#if os(iOS)
import AppState
import DesignSystem
import SharedUI
import SwiftUI

/// New Workspace on iPhone and iPad (design: New workspace › iPhone): one inset-grouped form over
/// the Mac sheet's model (`NewWorkspaceForm`, the same validation and submit): machine (when there
/// is more than one to choose), folder (the
/// path's crumbs and the recent folders fill it in one tap), name, agent and YOLO, worktree; Create
/// in the navigation bar and at the foot, disabled with the reason under it. The iPhone shows it
/// as its sheet, the iPad as a form sheet. ✕, Esc and ⌘. cancel; a swipe down cancels too unless
/// something was typed (then it asks).
public struct NewWorkspaceTouchSheet: View {
    let model: AppModel
    /// The iPad's form sheet: the agent tiles in one row.
    let wide: Bool
    @Environment(\.theme) private var theme

    public init(model: AppModel, wide: Bool) {
        self.model = model; self.wide = wide
    }

    public var body: some View {
        let f = model.dialogs.newWorkspace
        NavigationStack {
            if let f { form(f) }
        }
        .touchSheet(swipe: .rule(submitting: f?.submitting == true, edited: f?.edited == true)) { model.cancelNewWorkspace() }
    }

    private func form(_ f: NewWorkspaceForm) -> some View {
        let machine = model.machineName(f.machineId)
        let reason = model.newWorkspaceDisabledReason(f)
        let worktree = model.newWorkspaceWorktreeAvailability(f)
        let recent = model.newWorkspaceRecentFolders(machineId: f.machineId, runtimeId: f.runtimeId)
        let tiles = model.newWorkspaceAgentTiles(f)
        return Form {
            // Only a choice to make: one machine (and runtime) is not asked about.
            if model.newWorkspaceTargets.count > 1 {
                Section(L10n.t("sheet.newWorkspace.machine")) { machines(f) }
            }
            Section {
                TextField(L10n.t("sheet.newWorkspace.folderPlaceholder", machine),
                          text: Binding(get: { model.dialogs.newWorkspace?.folder ?? "" },
                                        set: { model.dialogs.newWorkspace?.editFolder($0) }))
                    .font(.body.monospaced())
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("newWorkspace.folder")
                crumbs(f)
            } header: {
                Text(L10n.t("sheet.newWorkspace.folder"))
            } footer: {
                if let line = f.folderCaption(machineLabel: machine) ?? model.newWorkspaceGitState(f) { Text(line) }
            }
            if !recent.isEmpty {
                Section(L10n.t("sheet.newWorkspace.recent")) {
                    ForEach(recent, id: \.self) { path in
                        choice(path, systemImage: "folder", chosen: FolderCrumb.normalized(f.folder) == path, mono: true) {
                            model.dialogs.newWorkspace?.chooseFolder(path)
                        }
                    }
                }
            }
            Section {
                TextField(L10n.t("sheet.newWorkspace.namePlaceholder", f.derivedName),
                          text: Binding(get: { model.dialogs.newWorkspace?.name ?? "" },
                                        set: { model.dialogs.newWorkspace?.editName($0) }))
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .accessibilityIdentifier("newWorkspace.name")
            } header: {
                Text(L10n.t("sheet.newWorkspace.name"))
            } footer: {
                if let e = f.nameError { Text(e).foregroundStyle(theme.color(.danger)) }
            }
            if !tiles.isEmpty, let pick = f.agentPick {
                let last = model.lastUsedTile(f.machineId)
                let selected = pick.selected(in: tiles, lastUsed: last)
                Section(L10n.t("sheet.newWorkspace.start")) {
                    AgentTilesTouch(tiles: tiles, selected: selected, columns: wide ? 7 : 4,
                                    yoloOn: selected.map { pick.yoloOn($0, settings: model.launches.settings) } ?? false,
                                    select: { model.dialogs.newWorkspace?.agentPick?.picked = $0 },
                                    toggleYolo: {
                                        model.dialogs.newWorkspace?.agentPick?.toggleYolo(in: tiles, lastUsed: last, settings: model.launches.settings)
                                    })
                        .padding(.vertical, 4)
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets())
                }
            }
            if !worktree.isHidden { worktreeSection(f, availability: worktree) }
            Section {
                Button { create() } label: {
                    Text(L10n.t("sheet.newWorkspace.create")).font(.body.weight(.semibold)).frame(maxWidth: .infinity)
                }
                .disabled(reason != nil || f.submitting)
                .accessibilityIdentifier("newWorkspace.create")
            } footer: {
                if let line = f.formError ?? reason {
                    Text(line).foregroundStyle(theme.color(f.formError != nil ? .danger : .secondary))
                        .accessibilityIdentifier("newWorkspace.reason")
                }
            }
        }
        .disabled(f.submitting)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("newWorkspace.form")
        .navigationTitle(L10n.t("sheet.newWorkspace.title"))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button(role: .close) { model.cancelNewWorkspace() }
                    .disabled(f.submitting)
                    .accessibilityIdentifier("newWorkspace.cancel")
            }
            ToolbarItem(placement: .confirmationAction) {
                if f.submitting {
                    ProgressView()
                } else {
                    Button(L10n.t("sheet.agentPick.create")) { create() }
                        .disabled(reason != nil)
                        .keyboardShortcut(.defaultAction)
                }
            }
        }
    }

    private func create() { Task { await model.submitNewWorkspace() } }

    /// One row per machine (and runtime, when a machine runs several) that takes `workspace.create`.
    @ViewBuilder private func machines(_ f: NewWorkspaceForm) -> some View {
        let targets = model.newWorkspaceTargets
        let perMachine = Dictionary(grouping: targets, by: { $0.machine.id }).mapValues(\.count)
        ForEach(Array(targets.enumerated()), id: \.offset) { _, t in
            let several = (perMachine[t.machine.id] ?? 0) > 1
            let machine = model.machineName(t.machine.id)
            let name = several ? "\(machine) · \(t.runtime.displayName)" : machine
            choice(t.machine.reachable ? name : L10n.t("sheet.newWorkspace.machineOffline", name), systemImage: "desktopcomputer",
                   chosen: t.machine.id == f.machineId && t.runtime.id == f.runtimeId, mono: false) {
                model.dialogs.newWorkspace?.switchMachine(t.machine.id, runtimeId: t.runtime.id)
            }
        }
    }

    /// The folder's crumbs: a tap goes up to that folder; the current one is filled in `link`. Each
    /// takes a tap over the row's full height.
    @ViewBuilder private func crumbs(_ f: NewWorkspaceForm) -> some View {
        let crumbs = FolderCrumb.crumbs(f.folder)
        if crumbs.count > 1 {
            ScrollView(.horizontal, showsIndicators: false) {
                HStack(spacing: 4) {
                    ForEach(Array(crumbs.enumerated()), id: \.element.id) { i, c in
                        if i > 0 { Text(verbatim: "›").font(.footnote).foregroundStyle(.secondary) }
                        let current = i == crumbs.count - 1
                        Button { model.dialogs.newWorkspace?.chooseFolder(c.path) } label: {
                            Text(c.label)
                                .font(.footnote.monospaced())
                                .lineLimit(1)
                                .padding(.horizontal, 10).padding(.vertical, 5)
                                .foregroundStyle(current ? theme.color(.nativeCanvas) : theme.color(.text))
                                .background(Capsule().fill(current ? theme.color(.link) : theme.color(.text).opacity(0.06)))
                                .frame(minHeight: 44)
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                    }
                }
            }
        }
    }

    private func worktreeSection(_ f: NewWorkspaceForm, availability a: Availability) -> some View {
        let on = f.newWorktree && a.isEnabled
        let caption = model.newWorkspaceWorktreeCaption(f)
        let isError = on && (f.branchError != nil || f.branchCaption != nil)
        return Section {
            Toggle(L10n.t("sheet.newWorkspace.newWorktree"),
                   isOn: Binding(get: { on }, set: { model.dialogs.newWorkspace?.setNewWorktree($0) }))
                .disabled(!a.isEnabled)
            if on {
                TextField(L10n.t("sheet.newWorkspace.branchPlaceholder"),
                          text: Binding(get: { model.dialogs.newWorkspace?.branch ?? "" },
                                        set: { model.dialogs.newWorkspace?.editBranch($0) }))
                    .font(.body.monospaced())
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
            }
        } header: {
            Text(L10n.t("sheet.newWorkspace.worktree"))
        } footer: {
            if let caption { Text(caption).foregroundStyle(theme.color(isError ? .danger : .secondary)) }
        }
    }

    /// A row of a pick-one list: a symbol, the title, a checkmark on the chosen one.
    private func choice(_ title: String, systemImage: String, chosen: Bool, mono: Bool, action: @escaping () -> Void) -> some View {
        Button(action: action) {
            HStack(spacing: 10) {
                Image(systemName: systemImage).foregroundStyle(theme.color(.link)).frame(width: 22)
                Text(title).font(mono ? .body.monospaced() : .body).foregroundStyle(theme.color(.text))
                    .lineLimit(1).truncationMode(.middle)
                Spacer(minLength: 4)
                if chosen { Image(systemName: "checkmark").foregroundStyle(theme.color(.link)) }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(chosen ? .isSelected : [])
    }
}
#endif
