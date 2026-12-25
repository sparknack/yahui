#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import PaneLayout
import PhoneState
import SharedUI
import ShellUI
import SwiftUI
import UsageWidget
import TerminalKit

// iPad (regular width) and the iPhone Duo laid flat: the Mac's window with
// touch sizes, from ShellUI (the tab strip capsule; the split pane plates with
// their headers and resizable gaps; the inspector; the management sheets),
// around the app's one `Shell` (`PhoneTerminals.shell`: made once on the app's
// Ghostty runtime, surfaces and terminal session pool, which the iPhone's
// screens share; it outlives this view through every size-class change). The
// sidebar is not the Mac's: it is iPhone Home in the window's sidebar card
// (`PadSidebar`, `TouchSidebarColumns`). Settings are not the Mac's either: the iPhone's pages
// (`PadSettingsView`). The iPad's own: Settings and pairing presented over the
// window, the scene's phase for the terminal views.
// The model's toasts show as the iPhone's notice (NoticeBanner) at the top of
// the pane area, under the tab row. The menu bar is the Mac's (`PadCommands`).

/// The pane screen is in a split view's detail: no back button. (Compact
/// width, an iPad app in Split View or Slide Over, uses the iPhone's screens.)
struct InSplitViewKey: EnvironmentKey { static let defaultValue = false }
extension EnvironmentValues {
    var inSplitView: Bool {
        get { self[InSplitViewKey.self] }
        set { self[InSplitViewKey.self] = newValue }
    }
}

struct PadRoot: View {
    let env: PhoneEnvironment
    @State private var showSettings = false
    @State private var settingsPage = SettingsPage.machines
    @State private var showPairing = false
    @State private var showNetworkDebug = false
    @Environment(\.scenePhase) private var phase

    var body: some View {
        if let shell = env.terminals.shell {
            MainWindow(shell: shell) {
                PadSidebar(env: env, openSettings: { showSettings = true },
                           openUsage: { settingsPage = .accountUsage; showSettings = true })
            } notice: {
                NoticeBanner(center: env.model.commands.toasts)
            }
                .environment(\.openSettings, OpenSettingsShim { showSettings = true })
                // The menu bar (a hardware keyboard: holding ⌘ lists it) acts on this window.
                .focusedSceneValue(\.shellMenuTarget, ShellMenuTarget(shell: shell, openSettings: { showSettings = true }))
                .environment(\.showNetworkDebug, ShowNetworkDebug { showNetworkDebug = true })
                // Settings: the iPhone's pages in the system Settings app's split view, over
                // the whole window (a sheet would be too narrow for the two columns).
                // A tap on the usage widget: Settings at Account Usage.
                .onOpenURL { if $0 == UsageLimitsWidget.url { settingsPage = .accountUsage; showSettings = true } }
                .fullScreenCover(isPresented: $showSettings) {
                    PadSettingsView(env: env, page: settingsPage) { showSettings = false; settingsPage = .machines }
                        .yahuiThemeRoot()
                }
                .sheet(isPresented: $showPairing) { PairingView(env: env).closeKeys { showPairing = false } }
                .sheet(isPresented: $showNetworkDebug) {
                    VStack(spacing: 0) {
                        HStack {
                            Spacer()
                            Button(PL10n.t("pane.done")) { showNetworkDebug = false }
                                .buttonStyle(.glass)
                        }
                        .padding([.top, .horizontal], 12)
                        NetworkDebugView(app: shell.model)
                    }
                    .closeKeys(PL10n.t("pane.done")) { showNetworkDebug = false }
                    .yahuiThemeRoot()
                }
                // A sub-agent opened in a chat plate: the sheet, once for the window.
                .modifier(SubagentSheetHost(model: env.model))
                #if DEBUG
                .overlay(alignment: .bottomTrailing) { PadDebugState(model: env.model) }
                #endif
                // Out of sight only in the background: an inactive window is still on screen (Control
                // Centre, the app switcher, an alert over it), so its terminals stay. Not active: the
                // cursor shows unfocused, as on the Mac when the app resigns.
                .onChange(of: phase, initial: true) { _, p in
                    shell.appHidden = p == .background
                    shell.runtime.setAppFocus(p == .active)
                }
                // The shell outlives this view: its invite button opens this view's pairing sheet.
                .onAppear {
                    shell.openInvite = { showPairing = true }
                    // The menu bar's shortcuts run as the app's own key commands, on this window.
                    PadKeyMonitor.target = ShellMenuTarget(shell: shell, openSettings: { showSettings = true })
                }
                .onDisappear { PadKeyMonitor.target = nil }
                // The workspace this window shows, however it got there, is where the iPhone's
                // screens open after a fold.
                .onChange(of: env.model.window.selectedWorkspace) { _, _ in env.followWindow() }
                // The Search command (⇧⌘F): the keyboard into the sidebar's search field.
                .onChange(of: shell.searchRequest) { _, _ in env.nav.searchFocused = true }
        } else {
            ContentUnavailableView(L10n.t("plate.openFailed"), systemImage: "exclamationmark.triangle")
        }
    }
}

#if DEBUG
/// The UI tests read the kind of the last command asked for here, and how many were asked for (the
/// iPhone's pane screen has its own, `pane.pagerState`).
private struct PadDebugState: View {
    let model: AppModel

    var body: some View {
        let log = model.commands.log
        Text(verbatim: "commands").font(.system(size: 1)).opacity(0.02).frame(width: 2, height: 2)
            .allowsHitTesting(false)
            .accessibilityIdentifier("pad.debugState")
            .accessibilityValue("last=\(log.last?.kind ?? "") count=\(log.count)")
    }
}
#endif

/// The iPad's menu bar: the Mac's commands (`ShellCommands`: the same registry, titles and
/// shortcuts) on the focused window's shell. The iPhone publishes no shell: no commands.
public struct PadCommands: Commands {
    @FocusedValue(\.shellMenuTarget) private var target

    public init() {}

    public var body: some Commands {
        if let target {
            ShellCommands(shell: target.shell, openSettings: target.openSettings)
        }
    }
}

#endif
