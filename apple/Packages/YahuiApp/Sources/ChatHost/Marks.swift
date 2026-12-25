#if os(macOS)
import AppKit
private typealias PlatformImage = NSImage
#else
import UIKit
private typealias PlatformImage = UIImage
#endif
import AppState
import DesignSystem
import SwiftUI

/// The official provider mark beside an agent's name (ported from the old
/// app's `ChatUI/AgentBrandIcon.swift`; the PNGs are its `brands/`
/// resources, now in this target's bundle). Draws nothing for a kind
/// without a mark; check `hasMark(_:)` first and fall back to a symbol.
public struct AgentBrandIcon: View {
    let kind: String
    let size: CGFloat
    @Environment(\.theme) private var theme

    public init(kind: String, size: CGFloat) { self.kind = kind; self.size = size }

    public static func hasMark(_ kind: String?) -> Bool { kind.flatMap(brand).flatMap { images[$0] } != nil }

    /// Agents with an official mark (Brands/SOURCES.md); others show the monogram.
    enum Brand: String, CaseIterable {
        case codex, claude, pi, opencode, omp, agy
        /// The light-appearance image; `codex` and `opencode` also have a dark one.
        var resourceName: String {
            switch self {
            case .codex: "codex-light"
            case .opencode: "opencode-light"
            default: rawValue
            }
        }
        var darkResourceName: String? {
            switch self {
            case .codex: "codex-dark"
            case .opencode: "opencode-dark"
            default: nil
            }
        }
        /// Drawn as a template in the text colour (Pi); Claude keeps its orange;
        /// Codex and OpenCode their own light and dark versions (OpenCode's terms:
        /// no recolouring); oh-my-pi and Antigravity their own colours.
        var isMonochrome: Bool { self == .pi }
        /// The mark is an app icon on its own plate (the image trimmed to the plate):
        /// a round mark fills its circle with the plate instead of setting the mark on a disc.
        var isPlate: Bool { self == .codex }
    }

    /// Whether the kind's mark is an app icon on its own plate (`Brand.isPlate`).
    public static func isPlate(_ kind: String?) -> Bool { kind.flatMap(brand)?.isPlate ?? false }

    /// The agent kinds as Herdr and Yahui report them (yahui-agents
    /// `agents.rs`: `claude-code` → claude; `oh-my-pi` → omp; `antigravity…` → agy).
    public static func canonicalKind(_ kind: String) -> String {
        switch kind.trimmingCharacters(in: .whitespacesAndNewlines).lowercased() {
        case "claude", "claude-code", "claude_code": "claude"
        case "omp", "oh-my-pi": "omp"
        case "agy", "antigravity", "antigravity-cli", "antigravity_cli": "agy"
        case "opencode", "open-code": "opencode"
        // Grok Build (account usage only): no official mark here; its monogram "G".
        case "grok", "grok-build", "grok_build": "grok"
        case let k: k
        }
    }

    /// The packaged app keeps resource bundles in Contents/Resources; a
    /// `swift run` build finds them through `Bundle.module`.
    private static let directory: URL? = {
        if let r = Bundle.main.resourceURL {
            let packaged = r.appendingPathComponent("YahuiApp_ChatHost.bundle/Brands", isDirectory: true)
            if FileManager.default.fileExists(atPath: packaged.appendingPathComponent("claude.png").path) { return packaged }
        }
        return Bundle.module.url(forResource: "Brands", withExtension: nil)
    }()

    /// A bundled mark as a `data:` URL, for the chat page (cached). The page's
    /// marks never name a file: WebKit fetches CSS mask images in CORS mode,
    /// which fails for `file:` URLs, and a mask drew nothing in the empty
    /// state (a blank tile).
    @MainActor public static func dataURL(_ name: String) -> String {
        if let u = dataURLs[name] { return u }
        let u = (directory?.appendingPathComponent("\(name).png")).flatMap { try? Data(contentsOf: $0) }
            .map { "data:image/png;base64," + $0.base64EncodedString() } ?? ""
        dataURLs[name] = u
        return u
    }
    @MainActor private static var dataURLs: [String: String] = [:]

    private static func load(_ name: String) -> PlatformImage? {
        guard let url = directory?.appendingPathComponent("\(name).png") else { return nil }
        return PlatformImage(contentsOfFile: url.path)
    }

    private static let images: [Brand: PlatformImage] = {
        var out: [Brand: PlatformImage] = [:]
        for b in Brand.allCases { out[b] = load(b.resourceName) }
        return out
    }()

    private static let darkImages: [Brand: PlatformImage] = {
        var out: [Brand: PlatformImage] = [:]
        for b in Brand.allCases { if let n = b.darkResourceName { out[b] = load(n) } }
        return out
    }()

    static func brand(_ kind: String) -> Brand? { Brand(rawValue: canonicalKind(kind)) }

    @Environment(\.colorScheme) private var colorScheme

    public var body: some View {
        if let b = Self.brand(kind), let image = (colorScheme == .dark ? Self.darkImages[b] : nil) ?? Self.images[b] {
            platformImage(image)
                .renderingMode(b.isMonochrome ? .template : .original)
                .resizable()
                .interpolation(.high)
                .scaledToFit()
                .foregroundStyle(theme.color(.nativeText))
                .frame(width: size, height: size)
                .accessibilityHidden(true)
        }
    }
}

private func platformImage(_ i: PlatformImage) -> Image {
    #if os(macOS)
    Image(nsImage: i)
    #else
    Image(uiImage: i)
    #endif
}

/// The provider mark of a terminal's agent, else the terminal symbol.
public struct AgentMark: View {
    let kind: String?
    let size: CGFloat
    var tint: ColorToken = .nativeSecondary
    @Environment(\.theme) private var theme

    public init(kind: String?, size: CGFloat, tint: ColorToken = .nativeSecondary) {
        self.kind = kind; self.size = size; self.tint = tint
    }

    public var body: some View {
        if let kind, AgentBrandIcon.hasMark(kind) {
            AgentBrandIcon(kind: kind, size: size)
        } else if let letter = kind.flatMap(AgentMonogram.letter) {
            // An agent without its own mark: its first letter on `agent-generic` (color page).
            AgentMonogram(letter: letter, size: size)
        } else {
            Image(systemName: "terminal")   // shells
                .font(.system(size: size * 0.9))
                .foregroundStyle(theme.color(tint))
                .frame(width: size, height: size)
        }
    }
}

/// The mark of an agent without its own (design 1795615900, color ›
/// agent-generic): its first letter in Canvas on a slate rounded square.
public struct AgentMonogram: View {
    let letter: String
    let size: CGFloat
    @Environment(\.theme) private var theme

    /// The letter for an agent kind; nil for no kind or a shell.
    public static func letter(_ kind: String) -> String? {
        let k = AgentBrandIcon.canonicalKind(kind)
        guard let first = k.first, !["shell", "terminal", "process"].contains(k.lowercased()) else { return nil }
        return String(first).uppercased()
    }

    public var body: some View {
        let scale = size / 16
        RoundedRectangle(cornerRadius: DesignTokens.Radius.agentMonogram * scale)
            .fill(theme.color(.agentGeneric))
            .frame(width: size, height: size)
            .overlay {
                Text(letter)
                    .font(.system(size: 10 * scale, weight: .bold))
                    .foregroundStyle(theme.color(.nativeCanvas))
            }
            .accessibilityHidden(true)
    }
}

/// The aggregated status mark (sidebar rows, tabs, plate headers): an
/// attention dot when a terminal waits on the user, a small working
/// indicator while an agent works, nothing when idle; the muted glyph
/// (`MutedMark`) in their place when the status alerts are muted.
public struct StatusMarkView: View {
    let mark: StatusMark?
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    public init(_ mark: StatusMark?) { self.mark = mark }

    public var body: some View {
        if let mark, mark.muted {
            MutedMark(mark.text)
        } else if let mark {
            Group {
                if mark.needsAttention {
                    Circle().fill(theme.color(mark.state == .error ? .danger : .attention))
                        .frame(width: DesignTokens.Layout.macAttentionDot, height: DesignTokens.Layout.macAttentionDot)
                } else if mark.state == .working {
                    #if os(macOS)
                    if WorkingMark.appKit {
                        // The same symbol and effect drawn by AppKit: SwiftUI's symbol effect updated
                        // the whole window's views every frame while an agent worked (a performance run).
                        // Laid out by SwiftUI's own (undrawn) symbol, so the mark sits exactly where it did.
                        Image(systemName: "circle.dotted")
                            .font(.system(size: 9, weight: .semibold))
                            .hidden()
                            .overlay { WorkingMark(animating: !reduceMotion) }
                    } else {
                        swiftUIMark
                    }
                    #else
                    swiftUIMark
                    #endif
                }
            }
            .help(mark.text)
            .accessibilityLabel(mark.text)
        }
    }

    private var swiftUIMark: some View {
        Image(systemName: "circle.dotted")
            .font(.system(size: 9, weight: .semibold))
            .foregroundStyle(theme.color(.nativeAccent))
            .symbolEffect(.rotate, isActive: !reduceMotion)
    }
}

/// The muted glyph: `bell.slash` where the attention dot or the working mark would be, on the
/// surfaces of a pane or tab whose status alerts are muted. Its help tag and accessibility label
/// are "Muted" and the state's words ("Muted, Needs you").
public struct MutedMark: View {
    let words: String?
    let size: CGFloat
    @Environment(\.theme) private var theme

    /// `words`: the state's words (`StatusMark.text`); `size`: the glyph's point size (the working mark's 9 pt).
    public init(_ words: String? = nil, size: CGFloat = 9) { self.words = words; self.size = size }

    /// "Muted", then the state's words.
    public static func label(_ words: String?) -> String {
        ([L10n.t("status.muted")] + [words].compactMap { $0 }.filter { !$0.isEmpty }).joined(separator: ", ")
    }

    public var body: some View {
        Image(systemName: "bell.slash")
            .font(.system(size: size, weight: .semibold))
            .foregroundStyle(theme.color(.nativeSecondary))
            .help(Self.label(words))
            .accessibilityLabel(Self.label(words))
    }
}

#if os(macOS)
/// The working mark's turning symbol, turned by Core Animation. SwiftUI draws `circle.dotted` at
/// 9 pt semibold in the accent colour once (`ImageRenderer`: the renderer and the view
/// `.symbolEffect(.rotate)` drew), its dots are taken from that drawing as vector shapes, and a
/// shape layer of a plain view shows them, turned clockwise about the ring's centre at the speed of
/// SwiftUI's indefinite rotate effect (one turn in 2 s, measured frame by frame).
/// The render server runs the turn and draws the dots crisply at each angle, as SwiftUI did: no
/// view is evaluated, laid out or drawn per frame. SwiftUI's own effect updated the window's whole
/// view graph every frame (about 270 ms of main thread per second with agents working on screen).
/// A plain view, not a hosting view (a hosting view per mark looped AppKit's constraint passes).
struct WorkingMark: NSViewRepresentable {
    let animating: Bool
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale

    /// Debug builds draw SwiftUI's own mark with `YAHUI_EXP_SWIFTUI_WORKING_MARK=1`, for side-by-side
    /// frames and timings.
    #if DEBUG
    static let appKit = ProcessInfo.processInfo.environment["YAHUI_EXP_SWIFTUI_WORKING_MARK"] != "1"
    #else
    static let appKit = true
    #endif

    /// One turn, in seconds: SwiftUI's indefinite `.rotate` turns this symbol at 180°/s, clockwise,
    /// at a constant speed (100 screenshots each timed by a clock in the window).
    static let period: CFTimeInterval = {
        #if DEBUG
        if let v = ProcessInfo.processInfo.environment["YAHUI_EXP_MARK_PERIOD"].flatMap(Double.init) { return v }
        #endif
        return 2.0
    }()

    /// The symbol as SwiftUI draws it for this appearance and accent colour (one for all marks).
    @MainActor static func glyph(dark: Bool) -> Glyph? {
        let key = "\(dark) \(NSColor.controlAccentColor.usingColorSpace(.sRGB)?.description ?? "")"
        if let g = glyphs[key] { return g }
        let r = ImageRenderer(content: Image(systemName: "circle.dotted")
            .font(.system(size: 9, weight: .semibold))
            .foregroundStyle(Color.accentColor)
            .environment(\.colorScheme, dark ? .dark : .light))
        r.scale = Glyph.scale
        guard let image = r.cgImage, let g = Glyph(image) else { return nil }
        glyphs[key] = g
        return g
    }
    @MainActor private static var glyphs: [String: Glyph] = [:]

    /// The symbol's dots as vector shapes, from a drawing at `scale` pixels per point.
    struct Glyph {
        static let scale: CGFloat = 16
        /// Points, as SwiftUI lays the symbol out.
        let size: CGSize
        /// The ring's centre (points from the bottom left): SwiftUI turns the symbol about it.
        let centre: CGPoint
        /// The dots (points, from the bottom left), each the ellipse of its pixels' moments.
        let path: CGPath
        let color: CGColor
        let dots: Int

        init?(_ image: CGImage) {
            let w = image.width, h = image.height, s = Self.scale
            var px = [UInt8](repeating: 0, count: w * h * 4)
            let space = CGColorSpace(name: CGColorSpace.sRGB) ?? CGColorSpaceCreateDeviceRGB()
            let drawn: Bool = px.withUnsafeMutableBytes { buf in
                guard let ctx = CGContext(data: buf.baseAddress, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4,
                                          space: space, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)
                else { return false }
                ctx.draw(image, in: CGRect(x: 0, y: 0, width: w, height: h))
                return true
            }
            guard drawn else { return nil }
            func alpha(_ i: Int) -> Double { Double(px[i * 4 + 3]) / 255 }
            // The dots: connected pixels with any ink.
            var label = [Int](repeating: -1, count: w * h)
            var comps: [[Int]] = []
            for start in 0..<(w * h) where label[start] < 0 && px[start * 4 + 3] > 0 {
                var stack = [start], members: [Int] = []
                label[start] = comps.count
                while let i = stack.popLast() {
                    members.append(i)
                    let x = i % w, y = i / w
                    for (dx, dy) in [(1, 0), (-1, 0), (0, 1), (0, -1)] {
                        let nx = x + dx, ny = y + dy
                        guard nx >= 0, ny >= 0, nx < w, ny < h else { continue }
                        let j = ny * w + nx
                        if label[j] < 0 && px[j * 4 + 3] > 0 { label[j] = comps.count; stack.append(j) }
                    }
                }
                comps.append(members)
            }
            guard comps.count >= 8 else { return nil }
            let path = CGMutablePath()
            var all = 0.0, cx = 0.0, cy = 0.0, r = 0.0, g = 0.0, b = 0.0, solid = 0.0
            for members in comps {
                var m = 0.0, mx = 0.0, my = 0.0
                for i in members {
                    let a = alpha(i), x = Double(i % w) + 0.5, y = Double(h - i / w) - 0.5
                    m += a; mx += a * x; my += a * y
                    if a > 0.95 {
                        r += Double(px[i * 4]); g += Double(px[i * 4 + 1]); b += Double(px[i * 4 + 2]); solid += a * 255
                    }
                }
                guard m > 0 else { continue }
                mx /= m; my /= m
                var sxx = 0.0, syy = 0.0, sxy = 0.0
                for i in members {
                    let a = alpha(i), x = Double(i % w) + 0.5 - mx, y = Double(h - i / w) - 0.5 - my
                    sxx += a * x * x; syy += a * y * y; sxy += a * x * y
                }
                sxx /= m; syy /= m; sxy /= m
                // Principal axes; a filled ellipse's variance along an axis is (semi-axis)² / 4,
                // scaled so the ellipse holds the dot's ink.
                let tr = sxx + syy, det = sxx * syy - sxy * sxy
                let l1 = tr / 2 + ((tr * tr / 4 - det).squareRoot()), l2 = max(tr / 2 - ((tr * tr / 4 - det).squareRoot()), 1e-6)
                var a1 = 2 * l1.squareRoot(), a2 = 2 * l2.squareRoot()
                let k = (m / (Double.pi * a1 * a2)).squareRoot()
                a1 *= k; a2 *= k
                let angle = 0.5 * atan2(2 * sxy, sxx - syy)
                let t = CGAffineTransform(translationX: mx / s, y: my / s).rotated(by: angle)
                path.addEllipse(in: CGRect(x: -a1 / s, y: -a2 / s, width: 2 * a1 / s, height: 2 * a2 / s), transform: t)
                all += m; cx += m * mx; cy += m * my
            }
            guard all > 0, solid > 0 else { return nil }
            size = CGSize(width: CGFloat(w) / s, height: CGFloat(h) / s)
            centre = CGPoint(x: cx / all / s, y: cy / all / s)
            self.path = path
            // Premultiplied at full alpha: the colour itself.
            color = CGColor(colorSpace: space, components: [r / solid, g / solid, b / solid, 1]) ?? NSColor.controlAccentColor.cgColor
            dots = comps.count
        }
    }

    func makeNSView(context: Context) -> WorkingMarkView { WorkingMarkView() }

    func updateNSView(_ view: WorkingMarkView, context: Context) {
        view.dark = colorScheme == .dark
        view.update(glyph: Self.glyph(dark: view.dark), animating: animating)
    }
}

final class WorkingMarkView: NSView {
    private(set) var mark = CAShapeLayer()
    private var shown: CGPath?
    private var centre = CGPoint.zero
    private var animating = false
    /// Turns started so far (a guard test counts them: one per start, none per frame).
    @MainActor static var started = 0
    static let key = "yahui.turn"

    var dark = false
    init() {
        super.init(frame: .zero)
        wantsLayer = true
        // A new accent colour in System Settings: the dots in the new colour, as SwiftUI redraws.
        // (A selector observer: the centre drops it with the view.)
        NotificationCenter.default.addObserver(self, selector: #selector(systemColorsChanged),
                                               name: NSColor.systemColorsDidChangeNotification, object: nil)
        layer?.addSublayer(mark)
        mark.actions = ["position": NSNull(), "bounds": NSNull(), "path": NSNull(), "fillColor": NSNull(),
                        "anchorPoint": NSNull(), "transform": NSNull()]
        setAccessibilityElement(false)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    @objc private func systemColorsChanged() {
        update(glyph: WorkingMark.glyph(dark: dark), animating: animating)
    }

    func update(glyph: WorkingMark.Glyph?, animating: Bool) {
        if let glyph, shown !== glyph.path {
            shown = glyph.path
            mark.path = glyph.path
            mark.fillColor = glyph.color
            mark.bounds = CGRect(origin: .zero, size: glyph.size)
            mark.anchorPoint = CGPoint(x: glyph.centre.x / glyph.size.width, y: glyph.centre.y / glyph.size.height)
            centre = glyph.centre
            needsLayout = true
        }
        if animating != self.animating {
            self.animating = animating
            restart()
        }
    }

    override func layout() {
        super.layout()
        // The symbol where SwiftUI lays it out (the view has its frame), turning about the ring's centre.
        let size = mark.bounds.size
        mark.position = CGPoint(x: bounds.minX + (bounds.width - size.width) / 2 + centre.x,
                                y: bounds.minY + (bounds.height - size.height) / 2 + centre.y)
    }

    /// A list reuses its cells, and a layer out of a window drops its animations: the turn starts
    /// again when the view is back in a window.
    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        restart()
    }

    private func restart() {
        mark.removeAnimation(forKey: Self.key)
        guard animating, window != nil else { return }
        let turn = CABasicAnimation(keyPath: "transform.rotation.z")
        turn.fromValue = 0
        turn.toValue = -2 * Double.pi   // clockwise (the layer's y axis points up)
        turn.duration = WorkingMark.period
        turn.repeatCount = .infinity
        turn.isRemovedOnCompletion = false
        mark.add(turn, forKey: Self.key)
        Self.started += 1
    }
}
#endif

/// The per-target pending spinner or the hollow "Last change unconfirmed" badge.
public struct PendingMark: View {
    let busy: Bool
    let unconfirmed: Bool
    @Environment(\.theme) private var theme

    public init(busy: Bool, unconfirmed: Bool) { self.busy = busy; self.unconfirmed = unconfirmed }

    public var body: some View {
        if busy {
            ProgressView().controlSize(.mini).frame(width: 12, height: 12)
                .help(L10n.t("common.waiting"))
                .accessibilityLabel(L10n.t("common.waiting"))
        } else if unconfirmed {
            Image(systemName: "exclamationmark.triangle")
                .font(.system(size: 10))
                .foregroundStyle(theme.color(.attention))
                .help(L10n.t("sidebar.unconfirmed"))
                .accessibilityLabel(L10n.t("sidebar.unconfirmed"))
        }
    }
}
