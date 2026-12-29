// swift-tools-version: 6.0
import PackageDescription

// Run scripts/build-core.sh first. It writes the XCFramework and Sources/SoulbeetCore/Generated.
let package = Package(
    name: "SoulbeetCore",
    platforms: [.iOS(.v18)],
    products: [
        .library(name: "SoulbeetCore", targets: ["SoulbeetCore"]),
    ],
    targets: [
        .binaryTarget(name: "client_coreFFI", path: "client_coreFFI.xcframework"),
        .target(
            name: "SoulbeetCore",
            dependencies: ["client_coreFFI"],
            // UniFFI 0.29 generates Swift 5 code.
            swiftSettings: [.swiftLanguageMode(.v5)],
            linkerSettings: [
                .linkedFramework("CoreFoundation"),
                .linkedFramework("Security"),
            ]
        ),
        .testTarget(name: "SoulbeetCoreTests", dependencies: ["SoulbeetCore"]),
    ]
)
