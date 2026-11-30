package org.remotehub.android.asr

import java.io.ByteArrayOutputStream
import java.io.DataOutputStream
import java.net.HttpURLConnection
import java.net.URL
import java.nio.charset.StandardCharsets

/**
 * Modular voice-to-text pipeline for Android.
 *
 * Phase 3 v1 ships an OpenAI-compatible HTTP ASR engine (keeping APK lightweight at ~15 MB).
 * Future offline Sherpa-ONNX / SenseVoice plugs into this exact interface without changing
 * transport or IME code.
 */
data class AsrConfig(
    val mode: AsrMode = AsrMode.OPENAI_COMPATIBLE_API,
    val apiBaseUrl: String = "",
    val apiKey: String = "",
    val model: String = "whisper-1",
)

enum class AsrMode {
    SYSTEM_SPEECH,
    OPENAI_COMPATIBLE_API,
}

interface VoiceAsrEngine {
    suspend fun transcribePcm16k(pcm16kMonoLe: ByteArray): Result<String>
}

/**
 * Concrete HTTP multipart ASR client compatible with OpenAI `/v1/audio/transcriptions` and
 * self-hosted Faster-Whisper / Whisper.cpp servers (R7-17).
 */
class OpenAiCompatibleAsrEngine(
    private val configProvider: () -> AsrConfig,
    private val connectTimeoutMs: Int = 8_000,
    private val readTimeoutMs: Int = 25_000,
) : VoiceAsrEngine {
    override suspend fun transcribePcm16k(pcm16kMonoLe: ByteArray): Result<String> {
        if (pcm16kMonoLe.isEmpty()) {
            return Result.failure(IllegalArgumentException("未采集到有效音频数据"))
        }
        val cfg = configProvider()
        val base = cfg.apiBaseUrl.trim().trimEnd('/')
        if (base.isEmpty()) {
            return Result.failure(
                IllegalStateException("未配置语音转文字服务地址，请在「语音」页面填写转写接口地址。")
            )
        }
        val endpoint = if (base.endsWith("/audio/transcriptions")) {
            base
        } else {
            "$base/audio/transcriptions"
        }
        val wavBytes = pcm16kToWav(pcm16kMonoLe)
        val model = cfg.model.trim().ifEmpty { "whisper-1" }
        val boundary = "----RemoteHubAsr${System.currentTimeMillis()}"

        return runCatching {
            val conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
                requestMethod = "POST"
                doOutput = true
                doInput = true
                connectTimeout = connectTimeoutMs
                readTimeout = readTimeoutMs
                setRequestProperty("Content-Type", "multipart/form-data; boundary=$boundary")
                if (cfg.apiKey.isNotBlank()) {
                    setRequestProperty("Authorization", "Bearer ${cfg.apiKey.trim()}")
                }
            }
            try {
                DataOutputStream(conn.outputStream).use { out ->
                    out.writeBytes("--$boundary\r\n")
                    out.writeBytes("Content-Disposition: form-data; name=\"model\"\r\n\r\n")
                    out.write(model.toByteArray(StandardCharsets.UTF_8))
                    out.writeBytes("\r\n")

                    out.writeBytes("--$boundary\r\n")
                    out.writeBytes(
                        "Content-Disposition: form-data; name=\"file\"; filename=\"voice.wav\"\r\n"
                    )
                    out.writeBytes("Content-Type: audio/wav\r\n\r\n")
                    out.write(wavBytes)
                    out.writeBytes("\r\n--$boundary--\r\n")
                    out.flush()
                }
                val code = conn.responseCode
                val stream = if (code in 200..299) conn.inputStream else conn.errorStream
                val body = stream?.bufferedReader(StandardCharsets.UTF_8)?.use { it.readText() } ?: ""
                if (code !in 200..299) {
                    throw IllegalStateException("转写接口返回 HTTP $code：${body.take(160)}")
                }
                extractTranscriptText(body)
            } finally {
                conn.disconnect()
            }
        }
    }
}

/**
 * Pure-Kotlin extractor for `"text": "..."` from OpenAI-compatible transcription JSON responses
 * (safe on both Android runtime and plain JVM unit tests without Android stub dependencies).
 */
internal fun extractTranscriptText(body: String): String {
    val trimmed = body.trim()
    if (trimmed.isEmpty()) return ""
    if (!trimmed.startsWith("{")) return trimmed

    val keyRegex = Regex(""""text"\s*:\s*"""")
    val match = keyRegex.find(trimmed) ?: return ""
    var i = match.range.last + 1
    val sb = StringBuilder()
    while (i < trimmed.length) {
        val c = trimmed[i]
        if (c == '"') {
            break
        }
        if (c == '\\' && i + 1 < trimmed.length) {
            i += 1
            when (val esc = trimmed[i]) {
                '"', '\\', '/' -> sb.append(esc)
                'b' -> sb.append('\b')
                'f' -> sb.append('\u000C')
                'n' -> sb.append('\n')
                'r' -> sb.append('\r')
                't' -> sb.append('\t')
                'u' -> {
                    if (i + 4 < trimmed.length) {
                        val hex = trimmed.substring(i + 1, i + 5)
                        val cp = hex.toIntOrNull(16)
                        if (cp != null) {
                            sb.append(cp.toChar())
                            i += 4
                        }
                    }
                }
                else -> sb.append(esc)
            }
        } else {
            sb.append(c)
        }
        i += 1
    }
    return sb.toString()
}

/** Wrap raw mono 16 kHz PCM16LE bytes in a minimal standard 44-byte RIFF/WAV header for HTTP ASR APIs. */
fun pcm16kToWav(pcm: ByteArray): ByteArray {
    val sampleRate = 16000
    val channels = 1
    val bitsPerSample = 16
    val byteRate = sampleRate * channels * bitsPerSample / 8
    val blockAlign = channels * bitsPerSample / 8
    val dataSize = pcm.size
    val riffSize = 36 + dataSize

    val out = ByteArray(44 + dataSize)
    fun putAscii(offset: Int, s: String) = s.forEachIndexed { i, c -> out[offset + i] = c.code.toByte() }
    fun putLe32(offset: Int, v: Int) {
        out[offset] = (v and 0xFF).toByte()
        out[offset + 1] = ((v ushr 8) and 0xFF).toByte()
        out[offset + 2] = ((v ushr 16) and 0xFF).toByte()
        out[offset + 3] = ((v ushr 24) and 0xFF).toByte()
    }
    fun putLe16(offset: Int, v: Int) {
        out[offset] = (v and 0xFF).toByte()
        out[offset + 1] = ((v ushr 8) and 0xFF).toByte()
    }

    putAscii(0, "RIFF")
    putLe32(4, riffSize)
    putAscii(8, "WAVE")
    putAscii(12, "fmt ")
    putLe32(16, 16)
    putLe16(20, 1) // PCM
    putLe16(22, channels)
    putLe32(24, sampleRate)
    putLe32(28, byteRate)
    putLe16(32, blockAlign)
    putLe16(34, bitsPerSample)
    putAscii(36, "data")
    putLe32(40, dataSize)
    System.arraycopy(pcm, 0, out, 44, dataSize)
    return out
}
