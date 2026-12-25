import Foundation
import Testing
@testable import AppState

/// A linked worktree's branch as its row's line 2 in the iPad's sidebar, when it differs from the
/// row's title (docs/01-overview/01.01 §4); in a group's list after the member's machine. The Mac's
/// rows show their titles only (`SidebarListTests.aMacRowShowsNoBranch`).
@Suite("Sidebar: a linked worktree's branch")
struct SidebarBranchLineTests {
    static func ws(_ id: String, _ title: String, branch: String?, linked: Bool = false) -> SidebarRow {
        SidebarRow(id: "workspace:\(id)", kind: .workspace, title: title, subtitle: branch, machineId: "A", runtimeId: "rt-a",
                   workspaceId: id, linkedWorktree: linked)
    }

    /// Machine A: the repository `repo` on `main` with its linked worktrees (one Herdr made for
    /// `Feature-X`, labelled `feature-x`; one on a `worktree/…` branch; one titled as its branch;
    /// one without a branch), and a plain workspace without a branch. A group holds three of them.
    static let tree: SidebarTree = {
        var repo = ws("w1", "repo", branch: "main")
        repo.children = [ws("w2", "feature-x", branch: "Feature-X", linked: true),
                         ws("w3", "fix-login", branch: "worktree/fix-login", linked: true),
                         ws("w4", "release", branch: "release", linked: true),
                         ws("w5", "detached", branch: nil, linked: true)]
        let a = SidebarRow(id: "machine:A", kind: .machine, title: "machine-a", machineId: "A",
                           children: [repo, ws("w6", "notes", branch: nil)])
        let members = [ws("w2", "feature-x", branch: "Feature-X", linked: true), ws("w4", "release", branch: "release", linked: true),
                       ws("w1", "repo", branch: "main")]
        return SidebarTree(machines: [a], groups: [SidebarGroupRow(id: "group:A/g1", groupId: "g1", storeMachineId: "A",
                                                                   name: "Release", members: members)])
    }()

    static func flat(_ filter: SidebarFilter) -> [SidebarItem] {
        SidebarItems.flatten(tree, filter: filter, search: nil, collapsed: [], expandedUnplaced: [],
                             runtimes: { _ in [] }, unplaced: { _ in [:] })
    }

    /// Line 2 of the line `id` as the sidebar's label draws it (`SidebarLabel.caption`) outside a group's list.
    static func line2(_ items: [SidebarItem], _ id: String) -> String? {
        guard let row = items.first(where: { $0.id == id })?.row else {
            Issue.record("no line \(id)")
            return nil
        }
        return SidebarCaption.of(row, showAgentStatus: true)
    }

    @Test func aLinkedWorktreeShowsItsBranchWhenItDiffersFromItsTitle() {
        let items = Self.flat(.all)
        #expect(Self.line2(items, "workspace:w2") == "Feature-X", "feature-x and Feature-X differ: compared exactly")
        #expect(Self.line2(items, "workspace:w3") == "worktree/fix-login", "the branch as it is, its prefix kept")
    }

    @Test func otherWorkspaceRowsKeepOneLine() {
        let items = Self.flat(.all)
        #expect(Self.line2(items, "workspace:w4") == nil, "a worktree titled as its branch")
        #expect(Self.line2(items, "workspace:w1") == nil, "a main workspace")
        #expect(Self.line2(items, "workspace:w5") == nil, "a worktree without a branch")
        #expect(Self.line2(items, "workspace:w6") == nil, "a workspace without a branch")
    }

    /// In a group's list the member's machine stays first; a linked worktree's branch follows it.
    @Test func aGroupsListShowsTheMachineThenTheBranch() {
        let items = Self.flat(.group("group:A/g1"))
        let lines = items.compactMap { i in i.row.map { SidebarCaption.of($0, showAgentStatus: true, machine: i.text) } }
        #expect(lines == ["machine-a · Feature-X", "machine-a", "machine-a"])
    }
}
