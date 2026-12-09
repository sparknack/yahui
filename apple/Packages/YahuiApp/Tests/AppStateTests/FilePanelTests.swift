import Foundation
import Testing
@testable import AppState

/// The file panel's rows of tabs and widths: per Herdr
/// tab by default, per workspace by the setting, kept across launches.
@MainActor @Suite struct FilePanelTests {
    func page(_ ids: [String], active: String? = nil) -> String {
        let tabs = ids.map { ["tabId": $0, "path": $0 + ".txt", "preview": false] as [String: Any] }
        var o: [String: Any] = ["tabs": tabs]
        if let active { o["active"] = active }
        return String(decoding: try! JSONSerialization.data(withJSONObject: o), as: UTF8.self)
    }

    func open(_ p: FilePanelStore, _ path: String) -> String {
        p.open(FileRef(machineId: "m", scope: .workspace("w"), path: path), preview: false)
        return p.pendingOpen!.tabId
    }

    @Test func eachHerdrTabHasItsOwnRowAndWidthState() {
        let storage = MemoryStorage()
        let p = FilePanelStore(storage: storage)
        #expect(p.ownership == .tab)
        p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t1"), fallback: .narrow)
        let a = open(p, "a")
        p.pageTabsChanged(page([a]))
        #expect(p.mode == .expanded)
        // Another tab: no files, the panel no wider than narrow.
        #expect(p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t2"), fallback: .expanded) == .narrow)
        #expect(p.current.isEmpty)
        // Back: the first row and its width state.
        #expect(p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t1"), fallback: .narrow) == .expanded)
        #expect(p.file(a)?.path == "a")
        // Kept across a relaunch.
        let again = FilePanelStore(storage: storage)
        again.show(key: again.ownerKey(machineId: "m", workspaceId: "w", tabId: "t1"), fallback: .narrow)
        #expect(again.file(a)?.path == "a")
        #expect(again.mode == .expanded)
    }

    @Test func toWorkspaceMergesTheTabsRowsAndBackLeavesTheRowWithTheShownTab() {
        let p = FilePanelStore(storage: MemoryStorage())
        p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t2"), fallback: .narrow)
        let b = open(p, "b")
        p.pageTabsChanged(page([b]))
        p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t1"), fallback: .narrow)
        let a = open(p, "a")
        p.pageTabsChanged(page([a]))
        p.setOwnership(.workspace, machineId: "m", workspaceId: "w", tabId: "t1", tabsOfWorkspace: ["t1", "t2"])
        #expect(Set(p.current.files.values.map(\.path)) == ["a", "b"])
        #expect(p.current.pageTabs().tabs.count == 2)
        p.setOwnership(.tab, machineId: "m", workspaceId: "w", tabId: "t1", tabsOfWorkspace: ["t1", "t2"])
        #expect(Set(p.current.files.values.map(\.path)) == ["a", "b"])
        #expect(p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t2"), fallback: .narrow) == .narrow)
        #expect(p.current.isEmpty)
    }

    @Test func aFileJustOpenedSurvivesAnOlderSnapshotAndMaximiseRestores() {
        let p = FilePanelStore(storage: MemoryStorage())
        p.show(key: "k", fallback: .narrow)
        let a = open(p, "a")
        p.pageTabsChanged(page([]))   // sent before the page saw the open
        #expect(p.file(a) != nil)
        p.pageTabsChanged(page([a]))
        p.pageTabsChanged(page([]))   // closed in the page
        #expect(p.file(a) == nil)
        #expect(p.mode == .narrow)    // the last tab closed: the viewer closes
        let c = open(p, "c")
        p.pageTabsChanged(page([c]))
        p.toggleMaximize()
        #expect(p.mode == .maximized)
        p.escape()
        #expect(p.mode == .expanded)
        p.closeViewer()
        #expect(p.mode == .narrow)
    }

    /// Closing the last file tab once left an empty viewer with no way to close it.
    @Test func noFileOpenMeansNoViewer() {
        let p = FilePanelStore(storage: MemoryStorage())
        p.show(key: "k", fallback: .narrow)
        let a = open(p, "a")
        p.pageTabsChanged(page([a]))
        p.toggleMaximize()
        #expect(p.mode == .maximized)
        p.pageTabsChanged(page([]))   // the last tab closed while maximised
        #expect(p.mode == .narrow)
        // An empty viewer however it came about: maximise does nothing, Esc closes it.
        p.setMode(.expanded)
        p.toggleMaximize()
        #expect(p.mode == .expanded)
        p.escape()
        #expect(p.mode == .narrow)
        // A Herdr tab whose row is empty shows no viewer.
        p.setMode(.expanded)
        p.show(key: "other", fallback: .narrow)
        #expect(p.show(key: "k", fallback: .narrow) == .narrow)
    }

    /// Without room beside the panes (the window at its minimum): an expanded viewer goes over them
    /// and shows Restore; its button does not toggle (the caller toasts); widening puts it back beside
    /// the panes by itself.
    @Test func withoutRoomTheExpandedViewerGoesOverAndMaximiseIsRefused() {
        let p = FilePanelStore(storage: MemoryStorage())
        p.show(key: "k", fallback: .narrow)
        _ = open(p, "a")   // a file open: with none there is nothing to maximise
        p.setMode(.expanded)
        #expect(FilePanelStore.isCramped(width: 660))
        #expect(!FilePanelStore.isCramped(width: 668))
        // Each side-by-side column keeps 340 pt beside the viewer.
        #expect(FilePanelStore.isCramped(width: 1000, columns: 2))
        #expect(!FilePanelStore.isCramped(width: 1008, columns: 2))
        #expect(FilePanelStore.minPanesWidth(columns: 3) == 1020)
        let two = LayoutTree.split(.horizontal, ratio: 0.5, first: .pane("a"),
                                   second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane("c")))
        #expect(two.columns == 2)
        #expect(LayoutTree.split(.horizontal, ratio: 0.5, first: two, second: .pane("d")).columns == 3)
        p.cramped = true
        #expect(p.showsOver)
        #expect(p.toggleMaximize() == false)
        #expect(p.mode == .expanded)
        p.cramped = false
        #expect(!p.showsOver)
        // Maximised while wide, then narrowed: Restore is refused, but it becomes expanded so that
        // widening puts it beside the panes.
        #expect(p.toggleMaximize())
        #expect(p.mode == .maximized)
        p.cramped = true
        #expect(p.toggleMaximize() == false)
        #expect(p.mode == .expanded && p.showsOver)
        p.cramped = false
        #expect(!p.showsOver)
        // Narrow (no viewer): Maximize still works when cramped.
        p.setMode(.narrow)
        p.cramped = true
        #expect(p.toggleMaximize())
        #expect(p.mode == .maximized)
    }

    /// The right sidebar's tab group: Info, Files, Changes in that order; Changes carries the
    /// uncommitted count, none at 0.
    @Test func sidebarTabGroupLabels() {
        #expect(SidebarTab.allCases == [.info, .files, .changes])
        #expect(SidebarTab.allCases.map { $0.title(changes: 0) } == ["Info", "Files", "Changes"])
        #expect(SidebarTab.changes.title(changes: 3) == "Changes 3")
        #expect(SidebarTab.info.title(changes: 3) == "Info")
        #expect(SidebarTab.files.title(changes: 3) == "Files")
    }
}
