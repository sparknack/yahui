import Testing
@testable import AppState

/// The pane menu as data: one description that the ••• menu, the long-press menu and the Mac's menus draw.
@Suite("Pane menu content")
struct PaneMenuContentTests {
    typealias Named = PaneMenuContent.Named

    /// Every command enabled, two other panes, two other tabs (one refused), named, with an address.
    static let full = PaneMenuContent.Input(
        commands: Dictionary(uniqueKeysWithValues: PaneMenuContent.commands.map { ($0, Availability.enabled) }),
        startAgent: .enabled, named: true,
        swap: .enabled, otherPanes: [Named(id: "p2", name: "logs"), Named(id: "p3", name: "Review")],
        move: .enabled, otherTabs: [Named(id: "t2", name: "deploy"), Named(id: "t3", name: "docs", availability: .disabled("Zoomed"))],
        showsChat: true, remedyCommand: "herdr agent attach", herdrAddress: "herdr://machine-a/p1", hide: .enabled)

    static func ids(_ s: [[PaneMenuEntry]]) -> [[String]] { s.map { $0.map(\.id) } }
    static func find(_ s: [[PaneMenuEntry]], _ id: String) -> PaneMenuEntry? { s.joined().first { $0.id == id } }

    @Test func sectionsInOrder() {
        let s = PaneMenuContent.sections(Self.full)
        #expect(Self.ids(s) == [
            ["splitRight", "splitDown", "startAgent"],
            ["renamePane", "clearName", "swapWith", "moveToTab", "toggleMaximize"],
            ["toggleChatTerminal", "toggleComposer", "toggleMutePane", "copyRemedyCommand", "copyHerdrAddress", "copyWorkingDirectory",
             "hidePane"],
            ["closePane", "closePaneEndTerminal"]
        ])
        #expect(Self.find(s, "renamePane")?.title == "Rename")
        #expect(Self.find(s, "renamePane")?.command == .renamePane)
        #expect(Self.find(s, "splitRight")?.symbol == ShortcutCommand.splitRight.symbol)
        #expect(Self.find(s, "copyRemedyCommand")?.kind == .action(.copy("herdr agent attach")))
        #expect(Self.find(s, "copyHerdrAddress")?.kind == .action(.copy("herdr://machine-a/p1")))
    }

    @Test func hiddenEntriesAreLeftOut() {
        var i = PaneMenuContent.Input(commands: [.closePane: .enabled])
        #expect(Self.ids(PaneMenuContent.sections(i)) == [["closePane"]])
        // Clear Name only for a pane with a name of its own; the remedy only where Show Chat is offered.
        i.commands[.renamePane] = .enabled
        i.remedyCommand = "herdr agent attach"
        #expect(Self.ids(PaneMenuContent.sections(i)) == [["renamePane"], ["closePane"]])
        i.named = true
        i.commands[.toggleChatTerminal] = .disabled("No chat")
        #expect(Self.ids(PaneMenuContent.sections(i)) == [["renamePane", "clearName"], ["toggleChatTerminal", "copyRemedyCommand"], ["closePane"]])
    }

    @Test func disabledEntriesKeepTheirReason() {
        var i = Self.full
        i.commands[.splitRight] = .disabled("Too narrow")
        i.hide = .disabled("The last pane")
        let s = PaneMenuContent.sections(i)
        #expect(Self.find(s, "splitRight")?.availability == .disabled("Too narrow"))
        #expect(Self.find(s, "splitRight")?.availability.reason == "Too narrow")
        #expect(Self.find(s, "hidePane")?.availability.reason == "The last pane")
        #expect(Self.find(s, "splitDown")?.availability == .enabled)
    }

    /// Swap With: a submenu of the tab's other panes; with no other pane it is shown, disabled, with the reason
    /// (by touch a plain item that says why), and has nothing in it.
    @Test func swapWith() {
        let s = PaneMenuContent.sections(Self.full)
        guard case .submenu(let panes)? = Self.find(s, "swapWith")?.kind else { Issue.record("Swap With is a submenu"); return }
        #expect(Self.ids(panes) == [["swap:p2", "swap:p3"]])
        #expect(panes.first?.first?.title == "logs")
        #expect(panes.first?.first?.kind == .action(.swap(with: "p2")))
        var one = Self.full
        one.swap = .disabled("The only pane in this tab")
        one.otherPanes = []
        let alone = Self.find(PaneMenuContent.sections(one), "swapWith")
        #expect(alone?.availability == .disabled("The only pane in this tab"))
        #expect(alone?.kind == .submenu([]))
        var none = Self.full
        none.swap = .hidden
        #expect(Self.find(PaneMenuContent.sections(none), "swapWith") == nil)
    }

    /// Move to Tab: the other tabs (each enabled or disabled with its reason), then New Tab and New Workspace.
    @Test func moveToTab() {
        let s = PaneMenuContent.sections(Self.full)
        guard case .submenu(let parts)? = Self.find(s, "moveToTab")?.kind else { Issue.record("Move to Tab is a submenu"); return }
        #expect(Self.ids(parts) == [["move:t2", "move:t3"], ["moveToNewTab", "moveToNewWorkspace"]])
        #expect(parts[0][1].availability == .disabled("Zoomed"))
        #expect(parts[0][0].kind == .action(.move(.tab("t2"))))
        #expect(parts[1][0].kind == .action(.move(.newTab)))
        #expect(parts[1][1].kind == .action(.move(.newWorkspace)))
        var alone = Self.full
        alone.otherTabs = []
        guard case .submenu(let only)? = Self.find(PaneMenuContent.sections(alone), "moveToTab")?.kind else { Issue.record("submenu"); return }
        #expect(Self.ids(only) == [["moveToNewTab", "moveToNewWorkspace"]])
        var off = Self.full
        off.move = .disabled("Busy")
        #expect(Self.find(PaneMenuContent.sections(off), "moveToTab")?.kind == .submenu([]))
    }

    @Test func titlesFollowTheState() {
        var i = Self.full
        i.maximized = false
        i.showsChat = false
        var s = PaneMenuContent.sections(i)
        #expect(Self.find(s, "toggleMaximize")?.title == "Maximize Pane")
        #expect(Self.find(s, "toggleMaximize")?.symbol == ShortcutCommand.toggleMaximize.symbol)
        #expect(Self.find(s, "toggleChatTerminal")?.title == "Show Chat")
        #expect(Self.find(s, "toggleChatTerminal")?.symbol == MenuSymbol.showChat)
        i.maximized = true
        i.showsChat = true
        s = PaneMenuContent.sections(i)
        #expect(Self.find(s, "toggleMaximize")?.title == "Restore Pane")
        #expect(Self.find(s, "toggleMaximize")?.symbol == MenuSymbol.restore)
        #expect(Self.find(s, "toggleChatTerminal")?.title == "Show Terminal")
        #expect(Self.find(s, "toggleChatTerminal")?.symbol == MenuSymbol.showTerminal)
    }

    /// The composer's toggle names what it will do: Hide Composer while it shows, Show Composer once hidden.
    @Test func composerToggleNamesWhatItDoes() {
        var i = Self.full
        i.composerHidden = false
        var s = PaneMenuContent.sections(i)
        #expect(Self.find(s, "toggleComposer")?.title == "Hide Composer")
        #expect(Self.find(s, "toggleComposer")?.symbol == MenuSymbol.hideComposer)
        #expect(Self.find(s, "toggleComposer")?.command == .toggleComposer)
        i.composerHidden = true
        s = PaneMenuContent.sections(i)
        #expect(Self.find(s, "toggleComposer")?.title == "Show Composer")
        #expect(Self.find(s, "toggleComposer")?.symbol == ShortcutCommand.toggleComposer.symbol)
    }

    /// No item of the pane menu names both of its states ("Show or Hide …", "… or …", "Show/Hide …").
    @Test func noItemNamesBothStates() {
        for hidden in [false, true] {
            for showsChat in [false, true] {
                for maximized in [false, true] {
                    for muted in [false, true] {
                        var i = Self.full
                        i.composerHidden = hidden; i.showsChat = showsChat; i.maximized = maximized; i.muted = muted
                        for e in PaneMenuContent.sections(i).joined() {
                            #expect(!e.title.contains(" or ") && !e.title.contains("/"), "\(e.id): \(e.title)")
                        }
                    }
                }
            }
        }
    }

    /// Mute Pane after Hide Composer names what it does to the pane's terminal's own flag: Mute Pane (also while only
    /// the tab mutes it), Unmute Pane once the pane itself is muted. Hidden where the runtime lacks `terminal.mute`;
    /// disabled with the reason (a device that can only view, a machine offline).
    @Test func muteNamesWhatItDoesToThePanesOwnFlag() {
        var i = Self.full
        var s = PaneMenuContent.sections(i)
        #expect(Self.find(s, "toggleMutePane")?.title == "Mute Pane")
        #expect(Self.find(s, "toggleMutePane")?.symbol == "bell.slash")
        #expect(Self.find(s, "toggleMutePane")?.command == .toggleMutePane)
        i.muted = true
        s = PaneMenuContent.sections(i)
        #expect(Self.find(s, "toggleMutePane")?.title == "Unmute Pane")
        #expect(Self.find(s, "toggleMutePane")?.symbol == MenuSymbol.unmute)
        #expect(Self.find(s, "toggleMutePane")?.destructive == false)
        i.commands[.toggleMutePane] = .disabled("This device can only view mac")
        #expect(Self.find(PaneMenuContent.sections(i), "toggleMutePane")?.availability.reason == "This device can only view mac")
        i.commands[.toggleMutePane] = .hidden
        #expect(Self.find(PaneMenuContent.sections(i), "toggleMutePane") == nil)
    }

    @Test func onlyClosingIsDestructive() {
        let s = PaneMenuContent.sections(Self.full)
        #expect(s.joined().filter(\.destructive).map(\.id) == ["closePane", "closePaneEndTerminal"])
    }
}
