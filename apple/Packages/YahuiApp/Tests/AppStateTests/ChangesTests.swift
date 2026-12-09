import Foundation
import Testing
@testable import AppState

/// The Changes tab's model: sections in order, the
/// comparison remembered per workspace, failures, the sidebar tab per owner,
/// diff tabs beside file tabs of the same path.
@MainActor @Suite struct ChangesTests {
    final class FakeChanges: ChangesHandle, @unchecked Sendable {
        var current: GitStatus?
        var comparison = "uncommitted"
        var opened: [String] = []
        var prefetched: [UInt32] = []
        var it: AsyncStream<ChangesEvent>.Iterator
        let cont: AsyncStream<ChangesEvent>.Continuation
        var statuses: [String: GitStatus] = [:]
        init() { let (s, c) = AsyncStream<ChangesEvent>.makeStream(); it = s.makeAsyncIterator(); cont = c }
        func status() -> GitStatus? { current }
        func loading() -> Bool { false }
        func load() {}
        func setComparison(_ c: String, base: String?) { comparison = c; current = statuses[c]; cont.yield(.loaded) }
        func file(section: String, path: String) -> FileLoad? { nil }
        func open(section: String, path: String) -> FileLoad? { opened.append(section + ":" + path); return .loading }
        func prefetch(_ count: UInt32) { prefetched.append(count) }
        func patch(section: String, path: String) async throws -> GitPatch { GitPatch(patch: "") }
        func next() async -> ChangesEvent? { await it.next() }
        func close() { cont.finish() }
    }

    final class FakeGit: GitAPI, @unchecked Sendable {
        let handle = FakeChanges()
        func changes(machineId: String, workspaceId: String) -> (any ChangesHandle)? { handle }
        func readSide(machineId: String, workspaceId: String, side: GitSide) async throws -> SideContent { SideContent(text: "") }
        func gitDiff(machineId: String, workspaceId: String, file: ChangedFile, mergeBase: String?) async throws -> GitPatch { GitPatch(patch: "") }
    }

    static func status(_ cmp: String, _ files: [ChangedFile], branch: UInt64? = 3) -> GitStatus {
        GitStatus(comparison: cmp, repo: GitRepoState(branch: "topic"), stamp: "s1",
                  counts: GitCounts(uncommitted: UInt64(cmp == "uncommitted" ? files.count : 0), branch: branch), files: files)
    }

    func settle() async { for _ in 0..<20 { await Task.yield() } }

    @Test func sectionsInOrderPrefetchedAndComparisonSwitch() async {
        let git = FakeGit()
        let unc = Self.status("uncommitted", [
            ChangedFile(path: "a.rs", section: "staged", status: "modified"),
            ChangedFile(path: "b.rs", section: "unstaged", status: "modified"),
            ChangedFile(path: "c.rs", section: "conflicted", status: "unmerged"),
            ChangedFile(path: "n.rs", section: "untracked", status: "untracked"),
        ].sorted { ["conflicted", "staged", "unstaged", "untracked"].firstIndex(of: $0.section)! < ["conflicted", "staged", "unstaged", "untracked"].firstIndex(of: $1.section)! })
        git.handle.statuses = ["uncommitted": unc, "branch": Self.status("branch", [ChangedFile(path: "x.rs", section: "branch", status: "added")])]
        git.handle.current = unc
        let c = ChangesModel(api: git, machineId: "m", workspaceId: "w")
        #expect(c.sections.map(\.section) == ["conflicted", "staged", "unstaged", "untracked"])
        #expect(!c.loading)
        git.handle.cont.yield(.loaded)
        await settle()
        #expect(git.handle.prefetched == [5])
        // Branch: one flat section; the comparison is the model's until the status says so.
        c.setComparison("branch")
        await settle()
        #expect(c.sections.map(\.section) == ["branch"])
        #expect(c.files.map(\.path) == ["x.rs"])
        c.close()
    }

    /// Open in Diff (a file a turn changed): nothing opened while the workspace's Changes had not
    /// answered yet (their list was empty: Changes never shown), nor for a file they do not list
    /// (outside the workspace). Now: the diff once the list has answered; else the file itself.
    @Test func showChangesOpensTheDiffOnceListedElseTheFile() async {
        let git = FakeGit(), files = FakeImageFiles()
        files.files = ["/Users/example/proj/a.rs": Data("x".utf8), "/Users/example/notes/m.md": Data("y".utf8)]
        let m = AppModel(storage: MemoryStorage())
        m.gitOverride = git
        m.filesOverride = files
        let open = Task { await m.showChanges(machineId: "m", link: "/Users/example/proj/a.rs", workspaceId: "w1", terminalId: nil,
                                              conversationId: "c", line: nil) }
        await settle()
        #expect(m.filePanel.pendingOpen == nil, "waits for the list's first answer")
        git.handle.current = Self.status("uncommitted", [ChangedFile(path: "a.rs", section: "unstaged", status: "modified")])
        git.handle.cont.yield(.loaded)
        await open.value
        #expect(m.filePanel.pendingOpen?.file.path == "a.rs")
        #expect(m.filePanel.pendingOpen?.file.diff?.section == "unstaged", "the diff")
        await m.showChanges(machineId: "m", link: "/Users/example/notes/m.md", workspaceId: "w1", terminalId: nil,
                            conversationId: "c", line: nil)
        #expect(m.filePanel.pendingOpen?.file.path == "/Users/example/notes/m.md")
        #expect(m.filePanel.pendingOpen?.file.diff == nil, "not in the Changes: the file itself")
    }

    @Test func notARepositoryDropsTheListAnOfflineNoticeKeepsIt() async {
        let git = FakeGit()
        git.handle.current = Self.status("uncommitted", [ChangedFile(path: "a.rs", section: "unstaged", status: "modified")])
        let c = ChangesModel(api: git, machineId: "m", workspaceId: "w")
        git.handle.cont.yield(.failed(code: "no_route", message: ""))
        await settle()
        #expect(c.status != nil && c.failure?.code == "no_route")
        git.handle.cont.yield(.failed(code: "not_a_repository", message: ""))
        await settle()
        #expect(c.status == nil && c.failure?.code == "not_a_repository")
        c.close()
    }

    @Test func comparisonAndSidebarRememberedDiffTabsBesideFileTabs() {
        let storage = MemoryStorage()
        let p = FilePanelStore(storage: storage)
        #expect(p.comparison(machineId: "m", workspaceId: "w") == "uncommitted")
        p.setComparison("branch", machineId: "m", workspaceId: "w")
        p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t1"), fallback: .narrow)
        p.sidebarTab = .changes
        p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t2"), fallback: .narrow)
        #expect(p.sidebarTab == .changes, "an owner without its own: the last one shown")
        p.sidebarTab = .files
        p.show(key: p.ownerKey(machineId: "m", workspaceId: "w", tabId: "t1"), fallback: .narrow)
        #expect(p.sidebarTab == .changes, "each owner its own")
        // A diff tab and the file tab of the same path: two tabs; the same diff again: the same tab.
        let f = ChangedFile(path: "a.rs", section: "unstaged", status: "modified")
        p.open(FileRef(machineId: "m", scope: .workspace("w"), path: "a.rs"), preview: false)
        let plain = p.pendingOpen!.tabId
        p.open(FileRef(machineId: "m", scope: .workspace("w"), path: "a.rs", diff: DiffRef(f)), preview: true)
        let diff = p.pendingOpen!.tabId
        #expect(plain != diff)
        p.open(FileRef(machineId: "m", scope: .workspace("w"), path: "a.rs", diff: DiffRef(f)), preview: false)
        #expect(p.pendingOpen!.tabId == diff)
        p.collapsedSections = ["staged"]
        p.diffLayout = "split"
        let again = FilePanelStore(storage: storage)
        #expect(again.comparison(machineId: "m", workspaceId: "w") == "branch")
        #expect(again.collapsedSections == ["staged"])
        #expect(again.diffLayout == "split")
        again.show(key: again.ownerKey(machineId: "m", workspaceId: "w", tabId: "t1"), fallback: .narrow)
        #expect(again.sidebarTab == .changes)
        #expect(again.file(diff)?.diff?.section == "unstaged")
    }

    @Test func letters() {
        let s = ["added": "A", "modified": "M", "deleted": "D", "renamed": "R", "copied": "C", "unmerged": "U", "untracked": "?"]
        for (status, l) in s { #expect(ChangedFile(path: "x", section: "staged", status: status).letter == l) }
    }
}
