import Foundation

/// Single source of truth for zero-jargon iOS / iPadOS user-facing copy.
/// Respects iOS sandbox boundaries: never promises background global key remapping or private USB drivers.
public enum IOSCopy {
    public static let appTitle = "10RemoteHub"
    public static let subtitle = "蓝牙遥控器语音助手与快捷指令伴侣"
    public static let capabilityNote = "支持直连蓝牙遥控器自带麦克风转文字、触发 iOS 快捷指令、前台演示翻页，以及同步桌面端配置。"
    public static let startVoiceLabel = "等待遥控器语音键"
    public static let copyTranscriptLabel = "复制转写结果"
    public static let runShortcutLabel = "触发快捷指令"
}

/// CoreBluetooth GATT UUIDs for BLE private voice remotes (`ATV Voice` `AB5E0001`).
/// Note: iOS CoreBluetooth hides standard `0x1812` HOGP services from apps, while private vendor
/// voice services remain directly accessible over CoreBluetooth.
public enum BleVoiceUUIDs {
    public static let atvVoiceService = "AB5E0001-5A21-4F05-BC7D-AF01F617B664"
    public static let atvVoiceTx = "AB5E0002-5A21-4F05-BC7D-AF01F617B664"
    public static let atvVoiceRx = "AB5E0003-5A21-4F05-BC7D-AF01F617B664"
    public static let atvVoiceCtl = "AB5E0004-5A21-4F05-BC7D-AF01F617B664"
}

/// Protocol bridging decoded 16 kHz PCM16LE audio from Rust `remotehub-ffi` into
/// Apple `SFSpeechRecognizer` or an OpenAI-compatible ASR endpoint.
public protocol IOSVoiceBridge: Sendable {
    func feedAtvControl(_ data: Data) -> [Data]
    func feedAtvAudio(_ data: Data) -> Data
}

/// Wraps raw 16 kHz mono PCM16LE bytes in a minimal 44-byte RIFF/WAV header for speech recognition or sharing.
public func wrapPcm16kAsWav(_ pcm: Data) -> Data {
    let sampleRate: UInt32 = 16_000
    let channels: UInt16 = 1
    let bitsPerSample: UInt16 = 16
    let byteRate: UInt32 = sampleRate * UInt32(channels) * UInt32(bitsPerSample) / 8
    let blockAlign: UInt16 = channels * bitsPerSample / 8
    let dataSize = UInt32(pcm.count)
    let riffSize = 36 + dataSize

    var out = Data(capacity: 44 + pcm.count)
    out.append(contentsOf: "RIFF".utf8)
    withUnsafeBytes(of: riffSize.littleEndian) { out.append(contentsOf: $0) }
    out.append(contentsOf: "WAVE".utf8)
    out.append(contentsOf: "fmt ".utf8)
    withUnsafeBytes(of: UInt32(16).littleEndian) { out.append(contentsOf: $0) }
    withUnsafeBytes(of: UInt16(1).littleEndian) { out.append(contentsOf: $0) }
    withUnsafeBytes(of: channels.littleEndian) { out.append(contentsOf: $0) }
    withUnsafeBytes(of: sampleRate.littleEndian) { out.append(contentsOf: $0) }
    withUnsafeBytes(of: byteRate.littleEndian) { out.append(contentsOf: $0) }
    withUnsafeBytes(of: blockAlign.littleEndian) { out.append(contentsOf: $0) }
    withUnsafeBytes(of: bitsPerSample.littleEndian) { out.append(contentsOf: $0) }
    out.append(contentsOf: "data".utf8)
    withUnsafeBytes(of: dataSize.littleEndian) { out.append(contentsOf: $0) }
    out.append(pcm)
    return out
}

/// Validates and sanitizes an iOS Shortcuts URL (`shortcuts://run-shortcut?name=...&input=text&text=...`).
public func buildShortcutRunURL(name: String, inputText: String? = nil) -> URL? {
    let trimmed = name.trimmingCharacters(in: .whitespacesAndNewlines)
    guard !trimmed.isEmpty, trimmed.count <= 120 else { return nil }
    guard !trimmed.unicodeScalars.contains(where: { $0.value < 32 }) else { return nil }

    var comps = URLComponents()
    comps.scheme = "shortcuts"
    comps.host = "run-shortcut"
    var items = [URLQueryItem(name: "name", value: trimmed)]
    if let text = inputText, !text.isEmpty {
        items.append(URLQueryItem(name: "input", value: "text"))
        items.append(URLQueryItem(name: "text", value: text))
    }
    comps.queryItems = items
    return comps.url
}
