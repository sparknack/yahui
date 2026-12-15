import AppState
import DesignSystem
import PaneLayout
import SharedUI
import SwiftUI

// The app's own machines (no design yet, built in the shell's
// style): the first-launch sheet (welcome → this Mac → another machine),
// Add Machine, the removal confirmation and the machine rows of Settings ›
// Machines. Shown only when the app runs its own hub
// (`AppModel.machineStore`); started from an invite (the tests, the iPad)
// nothing here appears.

extension View {
    /// The first-launch and Add Machine sheets and the removal question.
    func machineSheets(_ shell: Shell) -> some View {
        modifier(MachineSheets(shell: shell))
    }
}

/// Text with `code` spans (the remedies name commands to run).
func richText(_ s: String) -> Text {
    if let a = try? AttributedString(markdown: s, options: .init(interpretedSyntax: .inlineOnlyPreservingWhitespace)) {
        return Text(a)
    }
    return Text(s)
}

private struct MachineSheets: ViewModifier {
    let shell: Shell
    private var model: AppModel { shell.model }

    func body(content: Content) -> some View {
        if let store = model.machineStore {
            content
                .sheet(isPresented: Binding(get: { store.setup != nil }, set: { if !$0 { endSetup(store) } })) {
                    if let flow = store.setup {
                        SetupSheet(model: model, store: store, flow: flow) { endSetup(store) }.yahuiThemeRoot()
                    }
                }
                .sheet(item: Binding(get: { store.setup == nil ? store.addFlow : nil }, set: { if $0 == nil { store.closeAddMachine() } })) { flow in
                    AddMachineSheet(model: model, store: store, flow: flow).yahuiThemeRoot()
                }
                .sheet(item: Binding(get: { store.setup == nil && store.addFlow == nil ? store.removing : nil },
                                     set: { if $0 == nil { store.removing = nil } })) { m in
                    RemoveMachineSheet(machine: m, name: model.machineName(m), cancel: { store.removing = nil }) { delete in
                        Task {
                            // What became of the machine's files (deleted, kept, kept because another
                            // Mac still uses Yahui there): said in the window too, not only in Settings.
                            if await store.remove(m, deleteRemoteFiles: delete) == nil, let n = store.notice, !n.isEmpty {
                                _ = model.commands.toasts.show(.info, n)
                            }
                        }
                    }
                    .yahuiThemeRoot()
                }
        } else {
            content
        }
    }

    private func endSetup(_ store: MachineStore) {
        store.endSetup()
        shell.setupEnded?()
    }
}

/// The removal question (alert-styled, as ConfirmSheet): this Mac has
/// nothing to delete; a remote machine's files stay unless the user asks,
/// and the question says where they are.
struct RemoveMachineSheet: View {
    let machine: ManagedMachine
    /// Its name on every screen (`AppModel.machineName(_: ManagedMachine)`).
    let name: String
    let cancel: () -> Void
    let remove: (_ deleteRemoteFiles: Bool) -> Void
    @Environment(\.theme) private var theme

    static func message(_ m: ManagedMachine) -> String {
        m.isThisMac ? L10n.t("machines.removeThisMac")
            : L10n.t("machines.removeRemote", m.target ?? m.label, m.installDir ?? "~/.yahui")
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Text(L10n.t("machines.removeTitle", name)).font(.yahui(.macHeadline))
                .fixedSize(horizontal: false, vertical: true).debugFrame("alert-title")
            Text(Self.message(machine)).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
                .fixedSize(horizontal: false, vertical: true).debugFrame("alert-message")
            HStack {
                if !machine.isThisMac {
                    Button(L10n.t("machines.removeDelete"), role: .destructive) { remove(true) }
                        .debugFrame("remove-delete")
                }
                Spacer(minLength: 12)
                Button(L10n.t("common.cancel"), role: .cancel, action: cancel)
                    .keyboardShortcut(.cancelAction)
                    .debugFrame("sheet-cancel")
                PrimaryButton(title: L10n.t("machines.removeKeep"), submitting: false, destructive: true, returnConfirms: true) {
                    remove(false)
                }
                .debugFrame("remove-keep")
            }
            .padding(.top, 4)
        }
        .padding(20)
        .frame(minWidth: 300, idealWidth: 420, maxWidth: 460)
        .fixedSize(horizontal: false, vertical: true)
        .onEscape(cancel)
        .debugFrame("remove-sheet")
    }
}

/// A problem and its remedy (the remedy may name commands as `code`).
struct ProblemView: View {
    let problem: SetupProblem
    var tone: ColorToken = .danger
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            Image(systemName: "exclamationmark.triangle.fill").foregroundStyle(theme.color(tone))
            VStack(alignment: .leading, spacing: 4) {
                Text(problem.message).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeText))
                    .fixedSize(horizontal: false, vertical: true)
                if !problem.remedy.isEmpty {
                    richText(problem.remedy).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                        .textSelection(.enabled)
                        .fixedSize(horizontal: false, vertical: true)
                }
            }
        }
        .debugFrame("problem")
    }
}

/// One status line: a mark and a sentence.
struct StatusLine: View {
    enum Mark { case progress, ok, note }
    let mark: Mark
    let text: String
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 8) {
            switch mark {
            case .progress: ProgressView().controlSize(.small)
            case .ok: Image(systemName: "checkmark.circle.fill").foregroundStyle(theme.color(.success))
            case .note: Image(systemName: "info.circle").foregroundStyle(theme.color(.nativeSecondary))
            }
            Text(text).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeText))
                .fixedSize(horizontal: false, vertical: true)
        }
    }
}

/// How an added machine is doing, live.
struct MachineLinkLine: View {
    let model: AppModel
    let machine: ManagedMachine
    @Environment(\.theme) private var theme

    var body: some View {
        let s = MachineLinkStatus.of(machine, in: model.connection)
        HStack(spacing: 6) {
            switch s {
            case .online:
                Circle().fill(theme.color(.success)).frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
            case .updating, .connecting:
                ProgressView().controlSize(.mini)
            case .down:
                Circle().fill(theme.color(.nativeTertiary)).frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
            }
            Text(s.text).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                .lineLimit(3)
                .fixedSize(horizontal: false, vertical: true)
        }
        .debugFrame("link:\(machine.id)")
    }
}

/// A machine's versions line and, under a protocol mismatch, which Yahui to update (Settings › Machines).
/// `id`: the row's, for the walkthrough's frames.
struct MachineVersionsLines: View {
    let versions: MachineVersions
    let id: String
    @Environment(\.theme) private var theme

    var body: some View {
        if !versions.parts.isEmpty {
            machineVersionsText(versions, current: theme.color(.nativeSecondary), notCurrent: theme.color(.nativeTertiary),
                                attention: theme.color(.attention))
                .font(.yahui(.macCaption))
                .textSelection(.enabled)
                .fixedSize(horizontal: false, vertical: true)
                .debugFrame("versions:\(id)")
        }
        if !versions.remedies.isEmpty {
            VStack(alignment: .leading, spacing: 2) {
                ForEach(versions.remedies, id: \.self) { Text($0) }
            }
            .font(.yahui(.macCaption)).foregroundStyle(theme.color(.attention))
            .fixedSize(horizontal: false, vertical: true)
            .debugFrame("versions-remedy:\(id)")
        }
    }
}

// MARK: - First launch

/// Welcome → this Mac → another machine; Skip on every page, and closing
/// the sheet ends the flow too (the same actions stay in the sidebar and
/// Settings).
struct SetupSheet: View {
    let model: AppModel
    let store: MachineStore
    let flow: SetupFlow
    let close: () -> Void
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    private var stepNumber: Int {
        switch flow.page {
        case .welcome: 1
        case .thisMac: 2
        case .another, .finished: 3
        }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: Layout.macSheetSpacing) {
            Text(L10n.t("setup.step", stepNumber)).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeTertiary))
            switch flow.page {
            case .welcome: welcome
            case .thisMac: thisMac
            case .another, .finished: another
            }
        }
        .padding(Layout.macSheetPadding)
        .frame(width: Layout.macSheetWidth * 1.3)
        .onChange(of: flow.page) { _, p in if p == .finished { close() } }
        .debugFrame("setup-sheet")
    }

    private func title(_ key: String) -> some View {
        Text(L10n.t(key)).font(.yahui(.macSheetTitle)).foregroundStyle(theme.color(.nativeText))
    }

    private func para(_ key: String) -> some View {
        Text(L10n.t(key)).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeSecondary))
            .fixedSize(horizontal: false, vertical: true)
    }

    private func buttons(skip: String, primary: String?, busy: Bool = false, enabled: Bool = true,
                         action: @escaping () -> Void) -> some View {
        HStack {
            Spacer()
            Button(skip) { Task { await flow.skip() } }
                .keyboardShortcut(.cancelAction)
                .debugFrame("setup-skip")
            if let primary {
                PrimaryButton(title: primary, submitting: busy, enabled: enabled, action: action)
                    .debugFrame("setup-primary")
            }
        }
    }

    @ViewBuilder private var welcome: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: "rectangle.3.group").font(.system(size: 30)).foregroundStyle(Color.accentColor)
            VStack(alignment: .leading, spacing: 8) {
                title("setup.welcome.title")
                para("setup.welcome.message")
                para("setup.welcome.detail")
            }
        }
        buttons(skip: L10n.t("setup.notNow"), primary: L10n.t("setup.welcome.start")) { Task { await flow.next() } }
    }

    @ViewBuilder private var thisMac: some View {
        title("setup.thisMac.title")
        para("setup.thisMac.message")
        Group {
            switch flow.thisMac {
            case .checking: StatusLine(mark: .progress, text: L10n.t("setup.thisMac.checking"))
            case .found: StatusLine(mark: .ok, text: L10n.t("setup.thisMac.found"))
            case .missing(let p): ProblemView(problem: p, tone: .attention)
            case .adding: StatusLine(mark: .progress, text: L10n.t("setup.thisMac.adding"))
            case .added:
                VStack(alignment: .leading, spacing: 6) {
                    StatusLine(mark: .ok, text: L10n.t("setup.thisMac.added"))
                    if let m = store.thisMac { MachineLinkLine(model: model, machine: m) }
                }
            case .failed(let p): ProblemView(problem: p)
            }
        }
        .debugFrame("setup-status")
        switch flow.thisMac {
        case .checking, .adding:
            buttons(skip: L10n.t("setup.skip"), primary: L10n.t("setup.thisMac.add"), busy: true) {}
        case .found:
            buttons(skip: L10n.t("setup.skip"), primary: L10n.t("setup.thisMac.add")) { Task { await flow.addThisMac() } }
        case .missing, .failed:
            buttons(skip: L10n.t("setup.skip"), primary: L10n.t("setup.checkAgain")) { Task { await flow.check() } }
        case .added:
            buttons(skip: L10n.t("setup.skip"), primary: L10n.t("setup.continue")) { Task { await flow.next() } }
        }
    }

    @ViewBuilder private var another: some View {
        title("setup.another.title")
        para("setup.another.message")
        if let add = flow.add {
            AddMachineForm(model: model, flow: add)
            switch add.phase {
            case .editing:
                buttons(skip: L10n.t("setup.skip"), primary: L10n.t("addMachine.add"), enabled: add.disabledReason == nil) {
                    Task { await add.submit() }
                }
            case .working:
                buttons(skip: L10n.t("setup.skip"), primary: L10n.t("addMachine.add"), busy: true) {}
            case .failed:
                buttons(skip: L10n.t("setup.skip"), primary: L10n.t("addMachine.tryAgain")) { add.edit() }
            case .added:
                HStack {
                    Spacer()
                    PrimaryButton(title: L10n.t("setup.done"), submitting: false) { flow.finish() }.debugFrame("setup-primary")
                }
            }
        }
    }
}

// MARK: - Add Machine

/// `user@host` and a name; then the gateway's steps, the problem and its
/// remedy, or the added machine with its live state.
struct AddMachineForm: View {
    let model: AppModel
    @Bindable var flow: AddMachineFlow
    @FocusState private var targetFocused: Bool
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        VStack(alignment: .leading, spacing: Layout.macSheetFieldSpacing) {
            if !flow.profiles.isEmpty {
                HerdrProfilesList(flow: flow)
            }
            switch flow.phase {
            case .editing, .failed:
                if !flow.profiles.isEmpty {
                    Text(L10n.t("addMachine.herdr.or")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                }
                LabeledField(label: L10n.t("addMachine.target"), caption: L10n.t("addMachine.targetHelp"), captionIsError: false) {
                    TextField(L10n.t("addMachine.targetPlaceholder"), text: $flow.target)
                        .textFieldStyle(.roundedBorder)
                        .autocorrectionDisabled()
                        .focused($targetFocused)
                        .onSubmit { Task { await flow.submit() } }
                        .debugFrame("add-target")
                }
                LabeledField(label: L10n.t("addMachine.name"), caption: nil) {
                    TextField(L10n.t("addMachine.namePlaceholder"), text: $flow.label)
                        .textFieldStyle(.roundedBorder)
                        .onSubmit { Task { await flow.submit() } }
                        .debugFrame("add-name")
                }
                if case .failed(let p) = flow.phase {
                    ProblemView(problem: p)
                } else {
                    Text(L10n.t("addMachine.what")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                        .fixedSize(horizontal: false, vertical: true)
                }
            case .working:
                StatusLine(mark: .progress, text: L10n.t("addMachine.working", flow.effectiveLabel))
                ForEach(Array(flow.steps.enumerated()), id: \.offset) { _, s in
                    Text(s.message).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                }
            case .added(let m):
                StatusLine(mark: .ok, text: L10n.t("addMachine.added", model.machineName(m)))
                MachineLinkLine(model: model, machine: m)
            }
        }
        .debugFrame("add-form")
        .onAppear { targetFocused = true }
        // Herdr's saved machines: read once when the sheet opens (Refresh re-reads).
        .task { if !flow.profilesLoaded { await flow.loadProfiles() } }
    }
}

/// "From Herdr on this Mac": the ssh machines this Mac's Herdr has saved,
/// each with Add (Add All when several can be added). A one-time import
/// list: nothing is synced with Herdr, and Herdr's list is never changed.
struct HerdrProfilesList: View {
    let flow: AddMachineFlow
    @Environment(\.theme) private var theme

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(L10n.t("addMachine.herdr.title")).font(.yahui(.macHeadline)).foregroundStyle(theme.color(.nativeText))
                Spacer()
                Button(L10n.t("addMachine.herdr.refresh")) { Task { await flow.loadProfiles() } }
                    .disabled(flow.isWorking)
                    .debugFrame("herdr-refresh")
                if flow.addableProfiles.count > 1 {
                    Button(L10n.t("addMachine.herdr.addAll")) { Task { await flow.addAll() } }
                        .disabled(flow.isWorking)
                        .debugFrame("herdr-add-all")
                }
            }
            Text(L10n.t("addMachine.herdr.caption")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                .fixedSize(horizontal: false, vertical: true)
            ForEach(flow.profiles) { p in row(p) }
        }
        .debugFrame("herdr-profiles")
    }

    @ViewBuilder private func row(_ p: HerdrProfile) -> some View {
        let state = flow.state(of: p)
        HStack(alignment: .center, spacing: 8) {
            VStack(alignment: .leading, spacing: 2) {
                Text(p.label).font(.yahui(.macBody)).foregroundStyle(theme.color(.nativeText))
                Text(p.target).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                if case .unsupported(let why) = state {
                    Text(why).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeTertiary))
                        .fixedSize(horizontal: false, vertical: true)
                        .debugFrame("herdr-reason:\(p.id)")
                }
            }
            Spacer(minLength: 8)
            switch state {
            case .addable:
                Button(L10n.t("addMachine.herdr.add")) { Task { await flow.add(profile: p) } }
                    .disabled(flow.isWorking)
                    .debugFrame("herdr-add:\(p.id)")
            case .adding:
                ProgressView().controlSize(.small)
            case .added:
                Label(L10n.t("addMachine.herdr.added"), systemImage: "checkmark.circle.fill")
                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.success))
                    .debugFrame("herdr-added:\(p.id)")
            case .unsupported:
                Button(L10n.t("addMachine.herdr.add")) {}.disabled(true)
            }
        }
        .padding(.vertical, 2)
        .debugFrame("herdr-row:\(p.id)")
    }
}

/// Add Machine from the sidebar or Settings.
struct AddMachineSheet: View {
    let model: AppModel
    let store: MachineStore
    let flow: AddMachineFlow
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        VStack(alignment: .leading, spacing: Layout.macSheetSpacing) {
            Text(L10n.t("addMachine.title")).font(.yahui(.macSheetTitle)).foregroundStyle(theme.color(.nativeText))
            AddMachineForm(model: model, flow: flow)
            HStack {
                Spacer()
                switch flow.phase {
                case .added:
                    PrimaryButton(title: L10n.t("addMachine.close"), submitting: false) { store.closeAddMachine() }.debugFrame("add-primary")
                default:
                    Button(L10n.t("common.cancel"), role: .cancel) { store.closeAddMachine() }
                        .keyboardShortcut(.cancelAction)
                        .disabled(flow.isWorking)
                        .debugFrame("add-cancel")
                    if case .failed = flow.phase {
                        PrimaryButton(title: L10n.t("addMachine.tryAgain"), submitting: false) { flow.edit() }.debugFrame("add-primary")
                    } else {
                        PrimaryButton(title: L10n.t("addMachine.add"), submitting: flow.isWorking, enabled: flow.disabledReason == nil) {
                            Task { await flow.submit() }
                        }
                        .debugFrame("add-primary")
                    }
                }
            }
        }
        .padding(Layout.macSheetPadding)
        .frame(width: Layout.macSheetWidth * 1.3)
        .interactiveDismissDisabled(flow.isWorking)
        .debugFrame("add-sheet")
    }
}

// MARK: - Settings › Machines

/// The machines the user added: each with its live state, Rename and
/// Remove; Add This Mac (when it is not there) and Add Machine….
struct ManagedMachinesSection: View {
    let model: AppModel
    let store: MachineStore
    @State private var renaming: ManagedMachine?
    @State private var newName = ""
    @State private var removing: ManagedMachine?
    @State private var problem: SetupProblem?
    @State private var addingThisMac = false
    @Environment(\.openWindow) private var openWindow
    @Environment(\.theme) private var theme

    var body: some View {
        Form {
            Section {
                if store.machines.isEmpty {
                    VStack(alignment: .leading, spacing: 4) {
                        Text(L10n.t("machines.empty")).font(.yahui(.macBody))
                        Text(L10n.t("machines.emptyMessage")).font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                    }
                }
                ForEach(store.machines) { m in row(m) }
            }
            if let notice = store.notice {
                Section { StatusLine(mark: .note, text: notice).debugFrame("machines-notice") }
            }
            if let problem {
                Section { ProblemView(problem: problem) }
            }
            Section {
                HStack {
                    if store.thisMac == nil {
                        Button(L10n.t("machines.addThisMac")) {
                            Task {
                                addingThisMac = true
                                problem = await store.addThisMac()
                                addingThisMac = false
                            }
                        }
                        .disabled(addingThisMac)
                        .debugFrame("machines-add-this-mac")
                    }
                    Button(L10n.t("machines.addMachine")) {
                        store.openAddMachine()
                        openWindow(id: "main")
                    }
                    .debugFrame("machines-add")
                    Spacer()
                }
            }
        }
        .formStyle(.grouped)
        // The list once; link states and runtimes come from the hub connection, a
        // change of the hub's list re-reads it (MachineStore.hubListChanged).
        .task { await store.refresh() }
        .sheet(item: $removing) { m in
            RemoveMachineSheet(machine: m, name: model.machineName(m), cancel: { removing = nil }) { delete in self.remove(m, delete: delete) }
                .yahuiThemeRoot()
        }
        .alert(renaming.map { L10n.t("machines.renameTitle", model.machineName($0)) } ?? "",
               isPresented: Binding(get: { renaming != nil }, set: { if !$0 { renaming = nil } }), presenting: renaming) { m in
            TextField(L10n.t("addMachine.name"), text: $newName)
            Button(L10n.t("machines.save")) {
                let name = newName
                renaming = nil
                Task { problem = await store.rename(m, to: name) }
            }
            Button(L10n.t("common.cancel"), role: .cancel) { renaming = nil }
        }
        .debugFrame("settings-machines")
    }

    private func remove(_ m: ManagedMachine, delete: Bool) {
        removing = nil
        Task { problem = await store.remove(m, deleteRemoteFiles: delete) }
    }

    /// The machine's versions once its hub lists it (nothing before it first connected).
    private func versions(of m: ManagedMachine) -> MachineVersions? {
        guard let live = model.connection.machines.first(where: { $0.hubKey == m.hubKey }) else { return nil }
        return MachineVersions.of(machine: live, name: model.machineName(live.id), runtimes: model.catalog.runtimes(live.id),
                                  hubs: model.connection.hubs, device: .mac)
    }

    private func row(_ m: ManagedMachine) -> some View {
        HStack(alignment: .top) {
            Image(systemName: m.isThisMac ? "laptopcomputer" : "server.rack").foregroundStyle(theme.color(.nativeSecondary))
            VStack(alignment: .leading, spacing: 2) {
                Text(model.machineName(m)).font(.yahui(.macBody))
                Text(m.isThisMac ? L10n.t("machines.thisMac") : L10n.t("machines.overSsh", m.target ?? ""))
                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
                MachineLinkLine(model: model, machine: m)
                if let v = versions(of: m) { MachineVersionsLines(versions: v, id: m.id) }
            }
            Spacer()
            if store.busy.contains(m.id) {
                ProgressView().controlSize(.small)
            } else {
                Menu {
                    // Herdr's name wins: Rename… only where Herdr has none for the machine.
                    if model.canRename(m) {
                        Button(L10n.t("machines.rename")) { newName = m.label; renaming = m }
                    }
                    Button(L10n.t("machines.remove"), role: .destructive) { removing = m }
                } label: {
                    Image(systemName: "ellipsis.circle")
                }
                #if os(macOS)
                .menuStyle(.borderlessButton)
                #endif
                .fixedSize()
                .debugFrame("machine-menu:\(m.id)")
            }
        }
        .debugFrame("machine-row:\(m.id)")
    }
}
