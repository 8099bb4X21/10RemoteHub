package org.remotehub.android.core

import android.Manifest
import android.accessibilityservice.AccessibilityService
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothManager
import android.content.Context
import android.content.pm.PackageManager
import android.os.Build
import android.security.keystore.KeyGenParameterSpec
import android.security.keystore.KeyProperties
import android.util.Base64
import android.view.KeyEvent
import androidx.core.content.ContextCompat
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import org.remotehub.android.asr.AsrConfig
import org.remotehub.android.asr.OpenAiCompatibleAsrEngine
import org.remotehub.android.asr.VoiceAsrEngine
import org.remotehub.android.service.RemoteAccessibilityService
import org.remotehub.android.service.RemoteImeService
import org.remotehub.android.transport.BleGattBridge
import java.io.ByteArrayOutputStream
import java.nio.charset.StandardCharsets
import java.security.KeyStore
import javax.crypto.Cipher
import javax.crypto.KeyGenerator
import javax.crypto.SecretKey
import javax.crypto.spec.GCMParameterSpec

/**
 * Bounded 16 kHz mono 16-bit PCM capture buffer (unit-testable on JVM, R7-21).
 */
internal class VoiceCaptureBuffer(
    val maxBytes: Int = MAX_CAPTURE_PCM_BYTES,
) {
    companion object {
        // 60 seconds @ 16,000 Hz * 2 bytes/sample = 1,920,000 bytes (matches Desktop 60s cap).
        const val MAX_CAPTURE_PCM_BYTES = 16_000 * 2 * 60
    }

    private val lock = Any()
    private val out = ByteArrayOutputStream()

    fun reset() {
        synchronized(lock) {
            out.reset()
        }
    }

    fun size(): Int = synchronized(lock) { out.size() }

    fun append(chunk: ByteArray): Boolean {
        if (chunk.isEmpty()) return false
        synchronized(lock) {
            val remaining = maxBytes - out.size()
            if (remaining <= 0) return true
            val toWrite = minOf(chunk.size, remaining)
            out.write(chunk, 0, toWrite)
            return out.size() >= maxBytes
        }
    }

    fun takeAndReset(): ByteArray {
        synchronized(lock) {
            val bytes = out.toByteArray()
            out.reset()
            return bytes
        }
    }
}

/**
 * Persistence interface for ASR settings so both production Android Keystore storage and JVM
 * unit tests share one atomic contract (R8-17, R9-11).
 */
interface AsrConfigStore {
    fun load(): AsrConfig
    fun save(config: AsrConfig): Result<Unit>
}

/**
 * Android Keystore-backed ASR preference store (R8-17, R9-11):
 * Encrypts the API key BEFORE writing ANY preference field so a Keystore failure can NEVER
 * commit a new endpoint URL paired with a stale encrypted key from an earlier configuration!
 */
class AndroidKeystoreAsrConfigStore(
    context: Context,
) : AsrConfigStore {
    private companion object {
        const val PREFS_NAME = "remotehub_asr_prefs"
        const val KEY_BASE_URL = "asr_base_url"
        const val KEY_MODEL = "asr_model"
        const val KEY_API_KEY_ENC = "asr_api_key_enc"
        const val KEYSTORE_PROVIDER = "AndroidKeyStore"
        const val KEY_ALIAS = "remotehub_asr_key_v1"
        const val GCM_TAG_BITS = 128
        const val GCM_IV_BYTES = 12
    }

    private val prefs = context.applicationContext.getSharedPreferences(PREFS_NAME, Context.MODE_PRIVATE)

    override fun load(): AsrConfig {
        val url = prefs.getString(KEY_BASE_URL, "")?.trim().orEmpty()
        val model = prefs.getString(KEY_MODEL, "whisper-1")?.trim().orEmpty().ifEmpty { "whisper-1" }
        val apiKey = prefs.getString(KEY_API_KEY_ENC, null)?.let(::decryptSecret).orEmpty()
        return AsrConfig(
            apiBaseUrl = url,
            apiKey = apiKey,
            model = model,
        )
    }

    override fun save(config: AsrConfig): Result<Unit> = runCatching {
        val secret = config.apiKey.trim()
        // Encrypt FIRST before modifying any SharedPreferences field (R9-11)!
        val encryptedSecret: String? = if (secret.isEmpty()) {
            null
        } else {
            encryptSecret(secret)
                ?: throw IllegalStateException("系统密钥库不可用，无法安全加密保存接口密钥，已中止保存。")
        }
        val editor = prefs.edit()
            .putString(KEY_BASE_URL, config.apiBaseUrl.trim())
            .putString(KEY_MODEL, config.model.trim().ifEmpty { "whisper-1" })
        if (encryptedSecret == null) {
            editor.remove(KEY_API_KEY_ENC)
        } else {
            editor.putString(KEY_API_KEY_ENC, encryptedSecret)
        }
        if (!editor.commit()) {
            throw IllegalStateException("写入本地配置失败，请重试。")
        }
    }

    private fun getOrCreateKey(): SecretKey? = runCatching {
        val ks = KeyStore.getInstance(KEYSTORE_PROVIDER).apply { load(null) }
        (ks.getKey(KEY_ALIAS, null) as? SecretKey) ?: run {
            val gen = KeyGenerator.getInstance(KeyProperties.KEY_ALGORITHM_AES, KEYSTORE_PROVIDER)
            gen.init(
                KeyGenParameterSpec.Builder(
                    KEY_ALIAS,
                    KeyProperties.PURPOSE_ENCRYPT or KeyProperties.PURPOSE_DECRYPT,
                )
                    .setBlockModes(KeyProperties.BLOCK_MODE_GCM)
                    .setEncryptionPaddings(KeyProperties.ENCRYPTION_PADDING_NONE)
                    .setKeySize(256)
                    .build()
            )
            gen.generateKey()
        }
    }.getOrNull()

    private fun encryptSecret(plain: String): String? = runCatching {
        val key = getOrCreateKey() ?: return null
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.ENCRYPT_MODE, key)
        val iv = cipher.iv
        val ct = cipher.doFinal(plain.toByteArray(StandardCharsets.UTF_8))
        val combined = ByteArray(iv.size + ct.size)
        System.arraycopy(iv, 0, combined, 0, iv.size)
        System.arraycopy(ct, 0, combined, iv.size, ct.size)
        Base64.encodeToString(combined, Base64.NO_WRAP)
    }.getOrNull()

    private fun decryptSecret(encoded: String): String? = runCatching {
        val key = getOrCreateKey() ?: return null
        val combined = Base64.decode(encoded, Base64.NO_WRAP)
        if (combined.size <= GCM_IV_BYTES) return null
        val iv = combined.copyOfRange(0, GCM_IV_BYTES)
        val ct = combined.copyOfRange(GCM_IV_BYTES, combined.size)
        val cipher = Cipher.getInstance("AES/GCM/NoPadding")
        cipher.init(Cipher.DECRYPT_MODE, key, GCMParameterSpec(GCM_TAG_BITS, iv))
        String(cipher.doFinal(ct), StandardCharsets.UTF_8)
    }.getOrNull()
}

data class AndroidSessionUiState(
    val useRemoteMic: Boolean = true,
    val bleConnected: Boolean = false,
    val keyReady: Boolean = false,
    val voiceReady: Boolean = false,
    val recordingActive: Boolean = false,
    val connectedDeviceName: String = "",
    val statusMessage: String = "未连接遥控器，点击下方按钮连接已配对的蓝牙遥控器。",
    val lastCommittedText: String = "",
    val lastKeyAction: String = "",
    val asrApiBaseUrl: String = "",
    val asrApiKey: String = "",
    val asrModel: String = "whisper-1",
    val bondedDevices: List<Pair<String, String>> = emptyList(),
)

/**
 * Lifecycle-owned controller wiring [LocalMobileCoreBridge], [BleGattBridge], [VoiceAsrEngine],
 * [RemoteAccessibilityService], and [RemoteImeService.commitDirectText] together (R6-21..R9-12).
 */
class RemoteSessionController(
    private val context: Context,
    asrEngine: VoiceAsrEngine? = null,
    configStore: AsrConfigStore? = null,
    private val maxVoiceDurationMs: Long = MAX_VOICE_DURATION_MS,
) {
    internal companion object {
        const val MAX_VOICE_DURATION_MS = 60_000L

        val DEFAULT_INTERCEPTED_KEYS = setOf(
            KeyEvent.KEYCODE_DPAD_UP,
            KeyEvent.KEYCODE_DPAD_DOWN,
            KeyEvent.KEYCODE_DPAD_LEFT,
            KeyEvent.KEYCODE_DPAD_CENTER,
            KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE,
        )
    }

    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private val core = LocalMobileCoreBridge()
    private val voiceCapture = VoiceCaptureBuffer()
    private val voiceTimerLock = Any()
    private var voiceWatchdogJob: Job? = null
    private var voiceSessionSeq: Long = 0L

    private val asrLock = Any()
    private val activeConfigStore: AsrConfigStore = configStore ?: AndroidKeystoreAsrConfigStore(context)
    private var asrConfig: AsrConfig = runCatching { activeConfigStore.load() }.getOrDefault(AsrConfig())
    private val activeAsrEngine: VoiceAsrEngine = asrEngine
        ?: OpenAiCompatibleAsrEngine(configProvider = { synchronized(asrLock) { asrConfig } })

    private val _uiState = MutableStateFlow(
        AndroidSessionUiState(
            asrApiBaseUrl = asrConfig.apiBaseUrl,
            asrApiKey = asrConfig.apiKey,
            asrModel = asrConfig.model,
        )
    )
    val uiState: StateFlow<AndroidSessionUiState> = _uiState.asStateFlow()

    private val bleBridge = BleGattBridge(
        context = context.applicationContext,
        core = core,
        onOutput = ::handleCoreOutput,
        onConnectionState = ::handleBleState,
        onSessionReset = ::resetLiveCaptureAndCore,
        onPermissionDenied = ::handleBlePermissionDenied,
    )

    init {
        RemoteAccessibilityService.interceptEnabled = false
        RemoteAccessibilityService.activeRemoteName = ""
        RemoteAccessibilityService.suppressedKeyCodes = DEFAULT_INTERCEPTED_KEYS
        RemoteAccessibilityService.onInterceptedKey = ::handleAccessibilityKey
    }

    private fun cancelVoiceWatchdog(): Long = synchronized(voiceTimerLock) {
        voiceWatchdogJob?.cancel()
        voiceWatchdogJob = null
        voiceSessionSeq += 1L
        voiceSessionSeq
    }

    private fun armVoiceWatchdog() {
        val seq = cancelVoiceWatchdog()
        val job = scope.launch {
            delay(maxVoiceDurationMs)
            val stillCurrent = synchronized(voiceTimerLock) { voiceSessionSeq == seq }
            if (!stillCurrent) return@launch
            // Enforce strict 60-second monotonic deadline even on pure silence (R9-10)!
            val stopOut = core.stopVoiceCapture()
            for (cmd in stopOut.outboundCommands) {
                bleBridge.sendAtvCommand(cmd)
            }
            val captured = voiceCapture.takeAndReset()
            finalizeCapturedAudio(captured, autoStoppedByLimit = true)
        }
        synchronized(voiceTimerLock) {
            if (voiceSessionSeq == seq) {
                voiceWatchdogJob = job
            } else {
                job.cancel()
            }
        }
    }

    private fun resetLiveCaptureAndCore() {
        cancelVoiceWatchdog()
        voiceCapture.reset()
        core.resetSession()
        RemoteAccessibilityService.interceptEnabled = false
        _uiState.update { it.copy(recordingActive = false) }
    }

    private fun handleBlePermissionDenied() {
        cancelVoiceWatchdog()
        RemoteAccessibilityService.interceptEnabled = false
        RemoteAccessibilityService.activeRemoteName = ""
        _uiState.update {
            it.copy(
                bleConnected = false,
                keyReady = false,
                voiceReady = false,
                recordingActive = false,
                statusMessage = "系统拒绝了蓝牙访问权限，请在系统设置中允许蓝牙权限后重试。",
            )
        }
    }

    fun hasBluetoothConnectPermission(): Boolean {
        return if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.S) {
            ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.BLUETOOTH_CONNECT,
            ) == PackageManager.PERMISSION_GRANTED
        } else {
            ContextCompat.checkSelfPermission(
                context,
                Manifest.permission.BLUETOOTH,
            ) == PackageManager.PERMISSION_GRANTED
        }
    }

    @SuppressLint("MissingPermission")
    fun refreshBondedDevices() {
        if (!hasBluetoothConnectPermission()) {
            _uiState.update {
                it.copy(
                    bondedDevices = emptyList(),
                    statusMessage = "请先授予蓝牙连接权限后再连接蓝牙遥控器。",
                )
            }
            return
        }
        val manager = context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        val adapter: BluetoothAdapter? = manager?.adapter
        try {
            if (adapter == null || !adapter.isEnabled) {
                _uiState.update {
                    it.copy(
                        bondedDevices = emptyList(),
                        statusMessage = "请先开启手机蓝牙并配对遥控器。",
                    )
                }
                return
            }
            val devices = adapter.bondedDevices
                ?.map { dev -> dev.address to (dev.name?.takeIf(String::isNotBlank) ?: dev.address) }
                ?.sortedBy { it.second }
                ?: emptyList()
            _uiState.update {
                it.copy(
                    bondedDevices = devices,
                    statusMessage = if (devices.isEmpty()) {
                        "系统蓝牙中暂无已配对遥控器，请先在系统蓝牙设置中配对。"
                    } else {
                        "检测到 ${devices.size} 个已配对蓝牙设备，点击即可建立直连。"
                    },
                )
            }
        } catch (_: SecurityException) {
            _uiState.update {
                it.copy(
                    bondedDevices = emptyList(),
                    statusMessage = "系统拒绝了蓝牙访问权限，请在系统设置中开启蓝牙权限后重试。",
                )
            }
        }
    }

    @SuppressLint("MissingPermission")
    fun connectByAddress(address: String) {
        if (!hasBluetoothConnectPermission()) {
            _uiState.update { it.copy(statusMessage = "缺少蓝牙连接权限，请先允许蓝牙权限。") }
            return
        }
        val manager = context.getSystemService(Context.BLUETOOTH_SERVICE) as? BluetoothManager
        val adapter = manager?.adapter ?: return
        try {
            val device: BluetoothDevice = adapter.getRemoteDevice(address)
            val label = device.name?.takeIf(String::isNotBlank) ?: address
            RemoteAccessibilityService.activeRemoteName = label
            _uiState.update {
                it.copy(
                    connectedDeviceName = label,
                    statusMessage = "正在连接「$label」…",
                )
            }
            if (!bleBridge.connect(device)) {
                RemoteAccessibilityService.activeRemoteName = ""
                _uiState.update {
                    it.copy(
                        bleConnected = false,
                        keyReady = false,
                        voiceReady = false,
                        recordingActive = false,
                        statusMessage = "无法发起蓝牙连接「$label」，请确认遥控器已唤醒并在范围内后重试。",
                    )
                }
            }
        } catch (_: IllegalArgumentException) {
            _uiState.update { it.copy(statusMessage = "蓝牙设备地址无效，请刷新列表后重试。") }
        } catch (_: SecurityException) {
            _uiState.update {
                it.copy(statusMessage = "系统拒绝了蓝牙连接权限，请在系统设置中允许蓝牙权限后重试。")
            }
        }
    }

    fun disconnect() {
        cancelVoiceWatchdog()
        RemoteAccessibilityService.interceptEnabled = false
        RemoteAccessibilityService.activeRemoteName = ""
        bleBridge.disconnect()
        _uiState.update {
            it.copy(
                bleConnected = false,
                keyReady = false,
                voiceReady = false,
                recordingActive = false,
                connectedDeviceName = "",
                statusMessage = "已断开遥控器连接。",
            )
        }
    }

    fun setUseRemoteMic(enabled: Boolean) {
        val out = core.setUseRemoteMic(enabled)
        if (!enabled) {
            cancelVoiceWatchdog()
            voiceCapture.reset()
            // Forward `MIC_CLOSE` to the active BLE peer when disabling remote mic mid-session (R9-10)!
            for (cmd in out.outboundCommands) {
                bleBridge.sendAtvCommand(cmd)
            }
        }
        _uiState.update {
            it.copy(
                useRemoteMic = enabled,
                recordingActive = if (!enabled) false else it.recordingActive,
            )
        }
        if (enabled && !_uiState.value.bleConnected) {
            refreshBondedDevices()
        }
    }

    /**
     * Atomically persist ASR config (encrypting API key BEFORE updating any field) and acknowledge
     * success ONLY after persistence succeeds (R9-11)!
     */
    fun updateAsrConfig(apiBaseUrl: String, apiKey: String, model: String): Boolean {
        val next = AsrConfig(
            apiBaseUrl = apiBaseUrl.trim(),
            apiKey = apiKey.trim(),
            model = model.trim().ifEmpty { "whisper-1" },
        )
        val saveRes = runCatching { activeConfigStore.save(next) }.fold(
            onSuccess = { it },
            onFailure = { Result.failure(it) },
        )
        return saveRes.fold(
            onSuccess = {
                synchronized(asrLock) {
                    asrConfig = next
                }
                _uiState.update {
                    it.copy(
                        asrApiBaseUrl = next.apiBaseUrl,
                        asrApiKey = next.apiKey,
                        asrModel = next.model,
                        statusMessage = "已保存语音转写接口配置。",
                    )
                }
                true
            },
            onFailure = { err ->
                _uiState.update {
                    it.copy(
                        statusMessage = "保存语音转写接口配置失败：${err.message ?: "存储不可用"}",
                    )
                }
                false
            },
        )
    }

    private fun handleBleState(connected: Boolean, bleKeyReady: Boolean, voiceReady: Boolean) {
        if (!connected) {
            cancelVoiceWatchdog()
        }
        RemoteAccessibilityService.interceptEnabled = connected
        val accessibilityActive = connected && RemoteAccessibilityService.instance != null
        val effectiveKeyReady = connected && (bleKeyReady || accessibilityActive)
        _uiState.update { prev ->
            val msg = when {
                connected && voiceReady && effectiveKeyReady ->
                    "已连接「${prev.connectedDeviceName}」，按键与语音通道均已就绪。"
                connected && voiceReady ->
                    "已连接「${prev.connectedDeviceName}」，遥控器语音通道已就绪。"
                connected && bleKeyReady ->
                    "已连接「${prev.connectedDeviceName}」，蓝牙按键通道已就绪。"
                connected && accessibilityActive ->
                    "已连接「${prev.connectedDeviceName}」，已通过无障碍服务接管遥控器按键。"
                connected ->
                    "已连接「${prev.connectedDeviceName}」，未检测到可用的遥控器按键或语音服务（可开启无障碍服务接管外接遥控器按键）。"
                else -> "遥控器连接已断开。"
            }
            prev.copy(
                bleConnected = connected,
                keyReady = effectiveKeyReady,
                voiceReady = voiceReady,
                recordingActive = if (!connected) false else prev.recordingActive,
                statusMessage = msg,
            )
        }
    }

    private fun handleAccessibilityKey(keyCode: Int, down: Boolean): Boolean {
        if (keyCode !in DEFAULT_INTERCEPTED_KEYS) {
            return false
        }
        if (!down) {
            return true
        }
        val svc = RemoteAccessibilityService.instance
        val label = when (keyCode) {
            KeyEvent.KEYCODE_DPAD_UP -> {
                svc?.performScroll(up = true)
                "向上滚动"
            }
            KeyEvent.KEYCODE_DPAD_DOWN -> {
                svc?.performScroll(up = false)
                "向下滚动"
            }
            KeyEvent.KEYCODE_DPAD_LEFT -> {
                svc?.performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK)
                "返回上一页"
            }
            KeyEvent.KEYCODE_DPAD_CENTER, KeyEvent.KEYCODE_MEDIA_PLAY_PAUSE -> {
                svc?.clickNodeByLabel("确定")
                "确认 / 播放暂停"
            }
            else -> return false
        }
        _uiState.update {
            it.copy(
                keyReady = true,
                lastKeyAction = label,
                statusMessage = "已执行遥控器按键动作：$label",
            )
        }
        return true
    }

    private fun handleBleHidKeys(keys: List<KeyEdge>) {
        val svc = RemoteAccessibilityService.instance
        for (edge in keys) {
            if (!edge.down) continue
            val label = when (edge.trigger) {
                "hid:7:82", "hid:12:233" -> {
                    svc?.performScroll(up = true)
                    "向上滚动 (${edge.trigger})"
                }
                "hid:7:81", "hid:12:234" -> {
                    svc?.performScroll(up = false)
                    "向下滚动 (${edge.trigger})"
                }
                "hid:12:548", "hid:7:41" -> {
                    svc?.performGlobalAction(AccessibilityService.GLOBAL_ACTION_BACK)
                    "返回 (${edge.trigger})"
                }
                else -> "收到按键 ${edge.trigger}"
            }
            _uiState.update {
                it.copy(
                    keyReady = true,
                    lastKeyAction = label,
                    statusMessage = "已收到蓝牙遥控器按键：$label",
                )
            }
        }
    }

    private fun handleCoreOutput(output: CoreFrameOutput) {
        if (output.keys.isNotEmpty()) {
            handleBleHidKeys(output.keys)
        }
        if (output.voiceEdge == true) {
            voiceCapture.reset()
            armVoiceWatchdog()
            _uiState.update { it.copy(recordingActive = true, statusMessage = "正在接收遥控器语音…") }
        }
        var hitCap = false
        if (output.pcm16k.isNotEmpty()) {
            hitCap = voiceCapture.append(output.pcm16k)
        }
        if (output.voiceEdge == false || hitCap) {
            cancelVoiceWatchdog()
            if (hitCap) {
                // Stop ONLY the audio stream at the 60s cap (preserving peer codec & frameSize, R8-15)
                // AND forward `MIC_CLOSE` to the active BLE peer (R9-10)!
                val stopOut = core.stopVoiceCapture()
                for (cmd in stopOut.outboundCommands) {
                    bleBridge.sendAtvCommand(cmd)
                }
            }
            val captured = voiceCapture.takeAndReset()
            finalizeCapturedAudio(captured, autoStoppedByLimit = hitCap)
        }
    }

    private fun finalizeCapturedAudio(captured: ByteArray, autoStoppedByLimit: Boolean) {
        if (captured.isEmpty()) {
            _uiState.update {
                it.copy(
                    recordingActive = false,
                    statusMessage = if (autoStoppedByLimit) {
                        "遥控器语音已超时（60 秒无有效音频），已自动停止录音。"
                    } else {
                        "未采集到有效语音，请按住遥控器语音键重试。"
                    },
                )
            }
            return
        }
        val prefix = if (autoStoppedByLimit) "已达单次 60 秒上限，" else ""
        _uiState.update {
            it.copy(
                recordingActive = false,
                statusMessage = "${prefix}遥控器语音采集结束，正在转写…",
            )
        }
        scope.launch {
            val res = activeAsrEngine.transcribePcm16k(captured)
            res.onSuccess { text ->
                val trimmed = text.trim()
                if (trimmed.isEmpty()) {
                    _uiState.update {
                        it.copy(statusMessage = "未识别到有效文字，请靠近遥控器重试。")
                    }
                } else {
                    val committed = RemoteImeService.commitDirectText(trimmed, sendEnter = false)
                    _uiState.update {
                        it.copy(
                            lastCommittedText = trimmed,
                            statusMessage = if (committed) {
                                "已通过输入法上屏：$trimmed"
                            } else {
                                "识别完成，但当前输入焦点未接受写入（请切换至 10RemoteHub 输入法并聚焦输入框）：$trimmed"
                            },
                        )
                    }
                }
            }.onFailure { err ->
                _uiState.update {
                    it.copy(statusMessage = "语音转文字失败：${err.message ?: "未知错误"}")
                }
            }
        }
    }

    fun close() {
        cancelVoiceWatchdog()
        RemoteAccessibilityService.interceptEnabled = false
        RemoteAccessibilityService.activeRemoteName = ""
        RemoteAccessibilityService.onInterceptedKey = null
        RemoteAccessibilityService.suppressedKeyCodes = emptySet()
        bleBridge.disconnect()
        scope.cancel()
    }
}
