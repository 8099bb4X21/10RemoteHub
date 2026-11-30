package org.remotehub.android.transport

import android.annotation.SuppressLint
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCallback
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothProfile
import android.content.Context
import android.os.Build
import org.remotehub.android.core.CoreFrameOutput
import org.remotehub.android.core.LocalMobileCoreBridge
import org.remotehub.android.core.MobileCoreBridge
import java.util.UUID

/**
 * Pure connection-generation & CCCD state tracker for [BleGattBridge] (unit-testable on JVM, R6-22, R7-18, R8-11).
 *
 * Advances [activeToken] on BOTH new connections AND spontaneous disconnects so late callbacks from a
 * dropped link (e.g. stale `AUDIO_START` or `RX`) can NEVER be accepted after disconnect!
 */
internal class BleGattSessionState {
    var activeToken: Long = 0L
        private set
    var connected: Boolean = false
        private set
    var ctlSubscribed: Boolean = false
        private set
    var rxSubscribed: Boolean = false
        private set
    var hidReportSubscribedCount: Int = 0
        private set

    val keyReady: Boolean
        get() = connected && hidReportSubscribedCount > 0

    val voiceReady: Boolean
        get() = connected && ctlSubscribed && rxSubscribed

    fun beginConnection(): Long {
        activeToken += 1L
        connected = false
        ctlSubscribed = false
        rxSubscribed = false
        hidReportSubscribedCount = 0
        return activeToken
    }

    fun isCurrent(token: Long): Boolean = token == activeToken && token > 0L

    fun onDisconnected(token: Long): Boolean {
        if (!isCurrent(token)) return false
        activeToken += 1L
        connected = false
        ctlSubscribed = false
        rxSubscribed = false
        hidReportSubscribedCount = 0
        return true
    }

    fun onServicesReady(token: Long): Boolean {
        if (!isCurrent(token)) return false
        connected = true
        ctlSubscribed = false
        rxSubscribed = false
        hidReportSubscribedCount = 0
        return true
    }

    fun onDescriptorWriteResult(token: Long, charUuid: UUID?, success: Boolean): Boolean {
        if (!isCurrent(token)) return false
        if (!success) {
            if (charUuid == BleGattBridge.UUID_ATV_CTL || charUuid == BleGattBridge.UUID_ATV_RX) {
                ctlSubscribed = false
                rxSubscribed = false
            }
            return true
        }
        when (charUuid) {
            BleGattBridge.UUID_ATV_CTL -> ctlSubscribed = true
            BleGattBridge.UUID_ATV_RX -> rxSubscribed = true
            BleGattBridge.UUID_HID_REPORT -> hidReportSubscribedCount += 1
        }
        return true
    }
}

/**
 * Pure single-in-flight GATT operation serializer (unit-testable on JVM, R8-12).
 */
internal class GattOperationQueue<Op> {
    private val queue = ArrayDeque<Op>()
    var inFlight: Boolean = false
        private set

    fun clear() {
        queue.clear()
        inFlight = false
    }

    fun enqueue(op: Op) {
        queue.addLast(op)
    }

    fun pollNextIfIdle(): Op? {
        if (inFlight) return null
        val next = queue.removeFirstOrNull() ?: return null
        inFlight = true
        return next
    }

    fun clearInFlight() {
        inFlight = false
    }

    fun completeAndPollNext(): Op? {
        inFlight = false
        return pollNextIfIdle()
    }
}

/**
 * Serialized token-checked coordinator wrapping token validation, core decoder mutation,
 * session reset, and state/permission/output publication under ONE lock (`publishLock`) so a
 * paused stale callback can NEVER mutate `core` or publish permission denial after disconnect
 * or peer replacement (unit-testable on JVM, R7-20, R8-11, R9-06, R9-07)!
 */
internal class BleGattEventDispatcher(
    private val stateLock: Any,
    private val session: BleGattSessionState,
    private val onOutput: (CoreFrameOutput) -> Unit,
    private val onConnectionState: (connected: Boolean, keyReady: Boolean, voiceReady: Boolean) -> Unit,
    private val onSessionReset: () -> Unit = {},
    private val onPermissionDenied: () -> Unit = {},
) {
    private val publishLock = Any()

    /**
     * Start a new connection generation: invalidates any prior peer, clears decoder/capture state,
     * and IMMEDIATELY publishes `(connected=false, keyReady=false, voiceReady=false)` when
     * `notifyDisconnected` is true so replacing a connected peer clears readiness & interception (R9-07).
     */
    fun beginConnectionLocked(
        notifyDisconnected: Boolean = true,
        beforeAdvance: () -> Unit = {},
    ): Long {
        synchronized(publishLock) {
            val token = synchronized(stateLock) {
                beforeAdvance()
                session.beginConnection()
            }
            onSessionReset()
            if (notifyDisconnected) {
                onConnectionState(false, false, false)
            }
            return token
        }
    }

    /**
     * Atomically validate [token], invoke [coreAction] (mutating the shared core decoder), and
     * publish any resulting output while holding [publishLock] so disconnect/reset can NEVER
     * interleave between token check and core mutation (R9-06)!
     */
    fun dispatchNotificationIfCurrent(
        token: Long,
        verifyGattLocked: () -> Boolean = { true },
        coreAction: () -> CoreFrameOutput,
    ): CoreFrameOutput? {
        synchronized(publishLock) {
            val valid = synchronized(stateLock) { session.isCurrent(token) && verifyGattLocked() }
            if (!valid) return null
            val output = coreAction()
            if (output.voiceEdge != null || output.pcm16k.isNotEmpty() || output.keys.isNotEmpty()) {
                onOutput(output)
            }
            return output
        }
    }

    fun publishConnectionState(token: Long, connected: Boolean, keyReady: Boolean, voiceReady: Boolean): Boolean {
        synchronized(publishLock) {
            val valid = synchronized(stateLock) { session.isCurrent(token) }
            if (!valid) return false
            onConnectionState(connected, keyReady, voiceReady)
            return true
        }
    }

    fun publishDisconnected(token: Long, afterInvalidate: () -> Unit = {}): Boolean {
        synchronized(publishLock) {
            val transitioned = synchronized(stateLock) {
                if (session.onDisconnected(token)) {
                    afterInvalidate()
                    true
                } else {
                    false
                }
            }
            if (!transitioned) return false
            onSessionReset()
            onConnectionState(false, false, false)
            return true
        }
    }

    /**
     * Atomically validate [token] before invalidating the link and publishing permission denial so
     * an old superseded callback can NEVER emit denial against a newly ready replacement (R9-06)!
     */
    fun publishPermissionFailure(token: Long, afterInvalidate: () -> Unit = {}): Boolean {
        synchronized(publishLock) {
            val transitioned = synchronized(stateLock) {
                if (session.onDisconnected(token)) {
                    afterInvalidate()
                    true
                } else {
                    false
                }
            }
            if (!transitioned) return false
            onSessionReset()
            onConnectionState(false, false, false)
            onPermissionDenied()
            return true
        }
    }

    fun publishForcedDisconnect(permissionError: Boolean = false) {
        synchronized(publishLock) {
            onConnectionState(false, false, false)
            if (permissionError) {
                onPermissionDenied()
            }
        }
    }

    fun publishOutput(token: Long, output: CoreFrameOutput): Boolean {
        synchronized(publishLock) {
            val valid = synchronized(stateLock) { session.isCurrent(token) }
            if (!valid) return false
            onOutput(output)
            return true
        }
    }
}

/**
 * Native Android `BluetoothGatt` bridge for `BLE HID (0x1812)` & `ATV Voice (AB5E0001)` remotes.
 *
 * - Supports BOTH API 26–32 and API 33+ notification callbacks (R6-22)
 * - Strictly serializes ALL descriptor & characteristic writes one-at-a-time via [GattOperationQueue] (R8-12)
 * - Supports controller-initiated ATV commands (`sendAtvCommand`) on the same queue (R9-10)
 * - Catches [SecurityException] across every GATT lifecycle & close call (R8-10, R9-06)
 * - Closes failed GATT handles on discovery failure / null connect / disconnect (R9-07, R9-08)
 */
class BleGattBridge(
    private val context: Context,
    private val core: MobileCoreBridge,
    onOutput: (CoreFrameOutput) -> Unit,
    onConnectionState: (connected: Boolean, keyReady: Boolean, voiceReady: Boolean) -> Unit,
    onSessionReset: () -> Unit = {},
    onPermissionDenied: () -> Unit = {},
) {
    companion object {
        val UUID_CCCD: UUID = UUID.fromString("00002902-0000-1000-8000-00805f9b34fb")
        val UUID_HID_SERVICE: UUID = UUID.fromString("00001812-0000-1000-8000-00805f9b34fb")
        val UUID_HID_REPORT: UUID = UUID.fromString("00002a4d-0000-1000-8000-00805f9b34fb")
        val UUID_ATV_SERVICE: UUID = UUID.fromString("ab5e0001-5a21-4f05-bc7d-af01f617b664")
        val UUID_ATV_TX: UUID = UUID.fromString("ab5e0002-5a21-4f05-bc7d-af01f617b664")
        val UUID_ATV_RX: UUID = UUID.fromString("ab5e0003-5a21-4f05-bc7d-af01f617b664")
        val UUID_ATV_CTL: UUID = UUID.fromString("ab5e0004-5a21-4f05-bc7d-af01f617b664")
    }

    private sealed class GattOp {
        data class EnableNotify(val char: BluetoothGattCharacteristic) : GattOp()
        data class WriteChar(val char: BluetoothGattCharacteristic, val payload: ByteArray) : GattOp()
    }

    private val stateLock = Any()
    private val session = BleGattSessionState()
    private val opQueue = GattOperationQueue<GattOp>()
    private val dispatcher = BleGattEventDispatcher(
        stateLock = stateLock,
        session = session,
        onOutput = onOutput,
        onConnectionState = onConnectionState,
        onSessionReset = onSessionReset,
        onPermissionDenied = onPermissionDenied,
    )
    private var gatt: BluetoothGatt? = null
    private var atvTxChar: BluetoothGattCharacteristic? = null
    private var atvCtlChar: BluetoothGattCharacteristic? = null
    private var atvRxChar: BluetoothGattCharacteristic? = null

    private fun clearGattRefsLocked(): BluetoothGatt? {
        val prev = gatt
        gatt = null
        atvTxChar = null
        atvCtlChar = null
        atvRxChar = null
        opQueue.clear()
        return prev
    }

    @SuppressLint("MissingPermission")
    private fun safeCloseGatt(g: BluetoothGatt?): Boolean {
        if (g == null) return true
        return try {
            g.close()
            true
        } catch (_: SecurityException) {
            false
        }
    }

    /**
     * Initiate a BLE GATT connection to [device]. Returns `false` if `connectGatt` immediately
     * returned `null` or threw [SecurityException] (R9-07).
     */
    @SuppressLint("MissingPermission")
    fun connect(device: BluetoothDevice): Boolean {
        var prevGatt: BluetoothGatt? = null
        val token = dispatcher.beginConnectionLocked(notifyDisconnected = true) {
            prevGatt = clearGattRefsLocked()
        }
        safeCloseGatt(prevGatt)
        val nextGatt = try {
            device.connectGatt(
                context,
                false,
                createCallback(token),
                BluetoothDevice.TRANSPORT_LE,
            )
        } catch (_: SecurityException) {
            dispatcher.publishPermissionFailure(token) { clearGattRefsLocked() }
            return false
        }
        if (nextGatt == null) {
            dispatcher.publishDisconnected(token) { clearGattRefsLocked() }
            return false
        }
        synchronized(stateLock) {
            if (session.isCurrent(token)) {
                gatt = nextGatt
            } else {
                safeCloseGatt(nextGatt)
                return false
            }
        }
        return true
    }

    @SuppressLint("MissingPermission")
    fun disconnect() {
        var prevGatt: BluetoothGatt? = null
        dispatcher.beginConnectionLocked(notifyDisconnected = false) {
            prevGatt = clearGattRefsLocked()
        }
        val closeOk = safeCloseGatt(prevGatt)
        dispatcher.publishForcedDisconnect(permissionError = !closeOk)
    }

    /**
     * Enqueue a controller-originated ATV TX command (such as `MIC_CLOSE = 0x0D` at the 60s cap or
     * when disabling remote-mic mode) through the serialized GATT write queue (R9-10).
     */
    @SuppressLint("MissingPermission")
    fun sendAtvCommand(payload: ByteArray): Boolean {
        if (payload.isEmpty()) return false
        val target: Triple<BluetoothGatt, Long, Boolean>? = synchronized(stateLock) {
            val g = gatt
            val tx = atvTxChar
            val token = session.activeToken
            if (g == null || tx == null || !session.connected || !session.isCurrent(token)) {
                null
            } else {
                opQueue.enqueue(GattOp.WriteChar(tx, payload.copyOf()))
                Triple(g, token, !opQueue.inFlight)
            }
        }
        val (g, token, shouldDrain) = target ?: return false
        if (shouldDrain) {
            drainNextOp(g, token, completedPrior = false)
        }
        return true
    }

    private fun handlePermissionFailure(g: BluetoothGatt, token: Long) {
        var oldGatt: BluetoothGatt? = null
        val wasCurrent = dispatcher.publishPermissionFailure(token) {
            if (gatt === g) {
                oldGatt = clearGattRefsLocked()
            }
        }
        if (wasCurrent) {
            safeCloseGatt(oldGatt ?: g)
        }
    }

    private fun createCallback(token: Long): BluetoothGattCallback = object : BluetoothGattCallback() {
        private fun isActiveGattLocked(g: BluetoothGatt): Boolean =
            session.isCurrent(token) && gatt === g

        @SuppressLint("MissingPermission")
        override fun onConnectionStateChange(g: BluetoothGatt, status: Int, newState: Int) {
            val isConnected = synchronized(stateLock) {
                if (!isActiveGattLocked(g)) {
                    if (newState != BluetoothProfile.STATE_CONNECTED) {
                        safeCloseGatt(g)
                    }
                    return
                }
                newState == BluetoothProfile.STATE_CONNECTED && status == BluetoothGatt.GATT_SUCCESS
            }
            if (isConnected) {
                try {
                    g.requestConnectionPriority(BluetoothGatt.CONNECTION_PRIORITY_HIGH)
                    if (!g.discoverServices()) {
                        // Close the failed GATT handle so disconnect/cleanup never leaks it (R9-08)!
                        dispatcher.publishDisconnected(token) {
                            if (gatt === g) clearGattRefsLocked()
                        }
                        safeCloseGatt(g)
                    }
                } catch (_: SecurityException) {
                    handlePermissionFailure(g, token)
                }
            } else {
                dispatcher.publishDisconnected(token) {
                    if (gatt === g) {
                        clearGattRefsLocked()
                    }
                }
                safeCloseGatt(g)
            }
        }

        @SuppressLint("MissingPermission")
        override fun onServicesDiscovered(g: BluetoothGatt, status: Int) {
            val connectedNow: Boolean
            synchronized(stateLock) {
                if (!isActiveGattLocked(g)) return
                if (status != BluetoothGatt.GATT_SUCCESS) {
                    connectedNow = false
                } else {
                    session.onServicesReady(token)
                    connectedNow = true
                    opQueue.clear()

                    val atvService = g.getService(UUID_ATV_SERVICE)
                    val tx = atvService?.getCharacteristic(UUID_ATV_TX)
                    val ctl = atvService?.getCharacteristic(UUID_ATV_CTL)
                    val rx = atvService?.getCharacteristic(UUID_ATV_RX)
                    if (tx != null && ctl != null && rx != null) {
                        atvTxChar = tx
                        atvCtlChar = ctl
                        atvRxChar = rx
                        opQueue.enqueue(GattOp.EnableNotify(ctl))
                        opQueue.enqueue(GattOp.EnableNotify(rx))
                    }

                    // Also subscribe to standard BLE HID (0x1812) input Report characteristics (0x2A4D) (R7-18).
                    val hidService = g.getService(UUID_HID_SERVICE)
                    if (hidService != null) {
                        for (ch in hidService.characteristics) {
                            if (ch.uuid == UUID_HID_REPORT &&
                                (ch.properties and BluetoothGattCharacteristic.PROPERTY_NOTIFY) != 0
                            ) {
                                opQueue.enqueue(GattOp.EnableNotify(ch))
                            }
                        }
                    }
                }
            }
            if (!connectedNow) {
                // Close the failed GATT handle cleanly on discovery failure (R9-08)!
                dispatcher.publishDisconnected(token) {
                    if (gatt === g) clearGattRefsLocked()
                }
                safeCloseGatt(g)
                return
            }
            dispatcher.publishConnectionState(token, true, false, false)
            drainNextOp(g, token, completedPrior = false)
        }

        @SuppressLint("MissingPermission")
        override fun onDescriptorWrite(
            g: BluetoothGatt,
            descriptor: BluetoothGattDescriptor,
            status: Int,
        ) {
            val keyReadyNow: Boolean
            val voiceReadyNow: Boolean
            synchronized(stateLock) {
                if (!isActiveGattLocked(g)) return
                val ok = status == BluetoothGatt.GATT_SUCCESS
                val wasVoiceReady = session.voiceReady
                session.onDescriptorWriteResult(token, descriptor.characteristic?.uuid, ok)
                if (!wasVoiceReady && session.voiceReady) {
                    atvTxChar?.let { tx ->
                        opQueue.enqueue(GattOp.WriteChar(tx, core.bleAtvCapsCommand()))
                    }
                }
                keyReadyNow = session.keyReady
                voiceReadyNow = session.voiceReady
            }
            dispatcher.publishConnectionState(token, true, keyReadyNow, voiceReadyNow)
            drainNextOp(g, token, completedPrior = true)
        }

        @SuppressLint("MissingPermission")
        override fun onCharacteristicWrite(
            g: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            status: Int,
        ) {
            synchronized(stateLock) {
                if (!isActiveGattLocked(g)) return
            }
            drainNextOp(g, token, completedPrior = true)
        }

        @SuppressLint("MissingPermission")
        override fun onCharacteristicChanged(
            g: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
            value: ByteArray,
        ) {
            handleCharacteristicChanged(g, token, characteristic, value)
        }

        @Deprecated("Deprecated in API 33; required for minSdk 26..32 compatibility")
        @Suppress("DEPRECATION")
        @SuppressLint("MissingPermission")
        override fun onCharacteristicChanged(
            g: BluetoothGatt,
            characteristic: BluetoothGattCharacteristic,
        ) {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.TIRAMISU) {
                val payload = characteristic.value ?: ByteArray(0)
                handleCharacteristicChanged(g, token, characteristic, payload)
            }
        }
    }

    @SuppressLint("MissingPermission")
    private fun drainNextOp(g: BluetoothGatt, token: Long, completedPrior: Boolean) {
        var firstIteration = true
        while (true) {
            val op: GattOp = synchronized(stateLock) {
                if (!session.isCurrent(token) || gatt !== g) return
                val next = if (firstIteration && completedPrior) {
                    opQueue.completeAndPollNext()
                } else {
                    opQueue.pollNextIfIdle()
                }
                firstIteration = false
                next ?: return
            }
            val started = try {
                when (op) {
                    is GattOp.EnableNotify -> enableNotify(g, op.char)
                    is GattOp.WriteChar -> writeCharacteristicCompat(g, op.char, op.payload)
                }
            } catch (_: SecurityException) {
                handlePermissionFailure(g, token)
                return
            }
            if (started) {
                return
            }
            val (keyReadyNow, voiceReadyNow) = synchronized(stateLock) {
                if (!session.isCurrent(token) || gatt !== g) return
                opQueue.clearInFlight()
                session.keyReady to session.voiceReady
            }
            dispatcher.publishConnectionState(token, true, keyReadyNow, voiceReadyNow)
        }
    }

    @SuppressLint("MissingPermission")
    private fun handleCharacteristicChanged(
        g: BluetoothGatt,
        token: Long,
        characteristic: BluetoothGattCharacteristic,
        value: ByteArray,
    ) {
        // Atomically verify token + mutate core decoder + publish output under publishLock so a
        // paused stale callback can NEVER reactivate `core` after disconnect/replacement (R9-06)!
        val output = dispatcher.dispatchNotificationIfCurrent(
            token = token,
            verifyGattLocked = { gatt === g },
        ) {
            when (characteristic.uuid) {
                UUID_ATV_CTL -> core.feedBleAtvCtl(value)
                UUID_ATV_RX -> core.feedBleAtvRx(value)
                UUID_HID_REPORT -> {
                    val srcKey = "hid:${characteristic.instanceId}"
                    (core as? LocalMobileCoreBridge)?.feedBleHidReport(value, srcKey)
                        ?: core.feedBleFiber0d(characteristic.instanceId, value)
                }
                else -> CoreFrameOutput()
            }
        } ?: return

        if (output.outboundCommands.isNotEmpty()) {
            var shouldDrain = false
            synchronized(stateLock) {
                val tx = atvTxChar
                if (tx != null && session.isCurrent(token) && gatt === g) {
                    for (cmd in output.outboundCommands) {
                        opQueue.enqueue(GattOp.WriteChar(tx, cmd))
                    }
                    shouldDrain = !opQueue.inFlight
                }
            }
            if (shouldDrain) {
                drainNextOp(g, token, completedPrior = false)
            }
        }
    }

    @SuppressLint("MissingPermission")
    @Suppress("DEPRECATION")
    private fun enableNotify(g: BluetoothGatt, char: BluetoothGattCharacteristic): Boolean {
        if (!g.setCharacteristicNotification(char, true)) {
            return false
        }
        val desc = char.getDescriptor(UUID_CCCD) ?: return false
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            g.writeDescriptor(desc, BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE) ==
                BluetoothGatt.GATT_SUCCESS
        } else {
            desc.value = BluetoothGattDescriptor.ENABLE_NOTIFICATION_VALUE
            g.writeDescriptor(desc)
        }
    }

    @SuppressLint("MissingPermission")
    @Suppress("DEPRECATION")
    private fun writeCharacteristicCompat(
        g: BluetoothGatt,
        char: BluetoothGattCharacteristic,
        payload: ByteArray,
    ): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU) {
            g.writeCharacteristic(
                char,
                payload,
                BluetoothGattCharacteristic.WRITE_TYPE_DEFAULT,
            ) == BluetoothGatt.GATT_SUCCESS
        } else {
            char.value = payload
            g.writeCharacteristic(char)
        }
    }
}
