// swift-tools-version:5.9
// Spike 3 (wave 20261130141126, package -4): overlay panel show latency.
// Evidence, not product code. Build: swift build -c release
import PackageDescription

let package = Package(
    name: "overlayspike",
    platforms: [.macOS(.v14)],
    targets: [
        .executableTarget(name: "overlayspike", path: "Sources/overlayspike")
    ]
)
