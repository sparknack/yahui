import Foundation
import Observation

// The dialogs of the management flows as values.
// Each holds target ids (labels are re-read from the catalog on every
// revision), its inputs, and the inline errors; `apply(_:)` is its reducer
// for a command's resolution and says whether the dialog stays or closes.
// AppModel's management extension submits and feeds them.

/// What a dialog does after a command resolved.
public enum DialogStep: Equatable, Sendable {
    /// Stays open: inline error shown, inputs kept and re-enabled.
    case stay
    /// Closes: success (selection follows) or handed over to the tracker.
    case close
}

/// Why the last dialog closed (diagnostics, the state dump, tests).
public enum DialogCloseReason: String, Equatable, Sendable {
    case cancelled, succeeded, background, targetGone, runtimeRestarted, superseded
}

// MARK: - New workspace

public struct NewWorkspaceForm: Equatable, Sendable, Identifiable {
    public let id = "newWorkspace"
    public var machineId: String
    public var runtimeId: String
    public var folder: String
    public var name: String = ""
    public var folderTouched = false
    public var submitAttempted = false
    public var submitting = false
    /// Server-reported errors, under their fields or above the buttons.
    public var nameError: String?
    public var folderError: String?
    public var formError: String?
    /// The Worktree group: create the workspace on a new
    /// worktree of the folder's repository (`worktree.create` from the open
    /// checkout at that folder) instead of `workspace.create`.
    public var newWorktree = false
    public var branch = ""
    public var branchTouched = false
    public var branchError: String?
    /// The Agent row (Settings › Agents asks for a choice): what starts in the
    /// new workspace's terminal. nil: no row, a shell as before.
    public var agentPick: AgentPick?

    public init(machineId: String, runtimeId: String, folder: String) {
        self.machineId = machineId; self.runtimeId = runtimeId; self.folder = folder
    }

    public var branchName: String { branch.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// The branch caption: a server error, or the live validation.
    public var branchCaption: String? {
        if let branchError { return branchError }
        return Validation.caption(Validation.branch(branch), touched: branchTouched, submitted: submitAttempted)
    }

    /// Turns the Worktree group on or off; turning it on prefills the branch
    /// from the name when the branch is still empty (as on iPhone and iPad).
    public mutating func setNewWorktree(_ on: Bool) {
        guard on != newWorktree else { return }
        newWorktree = on
        branchError = nil
        formError = nil
        if on, branch.isEmpty, let l = label, Validation.branch(l) == nil { branch = l }
    }

    public mutating func editBranch(_ text: String) {
        guard text != branch else { return }
        branch = text
        branchTouched = true
        branchError = nil
    }

    /// A Recent folder or a breadcrumb: the folder becomes that path.
    public mutating func chooseFolder(_ path: String) {
        editFolder(path)
    }

    /// The automatic name the placeholder shows.
    public var derivedName: String { Validation.derivedName(folder) }

    /// The label sent: only a non-empty name.
    public var label: String? {
        let t = name.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.isEmpty ? nil : t
    }

    /// The folder caption (silent until edited or submitted).
    public func folderCaption(machineLabel: String) -> String? {
        if let folderError { return folderError }
        return Validation.caption(Validation.folder(folder, machineLabel: machineLabel), touched: folderTouched,
                                  submitted: submitAttempted)
    }

    /// Switching machines keeps the typed folder and re-validates it.
    public mutating func switchMachine(_ machineId: String, runtimeId: String) {
        self.machineId = machineId
        self.runtimeId = runtimeId
        folderError = nil
        formError = nil
    }

    // A text field writes its text back when it ends editing (the fields are
    // disabled while submitting): only a change clears a server error.
    public mutating func editFolder(_ text: String) {
        guard text != folder else { return }
        folder = text
        folderTouched = true
        folderError = nil
    }

    public mutating func editName(_ text: String) {
        guard text != name else { return }
        name = text
        nameError = nil
    }

    /// `worktree`: the submit was `worktree.create` (its errors go under Branch).
    public mutating func apply(_ r: CommandResolution, machineLabel: String, worktree: Bool = false) -> DialogStep {
        submitting = false
        switch r {
        case .done, .background:
            return .close
        case .failed(let code, let reason):
            nameError = nil; folderError = nil; formError = nil; branchError = nil
            if worktree {
                switch code {
                case "name_taken", "branch_taken", "worktree_exists":
                    branchError = L10n.t("sheet.newWorktree.branchTaken", branchName)
                case "invalid_branch":
                    branchError = L10n.t("sheet.newWorktree.branchInvalid")
                case "name_taken.path", "path_taken", "path_exists":
                    formError = L10n.t("sheet.newWorktree.folderTaken")
                default:
                    formError = reason
                }
                return .stay
            }
            switch code {
            case "name_taken": nameError = L10n.t("sheet.newWorkspace.nameTaken", label ?? derivedName, machineLabel)
            case "folder_not_found", "no_such_folder", "permission_denied", "not_a_directory": folderError = reason
            // The only checked input of workspace.create is the folder (herdr-core cannot start a terminal there).
            case "invalid_input", "invalid": folderError = L10n.t("reason.folderMissing")
            default: formError = reason
            }
            return .stay
        }
    }
}

// MARK: - New worktree

public struct NewWorktreeForm: Equatable, Sendable, Identifiable {
    public let id = "newWorktree"
    public var machineId: String
    public var runtimeId: String
    /// The repository's main workspace (a linked worktree's parent).
    public var sourceWorkspaceId: String
    public var branch = ""
    public var base = ""
    public var folder = ""
    /// The workspace's name; empty: the backend names it.
    public var name = ""
    public var optionsExpanded = false
    public var branchTouched = false
    public var submitAttempted = false
    public var submitting = false
    public var branchError: String?
    /// `name_taken`: the error offers Open It.
    public var offersOpenExisting = false
    public var folderError: String?
    public var formError: String?
    /// The Agent row, as in New Workspace; nil: no row.
    public var agentPick: AgentPick?


    public init(machineId: String, runtimeId: String, sourceWorkspaceId: String) {
        self.machineId = machineId; self.runtimeId = runtimeId; self.sourceWorkspaceId = sourceWorkspaceId
    }

    public var branchName: String { branch.trimmingCharacters(in: .whitespacesAndNewlines) }

    /// The branch caption: the live validation, a server error, or nil.
    public var branchCaption: String? {
        if let branchError { return branchError }
        return Validation.caption(Validation.branch(branch), touched: branchTouched, submitted: submitAttempted)
    }

    /// Why Create is disabled (an empty branch says so at once).
    public var disabledReason: String? { Validation.branch(branch) }

    /// The live description under a valid branch.
    public var info: String? {
        guard Validation.branch(branch) == nil, branchError == nil else { return nil }
        let from = base.isEmpty ? L10n.t("sheet.newWorktree.captionHead") : base
        let path = folder.trimmingCharacters(in: .whitespaces)
        return path.isEmpty ? L10n.t("sheet.newWorktree.caption", from) : L10n.t("sheet.newWorktree.captionPath", from, path)
    }

    public var primaryTitle: String { L10n.t("sheet.newWorktree.create") }

    public mutating func editBranch(_ text: String) {
        guard text != branch else { return }
        branch = text
        branchTouched = true
        branchError = nil
        offersOpenExisting = false
    }

    /// The `worktree.create` input with `folder` as `path`; the submit sets `folder` as the machine
    /// takes it first (`AppModel.sentFolder`).
    public var input: JSONValue {
        var o: [String: JSONValue] = ["workspace_id": .string(sourceWorkspaceId), "branch": .string(branchName)]
        let b = base.trimmingCharacters(in: .whitespaces), f = folder.trimmingCharacters(in: .whitespaces)
        if !b.isEmpty { o["base"] = .string(b) }
        if !f.isEmpty { o["path"] = .string(f) }
        let n = name.trimmingCharacters(in: .whitespacesAndNewlines)
        if !n.isEmpty { o["label"] = .string(n) }
        return .object(o)
    }

    /// `name_taken` names its conflict (`details.conflict`): the branch
    /// (`name_taken`) or the folder (`name_taken.path`, CommandRunner).
    public mutating func apply(_ r: CommandResolution) -> DialogStep {
        submitting = false
        switch r {
        case .done, .background:
            return .close
        case .failed(let code, let reason):
            branchError = nil; folderError = nil; formError = nil; offersOpenExisting = false
            switch code {
            case "name_taken", "branch_taken", "worktree_exists":
                branchError = L10n.t("sheet.newWorktree.branchTaken", branchName)
                offersOpenExisting = true
            case "path_taken", "path_exists":
                folderError = L10n.t("sheet.newWorktree.folderTaken")
                optionsExpanded = true
            case "name_taken.path":
                folderError = L10n.t("sheet.newWorktree.folderTaken")
                optionsExpanded = true
            case "invalid_branch":
                branchError = L10n.t("sheet.newWorktree.branchInvalid")
            default:
                formError = reason
            }
            return .stay
        }
    }
}

// MARK: - Open worktree

public struct OpenWorktreeList: Equatable, Sendable, Identifiable {
    public let id = "openWorktree"
    public var machineId: String
    public var runtimeId: String
    public var sourceWorkspaceId: String
    public var entries: [WorktreeEntry] = []
    public var loading = true
    public var loadError: String?
    public var filter = ""
    /// The highlighted row (its path).
    public var highlighted: String?
    /// The row whose `worktree.open` is being submitted (its spinner).
    public var opening: String?
    public var error: String?

    public init(machineId: String, runtimeId: String, sourceWorkspaceId: String, filter: String = "") {
        self.machineId = machineId; self.runtimeId = runtimeId; self.sourceWorkspaceId = sourceWorkspaceId
        self.filter = filter
    }

    /// Usable entries matching the filter: the main checkout first, then by
    /// last commit (newest first) when known, then by branch.
    public var visible: [WorktreeEntry] {
        let q = filter.trimmingCharacters(in: .whitespaces).lowercased()
        return entries.filter(\.usable)
            .filter { q.isEmpty || ($0.branch ?? "").lowercased().contains(q) || $0.path.lowercased().contains(q) }
            .sorted { a, b in
                if (a.isMain ?? false) != (b.isMain ?? false) { return a.isMain ?? false }
                if let x = a.lastCommitAt, let y = b.lastCommitAt, x != y { return x > y }
                return (a.branch ?? a.path) < (b.branch ?? b.path)
            }
    }

    public mutating func loaded(_ list: [WorktreeEntry], mainWorkspaceIds: Set<String>) {
        loading = false
        loadError = nil
        // Without the list's `is_main`, the main checkout is the one open as a non-linked workspace.
        entries = list.map { e in
            var e = e
            if e.isMain == nil, let w = e.workspaceId, mainWorkspaceIds.contains(w) { e.isMain = true }
            return e
        }
        if highlighted == nil || !visible.contains(where: { $0.path == highlighted }) { highlighted = visible.first?.path }
    }

    public mutating func editFilter(_ text: String) {
        filter = text
        if !visible.contains(where: { $0.path == highlighted }) { highlighted = visible.first?.path }
    }

    /// ↑/↓ moves the highlight.
    public mutating func move(_ delta: Int) {
        let v = visible
        guard !v.isEmpty else { highlighted = nil; return }
        let i = v.firstIndex { $0.path == highlighted } ?? (delta > 0 ? -1 : v.count)
        highlighted = v[min(v.count - 1, max(0, i + delta))].path
    }

    public var highlightedEntry: WorktreeEntry? { visible.first { $0.path == highlighted } }

    public mutating func apply(_ r: CommandResolution) -> DialogStep {
        opening = nil
        switch r {
        case .done, .background: return .close
        case .failed(_, let reason):
            error = reason
            return .stay
        }
    }
}

// MARK: - Remove worktree

public struct RemoveWorktreeAlert: Equatable, Sendable, Identifiable {
    public enum Variant: Equatable, Sendable {
        /// Return removes.
        case clean
        /// The loss spelled out, no default button; `force: true`.
        case dirty(changes: Int?)
    }

    public let id = "removeWorktree"
    public var machineId: String
    public var runtimeId: String
    /// The workspace removed, or (with `path`) the repository's workspace the path is resolved in.
    public var workspaceId: String
    /// A checkout no workspace shows (`worktree.remove {path}`, `worktree.remove:path`).
    public var path: String?
    /// The branch of a `path` checkout (its title).
    public var branch: String?
    public var variant: Variant = .clean
    public var submitting = false
    public var error: String?
    /// After an escalation, focus moves to Cancel.
    public var focusCancel = false

    public init(machineId: String, runtimeId: String, workspaceId: String, path: String? = nil, branch: String? = nil) {
        self.machineId = machineId; self.runtimeId = runtimeId; self.workspaceId = workspaceId
        self.path = path; self.branch = branch
    }

    public var isDirty: Bool { if case .dirty = variant { return true }; return false }

    /// Return confirms only the clean variant (the dirty variant has no default).
    public var returnConfirms: Bool { !isDirty }

    public var primaryTitle: String {
        switch variant {
        case .clean: L10n.t("alert.worktreeRemove.confirm")
        case .dirty: L10n.t("alert.worktreeRemove.confirmDirty")
        }
    }

    public var input: JSONValue {
        var o: [String: JSONValue] = ["workspace_id": .string(workspaceId), "force": .bool(isDirty)]
        if let path { o["path"] = .string(path) }
        return .object(o)
    }

    /// The dirty-state read returned while the alert is open (only before a submit).
    public mutating func dirtyRead(dirty: Bool?, changes: Int?) {
        guard !submitting, dirty == true else { return }
        switch variant {
        case .clean: variant = .dirty(changes: changes)
        // Escalated by `worktree_dirty` before the read: the count arrives now.
        case .dirty(nil): if changes != nil { variant = .dirty(changes: changes) }
        case .dirty: break
        }
    }


    public mutating func apply(_ r: CommandResolution) -> DialogStep {
        submitting = false
        switch r {
        case .done, .background:
            return .close
        case .failed(let code, let reason):
            error = nil
            switch code {
            case "worktree_dirty":
                if !isDirty { variant = .dirty(changes: nil) }
                focusCancel = true
            default:

                error = reason
            }
            return .stay
        }
    }
}

// MARK: - Confirmation alerts

public struct CloseConfirmation: Equatable, Sendable, Identifiable {
    public enum Subject: Equatable, Sendable {
        case workspace(String)
        case tab(String)
        case pane(String)
        /// Close every other tab of this tab's workspace.
        case otherTabs(String)
        case endTerminal(String)
    }

    public var machineId: String
    public var runtimeId: String
    public var subject: Subject
    public var id: String {
        switch subject {
        case .workspace(let x): "ws:\(x)"
        case .tab(let x): "tab:\(x)"
        case .pane(let x): "pane:\(x)"
        case .otherTabs(let x): "others:\(x)"
        case .endTerminal(let x): "term:\(x)"
        }
    }

    public init(machineId: String, runtimeId: String, subject: Subject) {
        self.machineId = machineId; self.runtimeId = runtimeId; self.subject = subject
    }
}

/// What an alert shows, computed from the catalog on every revision.
public struct ConfirmContent: Equatable, Sendable {
    public var title: String
    public var message: String
    public var primary: String
    /// The leading "Keep Terminals Running" button (only with a `:keep` capability).
    public var keep: String?
    /// Return confirms.
    public var returnConfirms = true
}

// MARK: - Inline rename

public struct InlineRename: Equatable, Sendable {
    public enum Object: String, Equatable, Sendable { case workspace, tab, pane }

    public var object: Object
    public var machineId: String
    public var runtimeId: String
    public var id: String
    public var original: String
    public var draft: String
    public var submitting = false
    /// `name_taken`: a red ring and this tooltip; Esc reverts.
    public var takenError: String?

    public init(object: Object, machineId: String, runtimeId: String, id: String, original: String, draft: String? = nil) {
        self.object = object; self.machineId = machineId; self.runtimeId = runtimeId; self.id = id
        self.original = original; self.draft = draft ?? original
    }

    public enum Decision: Equatable, Sendable { case cancel, submit(String) }

    /// Commit rules: trimmed text that differs and is non-empty is sent;
    /// an empty pane title clears it; an empty workspace or tab name is sent
    /// only where the runtime names it automatically, otherwise it reverts.
    public func decision(emptyIsAutomatic: Bool?) -> Decision {
        let t = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        if t == original { return .cancel }
        if t.isEmpty {
            switch object {
            case .pane: return original.isEmpty ? .cancel : .submit("")
            case .workspace, .tab: return emptyIsAutomatic == true && !original.isEmpty ? .submit("") : .cancel
            }
        }
        return .submit(t)
    }

    public var targetKind: TargetKind {
        switch object {
        case .workspace: .workspace
        case .tab: .tab
        case .pane: .pane
        }
    }
}

// MARK: - Workspace Groups

/// A Workspace Group's sheet (docs/01-overview/01.08 › Mac sidebar): New Workspace Group… from a
/// workspace's menu (a name, then a group on the group home holding the workspace), Rename…, and
/// the confirmation of Delete Group…. `+` names its group in a popover of its own.
public struct GroupSheet: Equatable, Sendable, Identifiable {
    public enum Kind: Equatable, Sendable {
        /// A new group with these members, on the group home.
        case create([GroupMemberRef])
        case rename(SidebarGroupRow)
        /// Asks first; the members' workspaces are not touched.
        case delete(SidebarGroupRow)
    }

    public let id: UUID
    public var kind: Kind
    public var draft: String
    public var submitting = false

    public init(kind: Kind, draft: String = "") {
        id = UUID(); self.kind = kind; self.draft = draft
    }

    public var nameCheck: GroupName.Check { GroupName.check(draft) }
}

/// The open dialogs of a window (at most one sheet or alert, plus an inline rename).
@MainActor @Observable public final class DialogStore {
    public var newWorkspace: NewWorkspaceForm? { didSet { followFolder() } }
    public var newWorktree: NewWorktreeForm? { didSet { followFolder() } }
    /// The folder list of the open New Workspace or New Worktree (`AppModel.pathSuggestions`, made as
    /// either opens): it follows the form's folder and machine, and goes when the form closes.
    public internal(set) var pathSuggestions: PathSuggestions?
    /// The agent choice of New Tab, Split and Start Agent….
    public var agentPick: AgentPickForm?
    public var openWorktree: OpenWorktreeList?
    public var removeWorktree: RemoveWorktreeAlert?
    public var confirm: CloseConfirmation?
    public var groupSheet: GroupSheet?
    public var rename: InlineRename?
    /// The inline rename field holds the keyboard focus (the walkthrough waits on it).
    public var renameFocused = false

    public private(set) var lastClosed: DialogCloseReason?
    /// Bumped when a dialog closes: focus returns to the invoking control.
    public private(set) var closeCount = 0

    public init() {}

    /// The open sheet or alert, by name (the state dump, tests).
    public var presented: String? {
        if newWorkspace != nil { return "newWorkspace" }
        if newWorktree != nil { return "newWorktree" }
        if agentPick != nil { return "agentPick" }
        if openWorktree != nil { return "openWorktree" }
        if removeWorktree != nil { return "removeWorktree" }
        if confirm != nil { return "confirm" }
        if groupSheet != nil { return "groupSheet" }
        return nil
    }

    /// Closes every sheet and alert (one at a time is shown).
    public func closeSheets(_ reason: DialogCloseReason) {
        let had = presented != nil
        newWorkspace = nil; newWorktree = nil; agentPick = nil; openWorktree = nil; removeWorktree = nil; confirm = nil; groupSheet = nil
        if had { closed(reason) }
    }

    public func closed(_ reason: DialogCloseReason) {
        lastClosed = reason
        closeCount += 1
    }

    /// Every change of a form (an edit, a crumb, a Recent folder, a machine switch) reaches its folder list.
    private func followFolder() {
        if let f = newWorkspace {
            pathSuggestions?.update(text: f.folder, machineId: f.machineId)
        } else if let f = newWorktree {
            pathSuggestions?.update(text: f.folder, machineId: f.machineId)
        } else if pathSuggestions != nil {
            pathSuggestions = nil
        }
    }
}
