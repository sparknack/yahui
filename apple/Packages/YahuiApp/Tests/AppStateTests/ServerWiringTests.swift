import Foundation
import Testing
@testable import AppState

// Server-side behaviour as the stores use it: group close, busy-shell checks, tracked
// commands, checkout removal.

/// w1 leads a reported worktree group with member w5.
@MainActor
private func groupClient(extra: [String] = []) -> FakeClient {
    managedClient(extra: extra) { cat in
        cat.workspaces[0].parentWorkspaceId = "w1"
        cat.workspaces[0].groupMemberIds = ["w5"]
        cat.workspaces[2].parentWorkspaceId = "w1"
        cat.workspaces[2].groupMemberIds = ["w5"]
    }
}

@Suite("Server UX wiring") @MainActor
struct ServerWiringTests {
    @Test func groupParentClosesAsAGroupWithTheCapability() async {
        let c = groupClient(extra: ["workspace.close:group"])
        let m = await startedModel(c)
        #expect(m.closesAsGroup(w1) && !m.closesAsGroup(w5))
        m.requestCloseWorkspace(w1)
        let content = m.dialogs.confirm.flatMap { m.content(of: $0) }
        #expect(content?.title == "Close worktree group “alpha”?")
        #expect(content?.message.hasPrefix("Closes 2 workspaces with 4 terminals on mac.") == true, "\(content?.message ?? "")")
        #expect(content?.primary == "Close Group")
        await m.confirmAlert()
        #expect(c.submits.last?.input == #"{"group":true,"terminals":"end","workspace_id":"w1"}"#)
        m.requestCloseWorkspace(w5)
        #expect(m.dialogs.confirm.flatMap { m.content(of: $0) }?.title == "Close workspace “feat-a”?", "a member closes alone")
    }

    @Test func herdrClosesTheGroupByDefaultWithoutTheInput() async {
        let c = groupClient()
        c.catalogs["m1"]!.workspaces[0].closesGroup = true
        let m = await startedModel(c)
        #expect(m.closesAsGroup(w1))
        m.requestCloseWorkspace(w1)
        await m.confirmAlert()
        #expect(c.submits.last?.input == #"{"terminals":"end","workspace_id":"w1"}"#, "no workspace.close:group: no group input")
    }

    @Test func groupCloseRequiredRoutesToTheGroupAlert() async {
        let c = groupClient()
        c.catalogs["m1"]!.workspaces[0].closesGroup = true
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: "group_close_required") }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestCloseTab("m1", "t2")
        #expect(m.dialogs.confirm?.subject == .workspace("w1"))
        #expect(m.commands.toasts.toasts.isEmpty, "the alert, not a toast")
        #expect(CommandRunner.reason(code: "group_close_required", message: nil) == "It leads a worktree group; close the group instead.")
    }

    @Test func busyShellAsksBeforeClosing() async {
        let c = managedClient { cat in
            cat.terminals[1].status = "idle"
            cat.terminals[0].busy = true
        }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestClosePane("m1", "p1")
        #expect(m.dialogs.confirm?.subject == .pane("p1"))
        #expect(m.dialogs.confirm.flatMap { m.content(of: $0) }?.message == "A program is working in it and will be stopped.")
    }

    @Test func trackedCommandsResolveFromTheLibrarysEvent() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c6", status: .outcomeUnknown, errorCode: "timeout", tracked: true) }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestCloseTab("m1", "t2")
        #expect(m.commands.tracked.first?.state == .pending)
        try? await Task.sleep(for: .milliseconds(80))
        #expect(c.recordReads.isEmpty, "a tracked command is not polled")
        var cat = c.catalogs["m1"]!
        cat.revision = "7"
        cat.tabs.removeAll { $0.id == "t2" }
        c.catalogs["m1"] = cat
        c.send(.commandResolved(machineId: "m1", record: CommandRecordInfo(id: "c6", kind: "tab.close", state: .submitted)))
        c.send(.catalogs(["m1"]))
        await settle { m.commands.tracked.isEmpty }
        #expect(m.commands.tracked.isEmpty)
        #expect(m.commands.toasts.toasts.isEmpty)
    }

    @Test func anUnconfirmedTrackedCommandFreesItsTarget() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c6", status: .outcomeUnknown, errorCode: "timeout", tracked: true) }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestCloseTab("m1", "t2")
        #expect(m.isBusy(.tab, "t2", machineId: "m1"))
        c.send(.commandUnconfirmed(machineId: "m1", commandId: "c6", reason: "source_lost"))
        await settle { m.commands.tracked.isEmpty }
        #expect(!m.isBusy(.tab, "t2", machineId: "m1"))
        #expect(m.commands.toasts.toasts.first?.message == "Couldn’t confirm that Herdr closed “two”. The list was refreshed.")
        #expect(m.commands.toasts.toasts.first?.level == .info)
    }

    @Test func aTrackedCommandTheLibraryDroppedEndsAfterLostEvents() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c6", status: .outcomeUnknown, errorCode: "timeout", tracked: true) }
        c.followed = []
        let m = await startedModel(c)
        await m.requestCloseTab("m1", "t2")
        #expect(m.isBusy(.tab, "t2", machineId: "m1"))
        c.send(.lagged)
        await settle { m.commands.tracked.isEmpty }
        #expect(!m.isBusy(.tab, "t2", machineId: "m1"))
    }

    @Test func pendingCommandsEndWithTheirClient() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c6", status: .outcomeUnknown, errorCode: "timeout", tracked: true) }
        let m = await startedModel(c)
        await m.requestCloseTab("m1", "t2")
        #expect(m.isBusy(.tab, "t2", machineId: "m1"))
        m.stop()
        #expect(!m.isBusy(.tab, "t2", machineId: "m1"))
    }

    @Test func trackedFailureToasts() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c6", status: .outcomeUnknown, errorCode: "timeout", tracked: true) }
        let m = await startedModel(c)
        await m.requestCloseTab("m1", "t2")
        c.send(.commandResolved(machineId: "m1", record: CommandRecordInfo(id: "c6", kind: "tab.close", state: .failed,
                                                                          errorCode: "forbidden")))
        await settle { !m.commands.toasts.toasts.isEmpty }
        #expect(m.commands.toasts.toasts.first?.message == "Couldn’t close “two”: This device isn’t allowed to do that.")
    }

    @Test func unopenedCheckoutsRemoveByPath() async {
        let c = managedClient(extra: ["worktree.remove:path"])
        c.worktreeList = [WorktreeEntry(path: "/home/u/src/repo", branch: "main", workspaceId: "w1", isMain: true),
                          WorktreeEntry(path: "/home/u/src/repo-old", branch: "old", dirty: true, changes: 2)]
        let m = await startedModel(c)
        m.openOpenWorktree(w1)
        await settle { m.dialogs.openWorktree?.loading == false }
        m.openRemoveWorktree(path: "/home/u/src/repo-old", branch: "old", dirty: true, changes: 2)
        let a = m.dialogs.removeWorktree!
        let content = m.content(of: a)!
        #expect(content.title == "Remove worktree “old”?")
        #expect(content.message == "Deletes the folder ~/src/repo-old on mac. The branch “old” and its commits stay.\nIt has 2 uncommitted changes. They will be lost.")
        #expect(!content.returnConfirms)
        await m.submitRemoveWorktree()
        #expect(c.submits.last?.input == #"{"force":true,"path":"/home/u/src/repo-old","workspace_id":"w1"}"#)
        #expect(m.dialogs.removeWorktree == nil)
    }

    @Test func aFieldWritingItsTextBackKeepsTheError() async {
        // The fields are disabled while submitting and write their text back when
        // they end editing; an instant refusal must survive that (Mac round 10).
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: "name_taken") }
        let m = await startedModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editName("dup")
        await m.submitNewWorkspace()
        m.dialogs.newWorkspace?.editName("dup")
        let folder = m.dialogs.newWorkspace!.folder
        m.dialogs.newWorkspace?.editFolder(folder)
        #expect(m.dialogs.newWorkspace?.nameError != nil)
        m.openNewWorktree(w1)
        m.dialogs.newWorktree?.editBranch("x")
        await m.submitNewWorktree()
        m.dialogs.newWorktree?.editBranch("x")
        #expect(m.dialogs.newWorktree?.offersOpenExisting == true)
        m.beginRename(.tab, machineId: "m1", id: "t1")
        m.editRename("two")
        await m.commitRename()
        m.editRename("two")
        #expect(m.dialogs.rename?.takenError != nil)
    }

    @Test func escalationGetsTheCountFromTheList() async {
        let c = managedClient()
        c.catalogs["m1"]!.runtimes[0].capabilities.append("worktree.list")
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: "worktree_dirty") }
        let m = await startedModel(c)
        m.openRemoveWorktree(w5)
        // The read on open said nothing yet; the source now knows 3 changes.
        c.worktreeList = [WorktreeEntry(path: "/home/u/src/repo-feat-a", branch: "feat-a", workspaceId: "w5", dirty: true, changes: 3)]
        await m.submitRemoveWorktree()
        await settle { m.dialogs.removeWorktree?.variant == .dirty(changes: 3) }
        #expect(m.content(of: m.dialogs.removeWorktree!)?.message.hasSuffix("It has 3 uncommitted changes. They will be lost.") == true)
    }

    @Test func pathRemovalNeedsTheCapability() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.openOpenWorktree(w1)
        await settle { m.dialogs.openWorktree?.loading == false }
        m.openRemoveWorktree(path: "/x", branch: nil, dirty: nil, changes: nil)
        #expect(m.dialogs.removeWorktree == nil)
    }
}
