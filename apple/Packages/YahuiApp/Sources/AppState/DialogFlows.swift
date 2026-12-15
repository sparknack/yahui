import Foundation
import Observation

// The dialog flows: opening each
// dialog with its prefill, submitting through the command runner with the
// dialog lifecycle, and keeping open dialogs honest when the catalog changes
// under them.

extension AppModel {
    public enum SplitDirection: String, Sendable { case right, down }

    func present(confirm c: CloseConfirmation) {
        dialogs.closeSheets(.superseded)
        dialogs.confirm = c
    }

    // MARK: - Close workspace

    public func requestCloseWorkspace(_ ws: WorkspaceRef) {
        guard canCloseWorkspace(ws).isEnabled, let w = workspace(ws) else { return }
        present(confirm: CloseConfirmation(machineId: ws.machineId, runtimeId: w.runtimeId, subject: .workspace(w.id)))
    }

    /// The alert's text from the current catalog (nil: its target is gone).
    public func content(of confirmation: CloseConfirmation) -> ConfirmContent? {
        guard let c = catalog.catalog(confirmation.machineId) else { return nil }
        let machine = machineName(confirmation.machineId)
        let rt = c.runtime(confirmation.runtimeId)
        switch confirmation.subject {
        case .workspace(let id):
            guard let w = c.workspace(id) else { return nil }
            let group = closesAsGroup(WorkspaceRef(machineId: confirmation.machineId, workspaceId: id))
            let members = group ? [w] + groupMembers(w, in: c) : [w]
            let tabs = members.flatMap { c.tabs(of: $0.id) }
            let panes = tabs.flatMap(\.paneIds)
            let terminals = Set(panes.compactMap { c.pane($0)?.terminalId }).count
            var message = group
                ? L10n.t("alert.workspaceClose.groupMessage", L10n.count("workspaces", members.count), L10n.count("terminals", terminals), machine)
                : L10n.t("alert.workspaceClose.message", L10n.count("tabs", tabs.count), L10n.count("terminals", terminals), machine)
            let agents = ClosePlanner.busyAgents(panes: panes, in: c)
            if let a = agents.first { message += " " + L10n.t("alert.common.agentWorkingInOne", L10n.agentName(a)) }
            return ConfirmContent(
                title: L10n.t(group ? "alert.workspaceClose.groupTitle" : "alert.workspaceClose.title", workspaceName(w)),
                message: message,
                primary: L10n.t(group ? "alert.workspaceClose.confirmGroup" : "alert.workspaceClose.confirm"),
                keep: rt?.supports("workspace.close:keep") == true ? L10n.t("alert.workspaceClose.keep") : nil)
        case .tab(let id):
            guard let t = c.tab(id) else { return nil }
            let agents = ClosePlanner.busyAgents(panes: t.paneIds, in: c)
            return ConfirmContent(title: L10n.t("alert.tabClose.title", tabName(t)),
                                  message: ClosePlanner.agentSentence(agents) ?? "",
                                  primary: L10n.t("alert.tabClose.confirm"),
                                  keep: rt?.supports("tab.close:keep") == true ? L10n.t("alert.workspaceClose.keep") : nil)
        case .pane(let id):
            guard c.pane(id) != nil else { return nil }
            let agents = ClosePlanner.busyAgents(panes: [id], in: c)
            return ConfirmContent(title: L10n.t("alert.paneClose.title", paneName(id, machineId: confirmation.machineId)),
                                  message: ClosePlanner.agentSentence(agents) ?? "", primary: L10n.t("alert.paneClose.confirm"), keep: nil)
        case .otherTabs(let id):
            guard c.tab(id) != nil else { return nil }
            let plan = ClosePlanner.closeOthers(keeping: id, in: c)
            guard !plan.tabs.isEmpty else { return nil }
            let busyTabs = plan.tabs.filter { !ClosePlanner.busyAgents(panes: c.tab($0)?.paneIds ?? [], in: c).isEmpty }.count
            return ConfirmContent(title: L10n.t("alert.tabCloseOthers.title", plan.tabs.count),
                                  message: L10n.t("alert.tabCloseOthers.message", L10n.agentName(plan.agents.first), busyTabs),
                                  primary: L10n.t("alert.tabCloseOthers.confirm"), keep: nil)
        case .endTerminal(let id):
            guard let t = c.terminal(id) else { return nil }
            return ConfirmContent(title: L10n.t("alert.terminalEnd.title", t.label),
                                  message: L10n.t("alert.terminalEnd.message", L10n.agentName(t.agentBusy ? t.agentKind : "process")),
                                  primary: L10n.t("alert.terminalEnd.confirm"), keep: nil)
        }
    }

    /// The alert's primary (or Keep Terminals Running). Alerts dismiss on
    /// click: the submitting state shows on the object, errors as a toast.
    public func confirmAlert(_ explicit: CloseConfirmation? = nil, keep: Bool = false) async {
        guard let conf = explicit ?? dialogs.confirm else { return }
        dialogs.confirm = nil
        dialogs.closed(.succeeded)
        let m = conf.machineId
        switch conf.subject {
        case .workspace(let id):
            guard let w = catalog.catalog(m)?.workspace(id) else { return }
            var input: [String: JSONValue] = ["workspace_id": .string(id), "terminals": .string(keep ? "keep" : "end")]
            // A group parent closes with its worktrees (`workspace.close {group: true}`).
            if closesAsGroup(WorkspaceRef(machineId: m, workspaceId: id)),
               catalog.runtime(machineId: m, runtimeId: w.runtimeId)?.supports("workspace.close:group") == true {
                input["group"] = true
            }
            await commands.perform(CommandIntent(
                machineId: m, runtimeId: w.runtimeId, kind: "workspace.close",
                input: .object(input),

                target: target(.workspace, id, m), effect: .gone(.workspace, id), verb: .close, name: workspaceName(w),
                machineLabel: machineName(m)))
        case .tab(let id):
            await closeTab(m, id, keep: keep)
        case .pane(let id):
            await closePane(m, id, keep: false)
        case .otherTabs(let id):
            await closeOtherTabs(m, id)
        case .endTerminal(let id):
            await endTerminal(m, id)
        }
    }

    public func cancelAlert() {
        guard dialogs.confirm != nil else { return }
        dialogs.confirm = nil
        dialogs.closed(.cancelled)
    }

    // MARK: - New workspace

    /// The (machine, runtime) choices of New Workspace: live runtimes that take `workspace.create`.
    public var newWorkspaceTargets: [(machine: MachineInfo, runtime: RuntimeInfo)] {
        connection.machines.filter { !$0.readOnly }.flatMap { m in
            // The runtimes alone (observed apart from the catalog's statuses).
            catalog.runtimes(m.id).filter { $0.supports("workspace.create") }.map { (m, $0) }
        }
    }

    public var canNewWorkspace: Availability { newWorkspaceTargets.isEmpty ? .hidden : .enabled }

    /// New Workspace… on one machine (its row's menu): hidden when none of its runtimes takes
    /// `workspace.create`, disabled with the reason while none can carry it out now (offline).
    public func canNewWorkspace(on machineId: String) -> Availability {
        let each = catalog.runtimes(machineId).map { availability("workspace.create", machineId: machineId, runtimeId: $0.id) }
        return each.first { $0.isEnabled } ?? each.first { !$0.isHidden } ?? .hidden
    }

    /// ⌘N, the footer, the machine row (`machineId`) or a workspace row (`from`: its machine and folder).
    public func openNewWorkspace(machineId: String? = nil, from: WorkspaceRef? = nil) {
        let targets = newWorkspaceTargets
        guard !targets.isEmpty else { return }
        let source = from ?? (machineId == nil ? window.selectedWorkspace : nil)
        let sourceWs = source.flatMap { workspace($0) }
        let wanted = machineId ?? source?.machineId
        let pick = targets.first { $0.machine.id == wanted && ($0.runtime.id == sourceWs?.runtimeId || sourceWs == nil) && $0.machine.reachable }
            ?? targets.first { $0.machine.id == wanted }
            ?? targets.first { $0.machine.reachable && $0.runtime.live }
            ?? targets[0]
        var folder = "~/"
        if let ref = source, ref.machineId == pick.machine.id, let w = sourceWs {
            let cwd = ref == window.selectedWorkspace ? focusedPaneId.flatMap { paneWorkingDirectory(ref.machineId, $0) } : nil
            folder = w.folder ?? w.checkoutPath ?? cwd ?? folder
        }
        // Shown as `~/…` like the plate headers; `sentFolder` sends it absolute again.
        folder = abbreviatedFolder(folder, machineId: pick.machine.id)
        dialogs.closeSheets(.superseded)
        var form = NewWorkspaceForm(machineId: pick.machine.id, runtimeId: pick.runtime.id, folder: folder)
        form.agentPick = agentPickForCreate()
        makePathSuggestions(pick.machine.id)
        dialogs.newWorkspace = form
    }

    /// The Folder field's list of a form about to open on `machineId`; setting the form lists its folder.
    func makePathSuggestions(_ machineId: String) {
        dialogs.pathSuggestions = PathSuggestions(api: filesAPI, machineId: machineId)
    }

    /// The Agent row of New Workspace: its tiles on the form's machine (they
    /// change with the machine chosen); empty: no row (nothing to choose).
    public func newWorkspaceAgentTiles(_ f: NewWorkspaceForm) -> [AgentTile] {
        createAgentTiles(f.agentPick, machineId: f.machineId, runtimeId: f.runtimeId)
    }

    /// The Agent row of a create sheet with `pick`: its tiles on that runtime; empty (no row) unless there is
    /// a choice (`AgentChoice.decision`): without an agent tile the create opens a shell, and the only tile,
    /// an agent, starts without being chosen (`agentRequest`).
    public func createAgentTiles(_ pick: AgentPick?, machineId: String, runtimeId: String) -> [AgentTile] {
        guard pick != nil else { return [] }
        let tiles = agentTiles(machineId: machineId, runtimeId: runtimeId)
        return AgentChoice.decision(tiles) == .choose ? tiles : []
    }

    /// Why Create Workspace is disabled (always shown as a caption), or nil.
    public func newWorkspaceDisabledReason(_ f: NewWorkspaceForm) -> String? {
        let a = availability("workspace.create", machineId: f.machineId, runtimeId: f.runtimeId,
                             target: target(.machine, f.machineId, f.machineId))
        if let r = a.reason { return r }
        if a.isHidden { return L10n.t("common.offline", machineName(f.machineId)) }
        if let r = Validation.folder(f.folder, machineLabel: machineName(f.machineId)) { return r }
        if newWorkspaceMakesWorktree(f) { return Validation.branch(f.branch) }
        return nil
    }

    /// The Recent column of New Workspace: the folders of the workspaces
    /// open on that machine and runtime (main checkouts, folders, else the
    /// first pane's working directory;
    /// in sidebar order, under `~`, at most six). Read from the catalog, so
    /// Yahui keeps no folder history of its own.
    public func newWorkspaceRecentFolders(machineId: String, runtimeId: String) -> [String] {
        guard let c = catalog.catalog(machineId) else { return [] }
        var seen = Set<String>(), out: [String] = []
        for w in c.workspaces.filter({ $0.runtimeId == runtimeId && !$0.isLinkedWorktree }).sorted(by: { $0.order < $1.order }) {
            // The catalog has no workspace folder today (YahuiFFI), so a plain
            // workspace counts by its first tab's first pane's working directory.
            let firstCwd = w.tabIds.lazy.compactMap { c.tab($0) }.flatMap { $0.paneIds }
                .compactMap { c.pane($0)?.terminalId }.compactMap { c.terminal($0)?.cwd }.first
            guard let p = w.checkoutPath ?? w.folder ?? firstCwd, p.hasPrefix("/") || p.hasPrefix("~") else { continue }
            let shown = FolderCrumb.normalized(abbreviatedFolder(FolderCrumb.normalized(p), machineId: machineId))
            if seen.insert(shown).inserted { out.append(shown) }
            if out.count == 6 { break }
        }
        return out
    }

    /// The open git checkout at New Workspace's folder, as the source of
    /// `worktree.create` (its repository's main workspace), or nil. A folder's
    /// listing does not say git (Yahui scans no folder for repositories), so
    /// only checkouts open as workspaces are known to be git.
    public func newWorkspaceRepository(_ f: NewWorkspaceForm) -> WorkspaceInfo? {
        guard let c = catalog.catalog(f.machineId) else { return nil }
        return newWorkspaceCheckout(f, in: c).flatMap { worktreeSource(WorkspaceRef(machineId: f.machineId, workspaceId: $0.id)) }
    }

    /// The git workspace of the form's runtime whose checkout (or folder) is the form's folder.
    func newWorkspaceCheckout(_ f: NewWorkspaceForm, in c: CatalogSnapshot) -> WorkspaceInfo? {
        let want = sentFolder(f.folder, machineId: f.machineId)
        guard want.hasPrefix("/") else { return nil }
        return c.workspaces.first { w in
            w.runtimeId == f.runtimeId && w.isGit
                && [w.checkoutPath, w.folder].compactMap { $0 }.contains { FolderCrumb.normalized($0) == want }
        }
    }

    /// The Worktree group: hidden when the runtime cannot create worktrees;
    /// disabled with the reason while the folder is not an open git checkout.
    public func newWorkspaceWorktreeAvailability(_ f: NewWorkspaceForm) -> Availability {
        guard catalog.catalog(f.machineId)?.runtimes.first(where: { $0.id == f.runtimeId })?.supports("worktree.create") == true else {
            return .hidden
        }
        guard let source = newWorkspaceRepository(f) else {
            return .disabled(L10n.t("sheet.newWorkspace.worktreeNeedsGit", machineName(f.machineId)))
        }
        if let r = commands.blockedReason(target(.workspace, source.id, f.machineId)) { return .disabled(r) }
        return .enabled
    }

    /// Create Workspace makes a worktree: the group is on and available.
    public func newWorkspaceMakesWorktree(_ f: NewWorkspaceForm) -> Bool {
        f.newWorktree && newWorkspaceWorktreeAvailability(f).isEnabled
    }

    /// The line under the Worktree group: what Create does, or why it can't.
    public func newWorkspaceWorktreeCaption(_ f: NewWorkspaceForm) -> String? {
        let a = newWorkspaceWorktreeAvailability(f)
        if let r = a.reason { return r }
        guard a.isEnabled, f.newWorktree else { return nil }
        if let c = f.branchCaption { return c }
        guard let source = newWorkspaceRepository(f) else { return nil }
        return L10n.t("sheet.newWorkspace.worktreeCaption", f.branchName,
                      repoName(machineId: f.machineId, workspaceId: source.id), machineName(f.machineId))
    }

    /// The git state beside the breadcrumbs ("git · main"), when the folder is an open checkout.
    public func newWorkspaceGitState(_ f: NewWorkspaceForm) -> String? {
        guard let c = catalog.catalog(f.machineId), let w = newWorkspaceCheckout(f, in: c) else { return nil }
        return w.branch.map { L10n.t("sheet.newWorkspace.gitBranch", $0) } ?? L10n.t("sheet.newWorkspace.git")
    }

    public func submitNewWorkspace() async {
        guard var f = dialogs.newWorkspace, !f.submitting else { return }
        f.submitAttempted = true
        guard newWorkspaceDisabledReason(f) == nil else { dialogs.newWorkspace = f; return }
        f.submitting = true
        f.formError = nil
        dialogs.newWorkspace = f
        let label = machineName(f.machineId)
        let worktree = newWorkspaceMakesWorktree(f) ? newWorkspaceRepository(f) : nil
        let r: CommandResolution
        if let source = worktree {
            // A workspace on a new worktree: `worktree.create` from the checkout at the folder.
            var input: [String: JSONValue] = ["workspace_id": .string(source.id), "branch": .string(f.branchName)]
            if let l = f.label { input["label"] = .string(l) }
            r = await commands.perform(CommandIntent(
                machineId: f.machineId, runtimeId: source.runtimeId, kind: "worktree.create", input: .object(input),
                target: target(.workspace, source.id, f.machineId), effect: .created(.workspace, resultKey: "workspace_id"),
                verb: .create, name: f.label ?? f.branchName, machineLabel: label, showOnSuccess: true), reportFailure: false)
        } else {
            var input: [String: JSONValue] = ["folder": .string(sentFolder(f.folder, machineId: f.machineId))]
            if let l = f.label { input["label"] = .string(l) }
            r = await commands.perform(CommandIntent(
                machineId: f.machineId, runtimeId: f.runtimeId, kind: "workspace.create", input: .object(input),
                target: target(.machine, f.machineId, f.machineId), effect: .created(.workspace, resultKey: "workspace_id"),
                verb: .create, name: f.label ?? f.derivedName, machineLabel: label, showOnSuccess: true), reportFailure: false)
        }
        guard var current = dialogs.newWorkspace else { return }
        if current.apply(r, machineLabel: label, worktree: worktree != nil) == .close {
            dialogs.newWorkspace = nil
            dialogs.closed(r == .background ? .background : .succeeded)
            let runtime = worktree?.runtimeId ?? f.runtimeId
            let request = agentRequest(f.agentPick, machineId: f.machineId, runtimeId: runtime)
            selectCreated(f.machineId, r, runtimeId: runtime, launch: request)
            await launchAfterCreate(request, machineId: f.machineId, runtimeId: runtime, r)
        } else {
            dialogs.newWorkspace = current
        }
    }

    /// The machine's home folder: the one its source reports, else (an older
    /// source) a guess from the catalog (`/Users/x`, `/home/x`: the most
    /// common prefix of terminal folders and checkouts).
    public func machineHome(_ machineId: String) -> String? {
        guard let c = catalog.catalog(machineId) else { return nil }
        if var home = c.home, home.hasPrefix("/") {
            while home.count > 1 && home.hasSuffix("/") { home.removeLast() }
            return home
        }
        var counts: [String: Int] = [:]
        for p in c.terminals.compactMap(\.cwd) + c.workspaces.compactMap({ $0.checkoutPath ?? $0.folder }) {
            let parts = p.split(separator: "/")
            if parts.count >= 2, parts[0] == "Users" || parts[0] == "home" { counts["/\(parts[0])/\(parts[1])", default: 0] += 1 }
        }
        return counts.max { ($0.value, $1.key) < ($1.value, $0.key) }?.key
    }

    /// `~` and `~/…` on the target machine (the backends take absolute folders):
    /// expanded with the machine's home when it is known, else sent as typed.
    public func expandedFolder(_ folder: String, machineId: String) -> String {
        let t = folder.trimmingCharacters(in: .whitespaces)
        guard t == "~" || t.hasPrefix("~/"), let home = machineHome(machineId) else { return t }
        return home + t.dropFirst()
    }

    /// A typed folder as the backends take it: `expandedFolder`, without a trailing `/` (a folder
    /// chosen from the folder list ends with one). Empty stays empty.
    func sentFolder(_ folder: String, machineId: String) -> String {
        FolderCrumb.normalized(expandedFolder(folder, machineId: machineId))
    }

    /// An absolute folder under the machine's home as `~/…` (the inverse of `expandedFolder`).
    public func abbreviatedFolder(_ folder: String, machineId: String) -> String {
        guard let home = machineHome(machineId) else { return folder }
        if folder == home { return "~" }
        if folder.hasPrefix(home + "/") { return "~" + folder.dropFirst(home.count) }
        return folder
    }

    public func cancelNewWorkspace() {
        guard let f = dialogs.newWorkspace, !f.submitting else { return }
        dialogs.newWorkspace = nil
        dialogs.closed(.cancelled)
    }

    // MARK: - New worktree

    public func openNewWorktree(_ ws: WorkspaceRef? = nil) {
        guard let ref = ws ?? menuWorkspace, canNewWorktree(ref).isEnabled, let source = worktreeSource(ref) else { return }
        dialogs.closeSheets(.superseded)
        var form = NewWorktreeForm(machineId: ref.machineId, runtimeId: source.runtimeId, sourceWorkspaceId: source.id)
        form.agentPick = agentPickForCreate()
        makePathSuggestions(ref.machineId)
        dialogs.newWorktree = form
    }

    /// The repository's name for titles: the main checkout's folder name, else its label.
    public func repoName(machineId: String, workspaceId: String) -> String {
        guard let w = catalog.catalog(machineId)?.workspace(workspaceId) else { return L10n.t("common.untitled") }
        if let p = w.checkoutPath ?? w.folder { return Validation.derivedName(p) }
        return workspaceName(w)
    }

    public func submitNewWorktree() async {
        guard var f = dialogs.newWorktree, !f.submitting else { return }
        f.submitAttempted = true
        guard f.disabledReason == nil else { dialogs.newWorktree = f; return }
        let a = availability("worktree.create", machineId: f.machineId, runtimeId: f.runtimeId,
                             target: target(.workspace, f.sourceWorkspaceId, f.machineId))
        guard a.isEnabled else { f.formError = a.reason; dialogs.newWorktree = f; return }
        f.submitting = true
        f.formError = nil
        dialogs.newWorktree = f
        // Options › Folder goes out as the machine takes it, as New Workspace's folder does.
        var sent = f
        sent.folder = sentFolder(f.folder, machineId: f.machineId)
        let r = await commands.perform(CommandIntent(
            machineId: f.machineId, runtimeId: f.runtimeId, kind: "worktree.create", input: sent.input,
            target: target(.workspace, f.sourceWorkspaceId, f.machineId), effect: .created(.workspace, resultKey: "workspace_id"),
            verb: .create, name: f.branchName, machineLabel: machineName(f.machineId), showOnSuccess: true), reportFailure: false)
        guard var current = dialogs.newWorktree else { return }
        if current.apply(r) == .close {
            dialogs.newWorktree = nil
            dialogs.closed(r == .background ? .background : .succeeded)
            let request = agentRequest(f.agentPick, machineId: f.machineId, runtimeId: f.runtimeId)
            selectCreated(f.machineId, r, runtimeId: f.runtimeId, launch: request)
            await launchAfterCreate(request, machineId: f.machineId, runtimeId: f.runtimeId, r)
        } else {
            dialogs.newWorktree = current
        }
    }

    public func cancelNewWorktree() {
        guard let f = dialogs.newWorktree, !f.submitting else { return }
        dialogs.newWorktree = nil
        dialogs.closed(.cancelled)
    }

    /// "Open It" after `name_taken`: the open list, filtered to that branch.
    public func openExistingFromNewWorktree() {
        guard let f = dialogs.newWorktree else { return }
        dialogs.newWorktree = nil
        presentOpenWorktree(machineId: f.machineId, runtimeId: f.runtimeId, source: f.sourceWorkspaceId, filter: f.branchName)
    }

    // MARK: - Open worktree

    public func openOpenWorktree(_ ws: WorkspaceRef? = nil) {
        guard let ref = ws ?? menuWorkspace, canOpenWorktree(ref).isEnabled, let source = worktreeSource(ref) else { return }
        presentOpenWorktree(machineId: ref.machineId, runtimeId: source.runtimeId, source: source.id, filter: "")
    }

    func presentOpenWorktree(machineId: String, runtimeId: String, source: String, filter: String) {
        dialogs.closeSheets(.superseded)
        dialogs.openWorktree = OpenWorktreeList(machineId: machineId, runtimeId: runtimeId, sourceWorkspaceId: source, filter: filter)
        Task { await reloadWorktrees() }
    }

    /// The list is a read: on open and on catalog changes, never a Refresh button.
    public func reloadWorktrees() async {
        guard let l = dialogs.openWorktree else { return }
        do {
            let list = try await commands.worktrees(machineId: l.machineId, runtimeId: l.runtimeId, workspaceId: l.sourceWorkspaceId)
            guard dialogs.openWorktree?.sourceWorkspaceId == l.sourceWorkspaceId else { return }
            let mains = Set(catalog.catalog(l.machineId)?.workspaces.filter { !$0.isLinkedWorktree }.map(\.id) ?? [])
            dialogs.openWorktree?.loaded(list, mainWorkspaceIds: mains)
        } catch {
            dialogs.openWorktree?.loading = false
            dialogs.openWorktree?.loadError = L10n.t("sheet.openWorktree.loadFailed", CommandRunner.reason(code: "", message: "\(error)"))
        }
    }

    /// Return or double-click: select an open checkout's workspace (no
    /// command) or `worktree.open` it, then close.
    public func activateWorktree(_ path: String? = nil) async {
        guard var l = dialogs.openWorktree, l.opening == nil else { return }
        guard let entry = path.flatMap({ p in l.visible.first { $0.path == p } }) ?? l.highlightedEntry else { return }
        if let w = entry.workspaceId, catalog.catalog(l.machineId)?.workspace(w) != nil {
            dialogs.openWorktree = nil
            dialogs.closed(.succeeded)
            openWorkspace(WorkspaceRef(machineId: l.machineId, workspaceId: w))
            return
        }
        l.opening = entry.path
        l.error = nil
        dialogs.openWorktree = l
        let r = await commands.perform(CommandIntent(
            machineId: l.machineId, runtimeId: l.runtimeId, kind: "worktree.open",
            input: ["workspace_id": .string(l.sourceWorkspaceId), "path": .string(entry.path)],
            target: target(.workspace, l.sourceWorkspaceId, l.machineId), effect: .created(.workspace, resultKey: "workspace_id"),
            verb: .open, name: entry.branch ?? Validation.derivedName(entry.path), machineLabel: machineName(l.machineId),
            showOnSuccess: true), reportFailure: false)
        guard var current = dialogs.openWorktree else { return }
        if current.apply(r) == .close {
            dialogs.openWorktree = nil
            dialogs.closed(r == .background ? .background : .succeeded)
            selectCreated(l.machineId, r, runtimeId: l.runtimeId)
        } else {
            dialogs.openWorktree = current
        }
    }

    public func cancelOpenWorktree() {
        guard let l = dialogs.openWorktree, l.opening == nil else { return }
        dialogs.openWorktree = nil
        dialogs.closed(.cancelled)
    }

    /// The empty list's "New Worktree…".
    public func newWorktreeFromOpenList() {
        guard let l = dialogs.openWorktree else { return }
        dialogs.openWorktree = nil
        makePathSuggestions(l.machineId)
        dialogs.newWorktree = NewWorktreeForm(machineId: l.machineId, runtimeId: l.runtimeId, sourceWorkspaceId: l.sourceWorkspaceId)
    }

    // MARK: - Remove worktree

    public func openRemoveWorktree(_ ws: WorkspaceRef? = nil) {
        guard let ref = ws ?? menuWorkspace, canRemoveWorktree(ref).isEnabled, let w = workspace(ref) else { return }
        dialogs.closeSheets(.superseded)
        dialogs.removeWorktree = RemoveWorktreeAlert(machineId: ref.machineId, runtimeId: w.runtimeId, workspaceId: w.id)
        readDirty(ref)
    }

    /// The dirty state and its count, read without blocking (the alert
    /// starts clean, or escalated by `worktree_dirty` it gets the count).
    func readDirty(_ ref: WorkspaceRef) {
        guard let w = workspace(ref), availability("worktree.list", machineId: ref.machineId, runtimeId: w.runtimeId).isEnabled,
              let source = worktreeSource(ref) else { return }
        Task { [weak self] in
            guard let self, let list = try? await self.commands.worktrees(machineId: ref.machineId, runtimeId: w.runtimeId,
                                                                          workspaceId: source.id) else { return }
            let entry = list.first { $0.workspaceId == w.id } ?? list.first { $0.path == w.checkoutPath }
            guard let entry, self.dialogs.removeWorktree?.workspaceId == w.id else { return }
            self.dialogs.removeWorktree?.dirtyRead(dirty: entry.dirty, changes: entry.changes)
        }
    }

    /// Remove… on a checkout no workspace shows (`worktree.remove {path}`).
    public func openRemoveWorktree(path: String, branch: String?, dirty: Bool?, changes: Int?) {
        guard let l = dialogs.openWorktree,
              availability("worktree.remove:path", machineId: l.machineId, runtimeId: l.runtimeId).isEnabled else { return }
        dialogs.closeSheets(.superseded)
        var a = RemoveWorktreeAlert(machineId: l.machineId, runtimeId: l.runtimeId, workspaceId: l.sourceWorkspaceId,
                                    path: path, branch: branch)
        a.dirtyRead(dirty: dirty, changes: changes)
        dialogs.removeWorktree = a
    }

    /// The alert's text from the current catalog (nil: its workspace is gone).
    public func content(of a: RemoveWorktreeAlert) -> ConfirmContent? {
        if let p = a.path {
            guard catalog.catalog(a.machineId)?.workspace(a.workspaceId) != nil else { return nil }
            let name = a.branch ?? Validation.derivedName(p)
            var message = a.branch.map { L10n.t("alert.worktreeRemove.messageUnopened", Self.abbreviate(p), machineName(a.machineId), $0) }
                ?? L10n.t("alert.worktreeRemove.messageUnopenedDetached", Self.abbreviate(p), machineName(a.machineId))
            if case .dirty(let n) = a.variant {
                message += "\n" + (n.map { L10n.t("alert.worktreeRemove.dirty", L10n.count("changes", $0)) } ?? L10n.t("alert.worktreeRemove.dirtyUnknown"))
            }
            return ConfirmContent(title: L10n.t("alert.worktreeRemove.title", name), message: message,
                                  primary: a.primaryTitle, keep: nil, returnConfirms: a.returnConfirms)
        }
        guard let w = catalog.catalog(a.machineId)?.workspace(a.workspaceId) else { return nil }
        let path = (w.checkoutPath ?? w.folder).map(Self.abbreviate) ?? workspaceName(w)
        let machine = machineName(a.machineId)
        var message = w.branch.map { L10n.t("alert.worktreeRemove.message", path, machine, $0) }
            ?? L10n.t("alert.worktreeRemove.messageDetached", path, machine)
        if let c = catalog.catalog(a.machineId) {
            let agents = ClosePlanner.busyAgents(panes: c.tabs(of: w.id).flatMap(\.paneIds), in: c)
            if let s = ClosePlanner.agentSentence(agents) { message += " " + s }
        }
        switch a.variant {
        case .clean: break
        case .dirty(let n):
            message += "\n" + (n.map { L10n.t("alert.worktreeRemove.dirty", L10n.count("changes", $0)) } ?? L10n.t("alert.worktreeRemove.dirtyUnknown"))
        }
        return ConfirmContent(title: L10n.t("alert.worktreeRemove.title", w.branch ?? workspaceName(w)), message: message,
                              primary: a.primaryTitle, keep: nil, returnConfirms: a.returnConfirms)
    }

    /// `viaReturn`: the Return key, which does nothing in the dirty variant.
    public func submitRemoveWorktree(viaReturn: Bool = false) async {
        guard var a = dialogs.removeWorktree, !a.submitting else { return }
        if viaReturn && !a.returnConfirms { return }
        guard let w = catalog.catalog(a.machineId)?.workspace(a.workspaceId) else { return }
        a.submitting = true
        a.error = nil
        dialogs.removeWorktree = a
        // A path checkout has no workspace to watch disappear: done is done.
        let effect: ExpectedEffect = a.path == nil ? .gone(.workspace, a.workspaceId) : .none
        let name = a.path.map { a.branch ?? Validation.derivedName($0) } ?? w.branch ?? workspaceName(w)
        let r = await commands.perform(CommandIntent(
            machineId: a.machineId, runtimeId: a.runtimeId, kind: "worktree.remove", input: a.input,
            target: target(.workspace, a.workspaceId, a.machineId), effect: effect, verb: .remove,
            name: name, machineLabel: machineName(a.machineId)), reportFailure: false)
        guard var current = dialogs.removeWorktree else { return }
        if current.apply(r) == .close {
            dialogs.removeWorktree = nil
            dialogs.closed(r == .background ? .background : .succeeded)
        } else {
            dialogs.removeWorktree = current
            if current.variant == .dirty(changes: nil), current.path == nil {
                readDirty(WorkspaceRef(machineId: current.machineId, workspaceId: current.workspaceId))
            }
        }
    }

    public func cancelRemoveWorktree() {
        guard let a = dialogs.removeWorktree, !a.submitting else { return }
        dialogs.removeWorktree = nil
        dialogs.closed(.cancelled)
    }

    static func abbreviate(_ path: String) -> String {
        // Remote homes are unknown: abbreviate the common macOS and Linux home prefixes.
        for prefix in ["/Users/", "/home/"] where path.hasPrefix(prefix) {
            let rest = path.dropFirst(prefix.count)
            if let slash = rest.firstIndex(of: "/") { return "~" + rest[slash...] }
            return "~"
        }
        return path
    }

    // MARK: - Inline rename

    public func beginRename(_ object: InlineRename.Object, machineId: String, id: String, draft: String? = nil) {
        guard let c = catalog.catalog(machineId) else { return }
        let runtimeId: String, original: String, a: Availability
        switch object {
        case .workspace:
            guard let w = c.workspace(id) else { return }
            runtimeId = w.runtimeId; original = w.label
            a = canRenameWorkspace(WorkspaceRef(machineId: machineId, workspaceId: id))
        case .tab:
            guard let t = c.tab(id) else { return }
            runtimeId = t.runtimeId; original = t.label
            a = canRenameTab(machineId, id)
        case .pane:
            guard let p = c.pane(id) else { return }
            runtimeId = p.runtimeId; original = p.title ?? ""
            a = canRenamePane(machineId, id)
        }
        guard a.isEnabled else { return }
        dialogs.rename = InlineRename(object: object, machineId: machineId, runtimeId: runtimeId, id: id, original: original, draft: draft)
    }

    public func editRename(_ text: String) {
        guard dialogs.rename?.submitting == false, dialogs.rename?.draft != text else { return }

        dialogs.rename?.draft = text
        dialogs.rename?.takenError = nil
    }

    /// Esc: cancel and restore the label.
    public func cancelRename() {
        guard dialogs.rename?.submitting == false else { return }
        dialogs.rename = nil
    }

    /// Return or click outside.
    public func commitRename() async {
        guard var r = dialogs.rename, !r.submitting else { return }
        // `workspace.rename:auto` / `tab.rename:auto`; else the runtime flag; else empty reverts.
        let rt = catalog.runtime(machineId: r.machineId, runtimeId: r.runtimeId)
        let autoCap = r.object == .pane ? false : (rt?.supports(r.object == .workspace ? "workspace.rename:auto" : "tab.rename:auto") ?? false)
        let auto: Bool? = autoCap ? true : rt?.emptyLabelIsAutomatic
        guard case .submit(let label) = r.decision(emptyIsAutomatic: auto) else {
            dialogs.rename = nil
            return
        }
        r.submitting = true
        dialogs.rename = r
        let kind: String, input: JSONValue
        switch r.object {
        case .workspace: kind = "workspace.rename"; input = ["workspace_id": .string(r.id), "label": .string(label)]
        case .tab: kind = "tab.rename"; input = ["tab_id": .string(r.id), "label": .string(label)]
        case .pane: kind = "pane.rename"; input = ["pane_id": .string(r.id), "title": .string(label)]
        }
        let name = r.original.isEmpty ? L10n.t("common.untitled") : r.original
        let res = await commands.perform(CommandIntent(
            machineId: r.machineId, runtimeId: r.runtimeId, kind: kind, input: input, target: target(r.targetKind, r.id, r.machineId),
            effect: .label(r.targetKind, r.id, label), verb: .rename, name: name, machineLabel: machineName(r.machineId)),
            reportFailure: false)
        guard dialogs.rename?.id == r.id else { return }
        switch res {
        case .done, .background:
            dialogs.rename = nil
        case .failed(let code, let reason):
            if code == "name_taken",
               ExpectedEffect.label(r.targetKind, r.id, label).observed(in: catalog.catalog(r.machineId)) {
                // The object already carries this name (a repeated commit after
                // the first one landed; Herdr refuses a rename to the current name).
                dialogs.rename = nil
            } else if code == "name_taken" {
                dialogs.rename?.submitting = false
                dialogs.rename?.takenError = L10n.t("rename.error.taken", label)
            } else {
                dialogs.rename = nil
                let typed = r.draft, object = r.object, machine = r.machineId, id = r.id
                _ = commands.toasts.show(.error, L10n.t("toast.renameFailed", name, reason), actions: [
                    Toast.Action(.tryAgain) { [weak self] in self?.beginRename(object, machineId: machine, id: id, draft: typed) }
                ])
            }
        }
    }

    // MARK: - The catalog changed under open dialogs

    func reconcileDialogs(before: [String: CatalogSnapshot]) {
        func now(_ m: String) -> CatalogSnapshot? { catalog.catalog(m) }
        func restarted(_ m: String, _ rt: String) -> Bool {
            guard let a = before[m]?.runtime(rt)?.epoch, let b = now(m)?.runtime(rt)?.epoch else { return false }
            return a != b
        }
        func gone(_ m: String, _ check: (CatalogSnapshot) -> Bool) -> Bool {
            guard let c = now(m), !c.stale else { return false }
            return !check(c)
        }
        let restartToast = { (m: String) in _ = self.commands.toasts.show(.error, L10n.t("toast.runtimeRestarted", self.machineName(m))) }

        if let conf = dialogs.confirm {
            if restarted(conf.machineId, conf.runtimeId) {
                dialogs.confirm = nil; dialogs.closed(.runtimeRestarted); restartToast(conf.machineId)
            } else if content(of: conf) == nil, gone(conf.machineId, { _ in false }) {
                // Closed elsewhere: the alert closes itself, without a toast.
                dialogs.confirm = nil; dialogs.closed(.targetGone)
            }
        }
        if let a = dialogs.removeWorktree, !a.submitting {
            if restarted(a.machineId, a.runtimeId) {
                dialogs.removeWorktree = nil; dialogs.closed(.runtimeRestarted); restartToast(a.machineId)
            } else if gone(a.machineId, { $0.workspace(a.workspaceId) != nil }) {
                dialogs.removeWorktree = nil; dialogs.closed(.targetGone)
                let name = before[a.machineId]?.workspace(a.workspaceId).map { $0.branch ?? workspaceName($0) } ?? ""
                _ = commands.toasts.show(.info, L10n.t("toast.closedElsewhere", name))
            }
        }
        if let a = dialogs.agentPick, !a.submitting {
            if restarted(a.machineId, a.runtimeId) {
                dialogs.agentPick = nil; dialogs.closed(.runtimeRestarted); restartToast(a.machineId)
            } else if gone(a.machineId, { c in
                switch a.action {
                case .newTab(let w): return c.workspace(w) != nil
                case .split(let p, _), .startAgent(let p, _): return c.pane(p) != nil
                }
            }) {
                dialogs.agentPick = nil; dialogs.closed(.targetGone)
            }
        }
        for (m, rt, source, close) in [
            dialogs.newWorktree.map { ($0.machineId, $0.runtimeId, $0.sourceWorkspaceId, !$0.submitting) },
            dialogs.openWorktree.map { ($0.machineId, $0.runtimeId, $0.sourceWorkspaceId, $0.opening == nil) }
        ].compactMap({ $0 }) where close {
            if restarted(m, rt) {
                dialogs.newWorktree = nil; dialogs.openWorktree = nil; dialogs.closed(.runtimeRestarted); restartToast(m)
            } else if gone(m, { $0.workspace(source) != nil }) {
                dialogs.newWorktree = nil; dialogs.openWorktree = nil; dialogs.closed(.targetGone)
                let name = before[m]?.workspace(source).map { workspaceName($0) } ?? ""
                _ = commands.toasts.show(.info, L10n.t("toast.closedElsewhere", name))
            }
        }
        if dialogs.openWorktree != nil, let l = dialogs.openWorktree, before[l.machineId]?.revision != now(l.machineId)?.revision {
            Task { await reloadWorktrees() }
        }
        if let r = dialogs.rename, !r.submitting {
            let exists: Bool = {
                guard let c = now(r.machineId), !c.stale else { return true }
                switch r.object {
                case .workspace: return c.workspace(r.id) != nil
                case .tab: return c.tab(r.id) != nil
                case .pane: return c.pane(r.id) != nil
                }
            }()
            if !exists { dialogs.rename = nil }
            else if restarted(r.machineId, r.runtimeId) { dialogs.rename = nil; restartToast(r.machineId) }
        }
    }
}
