import Foundation
import Testing
@testable import AppState

// The management flows over a fake client.

@MainActor
func settle(_ until: () -> Bool) async {
    for _ in 0..<300 {
        await Task.yield()
        if until() { return }
        try? await Task.sleep(for: .milliseconds(2))
    }
}

let allCapabilities = [
    "workspace.create", "workspace.rename", "workspace.move", "workspace.close",
    "tab.create", "tab.rename", "tab.move", "tab.close",
    "pane.split", "pane.close", "pane.rename", "pane.move", "pane.swap", "layout.set_ratio",
    "worktree.create", "worktree.open", "worktree.remove", "worktree.list",
    "terminal.end", "terminal.remove"
]

/// The fixture with every capability, a repository (w1 main, w5 linked) and an idle shell in t2.
@MainActor
func managedClient(extra: [String] = [], configure: (inout CatalogSnapshot) -> Void = { _ in }) -> FakeClient {
    let c = Fixture.client()
    var cat = Fixture.catalog()
    cat.runtimes[0].capabilities = allCapabilities + extra
    cat.workspaces[0].repoKey = "repo-1"
    cat.workspaces[0].branch = "main"
    cat.workspaces[0].checkoutPath = "/home/u/src/repo"
    cat.workspaces.append(WorkspaceInfo(id: "w5", runtimeId: "r1", label: "feat-a", order: 2, tabIds: ["t5"], branch: "feat-a",
                                        checkoutPath: "/home/u/src/repo-feat-a", isLinkedWorktree: true, repoKey: "repo-1"))
    cat.tabs.append(TabInfo(id: "t5", workspaceId: "w5", runtimeId: "r1", label: "feat-a", paneIds: ["p5"], layout: .pane("p5")))
    cat.panes.append(PaneInfo(id: "p5", runtimeId: "r1", workspaceId: "w5", tabId: "t5", content: .terminal("x5")))
    cat.terminals.append(TerminalInfo(id: "x5", runtimeId: "r1", label: "shell", paneIds: ["p5"]))
    configure(&cat)
    c.catalogs["m1"] = cat
    var t = Fixture.tree
    t.machines[0].children[0].children = [SidebarRow(id: "n-w5", kind: .workspace, title: "feat-a", machineId: "m1", runtimeId: "r1",
                                                     workspaceId: "w5", linkedWorktree: true)]
    c.tree = t
    return c
}

@MainActor
func startedModel(_ c: FakeClient) async -> AppModel {
    let m = AppModel(storage: MemoryStorage())
    m.commands.followUps = [.milliseconds(20), .milliseconds(20)]
    m.attach(c)
    await settle { m.refreshCount > 0 }
    return m
}

/// Replaces the catalog and lets the bridge apply it.
@MainActor
func change(_ c: FakeClient, _ m: AppModel, _ edit: (inout CatalogSnapshot) -> Void) async {
    var cat = c.catalogs["m1"]!
    edit(&cat)
    cat.revision = String((Int(cat.revision) ?? 0) + 1)
    c.catalogs["m1"] = cat
    let rev = cat.revision
    c.send(.catalogs(["m1"]))
    await settle { m.catalog.catalog("m1")?.revision == rev }
}

let w1 = WorkspaceRef(machineId: "m1", workspaceId: "w1")
let w2 = WorkspaceRef(machineId: "m1", workspaceId: "w2")
let w5 = WorkspaceRef(machineId: "m1", workspaceId: "w5")

/// New Worktree… is offered when the catalog says the workspace is in a git
/// repository (`worktree.repo_key`, published by the source whatever its
/// remote) and the runtime has `worktree.create`; nothing else is consulted.
@Suite("New Worktree from the catalog's repository") @MainActor
struct NewWorktreeFromCatalogTests {
    @Test func aRepositoryWithoutRemoteOrWorktreesOffersNewWorktree() async {
        let c = managedClient { $0.workspaces[1].repoKey = "/home/example/src/notes/.git" }
        let m = await startedModel(c)
        #expect(m.canNewWorktree(w2) == .enabled)
        #expect(m.worktreeSource(w2)?.id == "w2")
    }

    @Test func noRepositoryOrNoCapabilityHidesIt() async {
        let c = managedClient { $0.workspaces[1].isLinkedWorktree = true }
        let m = await startedModel(c)
        #expect(m.canNewWorktree(w2) == .hidden, "no repository in the catalog: not git, whatever else it says")
        let d = managedClient {
            $0.workspaces[1].repoKey = "/home/example/src/notes/.git"
            $0.runtimes[0].capabilities.removeAll { $0 == "worktree.create" }
        }
        let n = await startedModel(d)
        #expect(n.canNewWorktree(w2) == .hidden)
    }
}

@Suite("Command tracker") @MainActor
struct TrackerTests {
    @Test func noGlobalLockAndSpinnersPerTarget() async {
        let c = managedClient()
        c.submitDelay = .milliseconds(80)
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        // A pending close on t2 and a split of p1 run together.
        let close = Task { await m.requestCloseTab("m1", "t2") }
        await settle { m.isBusy(.tab, "t2", machineId: "m1") }
        #expect(m.isBusy(.tab, "t2", machineId: "m1"))
        #expect(!m.isBusy(.pane, "p1", machineId: "m1"))
        #expect(m.canSplit("m1", "p1") == .enabled, "a pending command elsewhere disables nothing here")
        #expect(m.canCloseTab("m1", "t2") == .disabled("Waiting for Herdr…"))
        let split = Task { await m.split("m1", "p1", .right) }
        await close.value
        await split.value
        #expect(c.submits.map(\.kind).sorted() == ["pane.split", "tab.close"])
        #expect(m.commands.tracked.contains { $0.intent.target == CommandTarget(.tab, "t2", machine: "m1") },
                "carried out, but the tab spins until the catalog drops it")
        await change(c, m) { $0.tabs.removeAll { $0.id == "t2" } }
        #expect(!m.isBusy(.tab, "t2", machineId: "m1"))
        #expect(m.commands.toasts.toasts.isEmpty, "no success toast")
    }

    @Test func rejectedDirectActionToastsWithTryAgainAndShakes() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c1", status: .rejected, errorCode: "command_not_supported", errorMessage: "no") }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.split("m1", "p1", .down)
        let t = m.commands.toasts.toasts
        #expect(t.count == 1)
        #expect(t[0].message == "Couldn’t split “shell”: Herdr doesn’t support this here.")
        #expect(t[0].actions.map(\.kind) == [.tryAgain, .copyDetails] || t[0].actions.map(\.kind) == [.tryAgain])
        #expect(t[0].dismissAt == nil, "errors stay until dismissed")
        #expect(m.commands.shake?.target == CommandTarget(.pane, "p1", machine: "m1"))
        m.commands.toasts.perform(t[0].actions[0], on: t[0].id)
        await settle { c.submits.count == 2 }
        #expect(c.submits.count == 2, "Try Again is a new intent")
    }

    @Test func unknownOutcomeObservedInTheCatalogIsSilent() async {
        // The effect is already there.
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c9", status: .outcomeUnknown, errorCode: "outcome_unknown") }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        c.catalogs["m1"]!.tabs.removeAll { $0.id == "t2" }
        c.catalogs["m1"]!.revision = "5"
        m.flushNow()
        // The model's catalog still has t2 at submit time; the check uses what the model holds now.
        let r = await m.commands.perform(CommandIntent(machineId: "m1", runtimeId: "r1", kind: "tab.close", input: ["tab_id": "t9"],
                                                       target: CommandTarget(.tab, "t9", machine: "m1"), effect: .gone(.tab, "t9"),
                                                       verb: .close, name: "x"))
        #expect(r == .done(resultJSON: nil))
        #expect(m.commands.toasts.toasts.isEmpty)
        #expect(m.commands.tracked.isEmpty)
    }

    @Test func unknownOutcomeToastsCheckAgainAndBadge() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c7", status: .outcomeUnknown, errorCode: "outcome_unknown") }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestCloseTab("m1", "t2")
        let t = m.commands.toasts.toasts
        #expect(t.count == 1)
        #expect(t[0].message == "Couldn’t confirm that Herdr closed “two”.")
        #expect(t[0].actions.map(\.kind) == [.checkAgain, .dismiss])
        #expect(m.isUnconfirmed(.tab, "t2", machineId: "m1"))
        #expect(m.canCloseTab("m1", "t2") == .enabled, "the user may simply do it again")
        // Closing another pane still works.
        c.submitResult = { _ in SubmitOutcome(commandId: "c8", status: .accepted) }
        await m.requestClosePane("m1", "p1")
        #expect(c.submits.last?.kind == "pane.close")
        // Check Again: the record says submitted → done once the catalog shows it.
        c.records["c7"] = CommandRecordInfo(id: "c7", kind: "tab.close", state: .submitted)
        await m.commands.checkAgain("c7")
        #expect(c.recordReads.contains("c7"))
        await change(c, m) { $0.tabs.removeAll { $0.id == "t2" } }
        #expect(!m.isUnconfirmed(.tab, "t2", machineId: "m1"))
        #expect(!m.commands.toasts.toasts.contains { $0.message.contains("confirm") })
    }

    @Test func dismissedUnknownKeepsTheBadgeUntilTheCatalogChanges() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c7", status: .outcomeUnknown, errorCode: "outcome_unknown") }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestCloseTab("m1", "t2")
        let t = m.commands.toasts.toasts[0]
        m.commands.toasts.perform(t.actions[1], on: t.id)
        #expect(m.commands.toasts.toasts.isEmpty)
        #expect(m.isUnconfirmed(.tab, "t2", machineId: "m1"))
        await change(c, m) { $0.tabs[0].label = "renamed" }
        #expect(!m.isUnconfirmed(.tab, "t2", machineId: "m1"))
    }

    @Test func pendingIsFollowedAndAFailureToasts() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c5", status: .outcomeUnknown, errorCode: "timeout") }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestCloseTab("m1", "t2")
        #expect(m.commands.tracked.first?.state == .pending)
        #expect(m.commands.toasts.toasts.isEmpty, "a pending close shows only its spinner")
        c.records["c5"] = CommandRecordInfo(id: "c5", kind: "tab.close", state: .failed, errorCode: "layout_conflict")
        await settle { m.commands.tracked.isEmpty }
        #expect(m.commands.toasts.toasts.first?.message == "The layout changed on another device. Try again.")
    }

    @Test func pendingCreateLandsWithShowWhenNotVisible() async {
        let c = managedClient(extra: [])
        c.submitResult = { _ in SubmitOutcome(commandId: "c3", status: .outcomeUnknown, errorCode: "timeout") }
        let m = await startedModel(c)
        m.select(rowId: "n-w2")
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        await m.submitNewWorkspace()
        #expect(m.dialogs.newWorkspace == nil, "pending at the timeout: the sheet closes")
        #expect(m.dialogs.lastClosed == .background)
        #expect(m.isBusy(.machine, "m1", machineId: "m1"), "the spinner sits on the machine row")
        #expect(m.commands.toasts.toasts.first?.message == "Creating “tmp-x” on mac…")
        c.records["c3"] = CommandRecordInfo(id: "c3", kind: "workspace.create", state: .submitted, resultJSON: #"{"workspace_id":"w9"}"#)
        await settle { m.commands.tracked.first?.state == .awaitingCatalog }
        #expect(m.isBusy(.machine, "m1", machineId: "m1"), "carried out: spins until the catalog has it")
        await change(c, m) { $0.workspaces.append(WorkspaceInfo(id: "w9", runtimeId: "r1", label: "tmp-x", order: 9)) }
        #expect(!m.isBusy(.machine, "m1", machineId: "m1"))
        let t = m.commands.toasts.toasts.first
        #expect(t?.message == "Created “tmp-x”.")
        #expect(t?.actions.map(\.kind) == [.show])
    }

    /// A `worktree.create` refused with `name_taken`: `details.conflict` says
    /// which name, never the message (each message here reads the other way).
    @Test func theConflictSaysWhichNameIsTaken() async {
        let c = managedClient()
        var conflict: String? = "path"
        var message = "fatal: a branch named 'feat-a' already exists"
        c.submitResult = { _ in
            var o = SubmitOutcome(commandId: "c6", status: .rejected, errorCode: "name_taken", errorMessage: message)
            o.errorConflict = conflict
            return o
        }
        let m = await startedModel(c)
        let create = CommandIntent(machineId: "m1", runtimeId: "r1", kind: "worktree.create",
                                   input: ["workspace_id": "w1", "branch": "feat-a"], target: CommandTarget(.workspace, "w1", machine: "m1"),
                                   effect: .created(.workspace, resultKey: "workspace_id"), verb: .create, name: "feat-a")
        #expect(await m.commands.perform(create, reportFailure: false).code == "name_taken.path", "path: the folder")
        conflict = "branch"
        message = "fatal: '/r/feat-a' already exists"
        #expect(await m.commands.perform(create, reportFailure: false).code == "name_taken", "branch: the branch")
        conflict = nil
        #expect(await m.commands.perform(create, reportFailure: false).code == "name_taken", "none named: the branch")
        // Pending, then its record fails: the record's conflict picks the reason.
        var record = CommandRecordInfo(id: "c7", kind: "worktree.create", state: .failed, errorCode: "name_taken",
                                       errorMessage: "fatal: a branch named 'feat-a' already exists")
        record.errorConflict = "path"
        c.records["c7"] = record
        c.submitResult = { _ in SubmitOutcome(commandId: "c7", status: .outcomeUnknown, errorCode: "timeout") }
        await m.commands.perform(create)
        await settle { m.commands.tracked.isEmpty }
        #expect(m.commands.toasts.toasts.map(\.message) == ["Couldn’t create “feat-a”: That folder is already used."])
    }

    @Test func messagesNeverShowCodesOrIds() {
        #expect(CommandRunner.reason(code: "weird_code", message: "worktree_dirty happened") == "Herdr refused the change.")
        #expect(CommandRunner.reason(code: "x", message: "3f1c2a4e-1111-2222-3333-444455556666") == "Herdr refused the change.")
        #expect(CommandRunner.reason(code: "x", message: "failed tab.close") == "Herdr refused the change.")
        #expect(CommandRunner.reason(code: "x", message: "The disk is full") == "The disk is full.")
        for (key, text) in L10n.table where !key.hasPrefix("command.") {
            #expect(!CommandRunner.looksTechnical(text), "\(key): \(text)")
        }
    }
}

@Suite("Availability") @MainActor
struct AvailabilityTests {
    @Test func missingCapabilityHidesTransientReasonsDisable() async {
        let c = managedClient()
        c.catalogs["m1"]!.runtimes[0].capabilities.removeAll { $0 == "pane.swap" }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        #expect(m.canSwapPane("m1", "p1") == .hidden)
        #expect(m.canHidePane("m1", "p1") == .hidden, "no terminal.unplace: Hide Pane is absent, not disabled")
        #expect(m.canMaximize("m1", "p3") == .hidden, "a one-pane tab has no maximize")
        #expect(m.canMoveTab("m1", "t1", left: true) == .disabled("Already first"))
        #expect(m.canMoveTab("m1", "t2", left: false) == .disabled("Already last"))
        #expect(m.canRemoveWorktree(w1) == .hidden, "the main checkout is not a linked worktree")
        #expect(m.canRemoveWorktree(w5) == .enabled)
        #expect(m.canNewWorktree(w2) == .hidden, "not a git workspace")
        c.machineList = [MachineInfo(id: "m1", label: "mac", reachable: false)]
        c.send(.machines)
        await settle { m.connection.machine("m1")?.reachable == false }
        #expect(m.canSplit("m1", "p1") == .disabled("mac is offline"))
    }

    /// Copy Herdr Address: `machine:workspace:tab:pane`, the machine as
    /// Herdr names it (`herdrName`: the hub's own machine's host name as
    /// herdr-core cleans it, a saved profile's label), else Yahui's label,
    /// never the " (2)" of a shared name; on every device alike (no machine
    /// store needed); hidden off Herdr.
    @Test func herdrAddressNamesTheMachineAsHerdrDoes() async {
        let c = managedClient { cat in
            cat.panes[0].herdrAddress = "w1:t2:p3"
        }
        c.machineList = [MachineInfo(id: "m1", label: "studio", reachable: true, hubKey: "static:b-1")]
        let m = await startedModel(c)
        #expect(m.herdrAddress("m1", "p1") == "studio:w1:t2:p3", "no Herdr name: Yahui's label of the machine")
        #expect(m.canCopyHerdrAddress("m1", "p1") == .enabled)
        #expect(m.herdrAddress("m1", "p2") == nil && m.canCopyHerdrAddress("m1", "p2") == .hidden, "no Herdr IDs (herdr-core)")
        c.machineList = [MachineInfo(id: "m1", label: "This Mac", reachable: true, hubKey: "static:mac", herdrName: "machine-a")]
        c.send(.machines)
        await settle { m.connection.machine("m1")?.herdrName == "machine-a" }
        #expect(m.herdrAddress("m1", "p1") == "machine-a:w1:t2:p3", "the hub's own machine: its host name as herdr-core names it, never `Local`")
        c.machineList = [MachineInfo(id: "m1", label: "me@build", reachable: false, hubKey: "static:b-1", herdrName: "devbox",
                                     name: "devbox (2)")]
        c.send(.machines)
        await settle { m.connection.machine("m1")?.name == "devbox (2)" }
        #expect(m.herdrAddress("m1", "p1") == "devbox:w1:t2:p3",
                "a machine Herdr has saved: its label there, offline too, without the suffix that tells two names apart")
    }

    /// herdr-core has only flat terminals: a pane's address is the machine, `/` and its terminal's ID, the one
    /// herdr-core's CLI takes (`machine-a/t2w`), and Copy Herdr Address is offered for it.
    @Test func aHerdrCorePaneAddressIsTheMachineAndItsTerminalID() async {
        let c = managedClient { cat in
            cat.panes[1].herdrAddress = "t2w"
        }
        c.machineList = [MachineInfo(id: "m1", label: "studio", reachable: true, hubKey: "static:b-1", herdrName: "machine-a")]
        let m = await startedModel(c)
        #expect(m.herdrAddress("m1", "p2") == "machine-a/t2w")
        #expect(m.canCopyHerdrAddress("m1", "p2") == .enabled, "offered where the pane has an address")
        #expect(PaneMenuContent.copyHerdrAddress(m.herdrAddress("m1", "p2")) != nil, "the pane menu's item copies the same")
    }

    /// Copy Herdr Address of a workspace (`machine:workspace`) and of a tab
    /// (`machine:workspace:tab`): the same machine name as a pane's; hidden
    /// where the catalog has no Herdr IDs (herdr-core).
    @Test func workspaceAndTabHerdrAddresses() async {
        let c = managedClient { cat in
            cat.workspaces[0].herdrAddress = "w1K"
            cat.tabs[0].herdrAddress = "w1K:t1"
        }
        c.machineList = [MachineInfo(id: "m1", label: "studio", reachable: true, hubKey: "static:mac")]
        let m = await startedModel(c)
        #expect(m.herdrAddress("m1", workspace: "w1") == "studio:w1K")
        #expect(m.canCopyHerdrAddress("m1", workspace: "w1") == .enabled)
        #expect(m.herdrAddress("m1", tab: "t1") == "studio:w1K:t1")
        #expect(m.canCopyHerdrAddress("m1", tab: "t1") == .enabled)
        #expect(m.herdrAddress("m1", workspace: "w2") == nil && m.canCopyHerdrAddress("m1", workspace: "w2") == .hidden,
                "no Herdr IDs (herdr-core)")
        #expect(m.herdrAddress("m1", tab: "t2") == nil && m.canCopyHerdrAddress("m1", tab: "t2") == .hidden,
                "no Herdr IDs (herdr-core)")
        c.machineList = [MachineInfo(id: "m1", label: "This Mac", reachable: true, hubKey: "static:mac", herdrName: "studio-mac")]
        c.send(.machines)
        await settle { m.connection.machine("m1")?.herdrName == "studio-mac" }
        #expect(m.herdrAddress("m1", workspace: "w1") == "studio-mac:w1K", "Herdr's name of the machine, never `Local`")
        #expect(m.herdrAddress("m1", tab: "t1") == "studio-mac:w1K:t1")
    }

    /// A machine's one name: Herdr's, else Yahui's label (the client library's `name`); a machine the
    /// hubs no longer list keeps the name this device showed, also in a new model on the same storage
    /// (a relaunch before any hub answers); a machine never seen here is "Unknown machine", never its id.
    @Test func machineNameIsHerdrsThenTheLabelThenTheLastShown() async {
        let storage = MemoryStorage()
        let c = FakeClient()
        c.machineList = [MachineInfo(id: "id-build", label: "me@build", reachable: true, herdrName: "Build box"),
                         MachineInfo(id: "id-lab", label: "me@lab", reachable: true)]
        let m = AppModel(storage: storage)
        m.attach(c)
        await settle { m.connection.machines.count == 2 }
        #expect(m.machineName("id-build") == "Build box", "Herdr's name first")
        #expect(m.machineName("id-lab") == "me@lab", "else Yahui's label")
        c.machineList = [MachineInfo(id: "id-lab", label: "me@lab", reachable: true)]
        c.send(.machines)
        await settle { m.connection.machine("id-build") == nil }
        #expect(m.machineName("id-build") == "Build box", "no longer listed: the name shown last")
        let again = AppModel(storage: storage)
        #expect(again.connection.machines.isEmpty)
        #expect(again.machineName("id-build") == "Build box" && again.machineName("id-lab") == "me@lab", "after a relaunch")
        #expect(again.machineName("id-never") == "Unknown machine", "never seen on this device")
        #expect(!["id-build", "id-lab", "id-never"].contains { again.machineName($0).hasPrefix("id-") }, "never the id")
    }

    /// Disabled reasons and toasts name a machine as every screen does (Herdr's name over Yahui's label).
    @Test func aMachinesToastsAndDisabledReasonsUseItsName() async {
        let c = managedClient()
        c.machineList = [MachineInfo(id: "m1", label: "me@build", reachable: false, herdrName: "Build box")]
        let m = await startedModel(c)
        await settle { m.connection.machine("m1")?.herdrName == "Build box" }
        m.select(rowId: "n-w1")
        #expect(m.canSplit("m1", "p1") == .disabled("Build box is offline"))
        c.machineList = [MachineInfo(id: "m1", label: "me@build", reachable: true, herdrName: "Build box")]
        c.send(.machines)
        await settle { m.connection.machine("m1")?.reachable == true }
        c.submitResult = { _ in SubmitOutcome(commandId: "c3", status: .outcomeUnknown, errorCode: "timeout") }
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        await m.submitNewWorkspace()
        #expect(m.commands.toasts.toasts.first?.message == "Creating “tmp-x” on Build box…")
    }

    /// A device with read permission (the hub refuses its commands and views):
    /// every management entry is disabled with the reason, New Workspace has
    /// no target there, and the selection is not writable.
    @Test func readOnlyDeviceIsOfferedNoManagement() async {
        let c = managedClient()
        c.machineList = [MachineInfo(id: "m1", label: "mac", reachable: true, readOnly: true)]
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        let reason = Availability.disabled("This device can only view mac")
        #expect(m.canSplit("m1", "p1") == reason)
        #expect(m.canNewTab(w1) == reason)
        #expect(m.canRenameWorkspace(w1) == reason)
        #expect(m.canCloseWorkspace(w1) == reason)
        #expect(m.canCloseTab("m1", "t2") == reason)
        #expect(m.canRemoveWorktree(w5) == reason)
        #expect(m.canNewWorkspace == .hidden)
        #expect(!m.canSetRatio && !m.selectionWritable)
    }

    @Test func invitePermissionsByGateway() {
        let text = #"[{"gateway_id":"g1","permission":"read"},{"gateway_id":"g2","permission":"control"},"#
            + #"{"gateway_id":"g3","permission":"read"},{"gateway_id":"g3","permission":"control"}]"#
        let ro = InvitePermissions.readOnlyGateways(text)
        #expect(ro == ["g1"], "g3 has a control invite too")
        #expect(InvitePermissions.readOnlyGateways(#"{"gateway_id":"g1","permission":"read"}"#) == ["g1"])
        #expect(InvitePermissions.readOnlyGateways("{\"gateway_id\":\"a\",\"permission\":\"read\"}\n{\"gateway_id\":\"b\",\"permission\":\"control\"}") == ["a"])
        #expect(InvitePermissions.isReadOnly(routes: ["g1"], readOnly: ro))
        #expect(!InvitePermissions.isReadOnly(routes: ["g1", "g2"], readOnly: ro))
        #expect(!InvitePermissions.isReadOnly(routes: [], readOnly: ro))
    }

    /// Move Up / Move Down move among the rows shown beside the workspace:
    /// with Home first, the catalog's neighbour of a workspace can sit in the Home group, and a
    /// move before it changed Herdr's order and nothing on screen.
    @Test func movesFollowTheSidebarsGroups() async {
        let c = managedClient { cat in
            cat.workspaces.append(WorkspaceInfo(id: "w3", runtimeId: "r1", label: "gamma", order: 3, tabIds: []))
        }
        // Catalog order w1, w2, w3; the sidebar: Home [w2], then w1, w3.
        c.tree = SidebarTree(machines: [SidebarRow(id: "n-m1", kind: .machine, title: "mac", machineId: "m1", children: [
            SidebarRow(id: "n-home", kind: .home, title: "Home", machineId: "m1", children: [
                SidebarRow(id: "n-w2", kind: .workspace, title: "beta", machineId: "m1", runtimeId: "r1", workspaceId: "w2")
            ]),
            SidebarRow(id: "n-w1", kind: .workspace, title: "alpha", machineId: "m1", runtimeId: "r1", workspaceId: "w1"),
            SidebarRow(id: "n-w3", kind: .workspace, title: "gamma", machineId: "m1", runtimeId: "r1", workspaceId: "w3")
        ])])
        let m = await startedModel(c)
        let w3 = WorkspaceRef(machineId: "m1", workspaceId: "w3")
        #expect(m.canMoveWorkspace(w1, up: true) == .disabled("Already first"), "first of its group on screen")
        #expect(m.canMoveWorkspace(w2, up: false) == .disabled("Already last"), "alone in Home")
        #expect(m.canMoveWorkspace(w3, up: true) == .enabled)
        await m.moveWorkspace(w3, up: true)
        #expect(c.submits.last?.input == #"{"before_workspace_id":"w1","workspace_id":"w3"}"#, "before the row above it, not w2 in Home")
        await m.moveWorkspace(w1, up: false)
        #expect(c.submits.last?.input == #"{"workspace_id":"w1"}"#, "after w3: the end")
    }

    /// The Home row that is the home workspace keeps its place: no Move Up / Move Down for it, and no workspace
    /// beside it moves past it; the workspaces under it move among themselves.
    @Test func theHomeRowKeepsItsPlace() async {
        let c = managedClient { cat in
            cat.workspaces.append(WorkspaceInfo(id: "w3", runtimeId: "r1", label: "gamma", order: 3, tabIds: []))
        }
        // The sidebar: Home (w2, the home workspace) [w3], then w1.
        c.tree = SidebarTree(machines: [SidebarRow(id: "n-m1", kind: .machine, title: "mac", machineId: "m1", children: [
            SidebarRow(id: "n-home", kind: .workspace, title: "Home", machineId: "m1", runtimeId: "r1", workspaceId: "w2", children: [
                SidebarRow(id: "n-w3", kind: .workspace, title: "gamma", machineId: "m1", runtimeId: "r1", workspaceId: "w3")
            ], home: true),
            SidebarRow(id: "n-w1", kind: .workspace, title: "alpha", machineId: "m1", runtimeId: "r1", workspaceId: "w1")
        ])])
        let m = await startedModel(c)
        let w3 = WorkspaceRef(machineId: "m1", workspaceId: "w3")
        #expect(m.siblings(w2).isEmpty)
        #expect(m.canMoveWorkspace(w2, up: true) == .hidden && m.canMoveWorkspace(w2, up: false) == .hidden)
        #expect(m.siblings(w1) == [w1], "not past the Home row")
        #expect(m.canMoveWorkspace(w1, up: true) == .disabled("Already first"))
        #expect(m.siblings(w3) == [w3])
    }

    @Test func groupMembersMoveOnlyWithGroupMoves() async {
        // The group as the catalog publishes it (`worktree_group`).
        func grouped(_ cat: inout CatalogSnapshot) {
            cat.workspaces[0].parentWorkspaceId = "w1"
            cat.workspaces[0].groupMemberIds = ["w5"]
            cat.workspaces[2].parentWorkspaceId = "w1"
            cat.workspaces[2].groupMemberIds = ["w5"]
        }
        // A shared repository without a published group is no group (no second rule in the GUI).
        let plain = await startedModel(managedClient())
        #expect(!plain.inGroup(w1) && !plain.inGroup(w2))
        let m = await startedModel(managedClient(configure: grouped))
        #expect(m.inGroup(w1) && m.inGroup(w5) && !m.inGroup(w2))
        #expect(m.canMoveWorkspace(w1, up: false) == .hidden, "without workspace.move:group, groups are unmovable")
        #expect(m.canMoveWorkspace(w2, up: false) == .disabled("Already last"))
        let c = managedClient(extra: ["workspace.move:group"], configure: grouped)
        let g = await startedModel(c)
        #expect(g.canMoveWorkspace(w1, up: false) == .enabled, "with workspace.move:group the group's main workspace leads the block")
        #expect(g.canMoveWorkspace(w5, up: true) == .hidden, "a member never moves alone")
        await g.moveWorkspace(w1, up: false)
        #expect(c.submits.last?.input == #"{"group":true,"workspace_id":"w1"}"#)
        // The sidebar's drag reads `isMovable`: the same answer as "Move Up/Down not hidden".
        for model in [plain, m, g] {
            for w in model.catalog.catalog("m1")?.workspaces ?? [] {
                let ref = WorkspaceRef(machineId: "m1", workspaceId: w.id)
                #expect(model.catalog.isMovable(ref) == (model.canMoveWorkspace(ref, up: true) != .hidden), "\(w.id)")
                #expect(model.catalog.isMovable(ref) == (model.canMoveWorkspace(ref, up: false) != .hidden), "\(w.id)")
            }
        }
        #expect(!m.catalog.isMovable(WorkspaceRef(machineId: "m1", workspaceId: "nope")))
    }

    @Test func emptyRenameRestoresTheAutomaticNameWithTheCapability() async {
        let c = managedClient(extra: ["tab.rename:auto"])
        let m = await startedModel(c)
        m.beginRename(.tab, machineId: "m1", id: "t1")
        m.editRename("")
        await m.commitRename()
        #expect(c.submits.last?.input == #"{"label":"","tab_id":"t1"}"#, "`tab.rename:auto`")
        m.beginRename(.workspace, machineId: "m1", id: "w2")
        m.editRename(" ")
        await m.commitRename()
        #expect(c.submits.count == 1, "no `workspace.rename:auto`: an empty name reverts")
    }
}

@Suite("Close decisions") @MainActor
struct CloseTests {
    @Test func plans() {
        var cat = Fixture.catalog()
        cat.terminals[1].status = "working"
        #expect(ClosePlanner.closeTab("t3", in: cat, keepCapable: false) == .closeWorkspace("w2"))
        #expect(ClosePlanner.closeTab("t1", in: cat, keepCapable: false) == .confirm(agents: ["claude"], keep: false))
        #expect(ClosePlanner.closeTab("t2", in: cat, keepCapable: false) == .direct)
        #expect(ClosePlanner.closePane("p1", in: cat, keepCapable: false, tabKeepCapable: false) == .direct)
        #expect(ClosePlanner.closePane("p1", in: cat, keepCapable: true, tabKeepCapable: false) == .direct, "`pane.close:keep` does not keep an idle pane's terminal")
        #expect(ClosePlanner.closePane("p2", in: cat, keepCapable: false, tabKeepCapable: false) == .confirm(agents: ["claude"], keep: false))
        #expect(ClosePlanner.closePane("p2", in: cat, keepCapable: true, tabKeepCapable: false) == .confirm(agents: ["claude"], keep: true),
                "a working agent: the alert, with the keep choice")
        #expect(ClosePlanner.closePane("p4", in: cat, keepCapable: true, tabKeepCapable: false) == .closeWorkspace("w2"))
        #expect(ClosePlanner.closePane("p3", in: cat, keepCapable: true, tabKeepCapable: false) == .direct, "last pane of a non-last tab: the tab rule")
    }

    @Test func closeWorkspaceAlertConfirmsAndSelectsTheNeighbour() async {
        let c = managedClient { $0.terminals[1].status = "working" }
        let m = await startedModel(c)
        m.select(rowId: "n-w2")
        m.requestCloseWorkspace(w1)
        let content = m.dialogs.confirm.flatMap { m.content(of: $0) }
        #expect(content?.title == "Close workspace “alpha”?")
        #expect(content?.message == "Ends 2 tabs and 3 terminals on mac. Files stay on disk. Claude is working in one of them.")
        #expect(content?.primary == "Close Workspace")
        #expect(content?.keep == nil, "no workspace.close:keep")
        #expect(content?.returnConfirms == true)
        m.select(rowId: "n-w1")
        await m.confirmAlert()
        #expect(m.dialogs.confirm == nil)
        #expect(c.submits.last?.input == #"{"terminals":"end","workspace_id":"w1"}"#)
        await change(c, m) { cat in
            cat.workspaces.removeAll { $0.id == "w1" }
            cat.tabs.removeAll { $0.workspaceId == "w1" }
        }
        #expect(m.window.selectedWorkspace == w5, "the next workspace in sidebar order, never nil")
        #expect(m.commands.toasts.toasts.isEmpty)
    }

    @Test func alertClosesWhenItsTargetGoesElsewhere() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.requestCloseWorkspace(w2)
        #expect(m.dialogs.presented == "confirm")
        await change(c, m) { $0.workspaces.removeAll { $0.id == "w2" } }
        #expect(m.dialogs.confirm == nil)
        #expect(m.dialogs.lastClosed == .targetGone)
        #expect(m.commands.toasts.toasts.isEmpty, "4c: no toast")
    }

    @Test func idleTabClosesAtOnceAndTheNeighbourIsSelected() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.selectTab(m.tabs[1])
        await m.requestCloseTab("m1", "t2")
        #expect(m.dialogs.confirm == nil, "8a: no dialog")
        #expect(c.submits.last?.input == #"{"tab_id":"t2","terminals":"end"}"#)
        await change(c, m) { $0.tabs.removeAll { $0.id == "t2" } }
        #expect(m.displayedTab?.id == "t1")
    }

    @Test func lastTabRoutesToTheWorkspaceAlert() async {
        let m = await startedModel(managedClient())
        await m.requestCloseTab("m1", "t3")
        #expect(m.dialogs.confirm?.subject == .workspace("w2"))
    }

    @Test func blockedAgentTabAsks() async {
        let c = managedClient(extra: ["pane.close:keep", "pane.split:existing"])
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestCloseTab("m1", "t1")
        #expect(m.dialogs.confirm?.subject == .tab("t1"))
        #expect(m.dialogs.confirm.flatMap { m.content(of: $0) }?.message == "Claude is working in it and will be stopped.")
        m.cancelAlert()
        #expect(m.dialogs.lastClosed == .cancelled)
        #expect(c.submits.isEmpty, "Esc sends nothing")
    }

    @Test func paneCloseEndsTheTerminalWhereKeepIsOffered() async {
        let c = managedClient(extra: ["pane.close:keep", "pane.split:existing"])
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestClosePane("m1", "p1")
        #expect(m.dialogs.confirm == nil, "an idle pane closes at once")
        #expect(c.submits.last?.input == #"{"pane_id":"p1","terminal":"end"}"#)
        #expect(m.commands.toasts.toasts.isEmpty)

        await m.requestClosePane("m1", "p2")
        #expect(m.dialogs.confirm?.subject == .pane("p2"), "an agent works there")
        let content = m.dialogs.confirm.flatMap { m.content(of: $0) }
        #expect(content?.message == "Claude is working in it and will be stopped.")
        #expect(content?.primary == "Close Pane")
        #expect(content?.keep == "Keep Terminal Running", "one pane, one terminal")
        #expect(c.submits.count == 1)
        await m.confirmAlert()
        #expect(c.submits.last?.input == #"{"pane_id":"p2","terminal":"end"}"#)
        #expect(m.commands.toasts.toasts.isEmpty)
        #expect(m.canClosePane("m1", "p2") == .disabled("Waiting for Herdr…"), "until the catalog drops it")
    }

    @Test func paneAlertKeepChoiceKeepsTheTerminal() async {
        let c = managedClient(extra: ["pane.close:keep", "pane.split:existing"])
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestClosePane("m1", "p2")
        await m.confirmAlert(keep: true)
        #expect(c.submits.last?.input == #"{"pane_id":"p2","terminal":"keep"}"#)
        #expect(m.commands.toasts.toasts.first?.message == "Closed “claude”. It keeps running.")
        #expect(m.commands.toasts.toasts.first?.actions.map(\.kind) == [.show])
    }

    @Test func paneAlertWithoutKeepCapabilityOffersNoKeep() async {
        let m = await startedModel(managedClient())
        m.select(rowId: "n-w1")
        await m.requestClosePane("m1", "p2")
        #expect(m.dialogs.confirm?.subject == .pane("p2"))
        #expect(m.dialogs.confirm.flatMap { m.content(of: $0) }?.keep == nil)
    }

    @Test func hidePaneKeepsTheTerminalWithAToast() async {
        let c = managedClient(extra: ["terminal.unplace", "pane.split:existing"])
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        let terminalId = m.catalog.catalog("m1")?.pane("p1")?.terminalId
        #expect(terminalId != nil)
        await m.hidePane("m1", "p1")
        #expect(c.submits.last?.kind == "terminal.unplace")
        #expect(c.submits.last?.input == #"{"terminal_id":"\#(terminalId ?? "")"}"#)
        #expect(m.commands.toasts.toasts.first?.message.hasSuffix("It keeps running.") == true)
        #expect(m.commands.toasts.toasts.first?.actions.map(\.kind) == [.show])
    }

    @Test func closeOtherTabsWithoutAgentsGoesDirect() async {
        let c = managedClient { $0.terminals[1].status = "idle" }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.requestCloseOtherTabs("m1", "t1")
        #expect(m.dialogs.confirm == nil)
        #expect(c.submits.map(\.input) == [#"{"tab_id":"t2","terminals":"end"}"#])
    }
}

@Suite("New workspace") @MainActor
struct NewWorkspaceTests {
    @Test func prefillValidationAndSuccess() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"workspace_id":"w9","tab_id":"t9","pane_id":"p9"}"#) }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.openNewWorkspace()
        let f = m.dialogs.newWorkspace!
        #expect(f.machineId == "m1" && f.folder == "~/src/repo", "the prefill is shown under ~ like the plate headers")
        #expect(f.name.isEmpty && f.derivedName == "repo")
        m.dialogs.newWorkspace?.editFolder("tmp")
        #expect(m.newWorkspaceDisabledReason(m.dialogs.newWorkspace!) == "Choose a folder on mac.")
        #expect(m.dialogs.newWorkspace?.folderCaption(machineLabel: "mac") == "Choose a folder on mac.")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        #expect(m.newWorkspaceDisabledReason(m.dialogs.newWorkspace!) == nil)
        await m.submitNewWorkspace()
        #expect(c.submits.last?.input == #"{"folder":"/home/u/tmp-x"}"#, "the name is optional: no label; ~ expanded with the machine's home")
        #expect(m.dialogs.newWorkspace == nil)
        #expect(m.dialogs.lastClosed == .succeeded)
        #expect(m.window.selectedWorkspace?.workspaceId == "w9")
        #expect(m.window.selectedTabs["w9"] == "t9" && m.window.focusedPanes["t9"] == "p9")
        #expect(m.commands.toasts.toasts.isEmpty)
    }

    @Test func reportedHomeWinsOverTheGuess() async {
        // A home outside /Users and /home (root, an isolated test home): only the source can say it.
        let c = managedClient { $0.home = "/srv/tb-home/" }
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"workspace_id":"w9","tab_id":"t9","pane_id":"p9"}"#) }
        let m = await startedModel(c)
        #expect(m.machineHome("m1") == "/srv/tb-home", "the reported home (trailing slash dropped), not /home/u from the checkouts")
        #expect(m.expandedFolder("~", machineId: "m1") == "/srv/tb-home")
        #expect(m.abbreviatedFolder("/srv/tb-home/src", machineId: "m1") == "~/src")
        #expect(m.abbreviatedFolder("/home/u/src/repo", machineId: "m1") == "/home/u/src/repo")
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        await m.submitNewWorkspace()
        #expect(c.submits.last?.input == #"{"folder":"/srv/tb-home/tmp-x"}"#)
    }

    /// A folder chosen from the folder list ends with `/` (`~/a/`): it goes out absolute and without it.
    @Test func aChosenFolderGoesOutWithoutItsSlash() async {
        let c = managedClient { $0.home = "/Users/example" }
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"workspace_id":"w9","tab_id":"t9","pane_id":"p9"}"#) }
        let m = await startedModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/a/")
        await m.submitNewWorkspace()
        #expect(c.submits.last?.input == #"{"folder":"/Users/example/a"}"#)
    }

    @Test func olderSourceFallsBackToTheGuess() async {
        let c = managedClient()
        let m = await startedModel(c)
        #expect(c.catalogs["m1"]?.home == nil)
        #expect(m.machineHome("m1") == "/home/u", "no reported home: the most common /home/x prefix")
        #expect(m.expandedFolder("~/x", machineId: "m1") == "/home/u/x")
    }

    @Test func nameTakenStaysWithTheInputs() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: "name_taken") }
        let m = await startedModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editName("alpha")
        await m.submitNewWorkspace()
        #expect(m.dialogs.newWorkspace?.nameError == "A workspace named “alpha” already exists on mac.")
        #expect(m.dialogs.newWorkspace?.name == "alpha")
        #expect(m.dialogs.newWorkspace?.submitting == false)
        #expect(m.commands.toasts.toasts.isEmpty, "inline only")
    }

    @Test func validationRules() {
        #expect(Validation.folder("~", machineLabel: "m") == nil)
        #expect(Validation.folder("~/src/x", machineLabel: "m") == nil)
        #expect(Validation.folder("/abs", machineLabel: "m") == nil)
        #expect(Validation.folder("rel", machineLabel: "m") != nil)
        #expect(Validation.branch("") == "Enter a branch name.")
        #expect(Validation.branch("a b") == "Branch names can’t contain spaces or “..”.")
        #expect(Validation.branch("a..b") != nil)
        #expect(Validation.branch("feature/x") == nil)
        #expect(Validation.derivedName("~/src/yahui/") == "yahui")
        #expect(Validation.caption("x", touched: false, submitted: false) == nil)
        #expect(Validation.caption("x", touched: true, submitted: false) == "x")
        var f = NewWorkspaceForm(machineId: "a", runtimeId: "r", folder: "~/x")
        f.switchMachine("b", runtimeId: "r2")
        #expect(f.folder == "~/x", "1e: switching machines keeps the folder")
    }
}

@Suite("Worktrees") @MainActor
struct WorktreeFlowTests {
    @Test func newWorktreeFromALinkedRowUsesTheParent() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"workspace_id":"w7"}"#) }
        let m = await startedModel(c)
        m.openNewWorktree(w5)
        #expect(m.dialogs.newWorktree?.sourceWorkspaceId == "w1")
        #expect(m.repoName(machineId: "m1", workspaceId: "w1") == "repo")
        #expect(m.dialogs.newWorktree?.disabledReason == "Enter a branch name.")
        await m.submitNewWorktree()
        #expect(c.submits.isEmpty)
        m.dialogs.newWorktree?.editBranch("feat-b")
        #expect(m.dialogs.newWorktree?.info == "New branch from the current branch")
        await m.submitNewWorktree()
        #expect(c.submits.last?.input == #"{"branch":"feat-b","workspace_id":"w1"}"#)
        #expect(m.dialogs.newWorktree == nil)
        #expect(m.window.selectedWorkspace?.workspaceId == "w7")
    }

    /// Options › Folder goes out as the machine takes it, as New Workspace's folder does: `~` expanded
    /// with the machine's home, no trailing `/`.
    @Test func theFolderGoesOutAbsolute() async {
        let c = managedClient { $0.home = "/Users/example" }
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"workspace_id":"w7"}"#) }
        let m = await startedModel(c)
        m.openNewWorktree(w1)
        m.dialogs.newWorktree?.editBranch("feat-b")
        m.dialogs.newWorktree?.folder = "~/wt/x"
        await m.submitNewWorktree()
        #expect(c.submits.last?.input == #"{"branch":"feat-b","path":"/Users/example/wt/x","workspace_id":"w1"}"#)
    }

    /// `details.conflict` decides the field; each message here reads the other way.
    @Test func newWorktreeErrorsAreInline() async {
        let c = managedClient()
        var conflict: String? = "branch"
        var message = "fatal: '/r/feat-a' already exists"
        c.submitResult = { _ in
            var o = SubmitOutcome(commandId: "c", status: .rejected, errorCode: "name_taken", errorMessage: message)
            o.errorConflict = conflict
            return o
        }
        let m = await startedModel(c)
        m.openNewWorktree(w1)
        m.dialogs.newWorktree?.editBranch("feat-a")
        await m.submitNewWorktree()
        #expect(m.dialogs.newWorktree?.branchError == "A worktree for “feat-a” already exists.", "details.conflict = branch: under Branch")
        #expect(m.dialogs.newWorktree?.offersOpenExisting == true)
        #expect(m.dialogs.newWorktree?.folderError == nil)
        conflict = "path"
        message = "fatal: 'feat-a' is already used by worktree at '/r/feat-a'"
        await m.submitNewWorktree()
        #expect(m.dialogs.newWorktree?.folderError == "That folder is already used.", "details.conflict = path: under Folder")
        #expect(m.dialogs.newWorktree?.optionsExpanded == true)
        #expect(m.dialogs.newWorktree?.branchError == nil)
        #expect(m.dialogs.newWorktree?.primaryTitle == "Create Worktree", "no Trust and Create")
        conflict = nil
        message = "fatal: '/r/feat-a' already exists"
        await m.submitNewWorktree()
        #expect(m.dialogs.newWorktree?.branchError == "A worktree for “feat-a” already exists.", "no conflict named: under Branch")
        #expect(m.dialogs.newWorktree?.folderError == nil)
        m.openExistingFromNewWorktree()
        #expect(m.dialogs.openWorktree?.filter == "feat-a")
    }

    @Test func openListFiltersSelectsOpenEntriesAndOpensOthers() async {
        let c = managedClient()
        c.worktreeList = [WorktreeEntry(path: "/home/u/src/repo", branch: "main", workspaceId: "w1"),
                          WorktreeEntry(path: "/home/u/src/repo-feat-a", branch: "feat-a", workspaceId: "w5"),
                          WorktreeEntry(path: "/home/u/src/repo-old", branch: "old"),
                          WorktreeEntry(path: "/home/u/src/bare", bare: true),
                          WorktreeEntry(path: "/home/u/src/gone", branch: "gone", prunable: true)]
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .accepted, resultJSON: #"{"workspace_id":"w8"}"#) }
        let m = await startedModel(c)
        m.openOpenWorktree(w1)
        await settle { m.dialogs.openWorktree?.loading == false }
        let l = m.dialogs.openWorktree!
        #expect(l.visible.map(\.path) == ["/home/u/src/repo", "/home/u/src/repo-feat-a", "/home/u/src/repo-old"], "main first; no bare or prunable rows")
        #expect(l.visible.first?.isMain == true)
        m.dialogs.openWorktree?.move(1)
        await m.activateWorktree()
        #expect(c.submits.isEmpty, "17b: an open checkout is selected without a command")
        #expect(m.window.selectedWorkspace == w5)
        #expect(m.dialogs.openWorktree == nil)
        m.openOpenWorktree(w1)
        await settle { m.dialogs.openWorktree?.loading == false }
        m.dialogs.openWorktree?.editFilter("old")
        await m.activateWorktree()
        #expect(c.submits.last?.kind == "worktree.open")
        #expect(c.submits.last?.input == #"{"path":"/home/u/src/repo-old","workspace_id":"w1"}"#)
        #expect(m.window.selectedWorkspace?.workspaceId == "w8")
    }

    @Test func removeCleanIsOneConfirmThatClosesAndSelectsMain() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.select(rowId: "n-w5")
        m.openRemoveWorktree()
        let a = m.dialogs.removeWorktree!
        let content = m.content(of: a)!
        #expect(content.title == "Remove worktree “feat-a”?")
        #expect(content.message == "Deletes the folder ~/src/repo-feat-a on mac and closes its workspace. The branch “feat-a” and its commits stay.")
        #expect(content.primary == "Remove" && content.returnConfirms)
        await m.submitRemoveWorktree(viaReturn: true)
        #expect(c.submits.last?.input == #"{"force":false,"workspace_id":"w5"}"#)
        #expect(m.dialogs.removeWorktree == nil, "18a: the dialog is closed")
        await change(c, m) { cat in
            cat.workspaces.removeAll { $0.id == "w5" }
            cat.tabs.removeAll { $0.id == "t5" }
        }
        #expect(m.window.selectedWorkspace == w1, "selection moves to the main workspace")
    }

    @Test func removeDirtyEscalatesInPlace() async {
        let c = managedClient()
        var force = false
        c.submitResult = { _ in force ? SubmitOutcome(commandId: "c2", status: .accepted)
                                      : SubmitOutcome(commandId: "c1", status: .rejected, errorCode: "worktree_dirty") }
        let m = await startedModel(c)
        m.openRemoveWorktree(w5)
        await m.submitRemoveWorktree()
        let a = m.dialogs.removeWorktree
        #expect(a?.variant == .dirty(changes: nil), "18b: the same dialog, now dirty")
        #expect(a?.focusCancel == true)
        #expect(m.content(of: a!)?.primary == "Remove and Discard Changes")
        #expect(m.content(of: a!)?.message.hasSuffix("It has uncommitted changes. They will be lost.") == true)
        #expect(m.content(of: a!)?.returnConfirms == false)
        await m.submitRemoveWorktree(viaReturn: true)
        #expect(c.submits.count == 1, "Return does nothing in the dirty variant")
        force = true
        await m.submitRemoveWorktree()
        #expect(c.submits.last?.input == #"{"force":true,"workspace_id":"w5"}"#)
        #expect(c.submits.filter { $0.input.contains("true") }.count == 1, "force sent once")
        #expect(m.dialogs.removeWorktree == nil)
    }

    @Test func dirtyReadOpensTheDirtyVariant() async {
        let c = managedClient()
        c.worktreeList = [WorktreeEntry(path: "/home/u/src/repo-feat-a", branch: "feat-a", workspaceId: "w5", dirty: true, changes: 3)]
        let m = await startedModel(c)
        m.openRemoveWorktree(w5)
        await settle { m.dialogs.removeWorktree?.isDirty == true }
        #expect(m.dialogs.removeWorktree?.variant == .dirty(changes: 3))
        #expect(m.content(of: m.dialogs.removeWorktree!)?.message.hasSuffix("It has 3 uncommitted changes. They will be lost.") == true)
    }

    @Test func removedElsewhereClosesTheDialog() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.openRemoveWorktree(w5)
        await change(c, m) { $0.workspaces.removeAll { $0.id == "w5" } }
        #expect(m.dialogs.removeWorktree == nil)
        #expect(m.dialogs.lastClosed == .targetGone)
    }

    @Test func slowRemoveClosesAndSpins() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c4", status: .outcomeUnknown, errorCode: "timeout") }
        let m = await startedModel(c)
        m.select(rowId: "n-w5")
        m.openRemoveWorktree()
        await m.submitRemoveWorktree()
        #expect(m.dialogs.removeWorktree == nil && m.dialogs.lastClosed == .background)
        #expect(m.isBusy(.workspace, "w5", machineId: "m1"))
        await change(c, m) { cat in
            cat.workspaces.removeAll { $0.id == "w5" }
            cat.tabs.removeAll { $0.id == "t5" }
        }
        #expect(!m.isBusy(.workspace, "w5", machineId: "m1"))
        #expect(m.commands.toasts.toasts.isEmpty, "18e: no toast")
        #expect(m.window.selectedWorkspace == w1)
    }
}

@Suite("Inline rename") @MainActor
struct RenameTests {
    @Test func decisions() {
        func d(_ o: InlineRename.Object, _ original: String, _ draft: String, auto: Bool? = nil) -> InlineRename.Decision {
            InlineRename(object: o, machineId: "m", runtimeId: "r", id: "x", original: original, draft: draft).decision(emptyIsAutomatic: auto)
        }
        #expect(d(.tab, "one", "  one ") == .cancel)
        #expect(d(.tab, "one", " two ") == .submit("two"))
        #expect(d(.tab, "one", "") == .cancel, "empty reverts without tab.rename:auto")
        #expect(d(.workspace, "one", "", auto: true) == .submit(""))
        #expect(d(.pane, "title", "") == .submit(""), "an empty pane title clears it")
        #expect(d(.pane, "", "") == .cancel)
    }

    @Test func takenForTheNameItAlreadyHasClosesTheField() async {
        let c = managedClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: "name_taken") }
        let m = await startedModel(c)
        m.beginRename(.tab, machineId: "m1", id: "t1")
        m.editRename("two")
        // An earlier commit of the same name already landed.
        await change(c, m) { $0.tabs[0].label = "two" }
        await m.commitRename()
        #expect(m.dialogs.rename == nil, "Herdr refuses a rename to the current name: not an error to show")
        #expect(m.commands.toasts.toasts.isEmpty)
    }

    @Test func takenStaysOtherErrorsToastWithTryAgain() async {
        let c = managedClient()
        var code = "name_taken"
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: code) }
        let m = await startedModel(c)
        m.beginRename(.tab, machineId: "m1", id: "t1")
        #expect(m.dialogs.rename?.draft == "one")
        m.editRename("two")
        await m.commitRename()
        #expect(c.submits.last?.input == #"{"label":"two","tab_id":"t1"}"#)
        #expect(m.dialogs.rename?.takenError == "“two” is already used here.")
        code = "forbidden"
        await m.commitRename()
        #expect(m.dialogs.rename == nil)
        let t = m.commands.toasts.toasts.first!
        #expect(t.message == "Couldn’t rename “one”: This device isn’t allowed to do that.")
        m.commands.toasts.perform(t.actions[0], on: t.id)
        #expect(m.dialogs.rename?.draft == "two", "Try Again reopens the field with the typed text")
        m.cancelRename()
        #expect(m.dialogs.rename == nil)
    }

    @Test func successEndsTheFieldAndPaneTitleClears() async {
        let c = managedClient { $0.panes[0].title = "build" }
        let m = await startedModel(c)
        m.beginRename(.pane, machineId: "m1", id: "p1")
        m.editRename("")
        await m.commitRename()
        #expect(c.submits.last?.input == #"{"pane_id":"p1","title":""}"#)
        #expect(m.dialogs.rename == nil)
    }

    @Test func removedTargetEndsTheField() async {
        let c = managedClient()
        let m = await startedModel(c)
        m.beginRename(.workspace, machineId: "m1", id: "w2")
        await change(c, m) { $0.workspaces.removeAll { $0.id == "w2" } }
        #expect(m.dialogs.rename == nil)
        #expect(m.commands.toasts.toasts.isEmpty)
    }
}

@Suite("Shell commands") @MainActor
struct ShellCommandTests {
    @Test func inputs() async {
        let c = managedClient()
        c.submitResult = { kind in
            SubmitOutcome(commandId: "c", status: .accepted,
                          resultJSON: kind == "tab.create" ? #"{"tab_id":"t9","pane_id":"p9"}"# : kind == "pane.split" ? #"{"pane_id":"p8"}"# : nil)
        }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        await m.split("m1", "p1", .right)
        #expect(m.canSplit("m1", "p1") == .disabled("Waiting for Herdr…"), "until the new pane is in the catalog")
        await change(c, m) { $0.panes.append(PaneInfo(id: "p8", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x8"))) }
        await m.moveTab("m1", "t2", before: "t1")
        await m.moveTab("m1", "t1", before: nil)
        await m.setRatio(tabId: "t1", path: [.second], ratio: 0.31234)
        await m.swapPane("m1", "p1", with: "p2")
        await m.movePane("m1", "p1", to: .newTab)
        await m.moveWorkspace(w2, before: nil)
        #expect(c.submits.map(\.input) == [
            #"{"workspace_id":"w1"}"#,
            #"{"direction":"right","pane_id":"p1","terminal":{}}"#,
            #"{"before_tab_id":"t1","tab_id":"t2"}"#,
            #"{"tab_id":"t1"}"#,
            #"{"path":["second"],"ratio":0.312,"tab_id":"t1"}"#,
            #"{"pane_id":"p1","with_pane_id":"p2"}"#,
            #"{"destination":{"new_tab_in":"w1"},"pane_id":"p1"}"#,
            #"{"workspace_id":"w2"}"#
        ])
        #expect(m.window.selectedTabs["w1"] == "t9" && m.window.focusedPanes["t9"] == "p9")
        #expect(m.window.focusedPanes["t1"] == "p8")
    }

    @Test func navigation() async {
        let m = await startedModel(managedClient())
        m.select(rowId: "n-w1")
        m.selectTab(number: 1)
        #expect(m.displayedTab?.id == "t1")
        m.selectTab(offset: 1)
        #expect(m.displayedTab?.id == "t2")
        m.selectTab(offset: 1)
        #expect(m.displayedTab?.id == "t1", "wraps")
        m.selectTab(number: 1)
        m.window.focusPane("p1", in: "t1")
        m.focusPane(.right)
        #expect(m.focusedPaneId == "p2")
        #expect(m.workspaceOrder.map(\.workspaceId) == ["w1", "w5", "w2"])
        m.selectWorkspace(number: 3)
        #expect(m.window.selectedWorkspace == w2)
        m.selectWorkspace(offset: 1)
        #expect(m.window.selectedWorkspace == w1)
    }

    @Test func menuTargetsTheFocusedPanesWorkspace() async {
        let m = await startedModel(managedClient())
        m.select(rowId: "n-a2")
        #expect(m.selectedRow?.kind == .agent)
        m.focusArea = .panes
        #expect(m.menuWorkspace == w1)
        m.select(rowId: "n-w2")
        m.focusArea = .sidebar
        #expect(m.menuWorkspace == w2)
    }
}

@Suite("Policies") @MainActor
struct PolicyTests {
    @Test func neighbour() {
        #expect(SelectionPolicy.neighbour(of: "b", in: ["a", "b", "c"]) == "c")
        #expect(SelectionPolicy.neighbour(of: "c", in: ["a", "b", "c"]) == "b")
        #expect(SelectionPolicy.neighbour(of: "a", in: ["a"]) == nil)
        #expect(SelectionPolicy.neighbour(of: "a", in: ["a", "b", "c"], stillThere: ["c"]) == "c")
    }

    @Test func paneNavigation() {
        let tree: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"),
                                      second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane("c")))
        #expect(PaneNavigation.neighbour(of: "a", in: tree, .right) == "b" || PaneNavigation.neighbour(of: "a", in: tree, .right) == "c")
        #expect(PaneNavigation.neighbour(of: "b", in: tree, .down) == "c")
        #expect(PaneNavigation.neighbour(of: "c", in: tree, .up) == "b")
        #expect(PaneNavigation.neighbour(of: "c", in: tree, .left) == "a")
        #expect(PaneNavigation.neighbour(of: "a", in: tree, .left) == nil)
    }

    /// A left/right split drawn top/bottom (too narrow for its sides): the arrows go by what is drawn.
    @Test func paneNavigationFollowsTheDrawnStacking() {
        let tree: LayoutTree = .split(.horizontal, ratio: 0.5, first: .pane("a"),
                                      second: .split(.vertical, ratio: 0.5, first: .pane("b"), second: .pane("c")))
        #expect(PaneNavigation.neighbour(of: "a", in: tree, .down, stacked: [[]]) == "b")
        #expect(PaneNavigation.neighbour(of: "b", in: tree, .up, stacked: [[]]) == "a")
        #expect(PaneNavigation.neighbour(of: "c", in: tree, .up, stacked: [[]]) == "b")
        #expect(PaneNavigation.neighbour(of: "a", in: tree, .right, stacked: [[]]) == nil)
        #expect(PaneNavigation.neighbour(of: "b", in: tree, .left, stacked: [[]]) == nil)
    }

    @Test func paneDropZones() {
        let all = PaneDropOffer(swap: true, sides: [.left, .right, .up, .down])
        #expect(PaneDrop.zone(x: 0.5, y: 0.5, plate: "p", offer: all) == .swap("p"))
        #expect(PaneDrop.zone(x: 0.05, y: 0.5, plate: "p", offer: all) == .beside("p", .left))
        #expect(PaneDrop.zone(x: 0.9, y: 0.4, plate: "p", offer: all) == .beside("p", .right))
        #expect(PaneDrop.zone(x: 0.5, y: 0.1, plate: "p", offer: all) == .beside("p", .up))
        #expect(PaneDrop.zone(x: 0.45, y: 0.95, plate: "p", offer: all) == .beside("p", .down))
    }

    @Test func statusAggregate() {
        let ts = [TerminalInfo(id: "1", runtimeId: "r", status: "working"), TerminalInfo(id: "2", runtimeId: "r", status: "blocked", statusReason: "permission"),
                  TerminalInfo(id: "3", runtimeId: "r", status: "done"), TerminalInfo(id: "4", runtimeId: "r")]
        let s = StatusMark.aggregate(ts)
        #expect(s?.state == .blocked && s?.attention == 2 && s?.reason == "permission")
        #expect(StatusMark.aggregate([TerminalInfo(id: "1", runtimeId: "r", status: "working")])?.needsAttention == false)
        #expect(StatusMark.aggregate([TerminalInfo(id: "1", runtimeId: "r")]) == nil)
    }

    @Test func sidebarGroupsOnlyWithSeveralRuntimes() {
        let rows = [SidebarRow(id: "a", kind: .workspace, title: "tb-alpha", runtimeId: "r1", backend: "herdr"),
                    SidebarRow(id: "b", kind: .workspace, title: "tb-alpha", runtimeId: "r2", backend: "herdr-core"),
                    SidebarRow(id: "c", kind: .workspace, title: "other", runtimeId: "r1", backend: "herdr")]
        let machine = SidebarRow(id: "m", kind: .machine, title: "mac", children: rows)
        let rts = [RuntimeInfo(id: "r1", backend: "herdr", sessionName: "default"), RuntimeInfo(id: "r2", backend: "herdr-core", sessionName: "tb")]
        let g = SidebarGrouping.groups(of: machine, runtimes: rts)
        #expect(g.map(\.header) == ["herdr · default", "herdr-core · tb"])
        #expect(g.map { $0.rows.map(\.id) } == [["a", "c"], ["b"]])
        let one = SidebarGrouping.groups(of: SidebarRow(id: "m", kind: .machine, title: "mac", children: [rows[0], rows[2]]), runtimes: [rts[0]])
        #expect(one.count == 1 && one[0].header == nil)
    }

    /// While connecting, the footer names the hub by its name, else says only "Reconnecting"; a
    /// reconnecting machine by its name. Never a gateway id.
    @Test func connectingNeverShowsAGatewayId() {
        let unnamed = [HubInfo(index: 0, gatewayId: "gw_7f3a9c", connected: false)]
        #expect(ConnectionSlot.of(phase: .connecting, hubs: unnamed, machines: [], settled: false).text == "Reconnecting")
        let named = [HubInfo(index: 0, gatewayId: "gw_7f3a9c", connected: false, name: "Studio")]
        #expect(ConnectionSlot.of(phase: .connecting, hubs: named, machines: [], settled: false).text == "Reconnecting · Studio")
        let up = [HubInfo(index: 0, gatewayId: "gw_7f3a9c", connected: true)]
        let box = MachineInfo(id: "m", label: "me@build", reachable: true, link: "reconnecting", herdrName: "Build box")
        #expect(ConnectionSlot.of(phase: .ready, hubs: up, machines: [box], settled: true).text == "Reconnecting · Build box")
    }

    @Test func connectionSlot() {
        let hubs = [HubInfo(index: 0, gatewayId: "g", connected: false)]
        #expect(ConnectionSlot.of(phase: .ready, hubs: hubs, machines: [], settled: true) == .offline)
        let up = [HubInfo(index: 0, gatewayId: "g", connected: true)]
        #expect(ConnectionSlot.of(phase: .ready, hubs: up, machines: [MachineInfo(id: "m", label: "box", reachable: true, link: "reconnecting")], settled: true) == .reconnecting("box"))
        #expect(ConnectionSlot.of(phase: .ready, hubs: up, machines: [], settled: true) == .healthy)
        #expect(ConnectionSlot.healthy.text == nil)
    }
}

@Suite("Shortcut registry") @MainActor
struct ShortcutTests {
    @Test func defaultsHaveNoConflictsAndAvoidTerminalKeys() {
        let s = ShortcutStore(storage: MemoryStorage())
        #expect(s.conflicts().isEmpty, "\(s.conflicts())")
        for c in ShortcutCommand.allCases {
            if let k = s.chord(c) { #expect(!k.isTerminalReserved, "\(c)") }
            #expect(!c.title.hasPrefix("command."), "\(c) has a title")
        }
        #expect(s.chord(.closeTab)?.display == "⌘W")
        #expect(s.chord(.closePane)?.display == "⇧⌘W")
        #expect(s.chord(.newWorktree)?.display == "⌥⌘N")
        #expect(s.chord(.networkDebug)?.display == "⌥⇧⌘N")
        #expect(s.chord(.renameTab)?.display == "F2")
        #expect(s.chord(.workspace3)?.display == "⌃3")
        #expect(s.chord(.moveWorkspaceUp) == nil, "no default: it collided with focus-pane")
        #expect(ShortcutCommand.allCases.filter { $0.menu == .file }.prefix(6).map(\.rawValue)
                == ["newWorkspace", "newTab", "newWorktree", "openWorktree", "closeTab", "closePane"])
    }

    /// A ⌥/ shortcut for a split: ⌥ alone (and with ⇧ or ⌃) is recordable, it is
    /// run by the app's key monitor before a focused view (composer, terminal), and
    /// it persists.
    @Test func optionOnlyShortcutsAreRecordedAndRunBeforeViews() {
        let storage = MemoryStorage()
        let s = ShortcutStore(storage: storage)
        let opt = KeyChord("/", [.option])
        #expect(opt.recordable && opt.display == "⌥/")
        #expect(s.assign(opt, to: .splitRight) == .assigned)
        #expect(s.assign(KeyChord("/", [.option, .shift]), to: .splitDown) == .assigned)
        #expect(ShortcutStore(storage: storage).chord(.splitRight) == opt, "persisted")
        #expect(s.assign(opt, to: .splitDown) == .conflict(.splitRight), "conflicts are found for ⌥ chords too")
        #expect(opt.runsBeforeViews && KeyChord("/", [.option, .shift]).runsBeforeViews && KeyChord("/", [.option, .control]).runsBeforeViews)
        #expect(!KeyChord("d", [.command]).runsBeforeViews && !KeyChord("n", [.option, .command]).runsBeforeViews, "⌘ chords stay the menu's")
        #expect(s.assign(KeyChord(.leftArrow, [.option]), to: .nextTab) == .assignedReserved, "a terminal still keeps ⌥←")
    }

    /// Settings › Terminal › "Use Option as Meta key": on by default; Ghostty's
    /// `macos-option-as-alt` follows; a value saved before the setting keeps the others.
    @Test func optionAsMetaDefaultsOnAndDrivesGhostty() throws {
        var p = TerminalPreferences()
        #expect(p.optionAsMeta)
        #expect(p.configLines.contains("macos-option-as-alt = true"))
        p.optionAsMeta = false
        #expect(p.configLines.contains("macos-option-as-alt = false"))
        let old = try JSONDecoder().decode(TerminalPreferences.self, from: Data(#"{"fontSize":15,"optionAsAlt":"false"}"#.utf8))
        #expect(old.fontSize == 15 && old.optionAsMeta, "older saved value: default on, the rest kept")
        let round = try JSONDecoder().decode(TerminalPreferences.self, from: JSONEncoder().encode(p))
        #expect(round == p)
    }

    /// Settings › Terminal: "Copy on select" off by default (selecting never
    /// touches the clipboard), "Allow programs to write to the clipboard" on
    /// (OSC 52 writes); clipboard reads always refused.
    @Test func clipboardSettings() throws {
        var p = TerminalPreferences()
        #expect(!p.copyOnSelect && p.allowClipboardWrite)
        #expect(p.configLines.contains("copy-on-select = none"))
        #expect(p.configLines.contains("clipboard-write = allow") && p.configLines.contains("clipboard-read = deny"))
        p.copyOnSelect = true
        p.allowClipboardWrite = false
        #expect(p.configLines.contains("copy-on-select = clipboard") && p.configLines.contains("clipboard-write = deny"))
        let old = try JSONDecoder().decode(TerminalPreferences.self, from: Data(#"{"fontSize":14}"#.utf8))
        #expect(!old.copyOnSelect && old.allowClipboardWrite)
    }

    @Test func assignConflictMoveRestoreAndPersist() {
        let storage = MemoryStorage()
        let s = ShortcutStore(storage: storage)
        let d = KeyChord("d", [.command])
        #expect(s.assign(d, to: .newTab) == .conflict(.splitRight))
        #expect(s.assign(KeyChord("x"), to: .newTab) == .notRecordable)
        #expect(s.assign(KeyChord("x", [.shift]), to: .newTab) == .notRecordable, "⇧ alone would steal typing")
        // A terminal-reserved chord is recorded with a warning (settings-shortcuts).
        #expect(s.assign(KeyChord(.leftArrow, [.option]), to: .nextTab) == .assignedReserved)
        #expect(s.chord(.nextTab) == KeyChord(.leftArrow, [.option]) && s.isCustomized(.nextTab))
        s.reset(.nextTab)
        #expect(!s.isCustomized(.nextTab) && s.chord(.nextTab) == ShortcutCommand.nextTab.defaultChord, "↺")
        #expect(s.conflict(for: .newTab) == nil)
        let before = s.snapshot
        #expect(s.assign(d, to: .newTab, moving: true) == .assigned)
        #expect(s.chord(.newTab) == d && s.chord(.splitRight) == nil)
        #expect(ShortcutStore(storage: storage).chord(.newTab) == d, "persisted")
        s.restore(before)
        #expect(s.chord(.splitRight) == d, "undo")
        s.assign(nil, to: .newTab)
        #expect(s.chord(.newTab) == nil)
        s.restoreDefaults()
        #expect(s.chord(.newTab) == KeyChord("t", [.command]))
        #expect(s.conflicts().isEmpty)
    }

    /// Show or Hide Composer: a Pane command of the registry (so the Pane menu and Settings › Shortcuts
    /// list it), ⌃⌘E by default with no other command, alias or macOS menu on it, and the user may change it.
    @Test func toggleComposerIsARegisteredConfigurablePaneCommand() {
        let storage = MemoryStorage()
        let s = ShortcutStore(storage: storage)
        let c = ShortcutCommand.toggleComposer
        #expect(ShortcutCommand.allCases.contains(c) && c.menu == .pane)
        #expect(c.title == "Show or Hide Composer")
        let k = KeyChord("e", [.control, .command])
        #expect(s.chord(c) == k && k.display == "⌃⌘E")
        #expect(s.conflict(for: c) == nil && s.conflicts().isEmpty)
        #expect(!k.isSystemReserved && !k.isTerminalReserved && k.recordable && !k.runsBeforeViews)
        // Changed and kept; a chord another command has is a conflict, never bound silently.
        let other = KeyChord("h", [.control, .option, .command])
        #expect(s.assign(other, to: c) == .assigned && s.isCustomized(c))
        #expect(ShortcutStore(storage: storage).chord(c) == other, "persisted")
        #expect(s.assign(KeyChord("t", [.control, .command]), to: c) == .conflict(.toggleChatTerminal))
        s.assign(nil, to: c)
        #expect(s.chord(c) == nil)
        s.reset(c)
        #expect(s.chord(c) == k)
    }

    @Test func recordingTakesEveryPressEscapeCancelsDeleteClears() {
        // Every chord a recording field gets is recorded, the menu's own included.
        #expect(ShortcutRecordingOutcome(KeyChord("t", [.command])) == .record(KeyChord("t", [.command])))
        #expect(ShortcutRecordingOutcome(KeyChord(.escape)) == .cancel)
        #expect(ShortcutRecordingOutcome(KeyChord(.delete)) == .clear)
        #expect(ShortcutRecordingOutcome(KeyChord(.deleteForward)) == .clear)
        #expect(ShortcutRecordingOutcome(KeyChord(.escape, [.command])) == .record(KeyChord(.escape, [.command])))
        #expect(ShortcutRecordingOutcome(nil) == .ignore, "a modifier alone: recording goes on")
        // ⌘T recorded for New Workspace is New Tab's: a conflict, never bound silently.
        let s = ShortcutStore(storage: MemoryStorage())
        #expect(s.assign(KeyChord("t", [.command]), to: .newWorkspace) == .conflict(.newTab))
        #expect(s.chord(.newWorkspace) == KeyChord("n", [.command]) && s.chord(.newTab) == KeyChord("t", [.command]))
        #expect(s.assign(KeyChord("q", [.command]), to: .newWorkspace) == .systemReserved)
        #expect(s.chord(.newWorkspace) == KeyChord("n", [.command]))
        let k = KeyChord("k", [.control, .option, .command])
        #expect(s.assign(k, to: .newWorkspace) == .assigned && s.chord(.newWorkspace) == k)
        #expect(ShortcutCommand.allCases.allSatisfy { !(ShortcutStore(storage: MemoryStorage()).chord($0)?.isSystemReserved ?? false) })
    }
}

@Suite("Toasts") @MainActor
struct ToastTests {
    @Test func infoCountsDownAndHoverPauses() {
        var now = Date(timeIntervalSince1970: 1000)
        let t = ToastCenter(now: { now })
        let id = t.show(.info, "hello")
        now += 4
        t.hover(id, true)
        now += 60
        t.expire()
        #expect(t.toasts.count == 1, "hover pauses")
        t.hover(id, false)
        now += 1.5
        t.expire()
        #expect(t.toasts.count == 1, "resumes with the time that was left")
        now += 1
        t.expire()
        #expect(t.toasts.isEmpty)
        t.show(.error, "e")
        now += 600
        t.expire()
        #expect(t.toasts.count == 1, "errors stay")
    }

    @MainActor @Test func aRepeatedInputNoticeReplacesTheShownOne() {
        let r = CommandRunner()
        r.notice("Paste", "not delivered")
        r.notice("Paste", "not delivered")
        r.notice("Paste", "not delivered")
        #expect(r.toasts.toasts.count == 1, "one notice, not a stack")
        r.notice("Text", "not delivered")
        #expect(r.toasts.toasts.count == 2)
    }

    @Test func atMostThree() {
        let t = ToastCenter()
        t.show(.error, "a"); t.show(.info, "b"); t.show(.error, "c"); t.show(.error, "d")
        #expect(t.toasts.map(\.message) == ["a", "c", "d"], "the oldest info goes first")
    }

    @Test func formatting() {
        #expect(L10n.t("toast.closeFailed", "x", "Herdr restarted.") == "Couldn’t close “x”: Herdr restarted.")
        #expect(L10n.count("tabs", 1) == "1 tab" && L10n.count("tabs", 3) == "3 tabs")
        #expect(L10n.t("missing.key") == "missing.key")
    }
}
