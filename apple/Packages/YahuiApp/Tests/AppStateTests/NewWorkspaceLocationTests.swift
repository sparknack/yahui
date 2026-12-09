import Foundation
import Testing
@testable import AppState

// New Workspace as redesigned (the Mac sheet
// follows iPad and iPhone: Location with machines, Recent and the folder's
// breadcrumbs; the Worktree group), as far as the backend goes today.

@Suite("New workspace: location and worktree") @MainActor
struct NewWorkspaceLocationTests {
    @Test func crumbs() {
        #expect(FolderCrumb.crumbs("~/src/kingfish/").map(\.label) == ["~", "src", "kingfish"])
        #expect(FolderCrumb.crumbs("~/src/kingfish").map(\.path) == ["~", "~/src", "~/src/kingfish"])
        #expect(FolderCrumb.crumbs("/opt/x").map(\.path) == ["/", "/opt", "/opt/x"])
        #expect(FolderCrumb.crumbs("~").map(\.label) == ["~"])
        #expect(FolderCrumb.crumbs("/").map(\.label) == ["/"])
        #expect(FolderCrumb.crumbs("rel/x").isEmpty && FolderCrumb.crumbs("").isEmpty)
        #expect(FolderCrumb.normalized(" ~/a/ ") == "~/a")
    }

    @Test func recentFoldersComeFromTheCatalog() async {
        let c = managedClient { cat in
            cat.workspaces[1].folder = "/home/u/notes"
            cat.workspaces.append(WorkspaceInfo(id: "w6", runtimeId: "r1", label: "again", order: 3, tabIds: [], folder: "/home/u/notes/"))
        }
        let m = await startedModel(c)
        // Main checkouts and plain folders in sidebar order, under ~, once each; linked worktrees left out.
        #expect(m.newWorkspaceRecentFolders(machineId: "m1", runtimeId: "r1") == ["~/src/repo", "~/notes"])
        #expect(m.newWorkspaceRecentFolders(machineId: "m1", runtimeId: "other").isEmpty)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.chooseFolder("~/notes")
        #expect(m.dialogs.newWorkspace?.folder == "~/notes")
    }

    @Test func worktreeOnlyForAnOpenGitCheckout() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        var f = m.dialogs.newWorkspace!
        #expect(m.newWorkspaceWorktreeAvailability(f) == .disabled("For a git checkout open on mac"))
        #expect(m.newWorkspaceGitState(f) == nil)
        m.dialogs.newWorkspace?.setNewWorktree(true)
        f = m.dialogs.newWorkspace!
        #expect(!m.newWorkspaceMakesWorktree(f), "unavailable: the group shows off and Create makes a plain workspace")
        #expect(m.newWorkspaceDisabledReason(f) == nil)
        // The repository's main checkout (and a linked worktree's folder, which leads back to it).
        m.dialogs.newWorkspace?.editFolder("~/src/repo/")
        f = m.dialogs.newWorkspace!
        #expect(m.newWorkspaceWorktreeAvailability(f) == .enabled)
        #expect(m.newWorkspaceRepository(f)?.id == "w1")
        #expect(m.newWorkspaceGitState(f) == "git · main")
        #expect(m.newWorkspaceDisabledReason(f) == "Enter a branch name.", "on and available: the branch is required")
        m.dialogs.newWorkspace?.editFolder("/home/u/src/repo-feat-a")
        f = m.dialogs.newWorkspace!
        #expect(m.newWorkspaceRepository(f)?.id == "w1", "a linked worktree's folder: the source is its main checkout")
        #expect(m.newWorkspaceGitState(f) == "git · feat-a")
    }

    @Test func worktreeHiddenWithoutTheCapability() async {
        let c = managedClient { $0.runtimes[0].capabilities.removeAll { $0 == "worktree.create" } }
        let m = await startedModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/src/repo")
        #expect(m.newWorkspaceWorktreeAvailability(m.dialogs.newWorkspace!) == .hidden)
    }

    @Test func createsAWorktreeFromTheCheckout() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"workspace_id":"w9","tab_id":"t9","pane_id":"p9"}"#) }
        let m = await startedModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/src/repo")
        m.dialogs.newWorkspace?.editName("ios-keys")
        m.dialogs.newWorkspace?.setNewWorktree(true)
        #expect(m.dialogs.newWorkspace?.branch == "ios-keys", "the branch is prefilled from the name")
        m.dialogs.newWorkspace?.editBranch("feat/ios-keys")
        let f = m.dialogs.newWorkspace!
        #expect(m.newWorkspaceWorktreeCaption(f) == "Creates branch feat/ios-keys in a new worktree of “repo” on mac")
        await m.submitNewWorkspace()
        #expect(c.submits.last?.kind == "worktree.create")
        #expect(c.submits.last?.input == #"{"branch":"feat/ios-keys","label":"ios-keys","workspace_id":"w1"}"#)
        #expect(m.dialogs.newWorkspace == nil && m.dialogs.lastClosed == .succeeded)
        #expect(m.window.selectedWorkspace?.workspaceId == "w9")
    }

    @Test func worktreeErrorsStayUnderBranch() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: "name_taken") }
        let m = await startedModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/src/repo")
        m.dialogs.newWorkspace?.setNewWorktree(true)
        m.dialogs.newWorkspace?.editBranch("feat-a")
        await m.submitNewWorkspace()
        let f = m.dialogs.newWorkspace
        #expect(f?.branchError == "A worktree for “feat-a” already exists.")
        #expect(f?.nameError == nil && f?.submitting == false)
        #expect(m.commands.toasts.toasts.isEmpty, "inline only")
    }

    @Test func inspectorEmptyStatesAreKeyed() {
        #expect(L10n.t("inspector.empty.noPane") == "Select a pane to see its agent")
        #expect(L10n.t("inspector.empty.machineOffline", "mbp-studio") == "mbp-studio is offline")
    }
}
