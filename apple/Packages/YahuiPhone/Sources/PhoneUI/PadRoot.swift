#if os(iOS)
import AppState
import DesignSystem
import PaneLayout
import PhoneState
import ShellUI
import SwiftUI
import TerminalKit

// iPad (regular width): the design's iPad is the Mac's window with touch
// sizes, so the iPad shows the Mac's own shell views from ShellUI (sidebar
// with projects, machines and agents; the tab strip capsule; the split pane
// plates with their headers and resizable gaps; the inspector; Settings;
// the management sheets), around a `Shell` of its own (Ghostty runtime,
// surfaces, terminal session pool). Only this file is the iPad's:
// Settings and pairing as sheets, the scene's phase for the terminal views.
// The model's toasts show as the iPhone's notice (PhoneRoot, NoticeBanner),
// at the top, clear of the composer.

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
    @State private var shell: Shell?
    @State private var failed = false
    @State private var showSettings = false
    @State private var showPairing = false
    @State private var showNetworkDebug = false
    @Environment(\.scenePhase) private var phase

    var body: some View {
        Group {
            if let shell {
                MainWindow(shell: shell)
                    .environment(\.openSettings, OpenSettingsShim { showSettings = true })
                    .environment(\.showNetworkDebug, ShowNetworkDebug { showNetworkDebug = true })
                    .sheet(isPresented: $showSettings) {
                        // Settings › Debug › Network Debug…: Settings closes, then the sheet shows.
                        PadSettings(shell: shell, close: { showSettings = false })
                            .environment(\.showNetworkDebug, ShowNetworkDebug {
                                showSettings = false
                                Task { @MainActor in
                                    try? await Task.sleep(for: .milliseconds(400))
                                    showNetworkDebug = true
                                }
                            })
                    }
                    .sheet(isPresented: $showPairing) { PairingView(env: env) }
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
                        .yahuiThemeRoot()
                    }
                    .onChange(of: phase, initial: true) { _, p in shell.appHidden = p == .background }
            } else if failed {
                ContentUnavailableView(L10n.t("plate.openFailed"), systemImage: "exclamationmark.triangle")
            } else {
                ProgressView()
            }
        }
        .onAppear(perform: make)
    }

    private func make() {
        guard shell == nil, !failed else { return }
        do {
            let s = Shell(model: env.model, runtime: try GhosttyRuntime())
            s.surfaces.keep = 8
            s.pool.maxHidden = 4
            s.openInvite = { showPairing = true }
            shell = s
        } catch {
            failed = true
        }
    }
}

/// Settings on iPad: the Mac's Settings pages (Appearance, Machines,
/// Shortcuts, Terminal, Connection) in a sheet; pairing another invite is
/// Connection's Open Invite… (the shell's `openInvite`: the pairing form).
private struct PadSettings: View {
    let shell: Shell
    let close: () -> Void

    var body: some View {
        ShellUI.SettingsView(shell: shell)
            .overlay(alignment: .topTrailing) {
                Button(PL10n.t("pane.done"), action: close)
                    .buttonStyle(.glass)
                    .padding(12)
                    .accessibilityIdentifier("settings.done")
            }
    }
}
#endif
