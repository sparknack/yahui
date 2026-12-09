import Foundation
import Testing
@testable import AppState

@Suite("Worktree reads and selection fallback") @MainActor
struct WorktreeTests {
    @Test func listIsARead() async throws {
        let c = managedClient()
        c.worktreeList = [WorktreeEntry(path: "/r", branch: "main", workspaceId: "w1")]
        let m = await startedModel(c)
        let list = try await m.commands.worktrees(machineId: "m1", runtimeId: "r1", workspaceId: "w1")
        #expect(list.map(\.branch) == ["main"])
        #expect(c.worktreeReads == ["m1 r1 w1"])
        #expect(c.submits.isEmpty, "worktree.list is not a command")
        #expect(m.commands.toasts.toasts.isEmpty)
        let empty = AppModel(storage: MemoryStorage())
        await #expect(throws: CommandRunnerError.noClient) { try await empty.commands.worktrees(machineId: "m", runtimeId: "r", workspaceId: "w") }
    }

    @Test func removedWorktreeFallsBackToItsMainWorkspace() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.select(rowId: "n-w5")
        #expect(m.displayedTab?.id == "t5")
        c.tree = Fixture.tree
        await change(c, m) { cat in
            cat.workspaces.removeAll { $0.id == "w5" }
            cat.tabs.removeAll { $0.id == "t5" }
        }
        #expect(m.window.selectedWorkspace == w1, "the repository's main workspace")
        #expect(m.selectedRow?.id == "n-w1")
        #expect(m.displayedTab != nil)
    }

    @Test func lastWorkspaceOfAMachineFallsBackToTheMachineRow() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.select(rowId: "n-w2")
        c.tree.machines[0].children = [c.tree.machines[0].children[1]]
        await change(c, m) { cat in cat.workspaces.removeAll { $0.id != "w2" } }
        await change(c, m) { cat in cat.workspaces.removeAll() }
        #expect(m.window.selectedWorkspace == nil)
        #expect(m.selectedRow?.id == "n-m1", "never a row that no longer exists")
    }
}
