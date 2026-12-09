import AppState
import DesignSystem
import Foundation
import Testing
@testable import TerminalKit
@testable import PaneLayout

/// The terminal theme must be readable on the plate in both appearances
/// (an earlier light grey on a light material was not).
@Suite("Terminal theme")
struct ThemeTests {
    static func luminance(_ hex: String) -> Double {
        let v = UInt32(hex.dropFirst().prefix(6), radix: 16) ?? 0
        func c(_ x: UInt32) -> Double {
            let s = Double(x) / 255
            return s <= 0.03928 ? s / 12.92 : pow((s + 0.055) / 1.055, 2.4)
        }
        return 0.2126 * c(v >> 16 & 0xFF) + 0.7152 * c(v >> 8 & 0xFF) + 0.0722 * c(v & 0xFF)
    }

    static func contrast(_ a: String, _ b: String) -> Double {
        let (x, y) = (luminance(a), luminance(b))
        return (max(x, y) + 0.05) / (min(x, y) + 0.05)
    }

    @Test(arguments: [ThemeAppearance.light, .dark])
    func foregroundReadsOnTheBackground(_ appearance: ThemeAppearance) {
        let theme = Theme.system(for: appearance.colorScheme)
        let v = TerminalTheme.value(for: theme)
        #expect(v.appearance == appearance.rawValue)
        #expect(v.palette.count == 16)
        #expect(Self.contrast(v.foreground, v.background) >= 7, "\(v.foreground) on \(v.background)")
        if appearance == .light {
            #expect(Self.luminance(v.foreground) < 0.2, "dark text in light appearance")
        } else {
            #expect(Self.luminance(v.foreground) > 0.5, "light text in dark appearance")
        }
    }

    @Test func ghosttyConfigCarriesTheColours() {
        let theme = Theme.system(for: .light)
        let text = TerminalTheme.configText(for: theme)
        let v = TerminalTheme.value(for: theme)
        #expect(text.contains("foreground = \(v.foreground)"))
        #expect(text.contains("palette = 15=\(v.palette[15])"))
        #expect(text.contains("background-opacity = 0"), "the plate shows through default cells")
    }
}

/// Small pure parts of the terminal surfaces.
@Suite("Terminal surface details")
struct SurfaceDetailTests {
    /// Herdr's frame shows or hides the tab's one cursor with its last DECTCEM.
    @Test func cursorShownIsTheFramesLastDecTcem() {
        #expect(HostedSurface.cursorShown(after: Data("\u{1b}[?25lcells\u{1b}[5;3H\u{1b}[?25h".utf8)) == true)
        #expect(HostedSurface.cursorShown(after: Data("\u{1b}[?25lcells\u{1b}[5;3H".utf8)) == false)
        #expect(HostedSurface.cursorShown(after: Data("plain".utf8)) == nil)
    }

    /// Trackpad scrolling: one line per 16 points, fractions carried; a
    /// direction change drops the carried part; a wheel notch is a line.
    @Test func wheelLinesCarryTrackpadFractions() {
        var r: CGFloat = 0
        #expect(TerminalSurfaceView.wheelLines(10, precise: true, remainder: &r) == 0)
        #expect(TerminalSurfaceView.wheelLines(10, precise: true, remainder: &r) == 1)
        #expect(TerminalSurfaceView.wheelLines(-8, precise: true, remainder: &r) == 0)
        #expect(TerminalSurfaceView.wheelLines(-24, precise: true, remainder: &r) == -2)
        #expect(TerminalSurfaceView.wheelLines(1, precise: false, remainder: &r) == 1)
        #expect(TerminalSurfaceView.wheelLines(-3, precise: false, remainder: &r) == -3)
    }
}
