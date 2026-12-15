import Foundation
import Testing
@testable import AppState

/// Settings › Terminal › Ghostty config: entries read as Ghostty reads a
/// config file, the ones a Yahui pane has no use for listed instead of
/// applied, and the settings with their own control kept in step with it.
@MainActor @Suite struct GhosttyUserConfigTests {
    @Test func entriesAreReadAsGhosttyReadsAConfigFile() {
        let text = "# a comment\n\n  font-size = 15  \r\nfont-family = \"Some Mono\"\nkeybind=ctrl+a=text:x\ncopy-on-select\n\tbackground =\"\""
        let e = GhosttyUserConfig.entries(text)
        #expect(e.map(\.line) == [3, 4, 5, 6, 7], "blank lines and comments are no entries; numbers are the text's lines")
        #expect(e.map(\.key) == ["font-size", "font-family", "keybind", "copy-on-select", "background"])
        #expect(e.map(\.value) == ["15", "Some Mono", "ctrl+a=text:x", nil, ""], "one pair of quotes removed; no `=`: no value")
        #expect(e[0].text == "font-size = 15", "trimmed, CR included")
    }

    @Test func entriesWithNoUseInAPaneAreSkipped() {
        func reason(_ line: String) -> GhosttyUserConfig.Reason? { GhosttyUserConfig.skip(GhosttyUserConfig.entries(line)[0]) }
        for line in ["window-decoration = false", "window-padding-x = 8", "macos-titlebar-style = tabs", "quick-terminal-position = top",
                     "gtk-single-instance = true", "command = /bin/zsh", "shell-integration = none", "unfocused-split-opacity = 0.7",
                     "confirm-close-surface = true", "keybind = super+d=new_split:right", "keybind = ctrl+shift+t=new_tab",
                     "keybind = global:ctrl+grave_accent=toggle_quick_terminal", "keybind = performable:super+w=close_surface",
                     "keybind = ctrl+==new_window"] {
            #expect(reason(line) == .noEffect, "\(line)")
        }
        for line in ["clipboard-read = allow", "config-file = ~/other.conf", "link-previews = false"] {
            #expect(reason(line) == .setByYahui, "\(line)")
        }
        for line in ["macos-option-as-alt = left", "window-vsync = false", "font-size = 14", "palette = 1=#ff0000", "cursor-style = bar",
                     "keybind = clear", "keybind = ctrl+a=text:hello", "keybind = super+==increase_font_size:1", "keybind = super+k=clear_screen",
                     "not-a-setting = 1"] {
            #expect(reason(line) == nil, "\(line): goes to Ghostty")
        }
    }

    @Test func appliedEntriesComeLastAndSkippedOnesNever() {
        var p = TerminalPreferences()
        p.ghosttyConfig = "cursor-style = bar\nwindow-decoration = false\n# note\nclipboard-read = allow\nkeybind = ctrl+a=text:hi"
        let lines = p.configLines
        #expect(Array(lines.suffix(2)) == ["cursor-style = bar", "keybind = ctrl+a=text:hi"])
        #expect(!lines.contains("window-decoration = false") && !lines.contains("clipboard-read = allow"))
        #expect(lines.contains("clipboard-read = deny"))
    }

    /// The list under the box: Yahui's skips and Ghostty's rejections, by line;
    /// the check sees the skipped lines blanked, so its line numbers are the box's.
    @Test func notAppliedListsSkipsAndRejections() {
        let text = "window-decoration = false\nfont-size = big\nnot-a-setting = 1\ncursor-style = bar"
        #expect(GhosttyUserConfig.checkedText(text) == "\nfont-size = big\nnot-a-setting = 1\ncursor-style = bar")
        let n = GhosttyUserConfig.notApplied(text, rejected: [2: "invalid value \"big\"", 3: "unknown field"])
        #expect(n.map(\.entry.line) == [1, 2, 3])
        #expect(n.map(\.reason) == [.noEffect, .invalid("invalid value \"big\""), .unknown])
        #expect(GhosttyUserConfig.plainQuotes("font-family = \u{201C}A B\u{201D}") == "font-family = \"A B\"")
    }

    /// An entry for a setting with its own control moves the control (the
    /// last entry; the font: the first after the last empty one).
    @Test func newEntriesMoveTheControls() {
        let old = TerminalPreferences()
        var p = old
        p.ghosttyConfig = """
            font-size = 15
            font-size = 16.5
            font-family = ""
            font-family = Some Mono
            font-family = Fallback Mono
            foreground = 112233
            background = black
            macos-option-as-alt = false
            copy-on-select = both
            clipboard-write = deny
            """
        let r = p.reconciled(with: old)
        #expect(r.fontSize == 16.5)
        #expect(r.fontFamily == "Some Mono")
        #expect(r.foreground == "#112233")
        #expect(r.background == nil, "a colour name: the control stays; Ghostty applies the entry")
        #expect(!r.optionAsMeta && r.copyOnSelect && !r.allowClipboardWrite)
        #expect(r.ghosttyConfig == p.ghosttyConfig, "the text stays as written")

        var reset = TerminalPreferences()
        reset.fontFamily = "Old Mono"
        var q = reset
        q.ghosttyConfig = "font-family = A\nfont-family = \"\""
        #expect(q.reconciled(with: reset).fontFamily == nil, "an empty entry last: Ghostty's default font")
        q.ghosttyConfig = "macos-option-as-alt = sometimes"
        #expect(q.reconciled(with: reset).optionAsMeta, "a value the control can't show leaves it")
    }

    /// A control that changes rewrites its entries; at its default it removes
    /// them; the font rewrites only the entry naming it.
    @Test func aChangedControlRewritesItsEntries() {
        var old = TerminalPreferences()
        old.ghosttyConfig = "font-size = 15\ncursor-style = bar\nfont-size = 15\nforeground = #112233\nbackground = #000000\nfont-family = A\nfont-family = B"
        old = old.reconciled(with: TerminalPreferences())
        #expect(old.fontSize == 15 && old.fontFamily == "A")

        var p = old
        p.fontSize = 16
        #expect(p.reconciled(with: old).ghosttyConfig
                == "font-size = 16\ncursor-style = bar\nfont-size = 16\nforeground = #112233\nbackground = #000000\nfont-family = A\nfont-family = B")

        p = old
        p.foreground = nil
        p.background = nil
        #expect(p.reconciled(with: old).ghosttyConfig == "font-size = 15\ncursor-style = bar\nfont-size = 15\nfont-family = A\nfont-family = B",
                "following the theme removes both colours' entries")

        p = old
        p.fontFamily = "C"
        #expect(p.reconciled(with: old).ghosttyConfig.hasSuffix("font-family = \"C\"\nfont-family = B"), "the fallback stays")
        p.fontFamily = nil
        #expect(!p.reconciled(with: old).ghosttyConfig.contains("font-family"), "the default font: no font entries")

        p = old
        p.optionAsMeta = false
        #expect(p.reconciled(with: old).ghosttyConfig == old.ghosttyConfig, "a control without entries leaves the text")
    }

    @Test func theStoreReconcilesAndSaves() throws {
        let storage = MemoryStorage()
        let s = TerminalSettings(storage: storage)
        s.value.ghosttyConfig = "font-size = 18\ncursor-style = bar"
        #expect(s.value.fontSize == 18, "the text moved the control")
        s.value.fontSize = 12
        #expect(s.value.ghosttyConfig == "font-size = 12\ncursor-style = bar", "the control rewrote the text")
        let again = TerminalSettings(storage: storage)
        #expect(again.value == s.value, "saved")

        let old = try JSONDecoder().decode(TerminalPreferences.self, from: Data(#"{"fontSize":14}"#.utf8))
        #expect(old.ghosttyConfig.isEmpty, "a value saved before the box existed")
        let round = try JSONDecoder().decode(TerminalPreferences.self, from: JSONEncoder().encode(s.value))
        #expect(round == s.value)
    }
}
