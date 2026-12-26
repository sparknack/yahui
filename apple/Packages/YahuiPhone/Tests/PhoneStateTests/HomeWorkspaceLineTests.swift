import AppState
import Foundation
import Testing
@testable import PhoneState

/// Home's rows follow the Mac sidebar's rule: a workspace row's line 2 never shows its branch (a linked worktree's
/// either); in the Groups tab it is the member's machine (docs/01-overview/01.01 §4).
@MainActor @Suite struct HomeWorkspaceLineTests {
    /// Machine m1 ("studio"): the repository `repo` on `main` (Claude working) with two linked
    /// worktrees, `feature-x` on `Feature-X` (Codex idle) and `release` on `release` (a shell);
    /// a group holding all three.
    func model() -> AppModel {
        let rt = RuntimeInfo(id: "r1", backend: "herdr")
        let c = CatalogSnapshot(
            machineId: "m1", runtimes: [rt],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "repo", tabIds: ["t1"], branch: "main"),
                         WorkspaceInfo(id: "w2", runtimeId: "r1", label: "feature-x", tabIds: ["t2"], branch: "Feature-X",
                                       isLinkedWorktree: true),
                         WorkspaceInfo(id: "w3", runtimeId: "r1", label: "release", tabIds: ["t3"], branch: "release",
                                       isLinkedWorktree: true)],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "chat", paneIds: ["p1"]),
                   TabInfo(id: "t2", workspaceId: "w2", runtimeId: "r1", label: "work", paneIds: ["p2"]),
                   TabInfo(id: "t3", workspaceId: "w3", runtimeId: "r1", label: "shell", paneIds: ["p3"])],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w2", tabId: "t2", content: .terminal("x2")),
                    PaneInfo(id: "p3", runtimeId: "r1", workspaceId: "w3", tabId: "t3", content: .terminal("x3"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", agentKind: "claude", status: "working", paneIds: ["p1"]),
                        TerminalInfo(id: "x2", runtimeId: "r1", agentKind: "codex", status: "idle", paneIds: ["p2"]),
                        TerminalInfo(id: "x3", runtimeId: "r1", paneIds: ["p3"])])
        let ws = { (id: String, title: String, branch: String, linked: Bool) in
            SidebarRow(id: "workspace:\(id)", kind: .workspace, title: title, subtitle: branch, machineId: "m1", runtimeId: "r1",
                       workspaceId: id, linkedWorktree: linked)
        }
        let feature = ws("w2", "feature-x", "Feature-X", true), release = ws("w3", "release", "release", true)
        var repo = ws("w1", "repo", "main", false)
        repo.children = [feature, release]
        let tree = SidebarTree(
            machines: [SidebarRow(id: "machine:m1", kind: .machine, title: "studio", machineId: "m1", children: [repo])],
            groups: [SidebarGroupRow(id: "group:m1/g1", groupId: "g1", storeMachineId: "m1", name: "Release",
                                     members: [feature, release, ws("w1", "repo", "main", false)])])
        let m = AppModel(storage: MemoryStorage())
        m.sidebar.groupsOffered = true
        m.attach(StaticClient(catalogs: ["m1": c], tree: tree, machines: [MachineInfo(id: "m1", label: "studio", reachable: true)]))
        m.flushNow()
        return m
    }

    @Test func noWorkspaceRowShowsItsBranch() {
        let rows = HomeModel.machines(model: model())[0].rows
        #expect(rows.map(\.title) == ["repo"])
        #expect(rows[0].children.map(\.title) == ["repo", "feature-x", "release"])
        #expect(rows[0].children[1].subtitle == nil, "a worktree whose branch differs from its title")
        #expect(rows[0].children[1].icon == "branch", "the worktree glyph stays")
        #expect(rows[0].children[2].subtitle == nil, "a worktree titled as its branch")
        #expect(rows[0].children[0].subtitle == nil, "the main workspace")
    }

    @Test func theGroupsTabShowsTheMachineOnly() {
        let s = HomeModel.sections(.groups, model: model(), group: "group:m1/g1")
        #expect(s.first?.rows.map(\.subtitle) == ["studio", "studio", "studio"])
    }
}
