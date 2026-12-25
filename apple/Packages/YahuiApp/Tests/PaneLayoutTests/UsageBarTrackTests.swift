#if os(macOS)
import AppKit
import DesignSystem
import SwiftUI
import Testing
@testable import AppState
@testable import ProviderMarks
import ChatHost

/// A usage window's bar (`UsageBarTrack`) and the touch views that draw it: the period mark is a line the bar's
/// height at the elapsed share of the period, kept inside the bar, not cut by the capsule's round ends, visible over
/// a full fill; no period, no mark.
@Suite("Usage bar") @MainActor
struct UsageBarTrackTests {
    /// Rendered pixels at scale 2, premultiplied RGBA, rows from the top.
    private struct Bitmap: Equatable {
        let width: Int, height: Int
        let bytes: [UInt8]

        func alpha(_ x: Int, _ y: Int) -> Int { Int(bytes[(y * width + x) * 4 + 3]) }
        func rgba(_ x: Int, _ y: Int) -> [Int] { (0..<4).map { Int(bytes[(y * width + x) * 4 + $0]) } }
        /// The columns in which a pixel differs from `other`'s by more than antialiasing noise.
        func differingColumns(_ other: Bitmap) -> [Int] {
            (0..<width).filter { x in
                (0..<height).contains { y in zip(rgba(x, y), other.rgba(x, y)).contains { abs($0 - $1) > 24 } }
            }
        }
    }

    private static let scale = 2.0

    private func render(_ view: some View, dark: Bool = false) throws -> Bitmap {
        let theme = Theme.system(for: dark ? .dark : .light)
        let renderer = ImageRenderer(content: view.environment(\.theme, theme).environment(\.colorScheme, theme.appearance.colorScheme))
        renderer.scale = Self.scale
        let image = try #require(renderer.cgImage)
        let w = image.width, h = image.height
        var bytes = [UInt8](repeating: 0, count: w * h * 4)
        let space = try #require(CGColorSpace(name: CGColorSpace.sRGB))
        let drawn = bytes.withUnsafeMutableBytes { raw -> Bool in
            guard let ctx = CGContext(data: raw.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: space,
                                      bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return false }
            ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
            return true
        }
        try #require(drawn)
        return Bitmap(width: w, height: h, bytes: bytes)
    }

    private typealias Layout = DesignTokens.Layout

    /// A footer meter's bar: meter width × meter height.
    private func bar(percent: Double = 0, level: UsageLevel = .normal, elapsed: Double?, dark: Bool = false) throws -> Bitmap {
        try render(UsageBarTrack(percent: percent, level: level, elapsed: elapsed).frame(width: Layout.meterWidth, height: Layout.meterHeight),
                   dark: dark)
    }

    /// The columns a mark inks in an empty bar: the track is a faint wash, the mark nearly opaque.
    private func markColumns(_ b: Bitmap) -> [Int] {
        let mid = b.height / 2
        return (0..<b.width).filter { b.alpha($0, mid) > 150 }
    }

    @Test func theMarkSitsAtTheElapsedShareKeptHalfItsWidthInside() {
        let w = Layout.meterWidth, m = Layout.meterMark
        #expect(m == 1.5)
        #expect(abs(UsageBarTrack.markCenter(width: w, elapsed: 5.0 / 7, mark: m) - w * 5 / 7) < 0.001)
        #expect(abs(UsageBarTrack.markCenter(width: w, elapsed: 0.8, mark: m) - 25.6) < 0.001)
        #expect(UsageBarTrack.markCenter(width: w, elapsed: 0, mark: m) == m / 2)
        #expect(UsageBarTrack.markCenter(width: w, elapsed: 1, mark: m) == w - m / 2)
        #expect(UsageBarTrack.markCenter(width: w, elapsed: -0.3, mark: m) == m / 2)
        #expect(UsageBarTrack.markCenter(width: w, elapsed: 1.4, mark: m) == w - m / 2)
    }

    /// 7 days with 2 left: the mark at 5/7 of the bar, 1.5 pt wide, the bar's whole height; without a period none.
    @Test func aBarDrawsItsMarkAtTheElapsedShare() throws {
        let marked = try bar(elapsed: 5.0 / 7), plain = try bar(elapsed: nil)
        let cols = markColumns(marked)
        let centre = Double(cols.reduce(0, +)) / Double(max(cols.count, 1)) + 0.5
        let want = Double(Layout.meterWidth) * 5 / 7 * Self.scale
        #expect(!cols.isEmpty, "the mark is drawn")
        #expect(abs(centre - want) <= Self.scale, "its centre at 5/7 of the bar within 1 pt: \(cols), want \(want)")
        #expect(cols.count <= 4, "about 1.5 pt wide: \(cols)")
        let x = Int(want)
        #expect((0..<marked.height).allSatisfy { marked.alpha(x, $0) > 150 }, "the bar's whole height")
        #expect(markColumns(plain).isEmpty, "no period: no mark")
        #expect(marked.differingColumns(plain).allSatisfy { cols.contains($0) || abs(Double($0) - want) <= 3 },
                "the mark is all that differs")
    }

    /// Reset passed: the mark at the left edge, square, not cut by the capsule's round end; at the end the same.
    @Test func theRoundEndsDoNotCutTheMark() throws {
        let plain = try bar(percent: 100, elapsed: nil)
        #expect(plain.alpha(0, 0) < 128, "the capsule's corner is round (no mark)")
        let start = try bar(elapsed: 0)
        let h = start.height
        #expect(start.alpha(0, 0) > 150 && start.alpha(0, h - 1) > 150 && start.alpha(1, 0) > 150 && start.alpha(1, h - 1) > 150,
                "the mark fills the corner at the start")
        #expect(start.alpha(4, h / 2) < 150, "1.5 pt wide, at the edge")
        let end = try bar(elapsed: 1)
        let r = end.width - 1
        #expect(end.alpha(r, 0) > 150 && end.alpha(r, h - 1) > 150, "and at the end")
    }

    /// Over a full fill of each level, in the light and the dark theme, the mark's ink differs from the fill's.
    @Test func theMarkShowsOverAFullFill() throws {
        for dark in [false, true] {
            for level in [UsageLevel.normal, .attention, .danger] {
                let marked = try bar(percent: 100, level: level, elapsed: 0.5, dark: dark)
                let plain = try bar(percent: 100, level: level, elapsed: nil, dark: dark)
                let x = marked.width / 2, y = marked.height / 2
                let d = zip(marked.rgba(x, y).prefix(3), plain.rgba(x, y).prefix(3)).map { abs($0 - $1) }.max() ?? 0
                #expect(d > 60, "level \(level), dark \(dark): mark \(marked.rgba(x, y)) over fill \(plain.rgba(x, y))")
            }
        }
    }

    /// The touch popover's and the Info tab's windows: a window's bar carries its mark (and nothing else changes).
    @Test func theTouchWindowsDrawTheMark() throws {
        func windows(_ elapsed: Double?) throws -> Bitmap {
            let row = UsageRow(window: "seven_day", name: "Weekly", percent: 20, level: .normal, percentText: "20%",
                               detail: "resets in 2d", elapsed: elapsed)
            let w = PaneAccountUsage.Windows(sections: [.init(group: nil, name: nil, rows: [row])])
            return try render(AccountUsageWindowsView(windows: w).frame(width: 200))
        }
        let marked = try windows(0.5), plain = try windows(nil)
        let cols = marked.differingColumns(plain)
        #expect(!cols.isEmpty, "the bar shows the period mark")
        #expect(cols.allSatisfy { abs(Double($0) - 100 * Self.scale) <= 3 }, "only at half the bar: \(cols)")
    }
}
#endif
