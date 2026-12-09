#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import ChatHost
import SharedUI
import SwiftUI
import TerminalKit

/// Settings (design: Settings › iPhone grouped lists): Machines, Appearance,
/// Security. Home's Settings tab.
struct SettingsView: View {
    let env: PhoneEnvironment

    var body: some View {
        NavigationStack {
            List {
                NavigationLink(PL10n.t("settings.machines")) { MachinesView(env: env) }
                    .accessibilityIdentifier("settings.machines")
                NavigationLink(PL10n.t("settings.appearance")) { AppearanceView(preferences: env.model.preferences) }
                    .accessibilityIdentifier("settings.appearance")
                Section {
                    PhoneAppIconPicker(preference: env.model.appIcon)
                } header: { Text(PL10n.t("settings.appIcon")) }
                Section {
                    // The terminal's text size; the view's grid follows.
                    let s = env.model.terminalSettings
                    Stepper(value: Binding(get: { s.value.fontSize }, set: { s.value.fontSize = $0 }),
                            in: TerminalPreferences.phoneSizes, step: 1) {
                        LabeledContent(PL10n.t("settings.terminalFontSize"), value: "\(Int(s.value.fontSize))")
                    }
                    .accessibilityIdentifier("settings.terminalFontSize")
                    NavigationLink(L10n.t("settings.ghosttyConfig")) {
                        List { GhosttyConfigSection(settings: s, check: GhosttyRuntime.rejectedLines(in:)) }
                            .navigationTitle(L10n.t("settings.ghosttyConfig"))
                            .navigationBarTitleDisplayMode(.inline)
                    }
                    .accessibilityIdentifier("settings.ghosttyConfigPage")
                } header: { Text(PL10n.t("settings.terminal")) }
                Section {
                    NavigationLink(PL10n.t("settings.newTabsAndPanes")) { AgentLaunchSettingsView(model: env.model) }
                        .accessibilityIdentifier("settings.newTabsAndPanes")
                }
                Section {
                    DeviceNameRow(env: env)
                } header: { Text(PL10n.t("settings.thisDevice")) }
                Section {
                    let auth = DeviceOwnerAuth.kind.name
                    Toggle(isOn: Binding(get: { env.lock.required }, set: { on in
                        Task { await env.lock.setRequired(on, reason: PL10n.t("lock.reason"), authenticate: DeviceOwnerAuth.authenticate) }
                    })) {
                        Text(PL10n.t("settings.requireAuth", auth))
                        Text(PL10n.t("settings.requireAuthDetail"))
                    }
                    .accessibilityIdentifier("settings.requireAuth")
                    if env.lock.required {
                        Picker(PL10n.t("settings.lockDelay"), selection: Binding(get: { env.lock.delay }, set: { env.lock.delay = $0 })) {
                            ForEach(AppLock.Delay.allCases, id: \.self) { Text($0.title).tag($0) }
                        }
                        .accessibilityIdentifier("settings.lockDelay")
                    }
                } header: { Text(PL10n.t("settings.security")) } footer: {
                    if let f = env.lock.failure, !env.lock.locked { Text(f) }
                }
                // Hidden until the version number is tapped five times in a row (DebugSwitches).
                if env.model.debug.unlocked {
                    Section {
                        Toggle(isOn: Binding(get: { env.netCapsule.enabled }, set: { env.netCapsule.enabled = $0 })) {
                            Text(L10n.t("settings.networkDebug"))
                            Text(L10n.t("settings.networkDebugDetail"))
                        }
                        .accessibilityIdentifier("settings.networkDebug")
                        Toggle(isOn: Binding(get: { env.model.debug.latencyTracing }, set: { env.model.debug.latencyTracing = $0 })) {
                            Text(L10n.t("settings.latencyDebug"))
                            Text(L10n.t("settings.latencyDebugDetail"))
                        }
                        .accessibilityIdentifier("settings.latencyDebug")
                    }
                }
                Section {
                    // The build: its version, its build number (when it was made) and the commit it is made from.
                    let info = Bundle.main.infoDictionary ?? [:]
                    LabeledContent(L10n.t("settings.version"), value: info["CFBundleShortVersionString"] as? String ?? "?")
                        .contentShape(Rectangle())
                        .onTapGesture { env.model.debug.versionTapped() }
                        .accessibilityIdentifier("settings.version")
                    LabeledContent(L10n.t("settings.build"),
                                   value: "\(info["CFBundleVersion"] as? String ?? "?") (\(info["YahuiCommit"] as? String ?? "unknown"))")
                        .textSelection(.enabled)
                        .accessibilityIdentifier("settings.commit")
                } header: { Text(L10n.t("settings.about")) }
            }
            .navigationTitle(PL10n.t("settings.title"))
            .navigationBarTitleDisplayMode(.inline)
        }
    }
}

/// Settings › Machines: the machines the paired hubs serve, in the Machines
/// tab's order, dragged to reorder it; the hubs, Add
/// Machine… (pair another invite) and unpairing.
struct MachinesView: View {
    let env: PhoneEnvironment
    @State private var pairing = false

    var body: some View {
        let c = env.model.connection
        let sidebar = env.model.sidebar
        let machines = MachineOrder.sorted(c.machines, as: sidebar.tree.machines.compactMap(\.machineId))
        List {
            MachineRoutesSection(machines: machines, header: PL10n.t("settings.machines")) { from, to in
                guard let m = MachineOrder.move(machines.map(\.id), from: from, to: to) else { return }
                sidebar.moveMachine(m.id, before: m.before)
            }
            Section {
                Button(PL10n.t("settings.addMachine")) { pairing = true }.accessibilityIdentifier("settings.addMachine")
            } footer: { Text(PL10n.t("settings.machinesFooter")) }
            HubsSection(hubs: c.hubs, header: PL10n.t("settings.hubs"))
            Section {
                ForEach(env.invites) { i in
                    Button(PL10n.t("settings.forget") + " · " + String(i.gatewayId.prefix(8)), role: .destructive) { env.forget(gatewayId: i.gatewayId) }
                }
                Button(PL10n.t("settings.forgetAll"), role: .destructive) { env.forget(gatewayId: nil) }
                    .accessibilityIdentifier("settings.unpair")
            }
        }
        .listStyle(.insetGrouped)
        // The machines' rows show their drag handles; nothing else here edits.
        .environment(\.editMode, .constant(.active))
        .navigationTitle(PL10n.t("settings.machines"))
        .sheet(isPresented: $pairing) { PairingView(env: env) }
    }
}

/// Settings › New Tabs and Panes (Settings › Agents on the Mac and iPad; kept
/// on this device): whether New Tab and Split offer the choice or open a shell
/// (the Mac's Shell / Choose Agent setting), what New Tab, Split and Start
/// Agent… offer, Shell included, in the tiles' order (drag to reorder), and
/// which agents start with YOLO on (those a machine lists with YOLO
/// arguments). With only Shell left on, New Tab and Split open a shell
/// without asking.
struct AgentLaunchSettingsView: View {
    let model: AppModel

    var body: some View {
        let store = model.launches
        let rows = model.agentSettingsRows()
        let yolo = rows.filter { !$0.yoloArgs.isEmpty }
        List {
            Section {
                Picker(PL10n.t("settings.newTabsAndPanes"), selection: Binding(get: { store.settings.chooseAgent },
                                                                             set: { store.settings.chooseAgent = $0 })) {
                    Text(L10n.t("settings.agents.shell")).tag(false)
                    Text(L10n.t("settings.agents.choose")).tag(true)
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("settings.agents.mode")
            }
            Section(L10n.t("settings.agents.offer")) {
                ForEach(rows) { row in
                    Toggle(isOn: Binding(get: { row.entry.offered }, set: { v in store.settings.update(row.id) { $0.offered = v } })) {
                        AgentRowLabel(row: row)
                    }
                    .accessibilityIdentifier("settings.agents.offer.\(row.id)")
                }
                .onMove { from, to in
                    var order = rows.map(\.id)
                    order.move(fromOffsets: from, toOffset: to)
                    store.settings.reorder(order)
                }
            }
            if !yolo.isEmpty {
                Section(PL10n.t("settings.yoloByDefault")) {
                    ForEach(yolo) { row in
                        Toggle(isOn: Binding(get: { row.entry.yolo }, set: { v in store.settings.update(row.id) { $0.yolo = v } })) {
                            AgentRowLabel(row: row)
                        }
                        .accessibilityIdentifier("settings.agents.yolo.\(row.id)")
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        // The Offer rows show their drag handles (the tiles' order).
        .environment(\.editMode, .constant(.active))
        .navigationTitle(PL10n.t("settings.newTabsAndPanes"))
        .navigationBarTitleDisplayMode(.inline)
    }
}

/// An agent's mark (Shell: the terminal symbol) and name.
private struct AgentRowLabel: View {
    let row: AgentSettingsRow

    var body: some View {
        Label {
            Text(row.name)
        } icon: {
            AgentMark(kind: row.isShell ? nil : row.id, size: 22, tint: .text)
        }
    }
}

/// This device's name on the Macs it paired with: rename it here too.
struct DeviceNameRow: View {
    let env: PhoneEnvironment
    @State private var name = ""
    @State private var saving = false
    @State private var failed = false

    var body: some View {
        HStack {
            TextField(PL10n.t("pairing.name"), text: $name)
                .accessibilityIdentifier("settings.deviceName")
                .onSubmit(save)
            if saving { ProgressView() } else {
                Button(PL10n.t("settings.rename"), action: save).disabled(name.trimmingCharacters(in: .whitespaces).isEmpty)
            }
        }
        .onAppear { if name.isEmpty { name = env.deviceName ?? DeviceName.proposed(model: PhoneEnvironment.modelIdentifier) } }
        .alert(PL10n.t("settings.renameFailed"), isPresented: $failed) { Button("OK") {} }
    }

    private func save() {
        saving = true
        Task {
            failed = !(await env.renameDevice(name))
            saving = false
        }
    }
}

/// Settings › Appearance: the theme (System or a named one), shared with the
/// Mac's storage key; Chat: Show items Yahui can't display (the shared
/// `AppPreferences`, the Mac's and iPad's wording; off by default).
struct AppearanceView: View {
    let preferences: AppPreferences
    @AppStorage(ThemePreference.storageKey) private var preference = ThemePreference.system

    var body: some View {
        List {
            Picker(PL10n.t("settings.theme"), selection: $preference) {
                Text(PL10n.t("settings.theme.system")).tag(ThemePreference.system)
                ForEach(Theme.all) { t in Text(t.name).tag(t.id) }
            }
            .pickerStyle(.inline)
            Section(L10n.t("settings.sectionChat")) {
                Toggle(isOn: Binding(get: { preferences.showUnrenderable }, set: { preferences.showUnrenderable = $0 })) {
                    Text(L10n.t("settings.showUnrenderable"))
                    Text(L10n.t("settings.showUnrenderableDetail"))
                }
                .accessibilityIdentifier("settings.showUnrenderable")
                Toggle(L10n.t("settings.showHooks"), isOn: Binding(get: { preferences.showHooks }, set: { preferences.showHooks = $0 }))
                    .accessibilityIdentifier("settings.showHooks")
                Toggle(isOn: Binding(get: { preferences.showMessageTimes }, set: { preferences.showMessageTimes = $0 })) {
                    Text(L10n.t("settings.showMessageTimes"))
                    Text(L10n.t("settings.showMessageTimesDetail"))
                }
                .accessibilityIdentifier("settings.showMessageTimes")
                Toggle(isOn: Binding(get: { preferences.keepInnerScroll }, set: { preferences.keepInnerScroll = $0 })) {
                    Text(L10n.t("settings.keepInnerScroll"))
                    Text(L10n.t("settings.keepInnerScrollDetail"))
                }
                .accessibilityIdentifier("settings.keepInnerScroll")
                Toggle(isOn: Binding(get: { preferences.scrollToBottomOnSend }, set: { preferences.scrollToBottomOnSend = $0 })) {
                    Text(L10n.t("settings.scrollToBottomOnSend"))
                    Text(L10n.t("settings.scrollToBottomOnSendDetail"))
                }
                .accessibilityIdentifier("settings.scrollToBottomOnSend")
                Toggle(isOn: Binding(get: { preferences.showCopyFinal }, set: { preferences.showCopyFinal = $0 })) {
                    Text(L10n.t("settings.showCopyFinal"))
                    Text(L10n.t("settings.showCopyFinalDetail"))
                }
                .accessibilityIdentifier("settings.showCopyFinal")
                Toggle(L10n.t("settings.copyMarkdown"), isOn: Binding(get: { preferences.copyMarkdown }, set: { preferences.copyMarkdown = $0 }))
                    .accessibilityIdentifier("settings.copyMarkdown")
                Toggle(isOn: Binding(get: { preferences.dimCompacted }, set: { preferences.dimCompacted = $0 })) {
                    Text(L10n.t("settings.dimCompacted"))
                    Text(L10n.t("settings.dimCompactedDetail"))
                }
                .accessibilityIdentifier("settings.dimCompacted")
                Toggle(isOn: Binding(get: { preferences.autoDismissTasks }, set: { preferences.autoDismissTasks = $0 })) {
                    Text(L10n.t("settings.autoDismissTasks"))
                    Text(L10n.t("settings.autoDismissTasksDetail"))
                }
                .accessibilityIdentifier("settings.autoDismissTasks")
                Toggle(isOn: Binding(get: { preferences.reducedPreloadOnCellular }, set: { preferences.reducedPreloadOnCellular = $0 })) {
                    Text(L10n.t("settings.reducedPreloadOnCellular"))
                    Text(L10n.t("settings.reducedPreloadOnCellularDetail"))
                }
                    .accessibilityIdentifier("settings.reducedPreloadOnCellular")
                Toggle(isOn: Binding(get: { preferences.projectIconsFromGitHub }, set: { preferences.projectIconsFromGitHub = $0 })) {
                    Text(L10n.t("settings.projectIcons"))
                    Text(L10n.t("settings.projectIconsDetail"))
                }
                .accessibilityIdentifier("settings.projectIcons")
                // The Home list's grouping (the Mac's Sidebar setting; shared preference).
                Toggle(L10n.t("settings.showHomeFirst"), isOn: Binding(get: { preferences.showHomeFirst },
                                                                     set: { preferences.showHomeFirst = $0 }))
                    .accessibilityIdentifier("settings.showHomeFirst")
                Toggle(isOn: Binding(get: { preferences.groupProjects }, set: { preferences.groupProjects = $0 })) {
                    Text(L10n.t("settings.groupProjects"))
                    Text(L10n.t("settings.groupProjectsDetail"))
                }
                .accessibilityIdentifier("settings.groupProjects")
            }
        }
        .navigationTitle(PL10n.t("settings.appearance"))
    }
}

/// Tap the status (design: Connection › iPhone 2/2): every machine and how
/// it is reached, the hubs.
struct ConnectionSheet: View {
    let env: PhoneEnvironment
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        NavigationStack {
            List {
                MachineRoutesSection(machines: env.model.connection.machines, header: PL10n.t("settings.machines"))
                HubsSection(hubs: env.model.connection.hubs, header: PL10n.t("settings.hubs"))
            }
            .listStyle(.insetGrouped)
            .navigationTitle(PL10n.t("connection.title"))
            .navigationBarTitleDisplayMode(.inline)
            .toolbar { ToolbarItem(placement: .confirmationAction) { Button(PL10n.t("connection.done")) { dismiss() } } }
        }
        .presentationDetents([.medium, .large])
    }
}


/// Settings › App Icon: the three designs (the system's alternate icons;
/// Cursor is the primary). iOS confirms a change with its own alert.
struct PhoneAppIconPicker: View {
    let preference: AppIconPreference
    @State private var failure: String?
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 14) {
            ForEach(AppIconChoice.allCases) { c in
                let on = preference.value == c
                Button {
                    guard UIApplication.shared.supportsAlternateIcons else { return }
                    UIApplication.shared.setAlternateIconName(c.alternateIconName) { error in
                        Task { @MainActor in
                            if let error { failure = error.localizedDescription } else { failure = nil; preference.value = c }
                        }
                    }
                } label: {
                    VStack(spacing: 6) {
                        Image(c.previewImageName).resizable().interpolation(.high)
                            .frame(width: 60, height: 60)
                            .clipShape(RoundedRectangle(cornerRadius: 14, style: .continuous))
                            .padding(3)
                            .overlay(RoundedRectangle(cornerRadius: 17, style: .continuous)
                                .strokeBorder(theme.color(.link), lineWidth: on ? 2.5 : 0))
                        Text(c.title).font(.caption.weight(on ? .semibold : .regular)).foregroundStyle(theme.color(.text))
                    }
                    .frame(maxWidth: .infinity)
                }
                .buttonStyle(.plain)
                .accessibilityLabel(c.title)
                .accessibilityAddTraits(on ? .isSelected : [])
                .accessibilityIdentifier("settings.appIcon.\(c.rawValue)")
            }
        }
        .padding(.vertical, 4)
        .onAppear {
            // The system's icon is the truth (it survives a reinstall of the same build).
            let now = AppIconChoice(alternateIconName: UIApplication.shared.alternateIconName)
            if preference.value != now { preference.value = now }
        }
        if let failure { Text(failure).font(.caption).foregroundStyle(.secondary) }
    }
}
#endif
