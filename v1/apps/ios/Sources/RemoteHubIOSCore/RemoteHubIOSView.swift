#if canImport(SwiftUI)
import SwiftUI

public struct RemoteHubIOSView: View {
    @State private var transcript: String = ""
    @State private var shortcutName: String = ""

    public init() {}

    public var body: some View {
        NavigationStack {
            Form {
                Section(header: Text("遥控器语音")) {
                    Text(IOSCopy.capabilityNote)
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                    TextField("按下遥控器语音键后的转写内容", text: $transcript, axis: .vertical)
                        .lineLimit(3...6)
                }

                Section(header: Text("触发快捷指令")) {
                    TextField("输入 iOS 快捷指令名称", text: $shortcutName)
                    if let url = buildShortcutRunURL(name: shortcutName, inputText: transcript) {
                        Link(IOSCopy.runShortcutLabel, destination: url)
                    }
                }
            }
            .navigationTitle(IOSCopy.appTitle)
        }
    }
}
#endif
