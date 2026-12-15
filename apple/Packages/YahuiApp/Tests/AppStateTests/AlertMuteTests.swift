import Foundation
import Testing
@testable import AppState

// Muted status alerts: a muted pane's or tab's agents leave every mark summed over several panes, while the
// pane's own surfaces keep its words beside the muted glyph; Mute Pane and Mute Tab are commands of the
// machine's source, offered by the runtime's capabilities.

@Suite("Muted status marks")
struct MutedStatusMarkTests {
    static func t(_ id: String, _ status: String?, muted: Bool = false) -> TerminalInfo {
        TerminalInfo(id: id, runtimeId: "r", status: status, alertsMuted: muted)
    }

    /// A mark summed over several panes leaves muted terminals out: their state, their attention, their request.
    @Test func aggregateLeavesMutedTerminalsOut() {
        let s = StatusMark.aggregate([Self.t("1", "working"), Self.t("2", "blocked", muted: true), Self.t("3", "done")])
        #expect(s == StatusMark(state: .done, attention: 1))
        var asking = Self.t("4", "idle", muted: true)
        asking.request = .approval
        #expect(StatusMark.aggregate([asking, Self.t("5", "working")]) == StatusMark(state: .working, attention: 0))
        #expect(StatusMark.aggregate([Self.t("6", "blocked", muted: true)]) == nil, "only muted terminals: no mark")
    }

    /// One pane's own mark: a muted terminal's keeps its state's words (the header still says "Needs you"), a
    /// request's too, with no attention and `muted`; idle when it reports nothing. Not muted: `aggregate`'s.
    @Test func paneKeepsTheWordsOfAMutedTerminal() {
        let m = StatusMark.pane(Self.t("1", "blocked", muted: true))
        #expect(m == StatusMark(state: .blocked, attention: 0, muted: true))
        #expect(m?.text == "Needs you" && m?.needsAttention == false)
        var asking = Self.t("2", "done", muted: true)
        asking.request = .answer
        #expect(StatusMark.pane(asking) == StatusMark(state: .blocked, attention: 0, need: .answer, muted: true))
        #expect(StatusMark.pane(asking)?.text == "Needs an answer")
        #expect(StatusMark.pane(Self.t("3", nil, muted: true)) == StatusMark(state: .idle, attention: 0, muted: true))
        #expect(StatusMark.pane(Self.t("4", "blocked")) == StatusMark(state: .blocked, attention: 1))
        #expect(StatusMark.pane(Self.t("5", nil)) == nil)
        #expect(StatusMark.pane(nil) == nil)
    }

    /// A muted tab's mark is the muted one with its terminals' most urgent words; an unmuted tab's is `aggregate`'s,
    /// without its muted panes.
    @Test func tabMarkOfAMutedTab() {
        let muted = TabInfo(id: "t", workspaceId: "w", runtimeId: "r", label: "1", muted: true)
        let inIt = [Self.t("1", "working", muted: true), Self.t("2", "error", muted: true)]
        #expect(StatusMark.tab(muted, terminals: inIt) == StatusMark(state: .error, attention: 0, muted: true))
        #expect(StatusMark.tab(muted, terminals: []) == StatusMark(state: .idle, attention: 0, muted: true))
        var open = muted
        open.muted = false
        #expect(StatusMark.tab(open, terminals: [Self.t("1", "working"), Self.t("2", "blocked", muted: true)])
                == StatusMark(state: .working, attention: 0))
        #expect(StatusMark.tab(open, terminals: inIt) == nil)
    }
}

@Suite("Mute commands") @MainActor
struct MuteCommandTests {
    static let capabilities = ["terminal.mute", "tab.mute"]

    /// Offered by the runtime's capabilities (every source lists both); a pane without a terminal has nothing to mute.
    @Test func offeredByTheCapabilities() async {
        let m = await startedModel(managedClient(extra: Self.capabilities))
        #expect(m.canMutePane("m1", "p2") == .enabled && m.canMuteTab("m1", "t1") == .enabled)
        #expect(m.canMutePane("m1", "p4") == .hidden, "a browser pane shows no terminal")
        let bare = await startedModel(managedClient())
        #expect(bare.canMutePane("m1", "p2") == .hidden && bare.canMuteTab("m1", "t1") == .hidden)
    }

    /// Disabled with the reason where no command can go: a device that can only view, a machine offline.
    @Test func disabledWithTheReason() async {
        let c = managedClient(extra: Self.capabilities)
        c.machineList = [MachineInfo(id: "m1", label: "mac", reachable: true, readOnly: true)]
        let m = await startedModel(c)
        #expect(m.canMutePane("m1", "p2") == .disabled("This device can only view mac"))
        #expect(m.canMuteTab("m1", "t1") == .disabled("This device can only view mac"))
        c.machineList = [MachineInfo(id: "m1", label: "mac", reachable: false)]
        c.send(.machines)
        await settle { m.connection.machine("m1")?.reachable == false }
        #expect(m.canMutePane("m1", "p2") == .disabled("mac is offline"))
        #expect(m.canMuteTab("m1", "t1") == .disabled("mac is offline"))
        await m.setPaneMuted("m1", "p2", true)
        #expect(c.submits.isEmpty, "nothing is sent")
    }

    /// `terminal.mute` on the pane's terminal and `tab.mute` on the tab, each with the flag to set. The command is
    /// the intent: what the menus say follows the catalog's flags, and a pane muted by its tab only is not muted itself.
    @Test func submittedKindAndInput() async {
        let c = managedClient(extra: Self.capabilities)
        let m = await startedModel(c)
        await m.setPaneMuted("m1", "p2", true)
        await m.setTabMuted("m1", "t1", true)
        await m.setPaneMuted("m1", "p2", false)
        #expect(c.submits.map(\.kind) == ["terminal.mute", "tab.mute", "terminal.mute"])
        #expect(c.submits.map(\.input) == [#"{"muted":true,"terminal_id":"x2"}"#, #"{"muted":true,"tab_id":"t1"}"#,
                                           #"{"muted":false,"terminal_id":"x2"}"#])
        #expect(c.submits.allSatisfy { $0.machine == "m1" && $0.runtime == "r1" })
        #expect(!m.isPaneMuted("m1", "p2") && !m.isTabMuted("m1", "t1"), "nothing changes before the catalog does")
        await change(c, m) { cat in
            cat.tabs[0].muted = true
            cat.terminals[1].muted = true
            cat.terminals[0].alertsMuted = true
            cat.terminals[1].alertsMuted = true
        }
        #expect(m.isPaneMuted("m1", "p2") && m.isTabMuted("m1", "t1"))
        #expect(!m.isPaneMuted("m1", "p1"), "muted by its tab only: its own flag is off")
        #expect(!m.isPaneMuted("m1", "p4") && !m.isTabMuted("m1", "t9"))
    }
}

@Suite("Mute shortcuts") @MainActor
struct MuteShortcutTests {
    /// Mute Pane (Pane menu, ⌃⌘M) and Mute Tab (Tab menu, ⌃⇧⌘M) are registry commands, so the menus and Settings ›
    /// Shortcuts list them. No other command, alias, macOS or iPadOS menu item has their keys, a focused terminal does
    /// not take them, the iPad runs them from its keyboard, and the user may change them.
    @Test func muteCommandsAreRegisteredWithTheirKeys() throws {
        let s = ShortcutStore(storage: MemoryStorage())
        #expect(ShortcutCommand.toggleMutePane.menu == .pane && ShortcutCommand.toggleMuteTab.menu == .tab)
        #expect(ShortcutCommand.toggleMutePane.title == "Mute Pane" && ShortcutCommand.toggleMuteTab.title == "Mute Tab")
        let pane = KeyChord("m", [.control, .command]), tab = KeyChord("m", [.control, .shift, .command])
        #expect(s.chord(.toggleMutePane) == pane && pane.display == "⌃⌘M")
        #expect(s.chord(.toggleMuteTab) == tab && tab.display == "⌃⇧⌘M")
        #expect(s.conflict(for: .toggleMutePane) == nil && s.conflict(for: .toggleMuteTab) == nil && s.conflicts().isEmpty)
        for k in [pane, tab] {
            #expect(!k.isSystemReserved && !k.isTerminalReserved && k.recordable && !k.runsBeforeViews, "\(k.display)")
            #expect(PadMenuShortcutTests.system[k] == nil, "\(k.display) is an iPadOS menu item's")
        }
        let padPane = try #require(KeyChord(hidUsage: 0x10, characters: "m", modifiers: [.control, .command]))
        let padTab = try #require(KeyChord(hidUsage: 0x10, characters: "m", modifiers: [.control, .shift, .command]))
        #expect(ShortcutCommand.padShortcut(padPane) { $0.defaultChord } == .toggleMutePane)
        #expect(ShortcutCommand.padShortcut(padTab) { $0.defaultChord } == .toggleMuteTab)
        #expect(s.assign(tab, to: .toggleMutePane) == .conflict(.toggleMuteTab))
        #expect(s.assign(KeyChord("m", [.control, .option, .command]), to: .toggleMutePane) == .assigned)
    }
}
