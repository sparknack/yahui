#if os(iOS)
import AppState
import DesignSystem
import PaneLayout
import SharedUI
import SwiftUI

// New Worktree and Open Worktree on iPhone and iPad: the Mac sheets' models (`NewWorktreeForm`,
// `OpenWorktreeList`) and flows, drawn for touch. Both are form sheets on iPad; ✕, Esc and ⌘.
// cancel; a swipe down cancels too unless a branch, base, folder or name was typed (then it asks).

/// New Worktree: the branch (focused), the base, name and folder under Options (the typed directory's
/// folders listed under the folder, as in New Workspace), the agent tiles when
/// Settings asks for a choice, Create in the navigation bar and at the foot with the reason it is
/// off under it.
struct NewWorktreeTouchSheet: View {
    let model: AppModel
    let wide: Bool
    @FocusState private var branchFocused: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let f = model.dialogs.newWorktree
        NavigationStack {
            if let f { form(f) }
        }
        .touchSheet(swipe: .rule(submitting: f?.submitting == true, edited: f?.edited == true)) { model.cancelNewWorktree() }
    }

    private func form(_ f: NewWorktreeForm) -> some View {
        let reason = f.formError ?? (f.branchCaption == f.disabledReason ? nil : f.disabledReason)
        let tiles = model.createAgentTiles(f.agentPick, machineId: f.machineId, runtimeId: f.runtimeId)
        return Form {
            Section {
                TextField(L10n.t("sheet.newWorktree.branchPlaceholder"),
                          text: Binding(get: { model.dialogs.newWorktree?.branch ?? "" },
                                        set: { model.dialogs.newWorktree?.editBranch($0) }))
                    .font(.body.monospaced())
                    .textInputAutocapitalization(.never)
                    .autocorrectionDisabled()
                    .focused($branchFocused)
                    .onSubmit(create)
                    .accessibilityIdentifier("newWorktree.branch")
                if f.offersOpenExisting {
                    Button(L10n.t("sheet.newWorktree.openIt")) { model.openExistingFromNewWorktree() }
                        .accessibilityIdentifier("newWorktree.openIt")
                }
            } header: {
                Text(L10n.t("sheet.newWorktree.branch"))
            } footer: {
                if let caption = f.branchCaption {
                    Text(caption).foregroundStyle(theme.color(.danger))
                } else if let info = f.info {
                    Text(info)
                }
            }
            Section {
                DisclosureGroup(L10n.t("sheet.newWorktree.options"),
                                isExpanded: Binding(get: { model.dialogs.newWorktree?.optionsExpanded ?? false },
                                                    set: { model.dialogs.newWorktree?.optionsExpanded = $0 })) {
                    LabeledContent(L10n.t("sheet.newWorktree.from")) {
                        TextField(L10n.t("sheet.newWorktree.fromPlaceholder"),
                                  text: Binding(get: { model.dialogs.newWorktree?.base ?? "" },
                                                set: { model.dialogs.newWorktree?.base = $0 }))
                            .multilineTextAlignment(.trailing)
                    }
                    LabeledContent(L10n.t("sheet.newWorkspace.name")) {
                        TextField(L10n.t("sheet.newWorktree.namePlaceholder"),
                                  text: Binding(get: { model.dialogs.newWorktree?.name ?? "" },
                                                set: { model.dialogs.newWorktree?.name = $0 }))
                            .multilineTextAlignment(.trailing)
                            .accessibilityIdentifier("newWorktree.name")
                    }
                    LabeledContent(L10n.t("sheet.newWorktree.folder")) {
                        TextField(L10n.t("sheet.newWorktree.folderPlaceholder"),
                                  text: Binding(get: { model.dialogs.newWorktree?.folder ?? "" },
                                                set: { model.dialogs.newWorktree?.folder = $0; model.dialogs.newWorktree?.folderError = nil }))
                            .multilineTextAlignment(.trailing)
                            .accessibilityIdentifier("newWorktree.folder")
                    }
                    if let s = model.pathSuggestions {
                        FolderRowsTouch(suggestions: s, id: "newWorktree") {
                            model.dialogs.newWorktree?.folder = $0
                            model.dialogs.newWorktree?.folderError = nil
                        }
                    }
                }
                .textInputAutocapitalization(.never)
                .autocorrectionDisabled()
            } footer: {
                if let e = f.folderError { Text(e).foregroundStyle(theme.color(.danger)) }
            }
            if !tiles.isEmpty, let pick = f.agentPick {
                let last = model.lastUsedTile(f.machineId)
                let selected = pick.selected(in: tiles, lastUsed: last)
                Section(L10n.t("sheet.newWorkspace.start")) {
                    AgentTilesTouch(tiles: tiles, selected: selected, columns: wide ? 7 : 4,
                                    yoloOn: selected.map { pick.yoloOn($0, settings: model.launches.settings) } ?? false,
                                    select: { model.dialogs.newWorktree?.agentPick?.picked = $0 },
                                    toggleYolo: {
                                        model.dialogs.newWorktree?.agentPick?.toggleYolo(in: tiles, lastUsed: last, settings: model.launches.settings)
                                    })
                        .padding(.vertical, 4)
                        .listRowBackground(Color.clear)
                        .listRowInsets(EdgeInsets())
                }
            }
            Section {
                Button(action: create) {
                    Text(f.primaryTitle).font(.body.weight(.semibold)).frame(maxWidth: .infinity)
                }
                .disabled(f.disabledReason != nil || f.submitting)
                .accessibilityIdentifier("newWorktree.create")
            } footer: {
                if let reason { Text(reason).foregroundStyle(theme.color(f.formError != nil ? .danger : .secondary)) }
            }
        }
        .disabled(f.submitting)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("newWorktree.form")
        .navigationTitle(L10n.t("sheet.newWorktree.title", model.repoName(machineId: f.machineId, workspaceId: f.sourceWorkspaceId)))
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button(role: .close) { model.cancelNewWorktree() }
                    .disabled(f.submitting)
                    .accessibilityIdentifier("newWorktree.cancel")
            }
            ToolbarItem(placement: .confirmationAction) {
                if f.submitting {
                    ProgressView()
                } else {
                    Button(L10n.t("sheet.agentPick.create"), action: create).disabled(f.disabledReason != nil)
                }
            }
        }
        .onAppear { branchFocused = true }
    }

    private func create() {
        guard model.dialogs.newWorktree?.disabledReason == nil else { return }
        Task { await model.submitNewWorktree() }
    }
}

/// Open Worktree: the repository's checkouts, the main one first; a tap opens one (or selects the
/// workspace already showing it), a swipe offers Remove… where the source can remove it, a long
/// press the same with the reason when it cannot. The search field filters; Return opens the
/// first match.
struct OpenWorktreeTouchSheet: View {
    let model: AppModel
    @Environment(\.theme) private var theme

    var body: some View {
        let l = model.dialogs.openWorktree
        NavigationStack {
            if let l { list(l) }
        }
        .touchSheet(swipe: .rule(submitting: l?.opening != nil, edited: false)) { model.cancelOpenWorktree() }
    }

    private func list(_ l: OpenWorktreeList) -> some View {
        Group {
            if l.loading {
                ProgressView(L10n.t("sheet.openWorktree.loading")).frame(maxWidth: .infinity, maxHeight: .infinity)
            } else if l.visible.isEmpty && l.loadError == nil {
                ContentUnavailableView {
                    Text(l.filter.isEmpty ? L10n.t("sheet.openWorktree.empty") : L10n.t("sheet.openWorktree.noMatch", l.filter))
                } actions: {
                    if l.filter.isEmpty, model.availability("worktree.create", machineId: l.machineId, runtimeId: l.runtimeId).isEnabled {
                        Button(L10n.t("sheet.openWorktree.newWorktree")) { model.newWorktreeFromOpenList() }
                            .accessibilityIdentifier("openWorktree.newWorktree")
                    }
                }
            } else {
                rows(l)
            }
        }
        .navigationTitle(L10n.t("sheet.openWorktree.title", model.repoName(machineId: l.machineId, workspaceId: l.sourceWorkspaceId)))
        .navigationBarTitleDisplayMode(.inline)
        .searchable(text: Binding(get: { model.dialogs.openWorktree?.filter ?? "" }, set: { model.dialogs.openWorktree?.editFilter($0) }),
                    placement: .navigationBarDrawer(displayMode: .always), prompt: L10n.t("sheet.openWorktree.filter"))
        .onSubmit(of: .search) { if l.highlightedEntry != nil { Task { await model.activateWorktree() } } }
        .toolbar {
            ToolbarItem(placement: .cancellationAction) {
                Button(role: .close) { model.cancelOpenWorktree() }
                    .disabled(l.opening != nil)
                    .accessibilityIdentifier("openWorktree.cancel")
            }
        }
    }

    private func rows(_ l: OpenWorktreeList) -> some View {
        let m = model.preferences.rowDensity.metrics
        return List {
            Section {
                ForEach(l.visible, id: \.path) { e in
                    row(e, in: l, metrics: m)
                }
            } footer: {
                if let e = l.error ?? l.loadError {
                    Text(e).foregroundStyle(theme.color(.danger)).accessibilityIdentifier("openWorktree.error")
                }
            }
        }
        .listStyle(.insetGrouped)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("openWorktree.list")
    }

    private func row(_ e: WorktreeEntry, in l: OpenWorktreeList, metrics m: RowMetrics) -> some View {
        let open = e.workspaceId.flatMap { model.catalog.catalog(l.machineId)?.workspace($0) } != nil
        let removal = model.worktreeRemoval(e, in: l)
        let branch = e.branch ?? L10n.t("sheet.openWorktree.detached")
        let path = (e.path as NSString).abbreviatingWithTildeInPath
        return Button { Task { await model.activateWorktree(e.path) } } label: {
            HStack(spacing: 10) {
                Image(systemName: "arrow.triangle.branch").foregroundStyle(theme.color(.link)).frame(width: 22)
                if m.twoLines {
                    VStack(alignment: .leading, spacing: 2) {
                        Text(branch).font(.body.weight(.semibold)).foregroundStyle(theme.color(.text))
                        Text(path).font(.footnote.monospaced()).foregroundStyle(theme.color(.secondary))
                            .lineLimit(1).truncationMode(.middle)
                    }
                } else {
                    Text(branch).font(.body.weight(.semibold)).foregroundStyle(theme.color(.text)).layoutPriority(1)
                    Text(path).font(.footnote.monospaced()).foregroundStyle(theme.color(.secondary))
                        .lineLimit(1).truncationMode(.middle)
                }
                Spacer(minLength: 4)
                if l.opening == e.path {
                    ProgressView()
                } else if e.isMain == true {
                    Text(L10n.t("sheet.openWorktree.tagMain")).font(.footnote).foregroundStyle(theme.color(.secondary))
                } else if open {
                    Text(L10n.t("sheet.openWorktree.tagOpen")).font(.footnote).foregroundStyle(theme.color(.secondary))
                }
            }
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .disabled(l.opening != nil)
        .listRowInsets(.vertical, m.rowInset)
        .swipeActions(edge: .trailing, allowsFullSwipe: false) {
            if let r = removal, r.1.isEnabled {
                Button(role: .destructive) { model.removeWorktree(e, in: l) } label: {
                    Label(L10n.t("sheet.openWorktree.remove"), systemImage: ShortcutCommand.removeWorktree.symbol)
                }
                .accessibilityIdentifier("openWorktree.remove")
            }
        }
        .contextMenu {
            if let r = removal {
                ActionItem(L10n.t("sheet.openWorktree.remove"), r.1, symbol: ShortcutCommand.removeWorktree.symbol, role: .destructive) {
                    model.removeWorktree(e, in: l)
                }
            }
        }
        .accessibilityIdentifier("openWorktree.row.\(e.branch ?? e.path)")
    }
}
#endif
