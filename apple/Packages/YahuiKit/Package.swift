// swift-tools-version: 6.2
import PackageDescription

// YahuiKit: the Rust client library (core/yahui-ffi) for Swift.
//
// - YahuiFFIRust: the static library and its C header, built by
//   apple/scripts/build-rust-apple.sh into YahuiFFI.xcframework (not committed).
// - YahuiFFI: the UniFFI-generated Swift (apple/scripts/gen-bindings.sh; committed).
// - YahuiKit: a thin hand-written layer (pull-based AsyncSequences,
//   Identifiable conformances, error helpers).
let package = Package(
    name: "YahuiKit",
    platforms: [.macOS(.v26), .iOS(.v26)],
    products: [
        .library(name: "YahuiKit", targets: ["YahuiKit"]),
        .library(name: "YahuiFFI", targets: ["YahuiFFI"])
    ],
    targets: [
        .binaryTarget(name: "YahuiFFIRust", path: "YahuiFFI.xcframework"),
        .target(
            name: "YahuiFFI",
            dependencies: ["YahuiFFIRust"],
            path: "Sources/YahuiFFI",
            // Generated code; strict Swift 6 checking is left to YahuiKit.
            swiftSettings: [.swiftLanguageMode(.v5)],
            linkerSettings: [
                .linkedFramework("Security"),
                // The iOS slices carry the Go runtime of the Tailscale node
                // (build-tailnet.sh), which also needs CoreFoundation.
                .linkedFramework("CoreFoundation", .when(platforms: [.iOS]))
            ]
        ),
        .target(name: "YahuiKit", dependencies: ["YahuiFFI"]),
        .testTarget(name: "YahuiKitTests", dependencies: ["YahuiKit"])
    ]
)
