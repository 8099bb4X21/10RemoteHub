package org.remotehub.android.core

import java.io.ByteArrayOutputStream

/**
 * Concrete Android implementation of [MobileCoreBridge] (R6-21, R7-18, R7-19, R8-13, R8-15).
 *
 * Implements the ATV Voice (`AB5E0001`) capability negotiation, exact frame accumulator,
 * IMA-ADPCM 16 kHz / 8 kHz linear-interpolated voice decoding, per-source BLE HID / FIBER0D
 * key decoding, and USB `0416:0602` ready handshake matching `v1/crates/core/src/protocols.rs`.
 */
class LocalMobileCoreBridge : MobileCoreBridge {
    private companion object {
        val STEP_TABLE = intArrayOf(
            7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 19, 21, 23, 25, 28, 31,
            34, 37, 41, 45, 50, 55, 60, 66, 73, 80, 88, 97, 107, 118, 130, 143,
            157, 173, 190, 209, 230, 253, 279, 307, 337, 371, 408, 449, 494, 544, 598, 658,
            724, 796, 876, 963, 1060, 1166, 1282, 1411, 1552, 1707, 1878, 2066, 2272, 2499,
            2749, 3024, 3327, 3660, 4026, 4428, 4871, 5358, 5894, 6484, 7132, 7845, 8630,
            9493, 10442, 11487, 12635, 13899, 15289, 16818, 18500, 20350, 22385, 24623, 27086,
            29794, 32767,
        )
        val INDEX_TABLE = intArrayOf(-1, -1, -1, -1, 2, 4, 6, 8, -1, -1, -1, -1, 2, 4, 6, 8)

        const val ATV_CTL_AUDIO_STOP = 0x00
        const val ATV_CTL_AUDIO_START = 0x04
        const val ATV_CTL_START_SEARCH = 0x08
        const val ATV_CTL_AUDIO_SYNC = 0x0A
        const val ATV_CTL_CAPS_RESP = 0x0B
        const val ATV_CTL_MIC_OPEN_REQ = 0x0C

        const val ATV_TX_GET_CAPS: Byte = 0x0A
        const val ATV_TX_MIC_OPEN: Byte = 0x0C
        const val ATV_TX_MIC_CLOSE: Byte = 0x0D

        const val CODEC_ADPCM_8K = 0x0001
        const val CODEC_ADPCM_16K = 0x0002

        const val FIBER0D_VOICE_KEY_REPORT = 0xF8

        val ATV_CMD_GET_CAPS = byteArrayOf(
            ATV_TX_GET_CAPS,
            0x01,
            0x00,
            0x00,
            (CODEC_ADPCM_8K or CODEC_ADPCM_16K).toByte(),
        )
    }

    private val lock = Any()
    private val usbDescriptors = mutableMapOf<Int, ByteArray>()
    // Per-report / per-characteristic held key sets so consumer-control reports NEVER falsely
    // release keys held on a keyboard report characteristic (R8-13)!
    private val heldHidKeysBySource = linkedMapOf<String, LinkedHashSet<String>>()

    // ATV Voice session state (parity with v1/crates/core/src/protocols.rs::AtvVoiceSession)
    private var useRemoteMic = true
    private var atvVersionMajor = 1
    private var atvVersionMinor = 0
    private var atvCodecsSupported = CODEC_ADPCM_8K or CODEC_ADPCM_16K
    private var atvFrameSize = 134
    private var atvSampleRate = 16_000
    private var atvActive = false
    private var atvAwaitingAudioStart = false
    private var adpcmPredictor = 0
    private var adpcmStepIndex = 0
    private var atvLast8kSample: Int? = null
    private val atvFrameBuf = ByteArrayOutputStream()

    override fun registerUsbHidDescriptor(interfaceNum: Int, descriptor: ByteArray) {
        synchronized(lock) {
            usbDescriptors[interfaceNum] = descriptor.copyOf()
        }
    }

    override fun feedUsbKeyReport(interfaceNum: Int, packet: ByteArray): List<KeyEdge> {
        synchronized(lock) {
            if (!usbDescriptors.containsKey(interfaceNum) || packet.isEmpty()) {
                return emptyList()
            }
            return decodeBootOrConsumerKeysLocked("usb:$interfaceNum", packet)
        }
    }

    override fun usb0416ReadyFrame(): ByteArray = byteArrayOf(0x03, 0x01)

    override fun feedUsb0416Voice(packet: ByteArray, nowMs: Long): CoreFrameOutput = CoreFrameOutput()

    override fun usb0416SetVoice(active: Boolean, nowMs: Long): CoreFrameOutput =
        CoreFrameOutput(voiceEdge = active)

    override fun tickUsb0416(nowMs: Long): CoreFrameOutput = CoreFrameOutput()

    override fun initBleFiber0d(firmware: String, reportMap: ByteArray, useRemoteMic: Boolean) {
        synchronized(lock) {
            this.useRemoteMic = useRemoteMic
            heldHidKeysBySource.clear()
        }
    }

    override fun feedBleFiber0d(reportId: Int, data: ByteArray): CoreFrameOutput {
        synchronized(lock) {
            if (data.isEmpty()) return CoreFrameOutput()
            if (reportId == FIBER0D_VOICE_KEY_REPORT && data.size >= 3 &&
                (data[0].toInt() and 0xFF) == 0x82 && (data[1].toInt() and 0xFF) == 0x03
            ) {
                val pressed = (data[2].toInt() and 0xFF) != 0
                val edges = listOf(KeyEdge("hid:7:234", pressed))
                if (!useRemoteMic) {
                    return CoreFrameOutput(keys = edges)
                }
                return if (pressed) {
                    CoreFrameOutput(
                        keys = edges,
                        voiceEdge = true,
                        outboundCommands = listOf(byteArrayOf(0x01)),
                    )
                } else {
                    CoreFrameOutput(
                        keys = edges,
                        voiceEdge = false,
                        outboundCommands = listOf(byteArrayOf(0x00)),
                    )
                }
            }
            return feedBleHidReportLocked("fiber0d:$reportId:${reportKindKey(data)}", data)
        }
    }

    /** Decode standard BLE HID (0x2A4D) keyboard / consumer-control report into key edges (R7-18, R8-13). */
    fun feedBleHidReport(data: ByteArray, sourceKey: String? = null): CoreFrameOutput {
        synchronized(lock) {
            if (data.isEmpty()) return CoreFrameOutput()
            val key = sourceKey ?: "ble:${reportKindKey(data)}"
            return feedBleHidReportLocked(key, data)
        }
    }

    private fun reportKindKey(data: ByteArray): String = when {
        data.size == 2 -> "consumer"
        data.size >= 8 -> "keyboard"
        else -> "compact:${data.size}"
    }

    private fun feedBleHidReportLocked(sourceKey: String, data: ByteArray): CoreFrameOutput {
        val edges = decodeBootOrConsumerKeysLocked(sourceKey, data)
        return CoreFrameOutput(keys = edges)
    }

    private fun isHeldByOtherSourceLocked(excludeKey: String, trigger: String): Boolean {
        for ((k, set) in heldHidKeysBySource) {
            if (k != excludeKey && trigger in set) return true
        }
        return false
    }

    private fun decodeBootOrConsumerKeysLocked(sourceKey: String, data: ByteArray): List<KeyEdge> {
        val nextHeld = linkedSetOf<String>()
        when {
            data.size == 2 -> {
                // Standard 16-bit LE Consumer Control usage (Page 12)
                val usage = (data[0].toInt() and 0xFF) or ((data[1].toInt() and 0xFF) shl 8)
                if (usage != 0) {
                    nextHeld.add("hid:12:$usage")
                }
            }
            data.size >= 8 -> {
                // Standard 8-byte HID keyboard report: [mods, reserved, k0..k5]
                val mods = data[0].toInt() and 0xFF
                for (bit in 0 until 8) {
                    if ((mods and (1 shl bit)) != 0) {
                        nextHeld.add("hid:7:${224 + bit}")
                    }
                }
                for (i in 2 until minOf(data.size, 8)) {
                    val code = data[i].toInt() and 0xFF
                    if (code >= 4) {
                        nextHeld.add("hid:7:$code")
                    }
                }
            }
            else -> {
                // Compact 1..7 byte report: treat non-zero bytes as Page 7 keyboard usages
                for (b in data) {
                    val code = b.toInt() and 0xFF
                    if (code >= 4) {
                        nextHeld.add("hid:7:$code")
                    }
                }
            }
        }
        val prevHeld = heldHidKeysBySource.getOrPut(sourceKey) { linkedSetOf() }
        val edges = mutableListOf<KeyEdge>()
        for (k in prevHeld) {
            if (k !in nextHeld && !isHeldByOtherSourceLocked(sourceKey, k)) {
                edges.add(KeyEdge(k, false))
            }
        }
        for (k in nextHeld) {
            if (k !in prevHeld && !isHeldByOtherSourceLocked(sourceKey, k)) {
                edges.add(KeyEdge(k, true))
            }
        }
        prevHeld.clear()
        prevHeld.addAll(nextHeld)
        return edges
    }

    override fun feedBleAtvCtl(data: ByteArray): CoreFrameOutput {
        synchronized(lock) {
            if (data.isEmpty()) return CoreFrameOutput()
            val opcode = data[0].toInt() and 0xFF
            return when (opcode) {
                ATV_CTL_CAPS_RESP -> {
                    if (data.size >= 9) {
                        atvVersionMajor = data[1].toInt() and 0xFF
                        atvVersionMinor = data[2].toInt() and 0xFF
                        atvCodecsSupported =
                            ((data[3].toInt() and 0xFF) shl 8) or (data[4].toInt() and 0xFF)
                        val frameSz =
                            ((data[5].toInt() and 0xFF) shl 8) or (data[6].toInt() and 0xFF)
                        if (frameSz in 20..512) {
                            atvFrameSize = frameSz
                        }
                    }
                    CoreFrameOutput()
                }
                ATV_CTL_START_SEARCH, ATV_CTL_MIC_OPEN_REQ -> {
                    if (!useRemoteMic) {
                        return CoreFrameOutput()
                    }
                    val cmd = micOpenCommandLocked()
                    if (atvActive) {
                        CoreFrameOutput(outboundCommands = listOf(cmd))
                    } else {
                        resetAtvStreamLocked()
                        atvActive = true
                        atvAwaitingAudioStart = true
                        CoreFrameOutput(voiceEdge = true, outboundCommands = listOf(cmd))
                    }
                }
                ATV_CTL_AUDIO_START -> {
                    if (!useRemoteMic) {
                        return CoreFrameOutput()
                    }
                    if (data.size >= 4) {
                        when (data[3].toInt() and 0xFF) {
                            CODEC_ADPCM_16K -> atvSampleRate = 16_000
                            CODEC_ADPCM_8K -> atvSampleRate = 8_000
                        }
                    }
                    if (atvActive) {
                        if (atvAwaitingAudioStart) {
                            atvAwaitingAudioStart = false
                        }
                        CoreFrameOutput()
                    } else {
                        resetAtvStreamLocked()
                        atvActive = true
                        atvAwaitingAudioStart = false
                        CoreFrameOutput(voiceEdge = true)
                    }
                }
                ATV_CTL_AUDIO_SYNC -> {
                    if (data.size >= 7) {
                        val hi = data[4].toInt()
                        val lo = data[5].toInt() and 0xFF
                        adpcmPredictor = ((hi shl 8) or lo).toShort().toInt()
                        adpcmStepIndex = (data[6].toInt() and 0xFF).coerceIn(0, STEP_TABLE.lastIndex)
                    }
                    CoreFrameOutput()
                }
                ATV_CTL_AUDIO_STOP -> finishVoiceLocked()
                else -> CoreFrameOutput()
            }
        }
    }

    override fun feedBleAtvRx(data: ByteArray): CoreFrameOutput {
        synchronized(lock) {
            if (!useRemoteMic || !atvActive || data.isEmpty()) return CoreFrameOutput()
            atvAwaitingAudioStart = false
            atvFrameBuf.write(data)
            val acc = atvFrameBuf.toByteArray()
            val pcmOut = ByteArrayOutputStream()
            var consumed = 0
            while (acc.size - consumed >= atvFrameSize) {
                val framePcm = decodeAtvFrameLocked(acc, consumed, atvFrameSize)
                pcmOut.write(framePcm)
                consumed += atvFrameSize
            }
            if (consumed > 0) {
                atvFrameBuf.reset()
                if (consumed < acc.size) {
                    atvFrameBuf.write(acc, consumed, acc.size - consumed)
                }
            }
            return CoreFrameOutput(pcm16k = pcmOut.toByteArray())
        }
    }

    override fun bleAtvCapsCommand(): ByteArray = ATV_CMD_GET_CAPS.copyOf()

    override fun lookupNineKey(digits: String): List<String> = emptyList()

    override fun migrateConfigJson(rawJson: String): String = rawJson

    fun setUseRemoteMic(enabled: Boolean): CoreFrameOutput {
        synchronized(lock) {
            if (enabled == useRemoteMic) return CoreFrameOutput()
            useRemoteMic = enabled
            return if (!enabled && atvActive) {
                val finished = finishVoiceLocked()
                finished.copy(outboundCommands = listOf(byteArrayOf(ATV_TX_MIC_CLOSE)))
            } else {
                CoreFrameOutput()
            }
        }
    }

    /**
     * Stop the active audio capture stream (e.g. at the 60s capture cap) while PRESERVING
     * the connected peer's negotiated ATV codec and frame size (R8-15)!
     */
    fun stopVoiceCapture(): CoreFrameOutput {
        synchronized(lock) {
            val finished = finishVoiceLocked()
            return finished.copy(outboundCommands = listOf(byteArrayOf(ATV_TX_MIC_CLOSE)))
        }
    }

    /** Reset ALL peer negotiation, voice stream, and held-key state on BLE disconnect or peer switch (R7-21, R8-11). */
    fun resetSession(): CoreFrameOutput {
        synchronized(lock) {
            val allHeld = linkedSetOf<String>()
            for (set in heldHidKeysBySource.values) {
                allHeld.addAll(set)
            }
            heldHidKeysBySource.clear()
            val releasedKeys = allHeld.map { KeyEdge(it, false) }
            val voiceFinished = finishVoiceLocked()
            atvVersionMajor = 1
            atvVersionMinor = 0
            atvCodecsSupported = CODEC_ADPCM_8K or CODEC_ADPCM_16K
            atvFrameSize = 134
            atvSampleRate = 16_000
            return CoreFrameOutput(
                keys = releasedKeys,
                voiceEdge = voiceFinished.voiceEdge,
            )
        }
    }

    private fun micOpenCommandLocked(): ByteArray {
        return if (atvVersionMajor >= 1) {
            if ((atvCodecsSupported and CODEC_ADPCM_16K) != 0) {
                atvSampleRate = 16_000
                byteArrayOf(ATV_TX_MIC_OPEN, 0x00, CODEC_ADPCM_16K.toByte())
            } else {
                atvSampleRate = 8_000
                byteArrayOf(ATV_TX_MIC_OPEN, 0x00, CODEC_ADPCM_8K.toByte())
            }
        } else {
            atvSampleRate = 8_000
            byteArrayOf(ATV_TX_MIC_OPEN)
        }
    }

    private fun resetAtvStreamLocked() {
        atvFrameBuf.reset()
        adpcmPredictor = 0
        adpcmStepIndex = 0
        atvLast8kSample = null
    }

    private fun finishVoiceLocked(): CoreFrameOutput {
        val was = atvActive
        atvActive = false
        atvAwaitingAudioStart = false
        resetAtvStreamLocked()
        return if (was) CoreFrameOutput(voiceEdge = false) else CoreFrameOutput()
    }

    private fun decodeAtvFrameLocked(buf: ByteArray, offset: Int, frameLength: Int): ByteArray {
        if (frameLength <= 6 || offset + frameLength > buf.size) return ByteArray(0)
        val hi = buf[offset + 3].toInt()
        val lo = buf[offset + 4].toInt() and 0xFF
        adpcmPredictor = ((hi shl 8) or lo).toShort().toInt()
        adpcmStepIndex = (buf[offset + 5].toInt() and 0xFF).coerceIn(0, STEP_TABLE.lastIndex)

        val payloadBytes = frameLength - 6
        val samples = IntArray(payloadBytes * 2)
        var outIdx = 0
        for (i in (offset + 6) until (offset + frameLength)) {
            val b = buf[i].toInt() and 0xFF
            val hiNib = (b ushr 4) and 0x0F
            val loNib = b and 0x0F
            samples[outIdx++] = decodeNibbleLocked(hiNib)
            samples[outIdx++] = decodeNibbleLocked(loNib)
        }

        return if (atvSampleRate == 8_000) {
            val out = ByteArrayOutputStream(samples.size * 4)
            var prev = atvLast8kSample ?: samples.firstOrNull() ?: 0
            for (cur in samples) {
                val mid = (prev + cur) shr 1
                writeLe16(out, mid)
                writeLe16(out, cur)
                prev = cur
            }
            if (samples.isNotEmpty()) {
                atvLast8kSample = samples.last()
            }
            out.toByteArray()
        } else {
            val out = ByteArrayOutputStream(samples.size * 2)
            for (s in samples) {
                writeLe16(out, s)
            }
            out.toByteArray()
        }
    }

    private fun decodeNibbleLocked(nibble: Int): Int {
        val step = STEP_TABLE[adpcmStepIndex]
        var diff = step shr 3
        if ((nibble and 1) != 0) diff += step shr 2
        if ((nibble and 2) != 0) diff += step shr 1
        if ((nibble and 4) != 0) diff += step
        adpcmPredictor = if ((nibble and 8) != 0) {
            (adpcmPredictor - diff).coerceIn(-32768, 32767)
        } else {
            (adpcmPredictor + diff).coerceIn(-32768, 32767)
        }
        adpcmStepIndex = (adpcmStepIndex + INDEX_TABLE[nibble]).coerceIn(0, STEP_TABLE.lastIndex)
        return adpcmPredictor
    }

    private fun writeLe16(out: ByteArrayOutputStream, sample: Int) {
        out.write(sample and 0xFF)
        out.write((sample ushr 8) and 0xFF)
    }
}
