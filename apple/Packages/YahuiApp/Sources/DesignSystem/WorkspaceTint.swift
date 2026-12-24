import SwiftUI

/// A workspace's colour from its hue (catalog `Workspace.hue`, degrees): one lightness and one chroma
/// for every hue, computed in OKLCH so a yellow and a blue look equally soft; one pair for light
/// appearance and one for dark.
public enum WorkspaceTint {
    /// OKLCH lightness and chroma of one appearance.
    public struct Tone: Equatable, Sendable {
        public let lightness: Double
        public let chroma: Double
    }

    /// Light appearance: a little deeper and fuller, so the block holds on a light ground.
    public static let light = Tone(lightness: 0.84, chroma: 0.09)
    /// Dark appearance: candy pastel on a dark ground.
    public static let dark = Tone(lightness: 0.86, chroma: 0.075)

    /// The colour as sRGB components in 0...1 (out-of-gamut channels clipped).
    public static func rgb(hue: Double, dark: Bool) -> (red: Double, green: Double, blue: Double) {
        let tone = dark ? Self.dark : Self.light
        let h = hue * .pi / 180
        let (L, a, b) = (tone.lightness, tone.chroma * cos(h), tone.chroma * sin(h))
        // OKLab to linear sRGB.
        let l = pow(L + 0.3963377774 * a + 0.2158037573 * b, 3)
        let m = pow(L - 0.1055613458 * a - 0.0638541728 * b, 3)
        let s = pow(L - 0.0894841775 * a - 1.2914855480 * b, 3)
        let r = 4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s
        let g = -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s
        let bl = -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s
        func encode(_ x: Double) -> Double {
            let c = min(max(x, 0), 1)
            return c <= 0.0031308 ? 12.92 * c : 1.055 * pow(c, 1 / 2.4) - 0.055
        }
        return (encode(r), encode(g), encode(bl))
    }

    public static func color(hue: Int, dark: Bool) -> Color {
        let c = rgb(hue: Double(hue), dark: dark)
        return Color(.sRGB, red: c.red, green: c.green, blue: c.blue)
    }
}

/// A workspace's colour block: a rounded square of its tint with a soft glow of the same colour
/// (weaker in light appearance), no border, in a `frame`-sided box where a row symbol sits.
public struct WorkspaceBlock: View {
    let hue: Int
    let dark: Bool
    let frame: CGFloat

    public init(hue: Int, dark: Bool, frame: CGFloat = 16) { self.hue = hue; self.dark = dark; self.frame = frame }

    /// The block's side within its box.
    public static func side(_ frame: CGFloat) -> CGFloat { (frame * 0.75).rounded() }

    public var body: some View {
        let tint = WorkspaceTint.color(hue: hue, dark: dark)
        let side = Self.side(frame)
        RoundedRectangle(cornerRadius: side / 4, style: .continuous)
            .fill(tint)
            .frame(width: side, height: side)
            .shadow(color: tint.opacity(dark ? 0.6 : 0.4), radius: 2.5)
            .frame(width: frame, height: frame)
            .accessibilityHidden(true)
    }
}
