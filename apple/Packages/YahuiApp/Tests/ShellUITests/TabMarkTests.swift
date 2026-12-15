import AppState
import Testing
@testable import ShellUI

/// The mark a tab's capsule and its overview card draw (`TabMark.of`): a muted tab shows the muted
/// glyph, its panes' most urgent state kept in words; a tab that is not muted sums only the panes
/// whose alerts are not muted.
@Suite("Tab mark") @MainActor
struct TabMarkTests {
    /// One tab in workspace `support` of machine A, a pane per terminal: `(status, alertsMuted)`.
    static func tab(muted: Bool, _ terminals: [(status: String, alertsMuted: Bool)]) -> (TabInfo, CatalogSnapshot) {
        let rt = "rt-A"
        let tab = TabInfo(id: "tab1", workspaceId: "support", runtimeId: rt, label: "review",
                          paneIds: terminals.indices.map { "p\($0)" }, muted: muted)
        let c = CatalogSnapshot(
            machineId: "A", runtimes: [RuntimeInfo(id: rt, backend: "herdr")],
            workspaces: [WorkspaceInfo(id: "support", runtimeId: rt, label: "support", tabIds: ["tab1"])], tabs: [tab],
            panes: terminals.indices.map { PaneInfo(id: "p\($0)", runtimeId: rt, workspaceId: "support", tabId: "tab1", content: .terminal("t\($0)")) },
            terminals: terminals.enumerated().map { i, t in
                TerminalInfo(id: "t\(i)", runtimeId: rt, label: "claude", agentKind: "claude", status: t.status, paneIds: ["p\(i)"],
                             workspaceId: "support", muted: t.alertsMuted && !muted, alertsMuted: t.alertsMuted)
            })
        return (tab, c)
    }

    private func mark(muted: Bool, _ terminals: [(status: String, alertsMuted: Bool)]) -> StatusMark? {
        let (tab, c) = Self.tab(muted: muted, terminals)
        return TabMark.of(tab, in: c, model: AppModel(storage: MemoryStorage()), machineId: "A").mark
    }

    /// A muted tab: the muted glyph with the words of its most urgent pane, never a count.
    @Test func aMutedTabShowsTheGlyphWithItsState() {
        let m = mark(muted: true, [("working", true), ("blocked", true)])
        #expect(m?.muted == true && m?.attention == 0 && m?.state == .blocked, "\(String(describing: m))")
        #expect(m?.text == "Needs you")
        // Its panes all idle: the glyph still shows, with the idle words.
        let idle = mark(muted: true, [("idle", true)])
        #expect(idle?.muted == true && idle?.state == .idle && idle?.attention == 0, "\(String(describing: idle))")
    }

    /// A tab that is not muted leaves its muted panes out: their state does not show, and a tab of
    /// muted panes only has no mark.
    @Test func aTabThatIsNotMutedLeavesItsMutedPanesOut() {
        let working = mark(muted: false, [("blocked", true), ("working", false)])
        #expect(working?.muted == false && working?.state == .working && working?.attention == 0, "\(String(describing: working))")
        let blocked = mark(muted: false, [("blocked", true), ("blocked", false)])
        #expect(blocked?.muted == false && blocked?.state == .blocked && blocked?.attention == 1, "\(String(describing: blocked))")
        #expect(mark(muted: false, [("blocked", true)]) == nil)
    }
}
