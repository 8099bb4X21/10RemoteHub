package org.remotehub.android

import kotlinx.coroutines.runBlocking
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import org.remotehub.android.asr.AsrConfig
import org.remotehub.android.asr.OpenAiCompatibleAsrEngine
import org.remotehub.android.asr.extractTranscriptText
import org.remotehub.android.asr.pcm16kToWav
import org.remotehub.android.core.CoreFrameOutput
import org.remotehub.android.core.LocalMobileCoreBridge
import org.remotehub.android.core.VoiceCaptureBuffer
import org.remotehub.android.service.RemoteAccessibilityService
import org.remotehub.android.transport.BleGattBridge
import org.remotehub.android.transport.BleGattEventDispatcher
import org.remotehub.android.transport.BleGattSessionState
import org.remotehub.android.transport.GattOperationQueue
import org.remotehub.android.ui.AndroidCopy

class CopyContractTest {
    @Test
    fun androidCopyContainsZeroJargonAndZeroBrandNames() {
        val all = listOf(
            AndroidCopy.title,
            AndroidCopy.onboardingTitle,
            AndroidCopy.onboardingAccessibility,
            AndroidCopy.voiceComputer,
            AndroidCopy.voiceRemote,
        ).joinToString(" ").lowercase()

        val bannedTerms = listOf(
            "winusb", "gatt", "hogp", "0416:0602", "fiber0d", "g.722.1", "evdev", "uinput",
            "\u4e2d\u56fd\u79fb\u52a8", "\u9b54\u767e\u76d2", "\u54aa\u5495", "\u7eff\u8054",
        )
        for (banned in bannedTerms) {
            assertFalse("Unexpected banned term: $banned", all.contains(banned))
        }
    }

    @Test
    fun wavHeaderWrapsPcm16kAccurately() {
        val pcm = ByteArray(640)
        val wav = pcm16kToWav(pcm)
        assertEquals(684, wav.size)
        assertEquals("RIFF", String(wav, 0, 4))
        assertEquals("WAVE", String(wav, 8, 4))
        assertEquals("data", String(wav, 36, 4))
    }

    @Test
    fun localCoreBridgeMatchesSharedAtvNegotiationFrameAccumulationCapPreserveAndMicGate() {
        val core = LocalMobileCoreBridge()
        assertEquals(5, core.bleAtvCapsCommand().size)

        // R7-19: Peer advertises 16 kHz ONLY (codecsSupported = 0x0002), frameSize = 134
        core.feedBleAtvCtl(
            byteArrayOf(0x0B, 0x01, 0x00, 0x00, 0x02, 0x00, 0x86.toByte(), 0x00, 0x14)
        )
        val openOut = core.feedBleAtvCtl(byteArrayOf(0x08))
        assertEquals(1, openOut.outboundCommands.size)
        assertEquals(
            "16kHz-only peer MUST be offered codec 2 (16kHz)",
            listOf(0x0C.toByte(), 0x00.toByte(), 0x02.toByte()),
            openOut.outboundCommands[0].toList(),
        )
        assertEquals(true, openOut.voiceEdge)

        val startAck = core.feedBleAtvCtl(byteArrayOf(0x04, 0x00, 0x00, 0x02))
        assertNull(startAck.voiceEdge)

        val twoFrames = ByteArray(268)
        val rxOut = core.feedBleAtvRx(twoFrames)
        assertEquals(1024, rxOut.pcm16k.size)

        val stopOut = core.feedBleAtvCtl(byteArrayOf(0x00))
        assertEquals(false, stopOut.voiceEdge)

        // R8-15 & R9-10: 8 kHz-only peer with 20-byte frames preserves negotiation across stopVoiceCapture()
        // and emits MIC_CLOSE (0x0D) for GATT transmission!
        core.feedBleAtvCtl(byteArrayOf(0x0B, 0x01, 0x00, 0x00, 0x01, 0x00, 0x14, 0x00, 0x14))
        val open8k = core.feedBleAtvCtl(byteArrayOf(0x08))
        assertEquals(listOf(0x0C.toByte(), 0x00.toByte(), 0x01.toByte()), open8k.outboundCommands[0].toList())
        val capStop = core.stopVoiceCapture()
        assertEquals(listOf(0x0D.toByte()), capStop.outboundCommands[0].toList())
        val reopen8k = core.feedBleAtvCtl(byteArrayOf(0x08))
        assertEquals(
            "stopVoiceCapture at cap must preserve negotiated 8 kHz codec",
            listOf(0x0C.toByte(), 0x00.toByte(), 0x01.toByte()),
            reopen8k.outboundCommands[0].toList(),
        )
        assertEquals(112, core.feedBleAtvRx(ByteArray(20)).pcm16k.size)

        // R7-19: Disabling remote mic MUST gate CTL_AUDIO_START and emit MIC_CLOSE
        val disableOut = core.setUseRemoteMic(false)
        assertEquals(listOf(0x0D.toByte()), disableOut.outboundCommands[0].toList())
        val gatedStart = core.feedBleAtvCtl(byteArrayOf(0x04, 0x00, 0x00, 0x02))
        assertNull(gatedStart.voiceEdge)
        val gatedRx = core.feedBleAtvRx(ByteArray(20))
        assertEquals(0, gatedRx.pcm16k.size)
    }

    @Test
    fun bleGattSessionStateDispatcherAndOpQueueIsolateCoreMutationDisconnectAndPermissionFailures() {
        val state = BleGattSessionState()
        val stateLock = Any()
        val publishedStates = mutableListOf<Triple<Boolean, Boolean, Boolean>>()
        val publishedOutputs = mutableListOf<CoreFrameOutput>()
        var resetCount = 0
        var permDenials = 0
        var coreInvocations = 0
        val dispatcher = BleGattEventDispatcher(
            stateLock = stateLock,
            session = state,
            onOutput = { publishedOutputs.add(it) },
            onConnectionState = { c, k, v -> publishedStates.add(Triple(c, k, v)) },
            onSessionReset = { resetCount += 1 },
            onPermissionDenied = { permDenials += 1 },
        )

        val conn1 = dispatcher.beginConnectionLocked(notifyDisconnected = true)
        assertEquals(1, resetCount)
        assertEquals(listOf(Triple(false, false, false)), publishedStates)
        assertTrue(state.onServicesReady(conn1))
        assertFalse(state.keyReady)
        assertFalse(state.voiceReady)

        assertTrue(state.onDescriptorWriteResult(conn1, BleGattBridge.UUID_ATV_CTL, true))
        assertFalse("voiceReady must stay false until BOTH CTL and RX CCCDs succeed", state.voiceReady)
        assertTrue(state.onDescriptorWriteResult(conn1, BleGattBridge.UUID_ATV_RX, true))
        assertTrue(state.voiceReady)
        assertFalse(state.keyReady)

        assertTrue(state.onDescriptorWriteResult(conn1, BleGattBridge.UUID_HID_REPORT, true))
        assertTrue(state.keyReady)

        // R8-11 & R9-06: Spontaneous disconnect invalidates conn1 token AND blocks core mutation!
        assertTrue(dispatcher.publishDisconnected(conn1))
        assertEquals(2, resetCount)
        val staleRes = dispatcher.dispatchNotificationIfCurrent(conn1) {
            coreInvocations += 1
            CoreFrameOutput(voiceEdge = true)
        }
        assertNull("Stale callback must NOT invoke core decoder after disconnect", staleRes)
        assertEquals(0, coreInvocations)
        assertTrue(publishedOutputs.isEmpty())

        // Peer replacement resets session & clears readiness immediately (R9-07)
        val conn2 = dispatcher.beginConnectionLocked(notifyDisconnected = true)
        assertEquals(3, resetCount)
        assertTrue(state.onServicesReady(conn2))
        assertTrue(dispatcher.publishConnectionState(conn2, true, false, false))
        // R9-06: Stale permission failure from conn1 MUST NOT publish denial against active conn2!
        assertFalse(dispatcher.publishPermissionFailure(conn1))
        assertEquals(0, permDenials)

        // R8-12: GattOperationQueue enforces strictly ONE in-flight write at a time
        val q = GattOperationQueue<String>()
        q.enqueue("cccd-ctl")
        q.enqueue("cccd-rx")
        q.enqueue("cccd-hid")
        assertEquals("cccd-ctl", q.pollNextIfIdle())
        assertNull("Second op MUST wait while first is in flight", q.pollNextIfIdle())
        assertEquals("cccd-rx", q.completeAndPollNext())
        q.enqueue("write-get-caps")
        assertEquals("cccd-hid", q.completeAndPollNext())
        assertEquals("write-get-caps", q.completeAndPollNext())
        assertNull(q.completeAndPollNext())
    }

    @Test
    fun voiceCaptureBufferEnforcesMaxByteLimitAndAsrEngineHandlesUnconfiguredAndJsonResponses() = runBlocking {
        val buf = VoiceCaptureBuffer(maxBytes = 100)
        assertFalse(buf.append(ByteArray(60)))
        assertEquals(60, buf.size())
        assertTrue(buf.append(ByteArray(80)))
        assertEquals(100, buf.size())
        val taken = buf.takeAndReset()
        assertEquals(100, taken.size)
        assertEquals(0, buf.size())

        val engine = OpenAiCompatibleAsrEngine(configProvider = { AsrConfig(apiBaseUrl = "") })
        val res = engine.transcribePcm16k(ByteArray(320))
        assertTrue(res.isFailure)
        assertEquals("你好，世界", extractTranscriptText("""{"text":"你好，世界"}"""))
        assertEquals("hello \"world\"", extractTranscriptText("""{"text": "hello \"world\""}"""))
    }

    @Test
    fun bleHidTracksHeldKeysPerSourceAndAccessibilityGatesLegacyDevicesAndRejectedRepeats() {
        val core = LocalMobileCoreBridge()
        val kbdDown = core.feedBleHidReport(byteArrayOf(0, 0, 82, 0, 0, 0, 0, 0), sourceKey = "hid:kbd")
        assertEquals(listOf("hid:7:82" to true), kbdDown.keys.map { it.trigger to it.down })

        val volDown = core.feedBleHidReport(byteArrayOf(0xE9.toByte(), 0x00), sourceKey = "hid:consumer")
        assertEquals(listOf("hid:12:233" to true), volDown.keys.map { it.trigger to it.down })

        val kbdStillHeld = core.feedBleHidReport(byteArrayOf(0, 0, 82, 0, 0, 0, 0, 0), sourceKey = "hid:kbd")
        assertTrue(kbdStillHeld.keys.isEmpty())

        val volUp = core.feedBleHidReport(byteArrayOf(0x00, 0x00), sourceKey = "hid:consumer")
        assertEquals(listOf("hid:12:233" to false), volUp.keys.map { it.trigger to it.down })

        val fDown = core.feedBleFiber0d(0xF8, byteArrayOf(0x82.toByte(), 0x03, 0x01))
        assertEquals(true, fDown.voiceEdge)
        assertEquals("hid:7:234", fDown.keys[0].trigger)

        // R8-14 & R9-09: Legacy API 28 internal keyboard excluded; verified BLE remote accepted
        assertFalse(
            RemoteAccessibilityService.isVerifiedExternalRemote(
                apiLevel = 28,
                isExternal = false,
                isVirtual = false,
                deviceId = 2,
                deviceName = "gpio-keys",
                connectedRemoteName = "BT Remote",
            )
        )
        assertFalse(
            RemoteAccessibilityService.isVerifiedExternalRemote(
                apiLevel = 28,
                isExternal = false,
                isVirtual = false,
                deviceId = 2,
                deviceName = "qwerty-keyboard",
                connectedRemoteName = "BT Remote",
            )
        )
        assertTrue(
            RemoteAccessibilityService.isVerifiedExternalRemote(
                apiLevel = 28,
                isExternal = false,
                isVirtual = false,
                deviceId = 5,
                deviceName = "BT Remote",
                connectedRemoteName = "BT Remote",
            )
        )
        // R9-09: Rejected initial press MUST NOT have its repeats consumed!
        val svc = RemoteAccessibilityService()
        val bound = setOf(19, 20)
        assertFalse(svc.processKeyEdge(true, true, 19, 0 /* ACTION_DOWN */, 0, bound) { _, _ -> false })
        assertFalse(svc.processKeyEdge(true, true, 19, 0 /* ACTION_DOWN */, 1, bound) { _, _ -> false })
        assertTrue(svc.processKeyEdge(true, true, 20, 0 /* ACTION_DOWN */, 0, bound) { _, _ -> true })
        assertTrue(svc.processKeyEdge(true, true, 20, 0 /* ACTION_DOWN */, 1, bound) { _, _ -> true })
        assertTrue(svc.processKeyEdge(true, true, 20, 1 /* ACTION_UP */, 0, bound) { _, _ -> true })
    }
}
