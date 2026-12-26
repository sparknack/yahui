#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import ChatHost
import SharedUI
import SwiftUI
import TerminalKit

/// Settings' pages: on iPhone one pushed list (Machines and Appearance open their own page, the
/// rest are its sections); on iPad (and the Duo laid flat) the split view's sidebar
/// (`PadSettingsView`), each page beside it. A mobile client only: nothing here configures a
/// machine, a hub or an agent's data sources.
enum SettingsPage: String, CaseIterable, Identifiable, Hashable {
    case machines, tailnet, appearance, appIcon, terminal, newTabsAndPanes, accountUsage, paneDrops, thisDevice, security, debug, about
    var id: String { rawValue }

    /// Debug is listed once unlocked (the version tapped five times); Dragging Panes only with the window's
    /// panes (`window`), not the iPhone's one pane at a time; Tailscale only when the build has the node.
    static func shown(debug: Bool, window: Bool, tailnet: Bool) -> [SettingsPage] {
        allCases.filter { ($0 != .debug || debug) && ($0 != .paneDrops || window) && ($0 != .tailnet || tailnet) }
    }

    var title: String {
        switch self {
        case .machines: PL10n.t("settings.machines")
        case .tailnet: PL10n.t("settings.tailnet")
        case .appearance: PL10n.t("settings.appearance")
        case .appIcon: PL10n.t("settings.appIcon")
        case .terminal: PL10n.t("settings.terminal")
        case .newTabsAndPanes: PL10n.t("settings.newTabsAndPanes")
        case .accountUsage: L10n.t("settings.accountUsage")
        case .paneDrops: PaneDropSetting.sectionTitle
        case .thisDevice: PL10n.t("settings.thisDevice")
        case .security: PL10n.t("settings.security")
        case .debug: L10n.t("settings.debug")
        case .about: L10n.t("settings.about")
        }
    }

    var symbol: String {
        switch self {
        case .machines: "desktopcomputer"
        case .tailnet: "network"
        case .appearance: "paintbrush"
        case .appIcon: "app.badge"
        case .terminal: "terminal"
        case .newTabsAndPanes: "plus.rectangle.on.rectangle"
        case .accountUsage: "gauge.with.dots.needle.50percent"
        case .paneDrops: "rectangle.split.2x1"
        case .thisDevice: "ipad.and.iphone"
        case .security: "lock"
        case .debug: "ladybug"
        case .about: "info.circle"
        }
    }

    /// The page on its own (the iPad's detail column).
    @MainActor @ViewBuilder func page(env: PhoneEnvironment) -> some View {
        switch self {
        case .machines, .tailnet, .appearance, .newTabsAndPanes: ownPage(env: env)
        default:
            List { sectionContent(env: env) }
                .listStyle(.insetGrouped)
                .navigationTitle(title)
                .navigationBarTitleDisplayMode(.inline)
        }
    }

    /// The pages the iPhone's list links to (the others are sections of the list).
    static let ownPages: [SettingsPage] = [.machines, .tailnet, .appearance, .newTabsAndPanes]

    /// The page in the iPhone's list: a link to its own page (pushed by value: the stack's path names it, which
    /// the window's Settings opens on), or a section of the list.
    @MainActor @ViewBuilder func section(env: PhoneEnvironment) -> some View {
        if Self.ownPages.contains(self) {
            NavigationLink(title, value: self).accessibilityIdentifier("settings.\(rawValue)")
        } else {
            sectionContent(env: env)
        }
    }

    /// Machines, Tailscale, Appearance and New Tabs and Panes: pages of their own on both.
    @MainActor @ViewBuilder private func ownPage(env: PhoneEnvironment) -> some View {
        switch self {
        case .machines: MachinesView(env: env)
        case .tailnet: TailnetSettingsView(tailnet: env.tailnet)
        case .appearance: AppearanceView(preferences: env.model.preferences, herdrLinks: env.model.herdrLinks, window: env.showsWindow)
        case .newTabsAndPanes: AgentLaunchSettingsView(model: env.model)
        default: EmptyView()
        }
    }

    /// The other pages: one section each.
    @MainActor @ViewBuilder private func sectionContent(env: PhoneEnvironment) -> some View {
        switch self {
        case .appIcon:
            Section { PhoneAppIconPicker(preference: env.model.appIcon) } header: { Text(title) }
        case .terminal: TerminalSettingsSection(env: env)
        case .accountUsage:
            AccountUsageSettingsSection(model: env.model)
            UsageWidgetSettingsSection(model: env.model)
        case .paneDrops: PaneDropSettingsSection(preferences: env.model.preferences)
        case .thisDevice:
            Section { DeviceNameRow(env: env) } header: { Text(title) }
        case .security: SecuritySection(env: env)
        case .debug: DebugSwitchesSection(env: env)
        case .about: AboutSection(env: env)
        default: EmptyView()
        }
    }
}

/// Settings on iPhone (design: Settings › iPhone grouped lists): a sheet over Home (the lists' gear); Done or a swipe
/// down closes it.
struct SettingsView: View {
    let env: PhoneEnvironment

    var body: some View {
        NavigationStack(path: Binding(get: { env.settingsPath }, set: { env.settingsPath = $0 })) {
            List {
                SettingsPage.machines.section(env: env)
                if env.tailnet.offered { SettingsPage.tailnet.section(env: env) }
                SettingsPage.appearance.section(env: env)
                SettingsPage.appIcon.section(env: env)
                SettingsPage.terminal.section(env: env)
                Section { SettingsPage.newTabsAndPanes.section(env: env) }
                SettingsPage.accountUsage.section(env: env)
                SettingsPage.thisDevice.section(env: env)
                SettingsPage.security.section(env: env)
                if env.model.debug.unlocked { SettingsPage.debug.section(env: env) }
                SettingsPage.about.section(env: env)
            }
            .navigationTitle(PL10n.t("settings.title"))
            .navigationBarTitleDisplayMode(.inline)
            // A page pushed by value.
            .navigationDestination(for: SettingsPage.self) { $0.page(env: env) }
            .modifier(SettingsDone { env.settingsShown = false })
        }
    }
}

/// Settings' Done, on the page it opens on: in Settings' top bar, or, while the system keeps its bar on a side
/// (`ScreenPlaces.SideBar`), in that bar where the system stands the bar's first button (a pushed page's back button
/// stands there), and not in the top bar. A pushed page has no Done: its back button leads to it. The bar is the
/// root's reading, in the window's coordinates: a sheet over the root has its bar buttons in the same place.
struct SettingsDone: ViewModifier {
    let done: () -> Void
    @Environment(\.screenPlaces) private var places
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        let at = places.sideBar?.middles(1)?.first
        content
            .toolbar {
                if at == nil {
                    ToolbarItem(placement: .confirmationAction) {
                        Button(PL10n.t("pane.done"), action: done).accessibilityIdentifier("settings.done")
                    }
                }
            }
            .overlay {
                if let at {
                    GeometryReader { g in
                        // This view's origin in the window (a sheet stands inset in it), whose coordinates the bar is in.
                        let o = g.frame(in: .global).origin
                        Button(action: done) {
                            GlassCircle {
                                Image(systemName: "checkmark").font(.system(size: 17, weight: .semibold)).foregroundStyle(theme.color(.text))
                            }
                        }
                        .accessibilityLabel(PL10n.t("pane.done"))
                        .accessibilityIdentifier("settings.done")
                        .position(x: at.x - o.x, y: at.y - o.y)
                    }
                    .ignoresSafeArea()
                }
            }
    }
}

/// Settings on iPad and the Duo laid flat, as the system's Settings app lays it out: the pages in a
/// sidebar list, the chosen page beside it; the same pages as on iPhone. Presented over the
/// window from the sidebar's Settings button and the menu bar's Settings…; Done closes it.
struct PadSettingsView: View {
    let env: PhoneEnvironment
    let done: () -> Void

    var body: some View {
        // The chosen page is the environment's: Settings taken over from the iPhone's sheet opens on its page.
        let page = env.settingsPage
        NavigationSplitView {
            List(SettingsPage.shown(debug: env.model.debug.unlocked, window: env.showsWindow, tailnet: env.tailnet.offered),
                 selection: Binding(get: { env.settingsPage }, set: { env.settingsPage = $0 })) { p in
                NavigationLink(value: p) { Label(p.title, systemImage: p.symbol) }
                    .accessibilityIdentifier("settings.\(p.rawValue)")
            }
            .listStyle(.sidebar)
            .navigationTitle(PL10n.t("settings.title"))
        } detail: {
            NavigationStack {
                (page ?? .machines).page(env: env)
                    .modifier(SettingsDone(done: done))
            }
            // A new page starts at its top, not inside the last page's pushed screen.
            .id(page)
        }
        // Esc and ⌘. are Done, with a hardware keyboard.
        .closeKeys(PL10n.t("pane.done"), done)
    }
}

/// Settings › Terminal: the text size (the view's grid follows) and the Ghostty config.
struct TerminalSettingsSection: View {
    let env: PhoneEnvironment
    @Environment(\.theme) private var theme

    var body: some View {
        let s = env.model.terminalSettings
        Section {
            // The window's panes (iPad) take the Mac's range; the iPhone's single pane a smaller one.
            Stepper(value: Binding(get: { s.value.fontSize }, set: { s.value.fontSize = $0 }),
                    in: env.showsWindow ? TerminalPreferences.sizes : TerminalPreferences.phoneSizes, step: 1) {
                LabeledContent(PL10n.t("settings.terminalFontSize"), value: "\(Int(s.value.fontSize))")
            }
            .accessibilityIdentifier("settings.terminalFontSize")
            NavigationLink(L10n.t("settings.ghosttyConfig")) {
                List {
                    GhosttyConfigSection(settings: s,
                                         configText: { TerminalTheme.configText(for: theme, prefs: $0) },
                                         changes: GhosttyRuntime.configChanges(in:), check: GhosttyRuntime.rejectedLines(in:))
                }
                    .navigationTitle(L10n.t("settings.ghosttyConfig"))
                    .navigationBarTitleDisplayMode(.inline)
            }
            .accessibilityIdentifier("settings.ghosttyConfigPage")
        } header: { Text(PL10n.t("settings.terminal")) }
    }
}

/// Settings › Dragging Panes (the window's panes): the drops a runtime carries out with several of its own
/// commands, offered once switched on (`PaneDropSetting`).
struct PaneDropSettingsSection: View {
    let preferences: AppPreferences

    var body: some View {
        Section {
            ForEach(PaneDropSetting.allCases) { s in
                Toggle(isOn: Binding(get: { preferences.paneDrop(s) }, set: { preferences.setPaneDrop(s, $0) })) {
                    Text(s.title)
                    Text(s.detail)
                }
                .accessibilityIdentifier("settings.paneDrop.\(s.rawValue)")
            }
        } header: { Text(PaneDropSetting.sectionTitle) }
    }
}

/// Settings › Account Usage: a switch per agent the sources can read (`AccountUsageState.agents`, by their names), whether
/// this device shows its account usage (`AppPreferences.showsUsage`), and under a shown agent whose reading meters two or
/// more quota groups a switch per group (`AppPreferences.showsUsageGroup`), kept on this device and never synced. It configures
/// nothing on any machine (which machine reads an agent is the Mac's Settings › Agents); when no agent is read on any
/// machine, one line says so.
struct AccountUsageSettingsSection: View {
    let model: AppModel

    var body: some View {
        let info = model.accountUsage.info
        let preferences = model.preferences
        Section {
            ForEach(info.agents) { a in
                Toggle(isOn: Binding(get: { preferences.showsUsage(a.kind) }, set: { preferences.setUsageShown(a.kind, $0) })) {
                    Label { Text(a.name) } icon: { AgentMark(kind: a.kind, size: 22, tint: .text) }
                }
                .accessibilityIdentifier("settings.accountUsage.\(a.kind)")
                // Its quota groups (two or more), right under it while it is shown; the names under the agent's.
                if preferences.showsUsage(a.kind) {
                    ForEach(AccountUsageRules.groups(a), id: \.id) { g in
                        Toggle(isOn: Binding(get: { preferences.showsUsageGroup(a.kind, g.id) },
                                             set: { preferences.setUsageGroupShown(a.kind, g.id, $0) })) {
                            Label { Text(g.name) } icon: { Color.clear.frame(width: 22, height: 22) }
                        }
                        .accessibilityIdentifier("settings.accountUsage.\(a.kind).\(g.id)")
                    }
                }
            }
        } header: { Text(L10n.t("settings.accountUsage")) } footer: {
            if !info.agents.contains(where: { $0.assignment != nil }) { Text(PL10n.t("settings.accountUsage.notRead")) }
        }
    }
}

/// Settings › Security: ask for Face ID / Touch ID / the passcode when Yahui opens.
struct SecuritySection: View {
    let env: PhoneEnvironment

    var body: some View {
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
    }
}

/// Settings › Debug (hidden until the version number is tapped five times in a row, DebugSwitches).
struct DebugSwitchesSection: View {
    let env: PhoneEnvironment

    var body: some View {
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
        } header: { Text(L10n.t("settings.debug")) }
    }
}

/// Settings › About: the build: its version, its build number (when it was made) and the commit it is made from.
struct AboutSection: View {
    let env: PhoneEnvironment

    var body: some View {
        Section {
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
}

/// Settings › Machines: the machines the paired hubs serve, in the Machines
/// tab's order, dragged to reorder it; the hubs, Add Machine… (pair another
/// hub), and one Unpair per hub paired here, named by the hub (a machine hub a
/// Mac's directory gave goes with that Mac). Unpairing the last one leaves the
/// app not paired.
struct MachinesView: View {
    let env: PhoneEnvironment
    @State private var pairing = false
    @State private var unpairing: InviteSummary?

    var body: some View {
        let c = env.model.connection
        let sidebar = env.model.sidebar
        let machines = MachineOrder.sorted(c.machines, as: sidebar.tree.machines.compactMap(\.machineId))
        let paired = Pairing.pairedHubs(env.invites)
        List {
            MachineRoutesSection(machines: machines, header: PL10n.t("settings.machines")) { from, to in
                guard let m = MachineOrder.move(machines.map(\.id), from: from, to: to) else { return }
                sidebar.moveMachine(m.id, before: m.before)
            } versions: { m in
                MachineVersions.of(machine: m, name: env.model.machineName(m.id), runtimes: env.model.catalog.runtimes(m.id), hubs: c.hubs,
                                   device: UIDevice.current.userInterfaceIdiom == .pad ? .iPad : .iPhone)
            }
            Section {
                Button(PL10n.t("settings.addMachine")) { pairing = true }.accessibilityIdentifier("settings.addMachine")
            } footer: { Text(PL10n.t("settings.machinesFooter")) }
            HubsSection(hubs: c.hubs, header: PL10n.t("settings.hubs"))
            if !paired.isEmpty {
                Section {
                    ForEach(paired) { i in
                        Button(PL10n.t("settings.unpair", Pairing.hubName(i.gatewayId, hubs: c.hubs)), role: .destructive) { unpairing = i }
                            .accessibilityIdentifier("settings.unpair.\(i.gatewayId)")
                    }
                }
            }
        }
        .listStyle(.insetGrouped)
        // The machines' rows show their drag handles; nothing else here edits.
        .environment(\.editMode, .constant(.active))
        .navigationTitle(PL10n.t("settings.machines"))
        .sheet(isPresented: $pairing) { PairingView(env: env) }
        .confirmationDialog(unpairing.map { PL10n.t("settings.unpairTitle", Pairing.hubName($0.gatewayId, hubs: c.hubs)) } ?? "",
                            isPresented: Binding(get: { unpairing != nil }, set: { if !$0 { unpairing = nil } }),
                            titleVisibility: .visible, presenting: unpairing) { i in
            Button(PL10n.t("settings.unpair", Pairing.hubName(i.gatewayId, hubs: c.hubs)), role: .destructive) {
                unpairing = nil
                env.unpair(gatewayId: i.gatewayId)
            }
            .accessibilityIdentifier("settings.unpair.confirm")
        } message: { i in
            let name = Pairing.hubName(i.gatewayId, hubs: c.hubs)
            Text(PL10n.t(paired.count == 1 ? "settings.unpairLastMessage" : "settings.unpairMessage", name))
        }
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
/// Mac's storage key; Sidebar: Row density, the Home list's grouping, Show backends (and, in
/// the iPad's window, whether the inspector opens with it); Chat: the chat's
/// toggles (the shared `AppPreferences`, the Mac's wording).
struct AppearanceView: View {
    let preferences: AppPreferences
    let herdrLinks: HerdrLinkPreference
    /// The iPad's window (and the Duo laid flat): it has an inspector.
    var window = false
    @AppStorage(ThemePreference.storageKey) private var preference = ThemePreference.system

    var body: some View {
        List {
            Picker(PL10n.t("settings.theme"), selection: $preference) {
                Text(PL10n.t("settings.theme.system")).tag(ThemePreference.system)
                ForEach(Theme.all) { t in Text(t.name).tag(t.id) }
            }
            .pickerStyle(.inline)
            // What draws the chat: the iPhone's pane and every chat plate of the iPad; Show frame rate only while ZeroKit
            // draws it.
            Section(L10n.t("settings.renderer")) {
                Picker(L10n.t("settings.renderer"), selection: Binding(get: { preferences.renderingEngine },
                                                                       set: { preferences.renderingEngine = $0 })) {
                    ForEach(RenderingEngine.allCases) { Text($0.name).tag($0) }
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("settings.renderer")
                if preferences.renderingEngine == .zerokit {
                    Toggle(L10n.t("settings.showFrameRate"), isOn: Binding(get: { preferences.showFrameRate },
                                                                         set: { preferences.showFrameRate = $0 }))
                        .accessibilityIdentifier("settings.showFrameRate")
                }
            }
            Section(L10n.t("settings.sectionSidebar")) {
                // The Home lists (the iPad's sidebar) and the inspector's Files and Changes rows.
                Picker(PL10n.t("settings.rowDensity"), selection: Binding(get: { preferences.rowDensity },
                                                                          set: { preferences.rowDensity = $0 })) {
                    ForEach(RowDensity.allCases) { Text(PL10n.t("settings.rowDensity.\($0.rawValue)")).tag($0) }
                }
                .pickerStyle(.segmented)
                .accessibilityIdentifier("settings.rowDensity")
                // The Home list's grouping (the Mac's Sidebar settings; shared preferences).
                Toggle(L10n.t("settings.showHomeFirst"), isOn: Binding(get: { preferences.showHomeFirst },
                                                                     set: { preferences.showHomeFirst = $0 }))
                    .accessibilityIdentifier("settings.showHomeFirst")
                // A machine's runtime after its name (`AppPreferences.shownRuntime`).
                Toggle(L10n.t("settings.showBackends"), isOn: Binding(get: { preferences.showBackends },
                                                                    set: { preferences.showBackends = $0 }))
                    .accessibilityIdentifier("settings.showBackends")
                Toggle(isOn: Binding(get: { preferences.groupProjects }, set: { preferences.groupProjects = $0 })) {
                    Text(L10n.t("settings.groupProjects"))
                    Text(L10n.t("settings.groupProjectsDetail"))
                }
                .accessibilityIdentifier("settings.groupProjects")
                if window {
                    Toggle(L10n.t("settings.showInspectorOnLaunch"), isOn: Binding(get: { preferences.showInspectorOnLaunch },
                                                                                 set: { preferences.showInspectorOnLaunch = $0 }))
                        .accessibilityIdentifier("settings.showInspectorOnLaunch")
                }
            }
            Section(L10n.t("settings.sectionChat")) {
                Toggle(L10n.t("settings.hideInputOfMutedPanes"), isOn: Binding(get: { preferences.hideInputOfMutedPanes }, set: { preferences.hideInputOfMutedPanes = $0 }))
                    .accessibilityIdentifier("settings.hideInputOfMutedPanes")
                if window {
                    Toggle(L10n.t("settings.showInputOnlyInFocusedPane"), isOn: Binding(get: { preferences.showInputOnlyInFocusedPane }, set: { preferences.showInputOnlyInFocusedPane = $0 }))
                        .accessibilityIdentifier("settings.showInputOnlyInFocusedPane")
                }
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
                Toggle(L10n.t("settings.askBeforeHerdrJump"), isOn: Binding(get: { herdrLinks.asksBeforeJumping },
                                                                          set: { herdrLinks.asksBeforeJumping = $0 }))
                    .accessibilityIdentifier("settings.askBeforeHerdrJump")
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
        .closeKeys(PL10n.t("connection.done")) { dismiss() }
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
