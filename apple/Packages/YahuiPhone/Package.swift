// swift-tools-version: 6.2
import PackageDescription

// YahuiPhone: the iPhone app's own code over the Mac app's shared targets
// (apple/Packages/YahuiApp: AppState, YahuiBridge, DesignSystem and
// ChatHost, SharedUI). The app itself is apple/YahuiPhone (a generated Xcode
// project wrapping this package).
//
// - PhoneState: navigation, pairing, home sections, tab and pane-map
//   geometry, restoration. Foundation and AppState only, so `swift test`
//   runs it on macOS without a simulator.
// - PhoneUI: the SwiftUI screens (iOS only; on macOS the target is empty).
//
// On Linux only PhoneState and its tests exist (YahuiApp offers AppState there).
#if os(Linux)
let package = Package(
    name: "YahuiPhone",
    products: [.library(name: "PhoneState", targets: ["PhoneState"])],
    dependencies: [.package(path: "../YahuiApp")],
    targets: [
        .target(name: "PhoneState", dependencies: [.product(name: "AppState", package: "YahuiApp")]),
        .testTarget(name: "PhoneStateTests", dependencies: ["PhoneState", .product(name: "AppState", package: "YahuiApp")])
    ]
)
#else
let package = Package(
    name: "YahuiPhone",
    platforms: [.macOS(.v26), .iOS(.v26)],
    products: [
        .library(name: "PhoneState", targets: ["PhoneState"]),
        .library(name: "PhoneUI", targets: ["PhoneUI"]),
        .library(name: "UsageWidget", targets: ["UsageWidget"])
    ],
    dependencies: [.package(path: "../YahuiApp")],
    targets: [
        .target(name: "PhoneState", dependencies: [.product(name: "AppState", package: "YahuiApp")]),
        // The Home Screen usage widget: its file, its rules and its views, used by the app (it writes the file, Settings
        // chooses the providers) and by the widget extension (apple/YahuiPhone/Widget). Small: AppState, DesignSystem
        // and the provider marks, so the extension stays light; `swift test` renders its pictures on macOS.
        .target(
            name: "UsageWidget",
            dependencies: [
                .product(name: "AppState", package: "YahuiApp"),
                .product(name: "DesignSystem", package: "YahuiApp"),
                .product(name: "ProviderMarks", package: "YahuiApp")
            ],
            swiftSettings: [.swiftLanguageMode(.v5)]
        ),
        .target(
            name: "PhoneUI",
            dependencies: [
                "PhoneState",
                "UsageWidget",
                .product(name: "AppState", package: "YahuiApp"),
                .product(name: "DesignSystem", package: "YahuiApp"),
                .product(name: "ProviderMarks", package: "YahuiApp"),
                .product(name: "SharedUI", package: "YahuiApp"),
                .product(name: "ChatHost", package: "YahuiApp"),
                .product(name: "YahuiBridge", package: "YahuiApp", condition: .when(platforms: [.iOS])),
                // The terminal (GhosttyKit's iOS slices, patch 0004) and its sessions.
                .product(name: "TerminalKit", package: "YahuiApp", condition: .when(platforms: [.iOS])),
                .product(name: "TerminalSession", package: "YahuiApp", condition: .when(platforms: [.iOS])),
                // The shell views the iPad shares with the Mac (sidebar, tab strip,
                // plates, inspector, settings, sheets).
                .product(name: "PaneLayout", package: "YahuiApp", condition: .when(platforms: [.iOS])),
                .product(name: "ShellUI", package: "YahuiApp", condition: .when(platforms: [.iOS]))
            ]
        ),
        .testTarget(name: "PhoneStateTests", dependencies: ["PhoneState", .product(name: "AppState", package: "YahuiApp")]),
        .testTarget(name: "UsageWidgetTests", dependencies: ["UsageWidget", .product(name: "AppState", package: "YahuiApp")],
                    swiftSettings: [.swiftLanguageMode(.v5)])
    ]
)
#endif
