// swift-tools-version: 6.0
import PackageDescription

let package = Package(
    name: "Watcher",
    platforms: [.macOS(.v15)],
    targets: [
        .target(name: "WatcherCore"),
        .executableTarget(name: "Watcher", dependencies: ["WatcherCore"]),
        .testTarget(name: "WatcherCoreTests", dependencies: ["WatcherCore"])
    ]
)
