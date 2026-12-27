#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import ChatHost
import DesignSystem
import PaneLayout
import SharedUI
import SwiftUI
import TerminalKit

/// The Settings window (settings-*): a sidebar of pages over
/// grouped forms. Pages in the spec's order: Appearance (theme tiles, the
/// sidebar's glass and toggles), Machines (read-only), Devices and Hub
/// (the app's own hub: pairing, revocation, listener, Stop/Start, Start at
/// login; Devices.swift), Shortcuts (the
/// one registry), Terminal (the spec's "libghostty" page), Connection,
/// Updates (the Mac only). The spec's General and Usage pages have no design or data yet.
public struct SettingsView: View {
    let shell: Shell
    @State private var page: Page? = .appearance
    #if os(macOS)
    /// One more at each click on a page: the page list's key view takes the keyboard (`SettingsPageListKeys`).
    @State private var listKeyboardClaims = 0
    #else
    @FocusState private var navFocused: Bool
    #endif

    public init(shell: Shell) { self.shell = shell }

    private var model: AppModel { shell.model }

    enum Page: String, CaseIterable, Identifiable {
        case appearance, agents, machines, devices, remoteAccess, hub, shortcuts, terminal, connection, updates
        var id: String { rawValue }
        /// The pages listed: Updates only on the Mac (the iPhone and iPad update from the App Store).
        static var shown: [Page] {
            #if os(macOS)
            allCases
            #else
            allCases.filter { $0 != .updates }
            #endif
        }
        var title: String { L10n.t("settings.\(rawValue)") }
        var symbol: String {
            switch self {
            case .appearance: "paintbrush"
            case .agents: "sparkles"
            case .machines: "desktopcomputer"
            case .devices: "iphone"
            case .remoteAccess: "network"
            case .hub: "server.rack"
            case .shortcuts: "keyboard"
            case .terminal: "terminal"
            case .connection: "globe"
            case .updates: "arrow.down.circle"
            }
        }
    }

    /// The page `by` pages from `page` (↑: -1, ↓: 1), within the list.
    static func page(_ page: Page?, steppedBy by: Int) -> Page {
        let all = Page.shown, i = all.firstIndex(of: page ?? .appearance) ?? 0
        return all[max(0, min(all.count - 1, i + by))]
    }

    public var body: some View {
        NavigationSplitView {
            // Plain rows, not a `List`: SwiftUI's outline list drew nothing here on macOS 27.2.
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(Page.shown) { p in
                        SettingsNavRow(page: p, selected: (page ?? .appearance) == p) {
                            page = p
                            #if os(macOS)
                            listKeyboardClaims += 1
                            #else
                            navFocused = true
                            #endif
                        }
                    }
                }
                .padding(.horizontal, 10)
                .padding(.vertical, 6)
            }
            // ↑ / ↓ step through the pages once the list has the keyboard (a click on a page gives it).
            #if os(macOS)
            // An AppKit key view behind the list: SwiftUI's focus (`.focusable()`) never reached the list in a
            // Settings window opened again (its window and views are kept between openings; a click there left
            // the window itself the first responder, and ↓ did nothing).
            .background(SettingsPageListKeys(claims: listKeyboardClaims) { by in page = Self.page(page, steppedBy: by) })
            #else
            .focusable()
            .focused($navFocused)
            .focusEffectDisabled()
            .onKeyPress(.upArrow) { page = Self.page(page, steppedBy: -1); return .handled }
            .onKeyPress(.downArrow) { page = Self.page(page, steppedBy: 1); return .handled }
            #endif
            .navigationSplitViewColumnWidth(min: DesignTokens.Layout.macSettingsSidebarMin,
                                            ideal: DesignTokens.Layout.macSettingsSidebarIdeal,
                                            max: DesignTokens.Layout.macSettingsSidebarMax)
            .toolbar(removing: .sidebarToggle)
        } detail: {
            Group {
                switch page ?? .appearance {
                case .appearance: AppearancePage(preferences: model.preferences, appIcon: model.appIcon, model: model)
                case .agents: AgentsPage(model: model)
                case .machines: MachinesPage(model: model)
                case .devices: DevicesOrNone(model: model)
                case .remoteAccess: RemoteAccessOrNone(model: model)
                case .hub: HubOrNone(model: model)
                case .shortcuts: ShortcutsPage(store: model.shortcuts)
                case .terminal: TerminalPage(settings: model.terminalSettings)
                case .connection: ConnectionPage(shell: shell)
                case .updates: UpdatesPage(model: model)
                }
            }
            .navigationTitle((page ?? .appearance).title)
            .debugFrame("settings-page")
        }
        .frame(minWidth: DesignTokens.Layout.macSettingsWindowMinWidth, idealWidth: DesignTokens.Layout.macSettingsWindowIdealWidth,
               minHeight: DesignTokens.Layout.macSettingsWindowMinHeight, idealHeight: DesignTokens.Layout.macSettingsWindowIdealHeight)
        .yahuiThemeRoot()
        .onAppear { takeRequestedPage() }
        .onChange(of: model.settingsPage) { _, _ in takeRequestedPage() }
        .debugFrame("settings")
    }

    private func takeRequestedPage() {
        if let p = model.settingsPage { page = Page(rawValue: p) ?? .appearance; model.settingsPage = nil }
    }
}

/// Settings › Appearance (settings-appearance): Theme as three preview
/// tiles, then Pane background with, directly under it, the selected
/// option's control (Glass appearance with Liquid Glass, Opacity with
/// Translucent; the iPad: Glass appearance alone); the Mac: Renderer (Web,
/// ZeroKit) with Show frame rate under it while ZeroKit is chosen, then App Icon; Sidebar: Show agent
/// status, Show right sidebar on launch; Dragging Panes: the three composed
/// drops (on by default); Chat: Show items Yahui can't display (off by
/// default; the chat pages follow at once). Every window follows at once.
/// The design's Transcript toggles (text size, Collapse finished work) are
/// not built.
private struct AppearancePage: View {
    let preferences: AppPreferences
    let appIcon: AppIconPreference
    let model: AppModel
    @AppStorage(ThemePreference.storageKey) private var theme = ThemePreference.system
    @AppStorage(GlassAppearance.storageKey) private var glass = GlassAppearance.default
    @AppStorage(PaneBackground.storageKey) private var paneBackground = PaneBackground.Option.default
    @AppStorage(PaneBackground.opacityStorageKey) private var paneOpacity = PaneBackground.defaultOpacity

    var body: some View {
        Form {
            Section(L10n.t("settings.sectionTheme")) {
                HStack(spacing: DesignTokens.Layout.macThemeTileSpacing) {
                    ThemeTile(id: ThemePreference.system, title: L10n.t("settings.themeSystem"), selection: $theme)
                    ThemeTile(id: Theme.systemLightID, title: L10n.t("settings.themeLight"), selection: $theme)
                    ThemeTile(id: Theme.systemDarkID, title: L10n.t("settings.themeDark"), selection: $theme)
                }
                .padding(DesignTokens.Layout.macThemeTilePadding)
                .debugFrame("settings-theme")
                ForEach(PaneBackground.settingsRows(paneBackground), id: \.self) { row in
                    switch row {
                    case .picker:
                        Picker(L10n.t("settings.paneBackground"), selection: $paneBackground) {
                            ForEach(PaneBackground.Option.allCases) { Text(L10n.t("settings.paneBackground.\($0.rawValue)")).tag($0) }
                        }
                        .pickerStyle(.segmented)
                        .debugFrame("settings-pane-background")
                    case .glassAppearance:
                        Picker(L10n.t("settings.glass"), selection: $glass) {
                            ForEach(GlassAppearance.allCases) { Text($0.name).tag($0) }
                        }
                        .pickerStyle(.segmented)
                        .debugFrame("settings-glass")
                    case .opacity:
                        PaneOpacityRow(value: $paneOpacity)
                            .debugFrame("settings-pane-opacity")
                    }
                }
            }
            #if os(macOS)
            // What draws the chat panes and the file viewer; Show frame rate only while ZeroKit draws them.
            Section {
                Picker(L10n.t("settings.renderer"), selection: Binding(get: { preferences.renderingEngine },
                                                                       set: { preferences.renderingEngine = $0 })) {
                    ForEach(RenderingEngine.allCases) { Text($0.name).tag($0) }
                }
                .pickerStyle(.segmented)
                .debugFrame("settings-renderer")
                if preferences.renderingEngine == .zerokit {
                    Toggle(L10n.t("settings.showFrameRate"), isOn: Binding(get: { preferences.showFrameRate },
                                                                         set: { preferences.showFrameRate = $0 }))
                        .debugFrame("settings-show-frame-rate")
                }
            }
            Section {
                AppIconPicker(preference: appIcon)
                    .debugFrame("settings-app-icon")
            } header: {
                Text(L10n.t("settings.appIcon"))
            } footer: {
                Text(L10n.t("settings.appIconDetail")).foregroundStyle(.secondary)
            }
            #endif
            Section(L10n.t("settings.sectionSidebar")) {
                Toggle(L10n.t("settings.showAgentStatus"), isOn: Binding(get: { preferences.showAgentStatus },
                                                                       set: { preferences.showAgentStatus = $0 }))
                    .debugFrame("settings-agent-status")
                Toggle(isOn: Binding(get: { preferences.showMachineResources },
                                     set: { preferences.showMachineResources = $0 })) {
                    Text(L10n.t("settings.showMachineResources"))
                    Text(L10n.t("settings.showMachineResourcesDetail"))
                }
                .debugFrame("settings-machine-resources")
                Toggle(L10n.t("settings.showInspectorOnLaunch"), isOn: Binding(get: { preferences.showInspectorOnLaunch },
                                                                             set: { preferences.showInspectorOnLaunch = $0 }))
                Toggle(L10n.t("settings.showSidebarOnHover"), isOn: Binding(get: { preferences.showSidebarOnHover },
                                                                          set: { preferences.showSidebarOnHover = $0 }))
                Toggle(L10n.t("settings.showHomeFirst"), isOn: Binding(get: { preferences.showHomeFirst },
                                                                     set: { preferences.showHomeFirst = $0 }))
                    .debugFrame("settings-home-first")
                Toggle(L10n.t("settings.showBackends"), isOn: Binding(get: { preferences.showBackends },
                                                                    set: { preferences.showBackends = $0 }))
                    .debugFrame("settings-show-backends")
                Toggle(isOn: Binding(get: { preferences.groupProjects }, set: { preferences.groupProjects = $0 })) {
                    Text(L10n.t("settings.groupProjects"))
                    Text(L10n.t("settings.groupProjectsDetail"))
                }
                .debugFrame("settings-group-projects")
                if model.sidebar.groupsOffered { GroupHomePicker(model: model) }
            }
            // Drops the runtime carries out in several steps (`PaneDropSetting`): offered only while on.
            Section(PaneDropSetting.sectionTitle) {
                ForEach(PaneDropSetting.allCases) { s in
                    Toggle(isOn: Binding(get: { preferences.paneDrop(s) }, set: { preferences.setPaneDrop(s, $0) })) {
                        Text(s.title)
                        Text(s.detail)
                    }
                    .debugFrame("settings-pane-drop:\(s.rawValue)")
                }
            }
            Section(L10n.t("settings.sectionChat")) {
                MarkdownThemePicker(preferences: preferences)
                Toggle(L10n.t("settings.hideInputOfMutedPanes"), isOn: Binding(get: { preferences.hideInputOfMutedPanes }, set: { preferences.hideInputOfMutedPanes = $0 }))
                    .accessibilityIdentifier("settings.hideInputOfMutedPanes")
                #if os(iOS)
                Toggle(L10n.t("settings.showInputOnlyInFocusedPane"), isOn: Binding(get: { preferences.showInputOnlyInFocusedPane }, set: { preferences.showInputOnlyInFocusedPane = $0 }))
                    .accessibilityIdentifier("settings.showInputOnlyInFocusedPane")
                #endif
                #if os(macOS)
                Picker(L10n.t("settings.messageWidth"), selection: Binding(get: { preferences.messageWidth }, set: { preferences.messageWidth = $0 })) {
                    ForEach(MessageWidth.allCases) { Text($0.name).tag($0) }
                }
                .pickerStyle(.segmented)
                .debugFrame("settings-message-width")
                #endif
                Toggle(isOn: Binding(get: { preferences.showUnrenderable }, set: { preferences.showUnrenderable = $0 })) {
                    Text(L10n.t("settings.showUnrenderable"))
                    Text(L10n.t("settings.showUnrenderableDetail"))
                }
                .debugFrame("settings-show-unrenderable")
                Toggle(L10n.t("settings.showHooks"), isOn: Binding(get: { preferences.showHooks }, set: { preferences.showHooks = $0 }))
                    .debugFrame("settings-show-hooks")
                Toggle(isOn: Binding(get: { preferences.showMessageTimes }, set: { preferences.showMessageTimes = $0 })) {
                    Text(L10n.t("settings.showMessageTimes"))
                    Text(L10n.t("settings.showMessageTimesDetail"))
                }
                .debugFrame("settings-show-message-times")
                Toggle(isOn: Binding(get: { preferences.keepInnerScroll }, set: { preferences.keepInnerScroll = $0 })) {
                    Text(L10n.t("settings.keepInnerScroll"))
                    Text(L10n.t("settings.keepInnerScrollDetail"))
                }
                .debugFrame("settings-keep-inner-scroll")
                Toggle(isOn: Binding(get: { preferences.scrollToBottomOnSend }, set: { preferences.scrollToBottomOnSend = $0 })) {
                    Text(L10n.t("settings.scrollToBottomOnSend"))
                    Text(L10n.t("settings.scrollToBottomOnSendDetail"))
                }
                .debugFrame("settings-scroll-on-send")
                Toggle(isOn: Binding(get: { preferences.showCopyFinal }, set: { preferences.showCopyFinal = $0 })) {
                    Text(L10n.t("settings.showCopyFinal"))
                    Text(L10n.t("settings.showCopyFinalDetail"))
                }
                .debugFrame("settings-copy-final")
                // The second copy of one selection gives plain text only where ZeroKit draws the chat.
                Toggle(isOn: Binding(get: { preferences.copyMarkdown }, set: { preferences.copyMarkdown = $0 })) {
                    Text(L10n.t("settings.copyMarkdown"))
                    if preferences.renderingEngine == .zerokit { Text(L10n.t("settings.copyMarkdownDetail")) }
                }
                .debugFrame("settings-copy-markdown")
                Toggle(L10n.t("settings.askBeforeHerdrJump"), isOn: Binding(get: { model.herdrLinks.asksBeforeJumping },
                                                                          set: { model.herdrLinks.asksBeforeJumping = $0 }))
                    .debugFrame("settings-herdr-jump-ask")
                Toggle(isOn: Binding(get: { preferences.dimCompacted }, set: { preferences.dimCompacted = $0 })) {
                    Text(L10n.t("settings.dimCompacted"))
                    Text(L10n.t("settings.dimCompactedDetail"))
                }
                .debugFrame("settings-dim-compacted")
                Toggle(isOn: Binding(get: { preferences.autoDismissTasks }, set: { preferences.autoDismissTasks = $0 })) {
                    Text(L10n.t("settings.autoDismissTasks"))
                    Text(L10n.t("settings.autoDismissTasksDetail"))
                }
                .debugFrame("settings-auto-dismiss-tasks")
                Toggle(isOn: Binding(get: { preferences.reducedPreloadOnCellular }, set: { preferences.reducedPreloadOnCellular = $0 })) {
                    Text(L10n.t("settings.reducedPreloadOnCellular"))
                    Text(L10n.t("settings.reducedPreloadOnCellularDetail"))
                }
                    .debugFrame("settings-reduced-preload")
                Toggle(isOn: Binding(get: { preferences.projectIconsFromGitHub }, set: { preferences.projectIconsFromGitHub = $0 })) {
                    Text(L10n.t("settings.projectIcons"))
                    Text(L10n.t("settings.projectIconsDetail"))
                }
                .debugFrame("settings-project-icons")
            }
            // The file panel (docs/01-overview/01.04): whose row of open files.
            Section(L10n.t("inspector.files")) {
                Picker(selection: Binding(get: { model.filePanel.ownership }, set: { o in
                    let ref = model.window.selectedWorkspace
                    model.filePanel.setOwnership(o, machineId: ref?.machineId, workspaceId: ref?.workspaceId,
                                                 tabId: model.displayedTab?.id, tabsOfWorkspace: model.tabs.map(\.id))
                })) {
                    Text(L10n.t("settings.fileTabsOwner.tab")).tag(FileTabsOwnership.tab)
                    Text(L10n.t("settings.fileTabsOwner.workspace")).tag(FileTabsOwnership.workspace)
                } label: {
                    Text(L10n.t("settings.fileTabsOwner"))
                    Text(L10n.t("settings.fileTabsOwner.caption"))
                }
                .debugFrame("settings-file-tabs-owner")
            }
        }
        .formStyle(.grouped)
        .debugFrame("settings-appearance")
    }
}

/// Settings › Appearance › Opacity (the Translucent pane background): a slider and its value as a
/// percentage, which takes the widest value's room so the slider keeps its length.
private struct PaneOpacityRow: View {
    @Binding var value: Double

    var body: some View {
        let percent = FloatingPointFormatStyle<Double>.Percent().precision(.fractionLength(0))
        LabeledContent(L10n.t("settings.paneOpacity")) {
            HStack {
                Slider(value: $value, in: PaneBackground.opacityRange, step: 0.01)
                Text(PaneBackground.opacityRange.upperBound, format: percent)
                    .hidden()
                    .overlay(alignment: .trailing) { Text(PaneBackground.opacitySetting(value), format: percent) }
                    .monospacedDigit()
            }
        }
    }
}

private struct MarkdownThemePicker: View {
    let preferences: AppPreferences
    @Environment(\.theme) private var theme

    private func ink(_ value: Int?, fallback: Color = .primary) -> Color {
        guard let value else { return fallback }
        return Color(.sRGB, red: Double(value >> 16) / 255, green: Double((value >> 8) & 255) / 255,
                     blue: Double(value & 255) / 255)
    }

    var body: some View {
        let colors = preferences.markdownTheme.palette(dark: theme.appearance == .dark)
        VStack(alignment: .leading, spacing: 8) {
            Picker(L10n.t("settings.markdownTheme"), selection: Binding(
                get: { preferences.markdownTheme }, set: { preferences.markdownTheme = $0 }
            )) {
                ForEach(MarkdownTheme.allCases) { Text($0.name).tag($0) }
            }
            .pickerStyle(.menu)
            .debugFrame("settings-markdown-theme")
            ViewThatFits(in: .horizontal) {
                sample(colors)
                sample(colors).font(.caption)
            }
            Text(L10n.t("settings.markdownTheme.detail")).font(.caption).foregroundStyle(.secondary)
        }
    }

    private func sample(_ colors: MarkdownTheme.Palette?) -> some View {
        HStack(spacing: 10) {
            Text(L10n.t("settings.markdownTheme.heading")).bold().foregroundStyle(ink(colors?.heading(1)))
            Text(L10n.t("settings.markdownTheme.bold")).bold().foregroundStyle(ink(colors?.strong))
            Text(L10n.t("settings.markdownTheme.italic")).italic().foregroundStyle(ink(colors?.emphasis))
            Text(L10n.t("settings.markdownTheme.code")).monospaced().foregroundStyle(ink(colors?.code))
                .padding(.horizontal, 4).background(theme.color(.code), in: RoundedRectangle(cornerRadius: 4))
            Text(L10n.t("settings.markdownTheme.link")).underline().foregroundStyle(ink(colors?.link, fallback: theme.color(.link)))
        }
        .accessibilityElement(children: .combine)
    }
}

/// A theme preview: the window ground, a sidebar and a plate; System is split
/// light/dark. The selected tile gets a 3 pt accent ring and a semibold label.
/// Settings › Sidebar › Keep New Groups On: Automatic (with the machine it picks now) or a machine
/// that can keep Workspace Groups. Mac and iPad.
private struct GroupHomePicker: View {
    let model: AppModel

    var body: some View {
        let chosen = model.sidebar.preferences.groupHome
        let tree = model.sidebar.shape
        let choices = GroupEditing.homeChoices(machines: model.connection.machines, order: tree.machines.compactMap(\.machineId),
                                               groups: tree.groups, groupHome: tree.groupHome, chosen: chosen,
                                               machineName: { model.machineName($0) })
        let automatic = chosen == nil
            ? tree.groupHome.map { L10n.t("settings.groupHome.automaticOn", model.machineName($0)) }
            : nil
        Picker(L10n.t("settings.groupHome"), selection: Binding(get: { chosen }, set: { model.sidebar.setGroupHome($0) })) {
            Text(automatic ?? L10n.t("settings.groupHome.automatic")).tag(String?.none)
            ForEach(choices) { Text($0.label).tag(Optional($0.id)) }
        }
        .debugFrame("settings-group-home")
    }
}

private struct ThemeTile: View {
    let id: String
    let title: String
    @Binding var selection: String
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        let on = selection == id
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.option)
        Button { selection = id } label: {
            VStack(spacing: Layout.macThemeTileLabelSpacing) {
                Group {
                    if id == ThemePreference.system {
                        HStack(spacing: 0) {
                            preview(Theme.named(Theme.systemLightID) ?? theme)
                            preview(Theme.named(Theme.systemDarkID) ?? theme)
                        }
                    } else {
                        preview(Theme.named(id) ?? theme)
                    }
                }
                .frame(height: Layout.macThemeTileHeight)
                .clipShape(shape)
                .overlay(shape.strokeBorder(theme.color(.nativeThemeTileBorder), lineWidth: 1))
                .overlay(shape.inset(by: -Layout.macThemeTileRing / 2)
                    .stroke(on ? theme.color(.nativeAccent) : .clear, lineWidth: Layout.macThemeTileRing))
                Text(title).font(.yahui(.macBody)).fontWeight(on ? .semibold : .regular)
                    .foregroundStyle(theme.color(.nativeText))
            }
            .frame(maxWidth: .infinity)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(on ? .isSelected : [])
        .debugFrame("theme-tile:\(id)")
    }

    private func preview(_ t: Theme) -> some View {
        HStack(spacing: Layout.macThemeTileInset) {
            RoundedRectangle(cornerRadius: 5).fill(t.color(.nativeThemeTileSidebar))
                .frame(width: Layout.macThemeTileSidebar)
            VStack(alignment: .leading, spacing: Layout.macThemeTileLineSpacing) {
                Capsule().fill(t.color(.nativeThemeTileLine)).frame(height: Layout.macThemeTileLine)
                Capsule().fill(t.color(.nativeThemeTileLine)).frame(width: Layout.macThemeTileLineShort, height: Layout.macThemeTileLine)
                Spacer(minLength: 0)
            }
            .padding(Layout.macThemeTileLinePadding)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(RoundedRectangle(cornerRadius: 5).fill(t.color(.nativeThemeTilePlate)))
        }
        .padding(Layout.macThemeTileInset)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(t.color(.nativeThemeTileGround))
    }
}

/// Settings › Agents (kept on this device): whether a new workspace, tab or
/// pane offers the agent choice or opens a shell, and per agent whether it is
/// offered and its YOLO default (a checkbox only for agents whose launchers
/// have YOLO arguments). The rows' order is the tiles' order: a row dragged
/// onto another takes its place, and a row's menu has Move Up and Move Down.
/// (`onMove` in a grouped `Form` gives the Mac no drag.)
private struct AgentsPage: View {
    let model: AppModel
    @Environment(\.theme) private var theme
    /// The row a dragged row is over.
    @State private var dropTarget: String?

    /// A switch's width (iPad: the touch switch is wider).
    #if os(macOS)
    private static let column: CGFloat = 38
    #else
    private static let column: CGFloat = 56
    #endif

    var body: some View {
        let store = model.launches
        let rows = model.agentSettingsRows()
        let order = rows.map(\.id)
        Form {
            Section {
                Picker(L10n.t("settings.agents.newCreates"), selection: Binding(get: { store.settings.chooseAgent },
                                                                                set: { store.settings.chooseAgent = $0 })) {
                    Text(L10n.t("settings.agents.shell")).tag(false)
                    Text(L10n.t("settings.agents.choose")).tag(true)
                }
                .pickerStyle(.segmented)
                .debugFrame("settings-agents-mode")
            }
            Section {
                ForEach(rows) { row in
                    HStack(spacing: 10) {
                        AgentMark(kind: row.isShell ? nil : row.id, size: 18, tint: .nativeText)
                        Text(row.name)
                        Spacer()
                        Group {
                            if !row.yoloArgs.isEmpty {
                                Toggle(L10n.t("settings.agents.yolo"), isOn: Binding(get: { row.entry.yolo },
                                                                                      set: { v in store.settings.update(row.id) { $0.yolo = v } }))
                                    .labelsHidden()
                                    #if os(macOS)
                                    .toggleStyle(.checkbox)
                                    #endif
                                    .help(row.yoloArgs.joined(separator: " "))
                            }
                        }
                        .frame(width: Self.column)
                        Toggle(L10n.t("settings.agents.offer"), isOn: Binding(get: { row.entry.offered },
                                                                              set: { v in store.settings.update(row.id) { $0.offered = v } }))
                            .labelsHidden()
                            .toggleStyle(.switch)
                            .frame(width: Self.column)
                    }
                    .contentShape(Rectangle())
                    .draggable(row.id)
                    .dropDestination(for: String.self) { dropped, _ in
                        guard let agent = dropped.first, agent != row.id, order.contains(agent) else { return false }
                        store.settings.move(agent, onto: row.id, in: order)
                        return true
                    } isTargeted: { dropTarget = $0 ? row.id : (dropTarget == row.id ? nil : dropTarget) }
                    .background(RoundedRectangle(cornerRadius: 5)
                        .fill(dropTarget == row.id ? theme.color(.nativeHoverFill) : .clear)
                        .padding(-4))
                    .contextMenu {
                        Button(L10n.t("command.moveWorkspaceUp")) { store.settings.move(row.id, by: -1, in: order) }
                            .disabled(row.id == order.first)
                        Button(L10n.t("command.moveWorkspaceDown")) { store.settings.move(row.id, by: 1, in: order) }
                            .disabled(row.id == order.last)
                    }
                    .debugFrame("settings-agent:\(row.id)")
                }
            } header: {
                HStack {
                    Text(L10n.t("settings.agents.offer"))
                    Spacer()
                    Text(L10n.t("settings.agents.yolo")).frame(width: Self.column)
                    Color.clear.frame(width: Self.column, height: 1)
                }
            }
            AccountUsageSections(store: model.accountUsage, preferences: model.preferences, machineName: { [model] in model.machineName($0) })
        }
        .formStyle(.grouped)
    }
}

/// Settings › Agents › Account Usage (protocol/account-usage.md): per agent
/// the one machine that reads its subscription quota (Off or a machine) and
/// how often; per machine its tokscale (version, or its state or error); the
/// version in force with Update when a newer one is out; Check Now. The
/// agents are the ones the sources say they can read. Under an agent whose
/// reading meters two or more quota groups, a switch per group: shown on this
/// Mac (device-local, also on a device that may not write the settings).
private struct AccountUsageSections: View {
    let store: AccountUsageStore
    let preferences: AppPreferences
    /// A machine's name (`AppModel.machineName`).
    let machineName: (String) -> String
    @Environment(\.theme) private var theme

    var body: some View {
        let info = store.info
        Section(L10n.t("settings.accountUsage")) {
            if info.agents.isEmpty {
                Text(L10n.t("settings.accountUsage.none")).foregroundStyle(theme.color(.nativeSecondary))
            }
            ForEach(info.agents) { a in
                HStack(spacing: 10) {
                    AgentMark(kind: a.kind, size: 18, tint: .nativeText)
                    Text(a.name)
                    Spacer()
                    Picker(a.name, selection: Binding(get: { a.assignment?.machineId ?? "" },
                                                      set: { store.assign(a.kind, machineId: $0.isEmpty ? nil : $0) })) {
                        Text(L10n.t("settings.accountUsage.off")).tag("")
                        ForEach(AccountUsageRules.machineOptions(info, agent: a.kind, machineName: machineName), id: \.id) { o in
                            Text(o.label).tag(o.id)
                        }
                    }
                    .labelsHidden()
                    .fixedSize()
                    .debugFrame("settings-account-usage-machine:\(a.kind)")
                    Picker(a.name, selection: Binding(get: { a.assignment?.intervalS ?? AccountUsageRules.intervals[2] },
                                                      set: { store.setInterval(a.kind, seconds: $0) })) {
                        ForEach(AccountUsageRules.intervalOptions(current: a.assignment?.intervalS), id: \.self) {
                            Text(AccountUsageRules.intervalText($0)).tag($0)
                        }
                    }
                    .labelsHidden()
                    .fixedSize()
                    .disabled(a.assignment == nil)
                    .debugFrame("settings-account-usage-interval:\(a.kind)")
                }
                .disabled(!info.writable)
                .debugFrame("settings-account-usage:\(a.kind)")
                ForEach(AccountUsageRules.groups(a), id: \.id) { g in
                    Toggle(isOn: Binding(get: { preferences.showsUsageGroup(a.kind, g.id) },
                                         set: { preferences.setUsageGroupShown(a.kind, g.id, $0) })) {
                        Text(g.name)
                    }
                    .toggleStyle(.switch)
                    .debugFrame("settings-account-usage-group:\(a.kind):\(g.id)")
                    .padding(.leading, 18 + 10)   // under the agent's name: after its mark and the row's spacing
                }
            }
        }
        if !info.machines.isEmpty {
            Section(L10n.t("settings.accountUsage.tool")) {
                ForEach(info.machines) { m in
                    HStack {
                        Text(machineName(m.machineId))
                        Spacer()
                        Text(AccountUsageRules.toolText(m.tool))
                            .foregroundStyle(theme.color(AccountUsageRules.toolFailed(m.tool) ? .danger : .nativeSecondary))
                            .textSelection(.enabled)
                    }
                    .opacity(m.reachable ? 1 : 0.5)
                    .debugFrame("settings-account-usage-tool:\(m.machineId)")
                }
                HStack {
                    Text(L10n.t("settings.accountUsage.version", info.toolVersion))
                    if let v = AccountUsageRules.updateOffered(info) {
                        Text(L10n.t("settings.accountUsage.latest", v)).foregroundStyle(theme.color(.nativeSecondary))
                        Button(L10n.t("settings.accountUsage.update")) { store.update() }
                            .debugFrame("settings-account-usage-update")
                    }
                    Spacer()
                    Button(L10n.t("settings.accountUsage.checkNow")) { Task { await store.checkNow() } }
                        .disabled(!info.writable || store.checking || !info.agents.contains { $0.assignment != nil })
                        .debugFrame("settings-account-usage-check")
                }
                if let f = store.failure {
                    Text(f).foregroundStyle(theme.color(.danger))
                }
            }
        }
    }
}

private struct TerminalPage: View {
    let settings: TerminalSettings
    @Environment(\.theme) private var theme

    var body: some View {
        let v = Binding(get: { settings.value }, set: { settings.value = $0 })
        Form {
            Section(L10n.t("settings.font")) {
                Picker(L10n.t("settings.font"), selection: Binding(get: { v.wrappedValue.fontFamily ?? "" },
                                                                    set: { v.wrappedValue.fontFamily = $0.isEmpty ? nil : $0 })) {
                    Text(L10n.t("settings.fontDefault")).tag("")
                    ForEach(Self.monospacedFamilies, id: \.self) { Text($0).tag($0) }
                    // A font named in the Ghostty config that is not in the list.
                    if let f = v.wrappedValue.fontFamily, !Self.monospacedFamilies.contains(f) { Text(f).tag(f) }
                }
                Stepper(value: v.fontSize, in: TerminalPreferences.sizes, step: 1) {
                    LabeledContent(L10n.t("settings.fontSize"), value: L10n.t("settings.fontSizeValue", Int(v.wrappedValue.fontSize)))
                }
            }
            Section(L10n.t("settings.colors")) {
                Toggle(L10n.t("settings.colorsTheme"), isOn: Binding(
                    get: { v.wrappedValue.foreground == nil && v.wrappedValue.background == nil },
                    set: { follow in
                        if follow { v.wrappedValue.foreground = nil; v.wrappedValue.background = nil }
                        else {
                            v.wrappedValue.foreground = theme.value(.terminalForeground).cssHex
                            v.wrappedValue.background = theme.value(.terminalBackground).cssHex
                        }
                    }))
                if v.wrappedValue.foreground != nil || v.wrappedValue.background != nil {
                    ColorPicker(L10n.t("settings.foreground"), selection: hexBinding(v, \.foreground), supportsOpacity: false)
                    ColorPicker(L10n.t("settings.background"), selection: hexBinding(v, \.background), supportsOpacity: false)
                }
            }
            Section {
                Toggle(isOn: v.optionAsMeta) {
                    Text(L10n.t("settings.optionAsMeta"))
                    Text(L10n.t("settings.optionAsMetaHelp"))
                }
                .debugFrame("settings-option-as-meta")
            }
            Section {
                Toggle(isOn: v.copyOnSelect) {
                    Text(L10n.t("settings.copyOnSelect"))
                    Text(L10n.t("settings.copyOnSelectHelp"))
                }
                .debugFrame("settings-copy-on-select")
                Toggle(isOn: v.allowClipboardWrite) {
                    Text(L10n.t("settings.clipboardWrite"))
                    Text(L10n.t("settings.clipboardWriteHelp"))
                }
                .debugFrame("settings-clipboard-write")
            }
            GhosttyConfigSection(settings: settings,
                                 configText: { TerminalTheme.configText(for: theme, prefs: $0) },
                                 changes: GhosttyRuntime.configChanges(in:), check: GhosttyRuntime.rejectedLines(in:))
        }
        .formStyle(.grouped)
        .debugFrame("settings-terminal")
    }

    private func hexBinding(_ v: Binding<TerminalPreferences>, _ key: WritableKeyPath<TerminalPreferences, String?>) -> Binding<Color> {
        Binding(get: {
            #if os(macOS)
            Color(nsColor: v.wrappedValue[keyPath: key].flatMap(Self.color) ?? .textColor)
            #else
            Color(uiColor: v.wrappedValue[keyPath: key].flatMap(Self.color) ?? .label)
            #endif
        }, set: { c in
            #if os(macOS)
            v.wrappedValue[keyPath: key] = Self.hex(NSColor(c))
            #else
            v.wrappedValue[keyPath: key] = Self.hex(UIColor(c))
            #endif
        })
    }

    #if os(macOS)
    static func color(_ hex: String) -> NSColor? {
        guard TerminalPreferences.isHex(hex), let n = UInt32(hex.dropFirst(), radix: 16) else { return nil }
        return NSColor(srgbRed: CGFloat((n >> 16) & 0xFF) / 255, green: CGFloat((n >> 8) & 0xFF) / 255, blue: CGFloat(n & 0xFF) / 255, alpha: 1)
    }

    static func hex(_ c: NSColor) -> String? {
        guard let s = c.usingColorSpace(.sRGB) else { return nil }
        let r = Int((s.redComponent * 255).rounded()), g = Int((s.greenComponent * 255).rounded()), b = Int((s.blueComponent * 255).rounded())
        return String(format: "#%02x%02x%02x", r, g, b)
    }

    static let monospacedFamilies: [String] = NSFontManager.shared.availableFontFamilies.filter { family in
        NSFont(name: family, size: 13).map { $0.isFixedPitch || $0.fontDescriptor.symbolicTraits.contains(.monoSpace) } ?? false
    }
    #else
    static func color(_ hex: String) -> UIColor? {
        guard TerminalPreferences.isHex(hex), let n = UInt32(hex.dropFirst(), radix: 16) else { return nil }
        return UIColor(red: CGFloat((n >> 16) & 0xFF) / 255, green: CGFloat((n >> 8) & 0xFF) / 255, blue: CGFloat(n & 0xFF) / 255, alpha: 1)
    }

    static func hex(_ c: UIColor) -> String? {
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        guard c.getRed(&r, green: &g, blue: &b, alpha: &a) else { return nil }
        return String(format: "#%02x%02x%02x", Int((min(max(r, 0), 1) * 255).rounded()), Int((min(max(g, 0), 1) * 255).rounded()),
                      Int((min(max(b, 0), 1) * 255).rounded()))
    }

    static let monospacedFamilies: [String] = UIFont.familyNames.sorted().filter { family in
        UIFont(name: family, size: 13).map { $0.fontDescriptor.symbolicTraits.contains(.traitMonoSpace) } ?? false
    }
    #endif
}

/// Settings › Shortcuts (settings-shortcuts): every registry command by
/// menu, a recorder per row (Canvas fill, hairline,
/// accent ring and "Press keys…" while recording), an attention outline
/// and "⚠ Also used by …" on a conflicting row, ↺ on rows that differ
/// from the default, the "Move ⌘D to Split Right?" alert, Restore
/// Defaults, and ⌘Z undo. A terminal-reserved key is recorded with a warning.
private struct ShortcutsPage: View {
    let store: ShortcutStore
    @State private var query = ""
    /// The recording field and the pending conflict live in `ShortcutRecording`
    /// (its key monitor takes every key press while a field records).
    private var recorder: ShortcutRecording { .shared }
    @State private var problem: (command: ShortcutCommand, text: String)?
    @Environment(\.undoManager) private var undo
    @Environment(\.theme) private var theme

    var body: some View {
        Form {
            Section {
                TextField(L10n.t("settings.shortcutSearch"), text: $query).textFieldStyle(.roundedBorder)
            }
            ForEach(MenuGroup.allCases, id: \.self) { group in
                let commands = ShortcutCommand.allCases.filter { $0.menu == group && matches($0) }
                if !commands.isEmpty {
                    Section(group.rawValue.capitalized) {
                        ForEach(commands, id: \.self) { c in row(c) }
                    }
                }
            }
            Section {
                HStack {
                    Spacer()
                    Button(L10n.t("settings.restoreDefaults")) { change { store.restoreDefaults() } }
                }
            }
        }
        .formStyle(.grouped)
        // A chord another command has is never bound silently: "Move ⌘T to
        // New Workspace?" (Cancel keeps both as they were).
        .alert(recorder.conflict.map { L10n.t("settings.shortcutConflictTitle", $0.chord.display, $0.command.title) } ?? "",
               isPresented: Binding(get: { recorder.conflict != nil }, set: { if !$0 { recorder.conflict = nil } })) {
            Button(L10n.t("common.cancel"), role: .cancel) { recorder.conflict = nil }
            Button(L10n.t("settings.shortcutMove")) {
                if let c = recorder.conflict { change { store.assign(c.chord, to: c.command, moving: true) } }
                recorder.conflict = nil
            }
            .keyboardShortcut(.defaultAction)
        } message: {
            Text(recorder.conflict.map { L10n.t("settings.shortcutConflictMessage", $0.other.title) } ?? "")
        }
        .onDisappear { recorder.cancel() }
        .debugFrame("settings-shortcuts")
    }

    private func matches(_ c: ShortcutCommand) -> Bool {
        let q = query.trimmingCharacters(in: .whitespaces).lowercased()
        guard !q.isEmpty else { return true }
        return c.title.lowercased().contains(q) || (store.chord(c)?.display.lowercased().contains(q) ?? false)
    }

    private func row(_ c: ShortcutCommand) -> some View {
        let other = store.conflict(for: c)
        return HStack(alignment: .firstTextBaseline) {
            VStack(alignment: .leading, spacing: 2) {
                Text(c.title)
                if let other {
                    Text(L10n.t("settings.shortcutAlsoUsed", other.title))
                        .font(.yahui(.macCaption)).foregroundStyle(theme.color(.attention))
                } else if let p = problem, p.command == c {
                    Text(p.text).font(.yahui(.macCaption)).foregroundStyle(theme.color(.attention))
                }
            }
            Spacer()
            if store.isCustomized(c) {
                Button { change { store.reset(c) } } label: {
                    Image(systemName: "arrow.counterclockwise")
                }
                .buttonStyle(.borderless)
                .help(L10n.t("settings.shortcutReset"))
                .accessibilityLabel(L10n.t("settings.shortcutReset"))
            }
            ShortcutRecorder(command: c, chord: store.chord(c), recording: recorder.command == c, conflicting: other != nil) {
                problem = nil
                recorder.begin(c) { outcome in
                    let chord: KeyChord?
                    switch outcome {
                    case .record(let k): chord = k
                    case .clear: chord = nil
                    case .cancel, .ignore: return
                    }
                    let before = store.snapshot
                    switch store.assign(chord, to: c) {
                    case .assigned: registerUndo(before)
                    case .assignedReserved:
                        registerUndo(before)
                        problem = (c, L10n.t("settings.shortcutReservedWarning", chord?.display ?? ""))
                    case .conflict(let other): if let chord { recorder.conflict = .init(chord: chord, command: c, other: other) }
                    case .notRecordable: problem = (c, L10n.t("settings.shortcutNotRecordable"))
                    case .systemReserved: problem = (c, L10n.t("settings.shortcutSystemReserved", chord?.display ?? ""))
                    }
                }
            }
        }
    }

    /// Runs a change with ⌘Z undo back to the state before it.
    private func change(_ body: () -> Void) {
        let before = store.snapshot
        body()
        registerUndo(before)
    }

    private func registerUndo(_ before: [ShortcutCommand: KeyChord?]) {
        undo?.registerUndo(withTarget: store) { target in MainActor.assumeIsolated { target.restore(before) } }
    }
}

/// A shortcut field (rounded 5, Canvas fill, hairline): click, then press
/// the shortcut (`ShortcutRecording` takes the key press before any menu
/// item or app shortcut); Delete clears it, Esc cancels.
private struct ShortcutRecorder: View {
    let command: ShortcutCommand
    let chord: KeyChord?
    let recording: Bool
    var conflicting = false
    let start: () -> Void
    @Environment(\.theme) private var theme

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.control)
        Text(recording ? L10n.t("settings.shortcutRecord") : (chord?.display ?? L10n.t("settings.shortcutNone")))
            .font(.yahui(.macShortcutKey))
            .foregroundStyle(theme.color(recording || chord == nil ? .nativeSecondary : .nativeText))
            .frame(minWidth: Layout.macShortcutFieldMinWidth, minHeight: Layout.macShortcutFieldHeight)
            .padding(.horizontal, Layout.macShortcutFieldPadding)
            .background(shape.fill(theme.color(.nativeCanvas)))
            .overlay(shape.strokeBorder(theme.color(.nativeShortcutFieldBorder), lineWidth: 1))
            .overlay {
                if recording {
                    shape.inset(by: -1).stroke(theme.color(.nativeAccent), lineWidth: 2)
                } else if conflicting {
                    shape.strokeBorder(theme.color(.attention), lineWidth: Layout.macShortcutConflictStroke)
                }
            }
            .contentShape(Rectangle())
            .onTapGesture { start() }
            .accessibilityAddTraits(.isButton)
            .debugFrame("settings-shortcut:\(command.rawValue)")
    }
}

/// A page in Settings' sidebar: its symbol and title, the selection drawn behind it.
private struct SettingsNavRow: View {
    let page: SettingsView.Page
    let selected: Bool
    let choose: () -> Void
    @Environment(\.theme) private var theme

    var body: some View {
        Label(page.title, systemImage: page.symbol)
            .font(.yahui(.macBody))
            .frame(maxWidth: .infinity, minHeight: 28, alignment: .leading)
            .padding(.horizontal, 8)
            .background {
                if selected {
                    RoundedRectangle(cornerRadius: DesignTokens.Layout.macSidebarRowRadius, style: .continuous)
                        .fill(theme.color(.nativeRowSelectedFill))
                }
            }
            .contentShape(Rectangle())
            .onTapGesture(perform: choose)
            .accessibilityElement(children: .combine)
            .accessibilityAddTraits(selected ? [.isButton, .isSelected] : .isButton)
            .accessibilityAction { choose() }
            .debugFrame("settings-nav:\(page.rawValue)")
    }
}

#if os(macOS)
/// The keys of Settings' page list on the Mac: a view behind the list that each click on a page (`claims`
/// grew) makes the window's first responder; plain ↑ / ↓ step through the pages, every other key goes on.
/// Clicks pass through it to the rows; it draws nothing (no focus ring, as the list had none).
struct SettingsPageListKeys: NSViewRepresentable {
    let claims: Int
    let step: (Int) -> Void

    final class KeyView: NSView {
        var step: (Int) -> Void = { _ in }
        var claims = 0
        override var acceptsFirstResponder: Bool { true }
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func keyDown(with event: NSEvent) {
            let plain = event.modifierFlags.intersection([.command, .option, .control, .shift]).isEmpty
            switch event.specialKey {
            case .upArrow? where plain: step(-1)
            case .downArrow? where plain: step(1)
            default: super.keyDown(with: event)
            }
        }
    }

    func makeNSView(context: Context) -> KeyView { KeyView() }

    func updateNSView(_ view: KeyView, context: Context) {
        view.step = step
        guard view.claims != claims else { return }
        view.claims = claims
        // After the click's own handling: the list holds the keyboard from here on.
        DispatchQueue.main.async { _ = view.window?.makeFirstResponder(view) }
    }
}
#endif

/// Settings › Machines: read-only until machine management exists.
private struct MachinesPage: View {
    let model: AppModel
    @Environment(\.theme) private var theme

    var body: some View {
        let machines = model.connection.machines
        if let store = model.machineStore {
            ManagedMachinesSection(model: model, store: store)
        } else if machines.isEmpty {
            ContentUnavailableView(L10n.t("settings.machinesEmpty"), systemImage: "desktopcomputer")
                .debugFrame("settings-machines")
        } else {
            ScrollView {
                VStack(alignment: .leading, spacing: 10) {
                    ForEach(machines) { m in machine(m) }
                }
                .padding(16)
                .frame(maxWidth: .infinity, alignment: .leading)
            }
            .debugFrame("settings-machines")
        }
    }

    private func machine(_ m: MachineInfo) -> some View {
        VStack(alignment: .leading, spacing: 2) {
            HStack {
                Circle().fill(theme.color(m.reachable ? .success : .nativeTertiary))
                    .frame(width: DesignTokens.Layout.macStatusDot, height: DesignTokens.Layout.macStatusDot)
                Text(model.machineName(m.id)).font(.yahui(.macBody))
                Spacer()
                Text(L10n.t(m.reachable ? "settings.machineReachable" : "settings.machineUnreachable"))
                    .font(.yahui(.macCaption)).foregroundStyle(theme.color(.nativeSecondary))
            }
            MachineVersionsLines(versions: MachineVersions.of(machine: m, name: model.machineName(m.id), runtimes: model.catalog.runtimes(m.id),
                                                              hubs: model.connection.hubs, device: .mac), id: m.id)
        }
    }
}

/// Settings › Devices when the app runs its own hub (else: nothing to manage).
private struct DevicesOrNone: View {
    let model: AppModel
    var body: some View {
        #if os(macOS)
        if let store = model.deviceStore {
            DevicesPage(store: store, machineNames: Dictionary(model.connection.machines.map { ($0.id, $0.name) },
                                                                uniquingKeysWith: { a, _ in a }),
                        machineName: { [model] in model.machineName($0) })
        } else { none }
        #else
        none
        #endif
    }
    private var none: some View { ContentUnavailableView(L10n.t("settings.devices"), systemImage: "iphone").debugFrame("settings-devices") }
}

/// Settings › Remote Access when the app runs its own hub.
private struct RemoteAccessOrNone: View {
    let model: AppModel
    var body: some View {
        #if os(macOS)
        if let store = model.remoteAccess {
            RemoteAccessPage(store: store, devices: model.deviceStore, machineName: { [model] in model.machineName($0) })
        } else { none }
        #else
        none
        #endif
    }
    private var none: some View { ContentUnavailableView(L10n.t("settings.remoteAccess"), systemImage: "network").debugFrame("settings-remoteAccess") }
}

/// Settings › Hub when the app runs its own hub.
private struct HubOrNone: View {
    let model: AppModel
    var body: some View {
        #if os(macOS)
        if let store = model.deviceStore { HubPage(store: store) } else { none }
        #else
        none
        #endif
    }
    private var none: some View { ContentUnavailableView(L10n.t("settings.hub"), systemImage: "server.rack").debugFrame("settings-hub") }
}

/// Settings › Connection: the hubs and the invite (read-only).
private struct ConnectionPage: View {
    let shell: Shell

    var body: some View {
        let model = shell.model
        Form {
            Section(L10n.t("settings.hubs")) {
                ForEach(model.connection.hubs, id: \.index) { h in
                    LabeledContent(h.gatewayId, value: L10n.t(h.connected ? "settings.hubConnected" : "settings.hubDisconnected"))
                }
            }
            Section(L10n.t("settings.invite")) {
                if let source = model.inviteSource { Text(source).textSelection(.enabled) }
                if let open = shell.openInvite { Button(L10n.t("settings.openInvite"), action: open) }
            }
            // Hidden until the version number is clicked five times in a row (DebugSwitches); the Mac's
            // Network Debug menu item, shortcut and status-popover entry with them.
            if model.debug.unlocked { DebugSection(model: model) }
            Section(L10n.t("settings.about")) {
                // The build: its version, its build number (when it was made) and the commit it is made from.
                let info = Bundle.main.infoDictionary ?? [:]
                LabeledContent(L10n.t("settings.version"), value: info["CFBundleShortVersionString"] as? String ?? "?")
                    .contentShape(Rectangle())
                    .onTapGesture { model.debug.versionTapped() }
                    .accessibilityIdentifier("settings.version")
                    .debugFrame("settings-version")
                if let commit = info["YahuiCommit"] as? String {
                    LabeledContent(L10n.t("settings.build"),
                                   value: "\(info["CFBundleVersion"] as? String ?? "?") (\(commit))").textSelection(.enabled)
                }
            }
        }
        .formStyle(.grouped)
        .debugFrame("settings-connection")
    }
}

/// Settings › Updates (the Mac): this build's version and build number; when the build updates
/// itself (it carries the update key), Check for updates automatically, Download updates
/// automatically, Check Now and what the last check found.
private struct UpdatesPage: View {
    let model: AppModel

    var body: some View {
        let info = Bundle.main.infoDictionary ?? [:]
        Form {
            Section {
                LabeledContent(L10n.t("settings.version"), value: info["CFBundleShortVersionString"] as? String ?? "?")
                LabeledContent(L10n.t("settings.build"), value: info["CFBundleVersion"] as? String ?? "?")
                    .textSelection(.enabled)
            }
            if let store = model.updates {
                Section {
                    Toggle(L10n.t("updates.checkAutomatically"),
                           isOn: Binding(get: { store.checkAutomatically }, set: { store.checkAutomatically = $0 }))
                        .debugFrame("settings-updates-check")
                    Toggle(L10n.t("updates.downloadAutomatically"),
                           isOn: Binding(get: { store.downloadAutomatically }, set: { store.downloadAutomatically = $0 }))
                        .disabled(!store.checkAutomatically)
                        .debugFrame("settings-updates-download")
                    HStack(spacing: 10) {
                        Button(L10n.t("updates.checkNow")) { store.checkNow() }
                            .disabled(store.phase == .checking || (store.phase.offer != nil && !store.phase.installable))
                            .debugFrame("settings-updates-check-now")
                        UpdateStatus(store: store)
                        Spacer(minLength: 0)
                        if let offer = store.phase.offer {
                            Button(L10n.t("updates.install")) { store.install() }
                                .disabled(!store.phase.installable)
                                .help(L10n.t("updates.title", offer.version))
                                .debugFrame("settings-updates-install")
                        }
                    }
                }
            }
        }
        .formStyle(.grouped)
        .debugFrame("settings-updates")
    }
}

/// What the last check found, beside Check Now.
private struct UpdateStatus: View {
    let store: UpdateStore
    @Environment(\.theme) private var theme

    var body: some View {
        switch store.phase {
        case .idle: EmptyView()
        case .checking: ProgressView().controlSize(.small)
        case .upToDate: Text(L10n.t("updates.upToDate")).foregroundStyle(theme.color(.nativeSecondary))
        case .failed(let message):
            Text(message).foregroundStyle(theme.color(.danger)).lineLimit(2).textSelection(.enabled)
        case .available(let o), .ready(let o):
            Text(L10n.t("updates.available", o.version)).foregroundStyle(theme.color(.nativeSecondary))
        case .downloading(_, let progress):
            ProgressView(value: progress ?? 0).progressViewStyle(.linear).frame(maxWidth: 160)
        case .installing: ProgressView().controlSize(.small)
        }
    }
}

/// Settings › Connection › Debug, once shown: Network Debug (the Mac's window, the iPad's sheet) and
/// Latency debug (the client traces the user's actions; protocol/latency-traces.md).
private struct DebugSection: View {
    let model: AppModel
    @Environment(\.showNetworkDebug) private var showNetworkDebug
    #if os(macOS)
    @Environment(\.openWindow) private var openWindow
    #endif

    var body: some View {
        Section(L10n.t("settings.debug")) {
            #if os(macOS)
            Button(L10n.t("connection.networkDebug")) { openWindow(id: NetworkDebugView.windowId) }
                .debugFrame("settings-network-debug")
            #else
            if let showNetworkDebug { Button(L10n.t("connection.networkDebug")) { showNetworkDebug() } }
            #endif
            Toggle(isOn: Binding(get: { model.debug.latencyTracing }, set: { model.debug.latencyTracing = $0 })) {
                Text(L10n.t("settings.latencyDebug"))
                Text(L10n.t("settings.latencyDebugDetail"))
            }
            .accessibilityIdentifier("settings.latencyDebug")
            .debugFrame("settings-latency-debug")
        }
    }
}
