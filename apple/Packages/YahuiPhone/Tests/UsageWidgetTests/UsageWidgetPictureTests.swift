#if os(macOS)
import AppKit
import AppState
import CoreImage
import DesignSystem
import SwiftUI
import Testing
import UniformTypeIdentifiers
@testable import UsageWidget

// The widget's pictures at the small size (170 pt, the system's 16 pt content margins), rendered without the Home
// Screen: 1, 2 and 3 providers in light and dark, the accented mode (approximated: the dark picture in one tint, as
// the system draws it), no reading yet, and an old reading. With YAHUI_WIDGET_SHOTS the PNGs go to that folder.

@MainActor @Suite struct UsageWidgetPictureTests {
    let now = Date()

    private func p(_ kind: String, _ name: String, status: String = "ok", readAt: TimeInterval = -120,
                   _ windows: [(String, Double, TimeInterval)]) -> UsageSnapshot.Provider {
        UsageSnapshot.Provider(kind: kind, name: name, status: status, readAt: now.addingTimeInterval(readAt), meters: windows.isEmpty ? [] : [
            windows.map { UsageSnapshot.Window(window: $0.0, usedPercent: $0.1, resetsAt: now.addingTimeInterval($0.2)) }])
    }

    private var claude: UsageSnapshot.Provider { p("claude", "Claude Code", [("five_hour", 42, 7900.0), ("seven_day", 63, 259_200.0)]) }
    private var codex: UsageSnapshot.Provider { p("codex", "Codex", [("300m", 86, 5100.0), ("10080m", 31, 432_000.0)]) }
    private var agy: UsageSnapshot.Provider { p("agy", "Antigravity CLI", [("five_hour", 100, 1800.0), ("seven_day", 48, 345_600.0)]) }
    private var grok: UsageSnapshot.Provider { p("grok", "Grok Build", status: "signed_out", []) }
    /// Both windows near their limit: only the lead one is coloured.
    private var hot: UsageSnapshot.Provider { p("codex", "Codex", [("300m", 88, 5100.0), ("10080m", 93, 432_000.0)]) }

    private func entry(_ providers: [UsageSnapshot.Provider]) -> UsageWidgetEntry {
        .at(now, snapshot: UsageSnapshot(writtenAt: now, providers: providers), choice: UsageWidgetChoice())
    }

    private func render(_ name: String, _ entry: UsageWidgetEntry, dark: Bool = false, tint: CIColor? = nil) throws {
        let scheme: ColorScheme = dark || tint != nil ? .dark : .light
        let view = UsageWidgetContent(entry: entry, margin: 16)
            .padding(16)
            .frame(width: 170, height: 170)
            .background(Theme.system(for: scheme).color(.nativeCanvas))
            .clipShape(RoundedRectangle(cornerRadius: 24, style: .continuous))
            .environment(\.colorScheme, scheme)
        let r = ImageRenderer(content: view)
        r.scale = 3
        var image = try #require(r.cgImage)
        #expect(image.width == 510 && image.height == 510)
        if let tint {
            let f = try #require(CIFilter(name: "CIColorMonochrome"))
            f.setValue(CIImage(cgImage: image), forKey: kCIInputImageKey)
            f.setValue(tint, forKey: kCIInputColorKey)
            f.setValue(1.0, forKey: kCIInputIntensityKey)
            let out = try #require(f.outputImage)
            image = try #require(CIContext().createCGImage(out, from: out.extent))
        }
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_WIDGET_SHOTS"] else { return }
        let url = URL(fileURLWithPath: dir).appendingPathComponent("widget-\(name).png")
        let dest = try #require(CGImageDestinationCreateWithURL(url as CFURL, UTType.png.identifier as CFString, 1, nil))
        CGImageDestinationAddImage(dest, image, nil)
        #expect(CGImageDestinationFinalize(dest))
    }

    @Test func oneTwoThreeLightAndDark() throws {
        for dark in [false, true] {
            let s = dark ? "dark" : "light"
            try render("1-\(s)", entry([claude]), dark: dark)
            try render("2-\(s)", entry([claude, codex]), dark: dark)
            try render("3-\(s)", entry([claude, codex, agy]), dark: dark)
        }
    }

    @Test func accentedEmptyStaleAndStates() throws {
        let tint = CIColor(red: 0.45, green: 0.7, blue: 1)
        try render("1-accented", entry([claude]), tint: tint)
        try render("3-accented", entry([claude, codex, agy]), tint: tint)
        try render("empty-light", entry([]))
        try render("empty-dark", entry([]), dark: true)
        let old = p("claude", "Claude Code", readAt: -3 * 3600, [("five_hour", 42, 7200.0), ("seven_day", 63, 259_200.0)])
        try render("1-stale", entry([old]))
        try render("3-stale-dark", entry([old, codex, agy]), dark: true)
        try render("3-signed-out", entry([claude, grok, agy]))
        try render("2-signed-out-dark", entry([grok, codex]), dark: true)
        try render("1-signed-out", entry([grok]))
        try render("2-hot", entry([hot, claude]))
        try render("3-hot-dark", entry([claude, hot, agy]), dark: true)
    }
}
#endif
