// swift-tools-version: 5.10
import PackageDescription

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
        .executableTarget(
            name: "SakerMac",
            dependencies: ["CMPV"],
            path: "Sources/SakerMac",
            linkerSettings: [
                .linkedFramework("AppKit"),
                .linkedFramework("QuartzCore"),
                .linkedFramework("OpenGL"),
                .linkedFramework("CoreVideo"),
                .linkedFramework("IOKit"),
                .linkedFramework("MediaPlayer"),
                .linkedFramework("AVFoundation")
            ]
        ),
        .testTarget(
            name: "SakerMacTests",
            dependencies: ["SakerMac"],
            path: "Tests/SakerMacTests"
        )
    ]
)
