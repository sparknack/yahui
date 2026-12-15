import Foundation

/// Settings › Terminal › Ghostty config: entries the user pastes in Ghostty's
/// own config syntax (`key = value`, `#` comments), added after Yahui's
/// config so they win. Read the way Ghostty reads a config file (its
/// `LineIterator`): one entry per line, surrounding spaces and tabs trimmed,
/// one pair of surrounding quotes removed from the value.
///
/// A Yahui terminal is one pane, fed by the machine it shows; Yahui's shell
/// owns windows, tabs and splits. Entries about those, about the shell
/// Ghostty would start, or that Yahui decides itself are not applied and
/// are listed under the box with the ones Ghostty rejects.
public enum GhosttyUserConfig {
    public struct Entry: Equatable, Sendable {
        /// 1-based line in the text.
        public var line: Int
        public var key: String
        /// As Ghostty reads it; nil: the line has no `=`.
        public var value: String?
        /// The line, trimmed.
        public var text: String

        public init(line: Int, key: String, value: String?, text: String) {
            self.line = line; self.key = key; self.value = value; self.text = text
        }
    }

    /// Why an entry is not applied.
    public enum Reason: Equatable, Sendable {
        /// Windows, tabs, splits, the quick terminal, the shell Ghostty would
        /// start, platform chrome: nothing of it exists around a Yahui pane.
        case noEffect
        /// Yahui decides it: programs never read the clipboard; the link
        /// under the pointer always shows its target; no other config file
        /// is read.
        case setByYahui
        /// Ghostty has no such setting.
        case unknown
        /// Ghostty cannot read the value: its message.
        case invalid(String)
    }

    /// An entry not applied, and why.
    public struct NotApplied: Equatable, Sendable, Identifiable {
        public var entry: Entry
        public var reason: Reason
        public var id: Int { entry.line }
    }

    /// The text's lines, split where Ghostty splits them (at `\n` only).
    static func lines(_ text: String) -> [String] {
        text.unicodeScalars.split(separator: "\n", omittingEmptySubsequences: false).map { String(Substring($0)) }
    }

    private static let trimmed = CharacterSet(charactersIn: " \t\r")
    private static let spaces = CharacterSet(charactersIn: " \t")

    /// Every entry: blank lines and `#` comments are none.
    public static func entries(_ text: String) -> [Entry] {
        var out: [Entry] = []
        for (i, raw) in lines(text).enumerated() {
            let line = raw.trimmingCharacters(in: trimmed)
            guard !line.isEmpty, !line.hasPrefix("#") else { continue }
            guard let eq = line.firstIndex(of: "=") else {
                out.append(Entry(line: i + 1, key: line, value: nil, text: line))
                continue
            }
            var value = line[line.index(after: eq)...].trimmingCharacters(in: spaces)
            if value.count >= 2, value.hasPrefix("\""), value.hasSuffix("\"") { value = String(value.dropFirst().dropLast()) }
            out.append(Entry(line: i + 1, key: line[..<eq].trimmingCharacters(in: spaces), value: value, text: line))
        }
        return out
    }

    /// Why Yahui skips `e` (`noEffect` or `setByYahui`); nil: it goes to Ghostty.
    public static func skip(_ e: Entry) -> Reason? {
        if setByYahui.contains(e.key) { return .setByYahui }
        if e.key == "keybind" { return e.value.map(keybindHasNoEffect) == true ? .noEffect : nil }
        if applied.contains(e.key) { return nil }
        if noEffect.contains(e.key) || noEffectPrefixes.contains(where: e.key.hasPrefix) { return .noEffect }
        return nil
    }

    /// The applied entries' lines, in order.
    public static func appliedLines(_ text: String) -> [String] {
        entries(text).filter { skip($0) == nil }.map(\.text)
    }

    /// The text with every skipped entry blanked: the same line numbers, for
    /// Ghostty's own check of the rest.
    public static func checkedText(_ text: String) -> String {
        var ls = lines(text)
        for e in entries(text) where skip(e) != nil { ls[e.line - 1] = "" }
        return ls.joined(separator: "\n")
    }

    /// The entries not applied, in order: Yahui's skips, and those Ghostty
    /// rejects (`rejected`: its message by line, from checking `checkedText`).
    public static func notApplied(_ text: String, rejected: [Int: String]) -> [NotApplied] {
        entries(text).compactMap { e in
            if let r = skip(e) { return NotApplied(entry: e, reason: r) }
            guard let m = rejected[e.line] else { return nil }
            return NotApplied(entry: e, reason: m == "unknown field" ? .unknown : .invalid(m))
        }
    }

    /// Single quotes and double quotes as the system's smart punctuation
    /// may have typed them, made plain (Ghostty reads only `"`).
    public static func plainQuotes(_ text: String) -> String {
        var t = text
        for (curly, plain) in [("\u{201C}", "\""), ("\u{201D}", "\""), ("\u{201E}", "\""), ("\u{2018}", "'"), ("\u{2019}", "'")] {
            t = t.replacingOccurrences(of: curly, with: plain)
        }
        return t
    }

    // MARK: Rules

    private static let setByYahui: Set<String> = ["clipboard-read", "link-previews", "config-file", "config-default-files"]

    /// Names under a skipped prefix that do apply.
    private static let applied: Set<String> = ["window-vsync", "macos-option-as-alt"]

    private static let noEffectPrefixes = ["window-", "quick-terminal-", "macos-", "gtk-", "linux-", "x11-"]

    private static let noEffect: Set<String> = [
        // The shell and its process: the terminal Yahui shows runs on its machine.
        "command", "initial-command", "env", "input", "wait-after-command", "abnormal-command-exit-runtime",
        "working-directory", "shell-integration", "shell-integration-features", "term", "async-backend",
        // Windows, tabs, splits and the app around them.
        "maximize", "fullscreen", "title", "class", "initial-window", "background-blur",
        "quit-after-last-window-closed", "quit-after-last-window-closed-delay", "confirm-close-surface", "undo-timeout",
        "resize-overlay", "resize-overlay-position", "resize-overlay-duration", "focus-follows-mouse",
        "tab-inherit-working-directory", "split-inherit-working-directory",
        "unfocused-split-opacity", "unfocused-split-fill", "split-divider-color", "split-preserve-zoom",
        "command-palette-entry", "app-notifications", "auto-update", "auto-update-channel", "drag-handle",
        "progress-style", "language"
    ]

    /// Key binding actions on windows, tabs, splits and the app.
    private static let noEffectActions: Set<String> = [
        "new_window", "new_tab", "previous_tab", "next_tab", "last_tab", "goto_tab", "move_tab", "move_tab_to_new_window",
        "toggle_tab_overview", "prompt_surface_title", "prompt_tab_title", "prompt_window_title", "set_tab_title",
        "set_window_title", "new_split", "goto_split", "goto_window", "toggle_split_zoom", "resize_split", "equalize_splits",
        "reset_window_size", "inspector", "show_gtk_inspector", "open_config", "reload_config", "set_window_theme",
        "close_surface", "close_tab", "close_window", "close_all_windows", "toggle_maximize", "toggle_fullscreen",
        "toggle_window_decorations", "toggle_window_float_on_top", "toggle_secure_input", "toggle_command_palette",
        "toggle_quick_terminal", "toggle_visibility", "toggle_background_opacity", "check_for_updates", "undo", "redo",
        "quit", "crash"
    ]

    /// A `keybind` value that does nothing in a pane: a global binding, or
    /// one whose action is about windows, tabs, splits or the app. The
    /// action follows the first `=` that is not part of the trigger (Ghostty
    /// reads `=+` and `==` as the `=` key).
    static func keybindHasNoEffect(_ value: String) -> Bool {
        var v = Substring(value)
        while let colon = v.firstIndex(of: ":") {
            let prefix = v[..<colon]
            if prefix == "global" { return true }
            guard ["all", "unconsumed", "performable"].contains(prefix) else { break }
            v = v[v.index(after: colon)...]
        }
        var i = v.startIndex
        while let eq = v[i...].firstIndex(of: "=") {
            let next = v.index(after: eq)
            if next < v.endIndex, v[next] == "+" || v[next] == "=" { i = next; continue }
            return noEffectActions.contains(String(v[next...].prefix { $0 != ":" }))
        }
        return false
    }
}
