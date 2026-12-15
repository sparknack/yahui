#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import DesignSystem
import PaneLayout
import SwiftUI

// The management dialogs on the Mac: one
// compact sheet chrome, alert-styled sheets for L1 confirmations and for
// Remove Worktree (which escalates in place). Every dialog
// closes itself on success and never shows ids, kinds or codes.
// Confirmation levels: L1 running work stops, L2 files are deleted, L3
// unsaved work is lost. iPhone and iPad present the same models drawn for
// touch (`TouchDialogs`).

extension View {
    /// Attaches the window's sheets and alerts.
    func managementDialogs(_ model: AppModel) -> some View {
        #if os(iOS)
        modifier(TouchDialogs(model: model, paneDialogs: true))
        #else
        modifier(ManagementDialogs(model: model))
        #endif
    }
}

private struct ManagementDialogs: ViewModifier {
    let model: AppModel

    func body(content: Content) -> some View {
        let d = model.dialogs
        content
            .sheet(item: Binding(get: { d.newWorkspace }, set: { if $0 == nil { model.cancelNewWorkspace() } })) { _ in
                NewWorkspaceSheet(model: model).yahuiThemeRoot()
            }
            .sheet(item: Binding(get: { d.agentPick }, set: { if $0 == nil { model.cancelAgentPick() } })) { _ in
                AgentPickSheet(model: model).yahuiThemeRoot()
            }
            .sheet(item: Binding(get: { d.confirm }, set: { if $0 == nil { model.cancelAlert() } })) { _ in
                ConfirmSheet(model: model).yahuiThemeRoot()
            }
            .sheet(item: Binding(get: { d.newWorktree }, set: { if $0 == nil { model.cancelNewWorktree() } })) { _ in
                NewWorktreeSheet(model: model).yahuiThemeRoot()
            }
            .sheet(item: Binding(get: { d.openWorktree }, set: { if $0 == nil { model.cancelOpenWorktree() } })) { _ in
                OpenWorktreeSheet(model: model).yahuiThemeRoot()
            }
            .sheet(item: Binding(get: { d.removeWorktree }, set: { if $0 == nil { model.cancelRemoveWorktree() } })) { _ in
                RemoveWorktreeSheet(model: model).yahuiThemeRoot()
            }
            .sheet(item: Binding(get: { d.groupSheet }, set: { if $0 == nil { model.cancelGroupSheet() } })) { _ in
                GroupSheetView(model: model).yahuiThemeRoot()
            }
    }
}

// MARK: - Shared chrome

extension View {
    /// A sheet's width: fixed on the Mac; on iPhone and iPad at most that, narrower when the sheet is.
    func sheetWidth(_ width: CGFloat) -> some View {
        #if os(iOS)
        frame(maxWidth: width)
        #else
        frame(width: width)
        #endif
    }
}

/// The compact sheet: a title, one column of fields with labels above,
/// an inline error line above the buttons, and Cancel · Primary trailing.
/// While submitting the primary shows a spinner at its own width and every
/// control is disabled; Esc is ignored then.
struct CompactSheet<Fields: View>: View {
    let title: String
    let primary: String
    let submitting: Bool
    /// Why the primary is disabled (always visible), or nil.
    let disabledReason: String?
    /// A server error that belongs to no field.
    let formError: String?
    var destructive = false
    var returnConfirms = true
    /// The disabled reason is already shown under its field.
    var reasonShownAtField = false
    var width: CGFloat = DesignTokens.Layout.macSheetWidth
    /// A list over a field holds the keys (the folder list): Esc closes it (`closeList`) and Cancel
    /// has no Esc.
    var keysTaken = false
    var closeList: () -> Void = {}
    let cancel: () -> Void
    let submit: () -> Void
    @ViewBuilder let fields: () -> Fields
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        VStack(alignment: .leading, spacing: Layout.macSheetSpacing) {
            Text(title).font(.yahui(.macSheetTitle)).foregroundStyle(theme.color(.nativeText))
            fields().disabled(submitting)
            if let line = formError ?? (reasonShownAtField ? nil : disabledReason) {
                Text(line)
                    .font(.yahui(.macCaption))
                    .foregroundStyle(theme.color(formError != nil ? .danger : .nativeSecondary))
                    .fixedSize(horizontal: false, vertical: true)
                    .debugFrame("sheet-error")
            }
            HStack {
                Spacer()
                Button(L10n.t("common.cancel"), role: .cancel, action: cancel)
                    .keyboardShortcut(keysTaken ? nil : .cancelAction)
                    .disabled(submitting)
                    .debugFrame("sheet-cancel")
                PrimaryButton(title: primary, submitting: submitting, destructive: destructive, returnConfirms: returnConfirms,
                              enabled: disabledReason == nil, action: submit)
                    .debugFrame("sheet-primary")
            }
        }
        .padding(Layout.macSheetPadding)
        .sheetWidth(width)
        .interactiveDismissDisabled(submitting)
        .onEscape { if keysTaken { closeList() } else if !submitting { cancel() } }
        .debugFrame("sheet")
    }
}

/// The primary: a spinner in place of its title while submitting, keeping its width.
struct PrimaryButton: View {
    let title: String
    let submitting: Bool
    var destructive = false
    var returnConfirms = true
    var enabled = true
    let action: () -> Void

    var body: some View {
        let button = Button(role: destructive ? .destructive : nil, action: action) {
            ZStack {
                Text(title).opacity(submitting ? 0 : 1)
                if submitting { ProgressView().controlSize(.small) }
            }
        }
        .disabled(!enabled || submitting)
        // Destructive primaries are red whether or not Return confirms them.
        let styled = button.modifier(DestructiveStyle(on: destructive))
        if returnConfirms {
            styled.keyboardShortcut(.defaultAction)
        } else {
            styled
        }
    }
}

/// A prominent red button for L1–L3 primaries in the app's own sheets.
private struct DestructiveStyle: ViewModifier {
    let on: Bool
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        if on {
            content.buttonStyle(.borderedProminent).tint(theme.color(.danger))
        } else {
            content
        }
    }
}

/// A labelled field with its caption (shown once edited or submitted).
struct LabeledField<Field: View>: View {
    let label: String
    let caption: String?
    var captionIsError = true
    @ViewBuilder let field: () -> Field
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(label).font(.yahui(.macFieldLabel)).foregroundStyle(theme.color(.nativeSecondary))
            field()
            if let caption {
                Text(caption).font(.yahui(.macCaption))
                    .foregroundStyle(theme.color(captionIsError ? .danger : .nativeSecondary))
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }
}

// MARK: - New workspace

/// New Workspace (design 1795615900, new-workspace › Mac): the same model as
/// iPad and iPhone. A Location box (machines with their status, the Recent
/// folders on the chosen machine | the folder's breadcrumbs and git state over
/// the Folder and Name fields), then the Worktree group. The folder is typed,
/// filled by crumbs and Recent, or picked level by level from the folder list
/// under the field (`PathSuggestionsList`); the Agent tiles (when Settings
/// › Agents asks for a choice) start an agent in the new workspace's terminal;
/// a worktree is made from a git checkout open as a workspace on that machine
/// (`worktree.create`).
struct NewWorkspaceSheet: View {
    let model: AppModel
    @FocusState private var folderFocused: Bool
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        if let f = model.dialogs.newWorkspace {
            let machine = model.machineName(f.machineId)
            let reason = model.newWorkspaceDisabledReason(f)
            let wt = model.newWorkspaceWorktreeAvailability(f)
            let shownAtField = reason == f.folderCaption(machineLabel: machine)
                || (model.newWorkspaceMakesWorktree(f) && reason == f.branchCaption)
            let folders = model.pathSuggestions
            CompactSheet(title: L10n.t("sheet.newWorkspace.title"), primary: L10n.t("sheet.newWorkspace.create"),
                         submitting: f.submitting, disabledReason: reason, formError: f.formError,
                         returnConfirms: !PathSuggestionsList.takesReturn(folders),
                         reasonShownAtField: shownAtField, width: Layout.macNewWorkspaceWidth,
                         keysTaken: PathSuggestionsList.shown(folders), closeList: { model.pathSuggestions?.open = false },
                         cancel: { model.cancelNewWorkspace() },
                         submit: { model.pathSuggestions?.open = false; Task { await model.submitNewWorkspace() } }) {
                VStack(alignment: .leading, spacing: Layout.macFieldLabelSpacing) {
                    Text(L10n.t("sheet.newWorkspace.location")).font(.yahui(.macFieldLabel)).foregroundStyle(theme.color(.nativeSecondary))
                    location(f, machine: machine)
                }
                if !wt.isHidden {
                    worktree(f, availability: wt)
                }
                let tiles = model.newWorkspaceAgentTiles(f)
                if !tiles.isEmpty, let pick = f.agentPick {
                    let last = model.lastUsedTile(f.machineId)
                    let selected = pick.selected(in: tiles, lastUsed: last)
                    AgentTilesRow(tiles: tiles, selected: selected,
                                  yoloOn: selected.map { pick.yoloOn($0, settings: model.launches.settings) } ?? false,
                                  select: { model.dialogs.newWorkspace?.agentPick?.picked = $0 },
                                  toggleYolo: { model.dialogs.newWorkspace?.agentPick?.toggleYolo(in: tiles, lastUsed: last, settings: model.launches.settings) })
                        .debugFrame("new-workspace-agents")
                }
            }
            .pathSuggestionsList(folders, focused: folderFocused, refocus: { folderFocused = true },
                                 write: { model.dialogs.newWorkspace?.chooseFolder($0) })
            .onAppear { folderFocused = true }
        }
    }

    // MARK: Location

    private func location(_ f: NewWorkspaceForm, machine: String) -> some View {
        let box = RoundedRectangle(cornerRadius: DesignTokens.Radius.locationBox)
        return HStack(spacing: 0) {
            ScrollView {
                VStack(alignment: .leading, spacing: 0) {
                    columnHeader(L10n.t("sheet.newWorkspace.machine"))
                    machineRows(f)
                    let recent = model.newWorkspaceRecentFolders(machineId: f.machineId, runtimeId: f.runtimeId)
                    if !recent.isEmpty {
                        columnHeader(L10n.t("sheet.newWorkspace.recent")).padding(.top, 8)
                        ForEach(recent, id: \.self) { path in
                            ListRowButton(systemImage: "folder", title: path,
                                          selected: FolderCrumb.normalized(f.folder) == path, id: "recent:\(path)") {
                                model.dialogs.newWorkspace?.chooseFolder(path)
                            }
                        }
                    }
                }
                .padding(.vertical, 8)
            }
            .frame(width: Layout.macNewWorkspaceMachineColumn)
            Rectangle().fill(theme.color(.nativeSeparator)).frame(width: Layout.macSeparator)
            VStack(alignment: .leading, spacing: 0) {
                crumbs(f)
                Rectangle().fill(theme.color(.nativeSeparator)).frame(height: Layout.macSeparator)
                VStack(alignment: .leading, spacing: Layout.macSheetFieldSpacing) {
                    LabeledField(label: L10n.t("sheet.newWorkspace.folder"), caption: f.folderCaption(machineLabel: machine)) {
                        // The user's edit opens the folder list; crumbs, Recent and a machine switch do not.
                        TextField(L10n.t("sheet.newWorkspace.folderPlaceholder", machine),
                                  text: Binding(get: { model.dialogs.newWorkspace?.folder ?? "" },
                                                set: { t in
                                                    let edited = t != model.dialogs.newWorkspace?.folder
                                                    model.dialogs.newWorkspace?.editFolder(t)
                                                    if edited { model.pathSuggestions?.open = true }
                                                }))
                            .textFieldStyle(.roundedBorder)
                            .focused($folderFocused)
                            .pathField(model.pathSuggestions) { model.dialogs.newWorkspace?.chooseFolder($0) }
                            .debugFrame("field-folder")
                    }
                    // Name stays (optional, sent only when typed).
                    LabeledField(label: L10n.t("sheet.newWorkspace.name"), caption: f.nameError) {
                        TextField(L10n.t("sheet.newWorkspace.namePlaceholder", f.derivedName),
                                  text: Binding(get: { model.dialogs.newWorkspace?.name ?? "" },
                                                set: { model.dialogs.newWorkspace?.editName($0) }))
                            .textFieldStyle(.roundedBorder)
                            .debugFrame("field-name")
                    }
                }
                .padding(16)
                Spacer(minLength: 0)
            }
            .frame(maxWidth: .infinity)
        }
        .frame(height: Layout.macNewWorkspaceLocationHeight)
        .background(box.fill(theme.color(.nativeCanvas)))
        .clipShape(box)
        .overlay(box.strokeBorder(theme.color(.nativeSeparator), lineWidth: Layout.macSeparator))
        .debugFrame("new-workspace-location")
    }

    private func columnHeader(_ text: String) -> some View {
        Text(text).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
            .padding(.horizontal, 16).padding(.vertical, 6)
    }

    /// One row per machine (and runtime, when a machine runs several) that takes `workspace.create`.
    @ViewBuilder private func machineRows(_ f: NewWorkspaceForm) -> some View {
        let targets = model.newWorkspaceTargets
        let perMachine = Dictionary(grouping: targets, by: { $0.machine.id }).mapValues(\.count)
        ForEach(Array(targets.enumerated()), id: \.offset) { _, t in
            let name = model.machineName(t.machine.id)
            ListRowButton(systemImage: "desktopcomputer", title: name,
                          subtitle: (perMachine[t.machine.id] ?? 0) > 1 ? t.runtime.displayName : nil,
                          selected: t.machine.id == f.machineId && t.runtime.id == f.runtimeId,
                          dot: t.machine.reachable ? .success : .nativeTertiary,
                          help: t.machine.reachable ? nil : L10n.t("sheet.newWorkspace.machineOffline", name),
                          id: "machine:\(t.machine.id)/\(t.runtime.id)") {
                model.dialogs.newWorkspace?.switchMachine(t.machine.id, runtimeId: t.runtime.id)
            }
        }
    }

    /// The folder's breadcrumbs (a chip per step; the current one filled in
    /// `link`; a click goes up to it) and the git state of an open checkout.
    private func crumbs(_ f: NewWorkspaceForm) -> some View {
        let crumbs = FolderCrumb.crumbs(f.folder)
        return HStack(spacing: 4) {
            // Leading-aligned chips; a long path compresses its chips' labels (no scrolling).
            ForEach(Array(crumbs.enumerated()), id: \.element.id) { i, c in
                if i > 0 {
                    Text("›").font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                }
                let current = i == crumbs.count - 1
                Button { model.dialogs.newWorkspace?.chooseFolder(c.path) } label: {
                    Text(c.label)
                        .font(.yahui(.macInspectorCrumb))
                        .lineLimit(1)
                        .truncationMode(.middle)
                        .padding(.horizontal, 10).padding(.vertical, 4)
                        .foregroundStyle(theme.color(current ? .nativeCanvas : .nativeText))
                        .background(Capsule().fill(theme.color(current ? .link : .nativeCanvas)))
                }
                .buttonStyle(.plain)
                .layoutPriority(current ? 1 : 0)
                .debugFrame("crumb:\(c.path)")
            }
            Spacer(minLength: 8)
            if let git = model.newWorkspaceGitState(f) {
                Text(git).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1)
                    .fixedSize()
                    .debugFrame("new-workspace-git")
            }
        }
        .frame(height: 30)
        .padding(.horizontal, 16).padding(.vertical, 7)
        .background(theme.color(.nativeHoverFill))
    }

    // MARK: Worktree

    private func worktree(_ f: NewWorkspaceForm, availability a: Availability) -> some View {
        let on = f.newWorktree && a.isEnabled
        let caption = model.newWorkspaceWorktreeCaption(f)
        return VStack(alignment: .leading, spacing: Layout.macFieldLabelSpacing) {
            Text(L10n.t("sheet.newWorkspace.worktree")).font(.yahui(.macFieldLabel)).foregroundStyle(theme.color(.nativeSecondary))
            HStack(spacing: 8) {
                // The switch first, as the design's `.mac-toggle` row; its own frame for the walkthrough.
                Toggle(L10n.t("sheet.newWorkspace.newWorktree"),
                       isOn: Binding(get: { on }, set: { model.dialogs.newWorkspace?.setNewWorktree($0) }))
                    .toggleStyle(.switch)
                    .controlSize(.small)
                    .labelsHidden()
                    .disabled(!a.isEnabled)
                    .debugFrame("toggle-worktree")
                Text(L10n.t("sheet.newWorkspace.newWorktree")).font(.yahui(.macBody))
                    .foregroundStyle(theme.color(a.isEnabled ? .nativeText : .nativeSecondary))
                    .onTapGesture { if a.isEnabled { model.dialogs.newWorkspace?.setNewWorktree(!on) } }
            }
            if on {
                TextField(L10n.t("sheet.newWorkspace.branchPlaceholder"),
                          text: Binding(get: { model.dialogs.newWorkspace?.branch ?? "" },
                                        set: { model.dialogs.newWorkspace?.editBranch($0) }))
                    .font(.yahui(.macInspectorBranch))
                    .textFieldStyle(.roundedBorder)
                    .debugFrame("field-worktree-branch")
            }
            if let caption {
                let isError = on && (f.branchError != nil || f.branchCaption != nil)
                Text(caption).font(.yahui(.macCaption))
                    .foregroundStyle(theme.color(isError ? .danger : .nativeSecondary))
                    .fixedSize(horizontal: false, vertical: true)
                    .debugFrame("worktree-caption")
            }
        }
        .frame(width: Layout.macNewWorkspaceWorktreeColumn, alignment: .leading)
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

/// A row of a list inside a sheet (`.mac-row`): a symbol in `link`, the
/// title, an optional status dot; the selected row has the neutral fill.
private struct ListRowButton: View {
    let systemImage: String
    let title: String
    /// A second line (the runtime when a machine runs several).
    var subtitle: String?
    let selected: Bool
    var dot: ColorToken?
    var help: String?
    let id: String
    let action: () -> Void
    @State private var hovered = false
    @Environment(\.theme) private var theme

    var body: some View {
        Button(action: action) {
            HStack(spacing: 7) {
                Image(systemName: systemImage).foregroundStyle(theme.color(.link)).frame(width: 16)
                VStack(alignment: .leading, spacing: 0) {
                    Text(title).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeText))
                        .lineLimit(1).truncationMode(.middle)
                    if let subtitle {
                        Text(subtitle).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1)
                    }
                }
                Spacer(minLength: 4)
                if let dot {
                    Circle().fill(theme.color(dot))
                        .frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
                }
            }
            .padding(.horizontal, 8)
            .padding(.vertical, subtitle == nil ? 0 : 3)
            .frame(minHeight: 28)
            .background {
                if selected || hovered {
                    RoundedRectangle(cornerRadius: DesignTokens.Radius.row)
                        .fill(theme.color(selected ? .nativeRowSelectedFill : .nativeHoverFill))
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .onHover { hovered = $0 }
        .padding(.horizontal, 8)
        .help(help ?? title)
        .accessibilityAddTraits(selected ? .isSelected : [])
        .debugFrame(id)
    }
}

// MARK: - New worktree

struct NewWorktreeSheet: View {
    let model: AppModel
    @FocusState private var branchFocused: Bool
    @FocusState private var folderFocused: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        if let f = model.dialogs.newWorktree {
            let folders = model.pathSuggestions
            CompactSheet(title: L10n.t("sheet.newWorktree.title", model.repoName(machineId: f.machineId, workspaceId: f.sourceWorkspaceId)),
                         primary: f.primaryTitle, submitting: f.submitting, disabledReason: f.disabledReason,
                         formError: f.formError, returnConfirms: !PathSuggestionsList.takesReturn(folders),
                         reasonShownAtField: f.branchCaption == f.disabledReason,
                         keysTaken: PathSuggestionsList.shown(folders), closeList: { model.pathSuggestions?.open = false },
                         cancel: { model.cancelNewWorktree() },
                         submit: { model.pathSuggestions?.open = false; Task { await model.submitNewWorktree() } }) {
                VStack(alignment: .leading, spacing: 4) {
                    Text(L10n.t("sheet.newWorktree.branch")).font(.yahui(.macFieldLabel)).foregroundStyle(theme.color(.nativeSecondary))
                    TextField(L10n.t("sheet.newWorktree.branchPlaceholder"),
                              text: Binding(get: { model.dialogs.newWorktree?.branch ?? "" },
                                            set: { model.dialogs.newWorktree?.editBranch($0) }))
                        .textFieldStyle(.roundedBorder)
                        .focused($branchFocused)
                        .debugFrame("field-branch")
                    if let caption = f.branchCaption {
                        HStack(spacing: 6) {
                            Text(caption).font(.yahui(.macCaption)).foregroundStyle(theme.color(.danger))
                            if f.offersOpenExisting {
                                Button(L10n.t("sheet.newWorktree.openIt")) { model.openExistingFromNewWorktree() }
                                    .linkButtonStyle().controlSize(.small)
                                    .debugFrame("open-it")
                            }
                        }
                    } else if let info = f.info {
                        Text(info).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    }
                }
                DisclosureGroup(L10n.t("sheet.newWorktree.options"),
                                isExpanded: Binding(get: { model.dialogs.newWorktree?.optionsExpanded ?? false },
                                                    set: {
                                                        model.dialogs.newWorktree?.optionsExpanded = $0
                                                        if !$0 { model.pathSuggestions?.open = false }
                                                    })) {
                    VStack(alignment: .leading, spacing: 10) {
                        // The base is free text until branch reads exist; the folder has the folder list.
                        LabeledField(label: L10n.t("sheet.newWorktree.from"), caption: nil) {
                            TextField(L10n.t("sheet.newWorktree.fromPlaceholder"),
                                      text: Binding(get: { model.dialogs.newWorktree?.base ?? "" },
                                                    set: { model.dialogs.newWorktree?.base = $0 }))
                                .textFieldStyle(.roundedBorder)
                        }
                        LabeledField(label: L10n.t("sheet.newWorktree.folder"), caption: f.folderError) {
                            TextField(L10n.t("sheet.newWorktree.folderPlaceholder"),
                                      text: Binding(get: { model.dialogs.newWorktree?.folder ?? "" },
                                                    set: { t in
                                                        let edited = t != model.dialogs.newWorktree?.folder
                                                        model.dialogs.newWorktree?.folder = t; model.dialogs.newWorktree?.folderError = nil
                                                        if edited { model.pathSuggestions?.open = true }
                                                    }))
                                .textFieldStyle(.roundedBorder)
                                .focused($folderFocused)
                                .pathField(folders) { model.dialogs.newWorktree?.folder = $0; model.dialogs.newWorktree?.folderError = nil }
                                .debugFrame("field-worktree-folder")
                        }
                    }
                    .padding(.top, 6)
                }
                .debugFrame("worktree-options")
                let tiles = model.createAgentTiles(f.agentPick, machineId: f.machineId, runtimeId: f.runtimeId)
                if !tiles.isEmpty, let pick = f.agentPick {
                    let last = model.lastUsedTile(f.machineId)
                    let selected = pick.selected(in: tiles, lastUsed: last)
                    AgentTilesRow(tiles: tiles, selected: selected,
                                  yoloOn: selected.map { pick.yoloOn($0, settings: model.launches.settings) } ?? false,
                                  select: { model.dialogs.newWorktree?.agentPick?.picked = $0 },
                                  toggleYolo: { model.dialogs.newWorktree?.agentPick?.toggleYolo(in: tiles, lastUsed: last, settings: model.launches.settings) })
                        .debugFrame("new-worktree-agents")
                }
            }
            .pathSuggestionsList(folders, focused: folderFocused, refocus: { folderFocused = true },
                                 write: { model.dialogs.newWorktree?.folder = $0; model.dialogs.newWorktree?.folderError = nil })
            .onAppear {
                branchFocused = true
                DispatchQueue.main.async { Platform.selectAllInFocusedField() }
            }
        }
    }
}

// MARK: - Open worktree

struct OpenWorktreeSheet: View {
    let model: AppModel
    @FocusState private var filterFocused: Bool
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        if let l = model.dialogs.openWorktree {
            VStack(alignment: .leading, spacing: Layout.macSheetSpacing) {
                Text(L10n.t("sheet.openWorktree.title", model.repoName(machineId: l.machineId, workspaceId: l.sourceWorkspaceId)))
                    .font(.yahui(.macSheetTitle))
                TextField(L10n.t("sheet.openWorktree.filter"),
                          text: Binding(get: { model.dialogs.openWorktree?.filter ?? "" }, set: { model.dialogs.openWorktree?.editFilter($0) }))
                    .textFieldStyle(.roundedBorder)
                    .focused($filterFocused)
                    .onKeyPress(.upArrow) { model.dialogs.openWorktree?.move(-1); return .handled }
                    .onKeyPress(.downArrow) { model.dialogs.openWorktree?.move(1); return .handled }
                    .onSubmit { Task { await model.activateWorktree() } }
                    .disabled(l.opening != nil)
                    .debugFrame("field-filter")
                list(l)
                    .frame(height: 260)
                if let e = l.error ?? l.loadError {
                    Text(e).font(.yahui(.macCaption)).foregroundStyle(theme.color(.danger)).debugFrame("sheet-error")
                }
                HStack {
                    Text(L10n.t("sheet.openWorktree.hint")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    Spacer()
                    Button(L10n.t("common.cancel"), role: .cancel) { model.cancelOpenWorktree() }
                        .keyboardShortcut(.cancelAction)
                        .disabled(l.opening != nil)
                        .debugFrame("sheet-cancel")
                }
            }
            .padding(Layout.macSheetPadding)
            .sheetWidth(Layout.macSheetWidth + 80)
            .interactiveDismissDisabled(l.opening != nil)
            .onAppear { filterFocused = true }
            .debugFrame("sheet")
        }
    }

    @ViewBuilder private func list(_ l: OpenWorktreeList) -> some View {
        if l.loading {
            ProgressView(L10n.t("sheet.openWorktree.loading")).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else if l.visible.isEmpty {
            VStack(spacing: 10) {
                Text(l.filter.isEmpty ? L10n.t("sheet.openWorktree.empty") : L10n.t("sheet.openWorktree.noMatch", l.filter))
                    .foregroundStyle(theme.color(.nativeSecondary))
                if l.filter.isEmpty, model.availability("worktree.create", machineId: l.machineId, runtimeId: l.runtimeId).isEnabled {
                    Button(L10n.t("sheet.openWorktree.newWorktree")) { model.newWorktreeFromOpenList() }
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            // Plain rows, not a `List` (SwiftUI's list broke on macOS 27.2): each row draws its own highlight.
            ScrollViewReader { proxy in
                ScrollView {
                    LazyVStack(alignment: .leading, spacing: 2) {
                        ForEach(l.visible, id: \.path) { e in
                            WorktreeRow(model: model, list: l, entry: e)
                        }
                    }
                    .padding(6)
                }
                .background(RoundedRectangle(cornerRadius: 8, style: .continuous).strokeBorder(theme.color(.nativeSeparator)))
                .onChange(of: l.highlighted) { _, h in if let h { proxy.scrollTo(h) } }
            }
        }
    }
}

private struct WorktreeRow: View {
    let model: AppModel
    let list: OpenWorktreeList
    let entry: WorktreeEntry
    @Environment(\.theme) private var theme

    var body: some View {
        let highlighted = list.highlighted == entry.path
        let openWs = entry.workspaceId.flatMap { model.catalog.catalog(list.machineId)?.workspace($0) }
        HStack(spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(entry.branch ?? L10n.t("sheet.openWorktree.detached")).font(.yahui(.macBody)).bold()
                Text((entry.path as NSString).abbreviatingWithTildeInPath).font(.yahui(.macCaption))
                    .foregroundStyle(theme.color(.nativeSecondary)).lineLimit(1).truncationMode(.middle)
            }
            Spacer()
            if list.opening == entry.path {
                ProgressView().controlSize(.small)
            } else if entry.isMain == true {
                // States, not actions: secondary text (Return selects an open checkout's workspace).
                Text(L10n.t("sheet.openWorktree.tagMain")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
            } else if openWs != nil {
                Text(L10n.t("sheet.openWorktree.tagOpen")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
            }

        }
        .padding(.vertical, 3)
        .padding(.horizontal, 6)
        .background(RoundedRectangle(cornerRadius: 6).fill(highlighted ? theme.color(.nativeDirectorySuggestionSelectedFill) : .clear))
        .contentShape(Rectangle())
        .onTapGesture(count: 2) { Task { await model.activateWorktree(entry.path) } }
        .onTapGesture { model.dialogs.openWorktree?.highlighted = entry.path }
        .contextMenu {
            // A linked worktree's workspace, or a checkout no workspace shows (`worktree.remove {path}`).
            if let r = model.worktreeRemoval(entry, in: list) {
                ActionItem(L10n.t("sheet.openWorktree.remove"), r.1, symbol: ShortcutCommand.removeWorktree.symbol, role: .destructive) {
                    model.removeWorktree(entry, in: list)
                }
            }
        }
        .debugFrame("worktree-row:\(entry.path)")
    }
}

// MARK: - Remove worktree (alert-styled, escalates in place)

struct RemoveWorktreeSheet: View {
    let model: AppModel
    @FocusState private var focus: Field?
    @Environment(\.theme) private var theme

    enum Field { case cancel, primary }

    var body: some View {
        if let a = model.dialogs.removeWorktree, let c = model.content(of: a) {
            let lines = c.message.split(separator: "\n", omittingEmptySubsequences: false).map(String.init)
            VStack(alignment: .leading, spacing: 12) {
                Image(systemName: a.isDirty ? "exclamationmark.triangle.fill" : "trash")
                    .font(.system(size: 30))
                    .foregroundStyle(theme.color(a.isDirty ? .danger : .nativeSecondary))
                Text(c.title).font(.yahui(.macHeadline)).fixedSize(horizontal: false, vertical: true).debugFrame("alert-title")
                Text(lines.first ?? "").font(.yahui(.macBody)).fixedSize(horizontal: false, vertical: true)
                ForEach(Array(lines.dropFirst().enumerated()), id: \.offset) { _, line in
                    Text(line).font(.yahui(.macBody)).bold()
                        .foregroundStyle(theme.color(.danger))
                        .fixedSize(horizontal: false, vertical: true)
                        .debugFrame("alert-dirty")
                }
                if let e = a.error {
                    Text(e).font(.yahui(.macCaption)).foregroundStyle(theme.color(.danger)).debugFrame("sheet-error")
                }
                HStack {
                    Spacer()
                    Button(L10n.t("common.cancel"), role: .cancel) { model.cancelRemoveWorktree() }
                        .keyboardShortcut(.cancelAction)
                        .disabled(a.submitting)
                        .focused($focus, equals: .cancel)
                        .debugFrame("sheet-cancel")
                    PrimaryButton(title: c.primary, submitting: a.submitting, destructive: true, returnConfirms: c.returnConfirms) {
                        Task { await model.submitRemoveWorktree() }
                    }
                    .focused($focus, equals: .primary)
                    .debugFrame("sheet-primary")
                }
            }
            .padding(20)
            .frame(minWidth: 260, idealWidth: 380, maxWidth: 420)
            .interactiveDismissDisabled(a.submitting)
            .onChange(of: a.focusCancel) { _, f in if f { focus = .cancel } }
            .debugFrame("sheet")
        }
    }
}

// MARK: - L1 confirmations

/// An alert-styled sheet (like Remove Worktree) for L1 confirmations, in
/// place of the system `.alert`: on macOS 26 a SwiftUI alert draws its
/// destructive primary as the blue default and gives the three-button
/// herdr-core variant no Return default. Here the primary is
/// red and Return confirms it; Esc cancels; the leading "Keep
/// Terminals Running" (only with the runtime's `:keep` option) sits at the
/// far left. The text is recomputed from the catalog on every revision;
/// the sheet closes by itself when its target goes elsewhere.
struct ConfirmSheet: View {
    let model: AppModel
    @Environment(\.theme) private var theme

    var body: some View {
        if let conf = model.dialogs.confirm, let c = model.content(of: conf) {
            VStack(alignment: .leading, spacing: 12) {
                AppIconImage()
                    .frame(width: 48, height: 48)
                    .accessibilityHidden(true)
                Text(c.title).font(.yahui(.macHeadline)).fixedSize(horizontal: false, vertical: true).debugFrame("alert-title")
                if !c.message.isEmpty {
                    Text(c.message).font(.yahui(.macBody)).fixedSize(horizontal: false, vertical: true).debugFrame("alert-message")
                }
                HStack {
                    if let keep = c.keep {
                        Button(keep) { Task { await model.confirmAlert(conf, keep: true) } }
                            .debugFrame("alert-keep")
                    }
                    Spacer(minLength: 12)
                    Button(L10n.t("common.cancel"), role: .cancel) { model.cancelAlert() }
                        .keyboardShortcut(.cancelAction)
                        .debugFrame("sheet-cancel")
                    PrimaryButton(title: c.primary, submitting: false, destructive: true, returnConfirms: true) {
                        Task { await model.confirmAlert(conf) }
                    }
                    .debugFrame("sheet-primary")
                }
                .padding(.top, 4)
            }
            .padding(20)
            .frame(minWidth: 260, idealWidth: 380, maxWidth: 420)
            .fixedSize(horizontal: false, vertical: true)
            .onEscape { model.cancelAlert() }
            // Return confirms even if the default button lost its key equivalent
            // (seen once after an appearance change with the sheet open).
            .onKeyPress(.return) {
                Task { await model.confirmAlert(conf) }
                return .handled
            }
            .debugFrame("sheet")
        }
    }
}

// MARK: - Workspace Groups

/// New Workspace Group… (from a workspace's menu) and Rename… as a compact sheet with the name;
/// Delete Group… as an alert-styled sheet like the L1 confirmations (red primary, Return confirms,
/// Esc cancels). The same on the Mac and the iPad.
struct GroupSheetView: View {
    let model: AppModel
    @FocusState private var nameFocused: Bool

    var body: some View {
        if let s = model.dialogs.groupSheet {
            switch s.kind {
            case .create, .rename: nameSheet(s)
            case .delete(let g): deleteSheet(s, g)
            }
        }
    }

    private func nameSheet(_ s: GroupSheet) -> some View {
        var creating = false
        if case .create = s.kind { creating = true }
        let check = s.nameCheck
        return CompactSheet(title: L10n.t(creating ? "sheet.group.newTitle" : "sheet.group.renameTitle"),
                            primary: L10n.t(creating ? "sheet.group.create" : "sheet.group.rename"),
                            submitting: s.submitting,
                            // An empty name only disables the primary; a refused one says why.
                            disabledReason: check.isOK ? nil : check == .invalid ? L10n.t("sheet.group.invalidName") : "",
                            formError: nil, reasonShownAtField: check != .invalid,
                            width: DesignTokens.Layout.macSheetWidth,
                            cancel: { model.cancelGroupSheet() }, submit: { Task { await model.submitGroupSheet() } }) {
            TextField(L10n.t("sheet.group.name"),
                      text: Binding(get: { model.dialogs.groupSheet?.draft ?? "" }, set: { model.dialogs.groupSheet?.draft = $0 }))
                .textFieldStyle(.roundedBorder)
                .focused($nameFocused)
                .debugFrame("field-group-name")
        }
        .onAppear {
            nameFocused = true
            DispatchQueue.main.async { Platform.selectAllInFocusedField() }
        }
    }

    private func deleteSheet(_ s: GroupSheet, _ g: SidebarGroupRow) -> some View {
        VStack(alignment: .leading, spacing: 12) {
            AppIconImage()
                .frame(width: 48, height: 48)
                .accessibilityHidden(true)
            Text(L10n.t("alert.groupDelete.title", g.name)).font(.yahui(.macHeadline))
                .fixedSize(horizontal: false, vertical: true).debugFrame("alert-title")
            Text(L10n.t("alert.groupDelete.message")).font(.yahui(.macBody))
                .fixedSize(horizontal: false, vertical: true).debugFrame("alert-message")
            HStack {
                Spacer(minLength: 12)
                Button(L10n.t("common.cancel"), role: .cancel) { model.cancelGroupSheet() }
                    .keyboardShortcut(.cancelAction)
                    .disabled(s.submitting)
                    .debugFrame("sheet-cancel")
                PrimaryButton(title: L10n.t("alert.groupDelete.confirm"), submitting: s.submitting, destructive: true, returnConfirms: true) {
                    Task { await model.submitGroupSheet() }
                }
                .debugFrame("sheet-primary")
            }
            .padding(.top, 4)
        }
        .padding(20)
        .frame(minWidth: 260, idealWidth: 380, maxWidth: 420)
        .fixedSize(horizontal: false, vertical: true)
        .interactiveDismissDisabled(s.submitting)
        .onEscape { if !s.submitting { model.cancelGroupSheet() } }
        .debugFrame("sheet")
    }
}

/// The app's icon over an alert and in the pairing and device sheets: the
/// icon chosen in Settings (the Mac: the Dock's image; iPhone/iPad: the
/// chosen design's preview image in the app's asset catalog).
struct AppIconImage: View {
    var body: some View {
        #if os(macOS)
        Image(nsImage: NSApp.applicationIconImage).resizable()
        #else
        Image(AppIconChoice(alternateIconName: UIApplication.shared.alternateIconName).previewImageName)
            .resizable().scaledToFit().clipShape(RoundedRectangle(cornerRadius: 12, style: .continuous))
        #endif
    }
}
