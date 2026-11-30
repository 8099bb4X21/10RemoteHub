package org.remotehub.android.core

/**
 * Kotlin facade over `remotehub-ffi` (Rust `MobileCoreSession`).
 *
 * Bridges raw USB OTG interrupt reports and Android `BluetoothGatt` notifications directly into
 * the shared Rust core so protocol state machines, G.722.1 / IMA-ADPCM decoding, nine-key T9,
 * and Schema v2 configuration behave identically across Desktop, Android, and iOS.
 */
data class KeyEdge(
    val trigger: String,
    val down: Boolean,
)

data class CoreFrameOutput(
    val keys: List<KeyEdge> = emptyList(),
    val voiceEdge: Boolean? = null,
    val outboundCommands: List<ByteArray> = emptyList(),
    val pcm16k: ByteArray = ByteArray(0),
    val warnings: List<String> = emptyList(),
)

interface MobileCoreBridge {
    fun registerUsbHidDescriptor(interfaceNum: Int, descriptor: ByteArray)
    fun feedUsbKeyReport(interfaceNum: Int, packet: ByteArray): List<KeyEdge>
    fun usb0416ReadyFrame(): ByteArray
    fun feedUsb0416Voice(packet: ByteArray, nowMs: Long): CoreFrameOutput
    fun usb0416SetVoice(active: Boolean, nowMs: Long): CoreFrameOutput
    fun tickUsb0416(nowMs: Long): CoreFrameOutput
    fun initBleFiber0d(firmware: String, reportMap: ByteArray, useRemoteMic: Boolean)
    fun feedBleFiber0d(reportId: Int, data: ByteArray): CoreFrameOutput
    fun feedBleAtvCtl(data: ByteArray): CoreFrameOutput
    fun feedBleAtvRx(data: ByteArray): CoreFrameOutput
    fun bleAtvCapsCommand(): ByteArray
    fun lookupNineKey(digits: String): List<String>
    fun migrateConfigJson(rawJson: String): String
}
