// swift-tools-version: 5.10
import Foundation
import PackageDescription

let packageDir = URL(fileURLWithPath: #filePath).deletingLastPathComponent().path
let rustCoreLibDir = "\(packageDir)/rust-core/lib"

let package = Package(
    name: "SakerMac",
    platforms: [
        .macOS(.v13)
    ],
    products: [
        .executable(name: "Saker", targets: ["SakerMac"])
    ],
    targets: [
        .target(
            name: "CMPV",
            path: "Sources/CMPV",
            publicHeadersPath: "include"
        ),
        .target(
            name: "CFFmpegBridge",
            path: "Sources/CFFmpegBridge",
            publicHeadersPath: "include",
            cSettings: [
                .unsafeFlags(["-I/opt/homebrew/include", "-I/usr/local/include"])
            ]
        ),
        .target(
            name: "CSakerCore",
            path: "Sources/CSakerCore",
            publicHeadersPath: "include"
        ),
        .executableTarget(
            name: "SakerMac",
            dependencies: ["CMPV", "CFFmpegBridge", "CSakerCore"],
            path: "Sources/SakerMac",
            linkerSettings: [
                .unsafeFlags(["-L\(rustCoreLibDir)", "-lsaker_core"]),
                .linkedFramework("AppKit"),
                .linkedFramework("QuartzCore"),
                .linkedFramework("OpenGL"),
                .linkedFramework("CoreVideo"),
                .linkedFramework("IOKit"),
                .linkedFramework("MediaPlayer"),
                .linkedFramework("AVFoundation"),
                .linkedFramework("AudioToolbox"),
                .linkedFramework("CoreAudio"),
                .linkedFramework("Metal")
            ]
        ),
        .testTarget(
            name: "SakerMacTests",
            dependencies: ["SakerMac"],
            path: "Tests/SakerMacTests",
            linkerSettings: [
                .unsafeFlags(["-L\(rustCoreLibDir)", "-lsaker_core"]),
                .linkedFramework("AudioToolbox"),
                .linkedFramework("CoreAudio"),
                .linkedFramework("Metal")
            ]
        )
    ]
)
