#if os(macOS)
import AppKit
import AppState
import ChatHost
import DesignSystem
import SwiftUI
import Testing
@testable import ShellUI

/// Codex's mark, an app icon on its own plate: in the sidebar's round mark the plate fills the disc, cut by its
/// circle; pictures of the inline marks at the sizes the tabs, pane headers and usage rows draw them.
@Suite("Codex mark") @MainActor
struct CodexMarkTests {
    /// `view` drawn at `scale` pixels per point: its sRGB pixels, premultiplied (width, height, RGBA).
    static func pixels(_ view: some View, dark: Bool, scale: CGFloat) throws -> (w: Int, h: Int, px: [UInt8]) {
        let theme = Theme.system(for: dark ? .dark : .light)
        let r = ImageRenderer(content: view.environment(\.theme, theme).environment(\.colorScheme, dark ? .dark : .light))
        r.scale = scale
        let image = try #require(r.cgImage)
        let w = image.width, h = image.height
        var px = [UInt8](repeating: 0, count: w * h * 4)
        let space = try #require(CGColorSpace(name: CGColorSpace.sRGB))
        px.withUnsafeMutableBytes { buf in
            let ctx = CGContext(data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
            ctx?.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
        }
        return (w, h, px)
    }

    /// The plate reaches the disc's edge (no canvas ring around a smaller mark), the circle cuts its corners, and
    /// the cloud comes out about as large as the other marks' logos (0.62 to 0.78 of the diameter).
    @Test func aCodexDiscIsItsPlateCutByTheCircle() throws {
        for dark in [false, true] {
            let (w, h, px) = try Self.pixels(SidebarAgentDisc(kind: "codex", diameter: 16), dark: dark, scale: 8)
            func at(_ x: Int, _ y: Int) -> (r: Int, g: Int, b: Int, a: Int) {
                let i = (y * w + x) * 4
                return (Int(px[i]), Int(px[i + 1]), Int(px[i + 2]), Int(px[i + 3]))
            }
            let mode = dark ? "dark" : "light"
            #expect(at(1, 1).a == 0, "the circle cuts the plate's corner (\(mode))")
            let mid = h / 2
            let blue = (0..<w).filter { x in let p = at(x, mid); return p.a > 200 && p.b - p.r > 60 }
            let extent = Double((blue.max() ?? 0) - (blue.min() ?? 0) + 1) / Double(w)
            #expect(!blue.isEmpty && extent >= 0.62 && extent <= 0.78, "the cloud across the disc (\(mode)): \(blue.isEmpty ? 0 : extent)")
            // Just inside the circle, halfway down: the plate's own colour.
            let edge = at(w * 6 / 100, mid)
            let luma = (edge.r + edge.g + edge.b) / 3
            #expect(edge.a > 240, "the plate reaches the edge (\(mode)): \(edge)")
            if dark { #expect(luma < 70, "the black plate: \(edge)") } else { #expect(luma > 200, "the white plate: \(edge)") }
        }
    }

    /// Pictures, light and dark, when `YAHUI_SIDEBAR_SHOTS_DIR` is set: the round marks alone and stacked beside
    /// Claude's and omp's, a tab's tile, a pane header and a usage row's mark, each as those views draw it.
    @Test func codexMarkShots() async throws {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_SIDEBAR_SHOTS_DIR"], !dir.isEmpty else { return }
        try FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        typealias Layout = DesignTokens.Layout
        for dark in [false, true] {
            let theme = Theme.system(for: dark ? .dark : .light)
            let sheet = VStack(alignment: .leading, spacing: 14) {
                HStack(spacing: 10) {
                    ForEach(["codex", "claude", "omp", "opencode", "pi"], id: \.self) { SidebarAgentDisc(kind: $0, diameter: 16) }
                    SidebarAgentDisc(kind: "codex", diameter: 16).opacity(0.5)
                }
                HStack(spacing: 0) {
                    // Stacked with 40% overlap, the upper over the lower, as the row's stack lays them out.
                    ForEach(Array(["omp", "claude", "codex"].enumerated()), id: \.offset) { i, k in
                        SidebarAgentDisc(kind: k, diameter: 16).offset(x: CGFloat(i) * -6.4).zIndex(Double(i))
                    }
                }
                HStack(spacing: Layout.macTabSpacing) {
                    RoundedRectangle(cornerRadius: DesignTokens.Radius.tabTile)
                        .fill(theme.color(.nativeTabTileFill))
                        .frame(width: Layout.macTabTile, height: Layout.macTabTile)
                        .overlay { AgentMark(kind: "codex", size: Layout.macTabMark, tint: .nativeText) }
                    Text("review").font(.yahui(.macTabLabelSelected)).foregroundStyle(theme.color(.nativeText))
                    RoundedRectangle(cornerRadius: DesignTokens.Radius.tabTile)
                        .fill(theme.color(.nativeTabTileFill))
                        .frame(width: Layout.macTabTile, height: Layout.macTabTile)
                        .overlay { AgentMark(kind: "claude", size: Layout.macTabMark, tint: .nativeText) }
                    Text("tests").font(.yahui(.macTabLabelSelected)).foregroundStyle(theme.color(.nativeSecondary))
                }
                HStack(spacing: Layout.macPlateHeaderSpacing) {
                    AgentMark(kind: "codex", size: Layout.macProviderMark, tint: .nativeSecondary)
                    Text("Codex").font(.yahui(.macPaneTitle)).foregroundStyle(theme.color(.nativeText))
                    Text("Working · ~/meadow").font(.yahui(.macPaneTitle)).foregroundStyle(theme.color(.nativeSecondary))
                }
                HStack(spacing: 6) {
                    AgentMark(kind: "codex", size: Layout.macUsageMark, tint: .nativeText)
                    AgentMark(kind: "claude", size: Layout.macUsageMark, tint: .nativeText)
                    AgentMark(kind: "codex", size: Layout.macUsageMark, tint: .nativeText).opacity(DesignTokens.Opacity.macUsageMarkOff)
                    AgentMark(kind: "codex", size: 18, tint: .nativeText)
                    AgentMark(kind: "codex", size: 22, tint: .nativeText)
                }
            }
            .padding(14)
            .frame(width: 280, alignment: .leading)
            .background(theme.color(.nativeCanvas))
            .environment(\.theme, theme)
            .environment(\.colorScheme, theme.appearance.colorScheme)
            let hosting = NSHostingView(rootView: sheet)
            let window = NSWindow(contentRect: NSRect(origin: .zero, size: hosting.fittingSize), styleMask: [.titled], backing: .buffered, defer: false)
            window.isReleasedWhenClosed = false
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            window.contentView = hosting
            window.orderFront(nil)
            defer { window.close() }
            try await Task.sleep(nanoseconds: 400_000_000)
            let rep = try #require(hosting.bitmapImageRepForCachingDisplay(in: hosting.bounds))
            hosting.cacheDisplay(in: hosting.bounds, to: rep)
            let png = try #require(rep.representation(using: .png, properties: [:]))
            try png.write(to: URL(fileURLWithPath: "\(dir)/codex-marks-\(dark ? "dark" : "light").png"))
        }
    }
}
#endif
