// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "RemoteHubIOS",
    platforms: [
        .iOS(.v17),
        .macOS(.v14),
    ],
    products: [
        .library(name: "RemoteHubIOSCore", targets: ["RemoteHubIOSCore"]),
    ],
    targets: [
        .target(
            name: "RemoteHubIOSCore",
            path: "Sources/RemoteHubIOSCore"
        ),
        .testTarget(
            name: "RemoteHubIOSCoreTests",
            dependencies: ["RemoteHubIOSCore"],
            path: "Tests/RemoteHubIOSCoreTests"
        ),
    ]
)
