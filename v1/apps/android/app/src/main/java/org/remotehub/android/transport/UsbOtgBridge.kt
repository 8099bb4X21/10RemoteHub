package org.remotehub.android.transport

import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbEndpoint
import android.hardware.usb.UsbInterface
import android.hardware.usb.UsbManager
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import org.remotehub.android.core.CoreFrameOutput
import org.remotehub.android.core.KeyEdge
import org.remotehub.android.core.MobileCoreBridge

/**
 * Non-Root Android USB OTG collector using standard `UsbManager`.
 *
 * Claims `0416:0602` key interfaces (1 & 4) independently from voice interface (3):
 * - Voice interface issues never block key reading (including `#` = `hid:7:204`).
 * - Kernel HID driver is detached via `claimInterface(intf, true)` so original keys never leak.
 */
class UsbOtgBridge(
    private val usbManager: UsbManager,
    private val core: MobileCoreBridge,
    private val scope: CoroutineScope,
    private val onKey: (KeyEdge) -> Unit,
    private val onVoiceFrame: (CoreFrameOutput) -> Unit,
    private val onHealthChanged: (keysReady: Boolean, voiceReady: Boolean) -> Unit,
) {
    companion object {
        const val VENDOR_0416 = 0x0416
        const val PRODUCT_0602 = 0x0602
        const val VOICE_INTERFACE = 3
        val KEY_INTERFACES = intArrayOf(1, 4)
        const val READ_EP_VOICE = 0x84
        const val WRITE_EP_VOICE = 0x05
    }

    private var conn: UsbDeviceConnection? = null
    private val claimed = mutableListOf<UsbInterface>()
    private val jobs = mutableListOf<Job>()

    fun attach(device: UsbDevice): Boolean {
        detach()
        if (!usbManager.hasPermission(device)) {
            onHealthChanged(false, false)
            return false
        }
        val connection = usbManager.openDevice(device) ?: run {
            onHealthChanged(false, false)
            return false
        }
        conn = connection

        var keysReady = false
        var voiceReady = false

        // 1. Claim key interfaces (decoupled from voice)
        for (idx in 0 until device.interfaceCount) {
            val intf = device.getInterface(idx)
            val isTargetKey = (device.vendorId == VENDOR_0416 && device.productId == PRODUCT_0602) &&
                (intf.id in KEY_INTERFACES)
            val isGenericHid = intf.interfaceClass == UsbConstants.USB_CLASS_HID &&
                !(device.vendorId == VENDOR_0416 && device.productId == PRODUCT_0602 && intf.id == VOICE_INTERFACE)

            if ((isTargetKey || isGenericHid) && connection.claimInterface(intf, true)) {
                claimed += intf
                val descriptor = ByteArray(1024)
                val len = connection.controlTransfer(
                    0x81, 6, 0x2200, intf.id, descriptor, descriptor.size, 1000
                )
                if (len > 0) {
                    runCatching {
                        core.registerUsbHidDescriptor(intf.id, descriptor.copyOf(len))
                        findInterruptEndpoint(intf, UsbConstants.USB_DIR_IN)?.let { ep ->
                            keysReady = true
                            startKeyLoop(connection, intf.id, ep)
                        }
                    }
                }
            }
        }

        // 2. Independently claim 0416:0602 voice interface 3
        if (device.vendorId == VENDOR_0416 && device.productId == PRODUCT_0602) {
            for (idx in 0 until device.interfaceCount) {
                val intf = device.getInterface(idx)
                if (intf.id == VOICE_INTERFACE && connection.claimInterface(intf, true)) {
                    claimed += intf
                    val inEp = findEndpointByAddress(intf, READ_EP_VOICE)
                    val outEp = findEndpointByAddress(intf, WRITE_EP_VOICE)
                    if (inEp != null && outEp != null) {
                        val ready = core.usb0416ReadyFrame()
                        connection.bulkTransfer(outEp, ready, ready.size, 1000)
                        voiceReady = true
                        startVoiceLoop(connection, inEp, outEp)
                    }
                }
            }
        }

        onHealthChanged(keysReady, voiceReady)
        return keysReady || voiceReady
    }

    private fun startKeyLoop(connection: UsbDeviceConnection, ifaceNum: Int, ep: UsbEndpoint) {
        jobs += scope.launch(Dispatchers.IO) {
            val buf = ByteArray(ep.maxPacketSize.coerceAtLeast(64))
            while (isActive) {
                val n = connection.bulkTransfer(ep, buf, buf.size, 200)
                if (n > 0) {
                    val edges = runCatching { core.feedUsbKeyReport(ifaceNum, buf.copyOf(n)) }
                        .getOrDefault(emptyList())
                    edges.forEach(onKey)
                }
            }
        }
    }

    private fun startVoiceLoop(
        connection: UsbDeviceConnection,
        inEp: UsbEndpoint,
        outEp: UsbEndpoint,
    ) {
        jobs += scope.launch(Dispatchers.IO) {
            val buf = ByteArray(64)
            while (isActive) {
                val now = System.currentTimeMillis()
                val n = connection.bulkTransfer(inEp, buf, buf.size, 50)
                val out = if (n > 0) {
                    core.feedUsb0416Voice(buf.copyOf(n), now)
                } else {
                    core.tickUsb0416(now)
                }
                for (cmd in out.outboundCommands) {
                    connection.bulkTransfer(outEp, cmd, cmd.size, 500)
                }
                if (out.voiceEdge != null || out.pcm16k.isNotEmpty() || out.warnings.isNotEmpty()) {
                    onVoiceFrame(out)
                }
                if (n <= 0) delay(10)
            }
        }
    }

    fun detach() {
        jobs.forEach { it.cancel() }
        jobs.clear()
        val c = conn
        if (c != null) {
            claimed.forEach { runCatching { c.releaseInterface(it) } }
            runCatching { c.close() }
        }
        claimed.clear()
        conn = null
        onHealthChanged(false, false)
    }

    private fun findInterruptEndpoint(intf: UsbInterface, direction: Int): UsbEndpoint? =
        (0 until intf.endpointCount)
            .map { intf.getEndpoint(it) }
            .firstOrNull { it.direction == direction }

    private fun findEndpointByAddress(intf: UsbInterface, address: Int): UsbEndpoint? =
        (0 until intf.endpointCount)
            .map { intf.getEndpoint(it) }
            .firstOrNull { it.address == address }
}
