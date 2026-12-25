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
/// app's `ChatUI/AgentBrandIcon.swift`; the PNGs are in this target's
/// `Resources/Brands`, shared by ChatHost and the iPhone's widget). Draws nothing for a kind
/// without a mark; check `hasMark(_:)` first and fall back to a symbol.
public struct AgentBrandIcon: View {
    let kind: String
    let size: CGFloat
    @Environment(\.theme) private var theme

    public init(kind: String, size: CGFloat) { self.kind = kind; self.size = size }

    public static func hasMark(_ kind: String?) -> Bool { kind.flatMap(brand).flatMap { images[$0] } != nil }

    /// The kind's mark for the appearance, as `body` draws it, for a surface that styles the image itself (the
    /// iPhone's usage widget): the image in its rendering mode, and whether it is a template (drawn in the foreground
    /// style); nil for a kind without a mark.
    public static func image(_ kind: String, dark: Bool) -> (image: Image, monochrome: Bool)? {
        guard let b = brand(kind), let i = (dark ? darkImages[b] : nil) ?? images[b] else { return nil }
        return (platformImage(i).renderingMode(b.isMonochrome ? .template : .original), b.isMonochrome)
    }

    /// Agents with an official mark (Brands/SOURCES.md); others show the monogram.
    enum Brand: String, CaseIterable {
        case codex, claude, pi, opencode, omp, agy, grok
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
        /// Drawn as a template in the text colour (Pi, Grok); Claude keeps its orange;
        /// Codex and OpenCode their own light and dark versions (OpenCode's terms:
        /// no recolouring); oh-my-pi and Antigravity their own colours.
        var isMonochrome: Bool { self == .pi || self == .grok }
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
        // Grok Build (account usage only): the Grok mark.
        case "grok", "grok-build", "grok_build": "grok"
        case let k: k
        }
    }

    /// The packaged app keeps resource bundles in Contents/Resources; a
    /// `swift run` build finds them through `Bundle.module`.
    private static let directory: URL? = {
        if let r = Bundle.main.resourceURL {
            let packaged = r.appendingPathComponent("YahuiApp_ProviderMarks.bundle/Brands", isDirectory: true)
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
