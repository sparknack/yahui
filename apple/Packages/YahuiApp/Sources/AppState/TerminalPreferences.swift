import Foundation
import Observation

/// Settings › Terminal: font, size, colours and the Option key, on
/// the existing Ghostty configuration (Yahui's own config text; never the
/// user's Ghostty files), and the user's own Ghostty config entries.
public struct TerminalPreferences: Equatable, Codable, Sendable {
    /// nil: Ghostty's default monospaced font.
    public var fontFamily: String?
    public var fontSize: Double = 13
    /// nil: the app theme's terminal colours.
    public var foreground: String?
    public var background: String?
    /// "Use Option as Meta key" (on by default): Option+key
    /// reaches the program as Alt/Meta (⌥/ sends ESC /) instead of typing the
    /// layout's alternate character. Ghostty's `macos-option-as-alt` on the
    /// Mac; the iPad's hardware keyboard follows the same setting
    /// (`GhosttyRuntime.optionAsAlt`).
    public var optionAsMeta = true
    /// "Copy on select" (off by default): a finished
    /// selection goes to the system clipboard; off, only ⌘C copies.
    public var copyOnSelect = false
    /// "Allow programs to write to the clipboard" (on by default): OSC 52
    /// writes from programs in the terminal (e.g. a remote editor's yank).
    /// Reads are always refused.
    public var allowClipboardWrite = true
    /// "Ghostty config": Ghostty config entries as the user wrote them
    /// (`GhosttyUserConfig`), added after everything else. Entries for a
    /// setting above stay in step with its control (`reconciled(with:)`).
    public var ghosttyConfig = ""

    public init() {}

    private enum CodingKeys: String, CodingKey {
        case fontFamily, fontSize, foreground, background, optionAsMeta, copyOnSelect, allowClipboardWrite, ghosttyConfig
    }

    /// Missing keys keep their defaults (a value saved before a setting existed keeps the others).
    public init(from decoder: Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        fontFamily = try c.decodeIfPresent(String.self, forKey: .fontFamily)
        fontSize = try c.decodeIfPresent(Double.self, forKey: .fontSize) ?? 13
        foreground = try c.decodeIfPresent(String.self, forKey: .foreground)
        background = try c.decodeIfPresent(String.self, forKey: .background)
        optionAsMeta = try c.decodeIfPresent(Bool.self, forKey: .optionAsMeta) ?? true
        copyOnSelect = try c.decodeIfPresent(Bool.self, forKey: .copyOnSelect) ?? false
        allowClipboardWrite = try c.decodeIfPresent(Bool.self, forKey: .allowClipboardWrite) ?? true
        ghosttyConfig = try c.decodeIfPresent(String.self, forKey: .ghosttyConfig) ?? ""
    }

    public static let sizes: ClosedRange<Double> = 9...24
    /// The iPhone's default and range (13 was too big there;
    /// Ghostty's size on iOS draws larger than the same number on the Mac).
    public static let phoneDefaultSize: Double = 10
    public static let phoneSizes: ClosedRange<Double> = 7...16

    /// The Ghostty config lines these settings add (after the theme's
    /// colours): the controls', then the applied Ghostty config entries.
    public var configLines: [String] {
        var lines: [String] = []
        if let f = fontFamily?.trimmingCharacters(in: .whitespaces), !f.isEmpty { lines.append("font-family = \"\(f)\"") }
        lines.append("macos-option-as-alt = \(optionAsMeta)")
        lines.append("copy-on-select = \(copyOnSelect ? "clipboard" : "none")")
        lines.append("clipboard-write = \(allowClipboardWrite ? "allow" : "deny")")
        lines.append("clipboard-read = deny")
        if let fg = foreground, Self.isHex(fg) { lines.append("foreground = \(fg)") }
        if let bg = background, Self.isHex(bg) { lines.append("background = \(bg)") }
        return lines + GhosttyUserConfig.appliedLines(ghosttyConfig)
    }

    public static func isHex(_ s: String) -> Bool {
        s.count == 7 && s.hasPrefix("#") && s.dropFirst().allSatisfy(\.isHexDigit)
    }

    // MARK: Ghostty config entries and the controls

    /// The settings above that Ghostty config entries can also set, by key.
    enum Control: String, CaseIterable {
        case fontFamily = "font-family", fontSize = "font-size", foreground, background
        case optionAsAlt = "macos-option-as-alt", copyOnSelect = "copy-on-select", clipboardWrite = "clipboard-write"
    }

    /// The value `c`'s control writes into its entries; nil: the control is
    /// at its default, and its entries go.
    func written(_ c: Control) -> String? {
        switch c {
        case .fontFamily: fontFamily.flatMap { $0.trimmingCharacters(in: .whitespaces).isEmpty ? nil : "\"\($0)\"" }
        case .fontSize: String(format: "%g", fontSize)
        case .foreground: foreground
        case .background: background
        case .optionAsAlt: optionAsMeta ? "true" : "false"
        case .copyOnSelect: copyOnSelect ? "clipboard" : "none"
        case .clipboardWrite: allowClipboardWrite ? "allow" : "deny"
        }
    }

    /// `c`'s control takes its entries' values (in order). A value the
    /// control cannot show (a colour name, `ask`) leaves it as it is; Ghostty
    /// still applies the entry.
    mutating func take(_ c: Control, _ values: [String]) {
        let last = values.last
        switch c {
        case .fontFamily:
            // Each entry adds a fallback, an empty one starts the list again: the font is the first after it.
            fontFamily = values.split(separator: "", omittingEmptySubsequences: false).last?.first
        case .fontSize:
            if let v = last.flatMap({ Double($0) }), v > 0, v < 1000 { fontSize = v }
        case .foreground:
            if let v = last.flatMap(Self.hex) { foreground = v }
        case .background:
            if let v = last.flatMap(Self.hex) { background = v }
        case .optionAsAlt:
            if let v = last, ["true", "false", "left", "right"].contains(v) { optionAsMeta = v != "false" }
        case .copyOnSelect:
            if let v = last, ["none", "primary", "clipboard", "both", "true", "false"].contains(v) {
                copyOnSelect = v == "clipboard" || v == "both"
            }
        case .clipboardWrite:
            if let v = last, ["allow", "deny", "ask"].contains(v) { allowClipboardWrite = v != "deny" }
        }
    }

    /// `#rrggbb` from `#rrggbb` or `rrggbb`.
    static func hex(_ s: String) -> String? {
        let h = s.hasPrefix("#") ? s : "#\(s)"
        return isHex(h) ? h : nil
    }

    /// These preferences replacing `old`: the side that changed wins and
    /// the other follows. New Ghostty config text sets the controls of the
    /// settings it has entries for; a control that changed rewrites its
    /// entries in the text (a control at its default removes them; the font
    /// rewrites only the entry that names the font, not the fallbacks).
    public func reconciled(with old: TerminalPreferences) -> TerminalPreferences {
        var v = self
        if ghosttyConfig != old.ghosttyConfig {
            let entries = GhosttyUserConfig.entries(ghosttyConfig)
            for c in Control.allCases {
                let values = entries.filter { $0.key == c.rawValue }.compactMap(\.value)
                if !values.isEmpty { v.take(c, values) }
            }
            return v
        }
        for c in Control.allCases where written(c) != old.written(c) {
            // Read again each time: a rewrite before may have removed lines.
            let mine = GhosttyUserConfig.entries(v.ghosttyConfig).filter { $0.key == c.rawValue && $0.value != nil }
            guard !mine.isEmpty else { continue }
            // Every entry of the key, or for the font the one that names it.
            let targets = c == .fontFamily
                ? Array(mine.split(omittingEmptySubsequences: false) { $0.value == "" }.last?.prefix(1) ?? [])
                : mine
            var lines = GhosttyUserConfig.lines(v.ghosttyConfig)
            var drop: Set<Int> = []
            if let value = written(c), !targets.isEmpty {
                for e in targets { lines[e.line - 1] = "\(c.rawValue) = \(value)" }
            } else {
                drop = Set(mine.map(\.line))
            }
            v.ghosttyConfig = lines.enumerated().filter { !drop.contains($0.offset + 1) }.map(\.element).joined(separator: "\n")
        }
        return v
    }
}

/// The stored terminal settings.
@MainActor @Observable public final class TerminalSettings {
    /// Setting it reconciles the Ghostty config entries with the controls
    /// (`TerminalPreferences.reconciled(with:)`), then saves.
    public var value: TerminalPreferences {
        get { stored }
        set {
            let v = newValue.reconciled(with: stored)
            guard v != stored else { return }
            stored = v
            storage.save(v, forKey: PreferenceKey.terminalAppearance)
        }
    }
    private var stored: TerminalPreferences
    @ObservationIgnored private let storage: PreferenceStorage
    /// This device's font size before any change (the iPhone's own, else `TerminalPreferences`'s): where
    /// Reset Text Size goes back to.
    public let defaultFontSize: Double

    public init(storage: PreferenceStorage, defaultFontSize: Double? = nil) {
        self.storage = storage
        self.defaultFontSize = defaultFontSize ?? TerminalPreferences().fontSize
        var v = storage.load(TerminalPreferences.self, forKey: PreferenceKey.terminalAppearance) ?? TerminalPreferences()
        if storage.load(TerminalPreferences.self, forKey: PreferenceKey.terminalAppearance) == nil, let d = defaultFontSize { v.fontSize = d }
        stored = v
    }
}
