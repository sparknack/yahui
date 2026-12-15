#if os(macOS)
import AppKit
import AppState
import DesignSystem
import SwiftUI
import Testing
@testable import ChatHost

/// The muted glyph: a status mark whose alerts are muted draws `bell.slash` where the attention dot or
/// the working mark would be, in the secondary ink of the light and the dark theme; its words are
/// "Muted" and the state's.
@Suite("Muted mark") @MainActor
struct MutedMarkTests {
    /// What `StatusMarkView(mark)` draws in a theme: how many pixels it inks and their mean lightness
    /// (0 black, 1 white); no pixels when it draws nothing.
    private func ink(_ mark: StatusMark?, dark: Bool) throws -> (pixels: Int, lightness: Double) {
        let theme = Theme.system(for: dark ? .dark : .light)
        let renderer = ImageRenderer(content: StatusMarkView(mark).padding(2)
            .environment(\.theme, theme).environment(\.colorScheme, theme.appearance.colorScheme))
        renderer.scale = 2
        guard let image = renderer.cgImage else { return (0, 0) }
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
        var pixels = 0, sum = 0.0
        for i in stride(from: 0, to: bytes.count, by: 4) where bytes[i + 3] > 64 {
            let a = Double(bytes[i + 3])
            // Premultiplied: the colour is the components over alpha.
            sum += (Double(bytes[i]) + Double(bytes[i + 1]) + Double(bytes[i + 2])) / (3 * a)
            pixels += 1
        }
        return (pixels, pixels == 0 ? 0 : sum / Double(pixels))
    }

    /// A muted pane that needs the user: the glyph, dark ink on the light theme and light ink on the
    /// dark one (the secondary label colour), never the attention dot's colour.
    @Test func aMutedMarkDrawsTheGlyphInBothThemes() throws {
        let muted = StatusMark(state: .blocked, attention: 0, muted: true)
        let light = try ink(muted, dark: false)
        let dark = try ink(muted, dark: true)
        #expect(light.pixels >= 20, "the glyph is drawn on the light theme: \(light)")
        #expect(dark.pixels >= 20, "the glyph is drawn on the dark theme: \(dark)")
        #expect(light.lightness < 0.4, "dark ink on the light theme: \(light)")
        #expect(dark.lightness > 0.6, "light ink on the dark theme: \(dark)")
        // An idle pane that is not muted draws nothing; a muted idle one still shows the glyph.
        #expect(try ink(StatusMark(state: .idle, attention: 0), dark: false).pixels == 0)
        #expect(try ink(StatusMark(state: .idle, attention: 0, muted: true), dark: false).pixels >= 20)
    }

    /// The glyph's help tag and accessibility label: "Muted", then the state's words.
    @Test func itsWordsAreMutedAndTheState() {
        #expect(MutedMark.label(StatusMark(state: .blocked, attention: 0, muted: true).text) == "Muted, Needs you")
        #expect(MutedMark.label(nil) == "Muted")
        #expect(MutedMark.label("") == "Muted")
    }
}
#endif
