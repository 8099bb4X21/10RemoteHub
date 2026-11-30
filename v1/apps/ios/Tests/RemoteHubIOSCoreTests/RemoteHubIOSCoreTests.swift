import Foundation
import XCTest
@testable import RemoteHubIOSCore

final class RemoteHubIOSCoreTests: XCTestCase {
    func testIOSCopyHasZeroJargonAndZeroBrandNames() {
        let all = [
            IOSCopy.appTitle,
            IOSCopy.subtitle,
            IOSCopy.capabilityNote,
            IOSCopy.startVoiceLabel,
            IOSCopy.copyTranscriptLabel,
            IOSCopy.runShortcutLabel,
        ].joined(separator: " ").lowercased()

        let bannedTerms = [
            "winusb", "gatt", "hogp", "0416:0602", "fiber0d", "g.722.1",
            "\u{4E2D}\u{56FD}\u{79FB}\u{52A8}", "\u{9B54}\u{767E}\u{76D2}", "\u{54AA}\u{5495}", "\u{7EFF}\u{8054}",
        ]
        for banned in bannedTerms {
            XCTAssertFalse(all.contains(banned), "Found banned term: \(banned)")
        }
    }

    func testWavHeaderWrapsPcm16k() {
        let pcm = Data(repeating: 0x12, count: 640)
        let wav = wrapPcm16kAsWav(pcm)
        XCTAssertEqual(wav.count, 684)
        XCTAssertEqual(String(data: wav.subdata(in: 0..<4), encoding: .ascii), "RIFF")
        XCTAssertEqual(String(data: wav.subdata(in: 8..<12), encoding: .ascii), "WAVE")
        XCTAssertEqual(String(data: wav.subdata(in: 36..<40), encoding: .ascii), "data")
    }

    func testShortcutURLValidation() {
        let url = buildShortcutRunURL(name: "晚安模式", inputText: "你好")
        XCTAssertNotNil(url)
        XCTAssertEqual(url?.scheme, "shortcuts")
        XCTAssertNil(buildShortcutRunURL(name: "   "))
        XCTAssertNil(buildShortcutRunURL(name: "bad\nname"))
    }
}
