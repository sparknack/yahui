import AppState
import Foundation
import Testing
@testable import PhoneState

/// The iPhone's screens and the iPad's window are two layouts of one model: the Duo folding or
/// unfolding (a window narrowed or widened) swaps them, and what was picked in one is where the
/// other opens.
@MainActor @Suite struct LayoutHandOverTests {
    let w1 = WorkspaceRef(machineId: "m1", workspaceId: "w1")
    let w2 = WorkspaceRef(machineId: "m1", workspaceId: "w2")
    /// Zoomed in Herdr on p2.
    let zoomed = TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "one", paneIds: ["p1", "p2", "p3"], zoomedPaneId: "p2")
    let plain = TabInfo(id: "t2", workspaceId: "w1", runtimeId: "r1", label: "two", paneIds: ["p4", "p5"])

    /// The window follows Herdr's zoom: a zoomed tab is its zoomed pane alone, and that pane is
    /// the focused one (not another, hidden pane). Folded, the iPhone's screen opens on that pane,
    /// not on the one it remembered from before.
    @Test func theWindowFollowsTheZoomAndTheFoldKeepsItsPane() {
        let w = WindowState(storage: MemoryStorage())
        w.followsSharedZoom = false
        w.focusPane("p1", in: "t1")
        #expect(w.focusedPane(in: zoomed) == "p1", "the iPhone keeps its own pane")
        w.handOver(toWindow: true, displayed: zoomed)
        #expect(w.followsSharedZoom && w.focusedPane(in: zoomed) == "p2")
        w.handOver(toWindow: false, displayed: zoomed)
        #expect(!w.followsSharedZoom)
        #expect(w.focusedPane(in: zoomed) == "p2", "the pane the window showed")
    }

    /// The window had maximized p4; the iPhone then moved to p5. Unfolded, p5 is on screen and
    /// focused: the maximize that would hide it is dropped. A maximize of the pane itself stays.
    @Test func unfoldedTheWindowShowsTheIPhonesPane() {
        let w = WindowState(storage: MemoryStorage())
        w.focusPane("p4", in: "t2")
        w.setMaximized("p4", in: "t2")
        w.handOver(toWindow: false, displayed: plain)
        w.focusPane("p5", in: "t2")
        w.handOver(toWindow: true, displayed: plain)
        #expect(w.maximizedPane(in: plain) == nil)
        #expect(w.focusedPane(in: plain) == "p5")
        w.setMaximized("p5", in: "t2")
        w.handOver(toWindow: false, displayed: plain)
        w.handOver(toWindow: true, displayed: plain)
        #expect(w.maximizedPane(in: plain) == "p5" && w.focusedPane(in: plain) == "p5")
    }

    /// No workspace shown: only the zoom rule changes.
    @Test func withNoTabOnlyTheZoomRuleChanges() {
        let w = WindowState(storage: MemoryStorage())
        w.handOver(toWindow: false, displayed: nil)
        #expect(!w.followsSharedZoom && w.focusedPanes.isEmpty)
        w.handOver(toWindow: true, displayed: nil)
        #expect(w.followsSharedZoom)
    }

    /// A workspace picked in the window's sidebar is where the iPhone's screens open after a fold:
    /// the sidebar's list becomes the shown tab, and
    /// its stack ends with the workspace, in place of the one it ended with, under its lists.
    @Test func aWindowPickIsWhereTheIPhoneOpens() {
        let storage = MemoryStorage()
        let nav = PhoneNavigation(storage: storage)
        nav.tab = .groups
        nav.followWindow(w1, sidebarTab: .needsYou)
        #expect(nav.tab == .needsYou && nav.path == [.workspace(w1)])
        nav.setPath([.group(rowId: "g", title: "yahui"), .workspace(w1)], for: .machines)
        nav.followWindow(w2, sidebarTab: .machines)
        #expect(nav.tab == .machines && nav.path == [.group(rowId: "g", title: "yahui"), .workspace(w2)])
        #expect(PhoneNavigation(storage: storage).path(for: .machines) == nav.path, "kept for the next launch")
        #expect(PhoneNavigation(storage: storage).tab == .machines)
    }

    /// A list pushed or popped in the sidebar after the pick sets the stack to its lists (the
    /// workspace goes with them): the fold puts the workspace back on top of the lists shown.
    @Test func theFoldOpensThePickUnderTheListsShown() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.tab = .machines
        nav.layoutChanged(toWindow: true, sidebarTab: .machines)
        nav.followWindow(w1, sidebarTab: .machines)
        nav.setPath([.group(rowId: "g", title: "yahui")], for: .machines)
        nav.layoutChanged(toWindow: false, sidebarTab: .machines)
        #expect(nav.path == [.group(rowId: "g", title: "yahui"), .workspace(w1)])
    }

    /// Nothing moved in the window: the iPhone's screens open where they were; a pick of an earlier
    /// window does not carry into the next.
    @Test func withoutAPickTheIPhoneOpensWhereItWas() {
        let nav = PhoneNavigation(storage: MemoryStorage())
        nav.tab = .machines
        nav.layoutChanged(toWindow: true, sidebarTab: .machines)
        nav.layoutChanged(toWindow: false, sidebarTab: .machines)
        #expect(nav.path == [])
        nav.layoutChanged(toWindow: true, sidebarTab: .machines)
        nav.followWindow(w1, sidebarTab: .machines)
        nav.layoutChanged(toWindow: false, sidebarTab: .machines)
        nav.popToHome()
        nav.layoutChanged(toWindow: true, sidebarTab: .machines)
        nav.layoutChanged(toWindow: false, sidebarTab: .machines)
        #expect(nav.path == [])
    }
}
