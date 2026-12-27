import AppKit
import AppState
import DesignSystem
import PaneLayout
import ShellUI
import SwiftUI
import TerminalKit
import YahuiBridge

// YahuiMac [--home=DIR] [--gateway=PATH] [--invites=PATH] [--control=SOCKET]
//          [--window-size=WxH] [--fresh] [--prefs-file=PATH] [--test-run]
// (Launch through LaunchServices, e.g. `open -a YahuiMac.app --args …`, and use
// the `=` forms: AppKit takes a bare argument for a file to open.)
//
// Normally the app uses its own hub (BuiltInHub: the bundled gateway on the
// owner's local socket, state in --home, by default
// ~/Library/Application Support/Yahui) and the user adds machines in the
// app. --invites connects to the hubs of an invite file instead (for
// tests). --control (debug builds) starts the control
// socket the GUI checks drive; with it, --appearance=light|dark launches in
// a stand-in for the system's appearance. --test-run (or
// YAHUI_TEST_RUN=1) offers the Test Run window in a release build.

@main
struct YahuiMacApp: App {
    @NSApplicationDelegateAdaptor(AppDelegate.self) private var delegate

    init() { MessagePathRule.install() }

    var body: some Scene {
        Window("Yahui", id: "main") {
            MainWindow(shell: AppEnvironment.shared.shell)
        }
        .macWindowStyle()
        // Always open the main window at launch; the app restores its own
        // window state (WindowState), not AppKit's saved window list.
        .defaultLaunchBehavior(.presented)
        .restorationBehavior(.disabled)
        .defaultSize(width: DesignTokens.Layout.macWindowDefaultWidth, height: DesignTokens.Layout.macWindowDefaultHeight)
        .commands {
            ShellCommands(shell: AppEnvironment.shared.shell)
            CommandGroup(replacing: .appInfo) {
                Button("About Yahui") { AppEnvironment.shared.showAbout() }
            }
            TestRunCommands(offered: AppEnvironment.shared.testRunOffered)
        }
        Settings {
            SettingsView(shell: AppEnvironment.shared.shell)
        }
        // Network Debug (Window › Network Debug…, ⌥⇧⌘N): polls only while open.
        Window(NetStrings.t("network.title"), id: NetworkDebugView.windowId) {
            NetworkDebugView(app: AppEnvironment.shared.model)
                .frame(minWidth: DesignTokens.Layout.macDebugWindowMinWidth, minHeight: DesignTokens.Layout.macDebugWindowMinHeight)
                .yahuiThemeRoot()
        }
        .defaultSize(width: DesignTokens.Layout.macDebugWindowDefaultWidth, height: DesignTokens.Layout.macDebugWindowDefaultHeight)
        .restorationBehavior(.disabled)
        // Test Run (a developer window): opened only from its menu item (`TestRunCommands`), which
        // `TestRunGate` decides; the scene's own Window menu item is removed.
        Window("Test Run", id: TestRunController.windowId) {
            TestRunHost(controller: AppEnvironment.shared.testRun)
        }
        .macWindowStyle()
        .defaultLaunchBehavior(.suppressed)
        .restorationBehavior(.disabled)
        .commandsRemoved()
        .defaultSize(width: DesignTokens.Layout.macWindowDefaultWidth, height: DesignTokens.Layout.macWindowDefaultHeight)
    }
}

/// The process-wide objects: launch configuration, the Ghostty runtime, the
/// stores and the window shell.
@MainActor final class AppEnvironment {
    static let shared = AppEnvironment()

    let launch: LaunchConfiguration
    /// UserDefaults, or the file of `--prefs-file` (test runs: cfprefsd would
    /// write the login's real `local.yahui.mac` whatever HOME says).
    let storage: PreferenceStorage
    let runtime: GhosttyRuntime
    let model: AppModel
    let shell: Shell
    #if DEBUG
    /// The walkthrough's fault injection (`--control` only).
    var fault: FaultClient?
    #endif


    private init() {
        launch = LaunchConfiguration(arguments: CommandLine.arguments)
        #if DEBUG
        // The walkthrough reads every view's frame; the performance runs measure the app as shipped.
        DebugFrames.recordsAll = launch.controlPath != nil && !CommandLine.arguments.contains { $0.hasPrefix("--perf-fleet=") }
        #endif
        // The preferences of the app before its bundle id moved (local.yahui.mac → dev.yahui.mac),
        // copied once, before anything reads the domain. Test runs (--prefs-file) never.
        if launch.prefsPath == nil { PreferencesMove.run(domain: Bundle.main.bundleIdentifier) }
        storage = launch.prefsPath.map { FileStorage(url: URL(fileURLWithPath: $0)) } ?? DefaultsStorage()
        if launch.fresh { storage.set(nil, forKey: PreferenceKey.window("main")) }
        do {
            runtime = try GhosttyRuntime()
        } catch {
            FileHandle.standardError.write(Data("ghostty runtime: \(error)\n".utf8))
            exit(1)
        }
        runtime.onAction = { @Sendable _, _ in false }
        model = AppModel(storage: storage)
        model.openExternal = AppEnvironment.openExternal
        // Latency traces describe this device so (Settings › Latency debug).
        model.traces.device = ("mac", TraceBook.buildWord(Bundle.main.infoDictionary), nil)
        shell = Shell(model: model, runtime: runtime)
        shell.openInvite = { [weak self] in self?.chooseInvite() }
        shell.setupEnded = { [weak self] in self?.setupEnded() }
        if let s = launch.windowSize { shell.initialContentSize = CGSize(width: s.width, height: s.height) }
        let m = model
        preloadNetwork = PreloadNetworkMonitor { [weak m] n in m?.preloads.network = n }
    }

    /// Where a web link opens (`AppModel.openExternal`): the walkthrough's hook (`--control`), else the
    /// default browser or mail app.
    static func openExternal(_ u: URL) {
        if !ChatTestHooks.open(u) { NSWorkspace.shared.open(u) }
    }

    /// The app's own hub (nil when started from an invite file).
    var hub: BuiltInHub?
    /// The network kind preloading follows (a hotspot or Low Data Mode: only the current tab's panes).
    var preloadNetwork: PreloadNetworkMonitor?
    /// The app's own update (only a build that carries the update key).
    var updater: AppUpdater?

    /// The Test Run window's controller (its gateway: the one the app's hub runs).
    lazy var testRun = TestRunController(gateway: BuiltInHub.gatewayURL(launch), runtime: runtime, preferences: storage)

    /// Whether the menu bar offers Test Run.
    var testRunOffered: Bool {
        #if DEBUG
        let debug = true
        #else
        let debug = Bundle.main.bundleIdentifier == "local.yahui.mac"
        #endif
        return TestRunGate.offered(debug: debug, launch: launch, environment: ProcessInfo.processInfo.environment)
    }

    /// Starts the client: from `--invites` when given, else the app's own hub.
    func start() {
        #if DEBUG
        // The walkthrough runs a relay on this Mac (an IP address, local http://).
        if launch.controlPath != nil {
            RemoteAccessStore.acceptsTestURLs = true
            YahuiPasteboard.testName = "local.yahui.test.\(ProcessInfo.processInfo.processIdentifier)"
        }
        #endif
        // The chosen app icon in the Dock (the bundle's own icon is Cursor).
        AppIconMac.apply(model.appIcon.value)
        // The app's own update: a build without the feed and key in its Info.plist never updates.
        if let store = UpdateStore.make(info: Bundle.main.infoDictionary ?? [:], storage: storage) {
            model.updates = store
            let u = AppUpdater(store: store, relaunches: launch.prefsPath == nil)
            updater = u
            u.start()
        }
        // Project icons from GitHub (whichever hub: the app's own or an invite's).
        let cache = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent("Yahui/project-icons", isDirectory: true)
        let prefs = model.preferences
        model.projectIcons = ProjectIconStore(directory: cache, fetcher: GitHubAvatarFetcher(size: 64),
                                              enabled: { MainActor.assumeIsolated { prefs.projectIconsFromGitHub } })
        #if DEBUG
        // The performance runs' synthetic fleet.
        if let arg = CommandLine.arguments.first(where: { $0.hasPrefix("--perf-fleet=") }) {
            let fleet = PerfFleetClient(spec: .init(String(arg.dropFirst("--perf-fleet=".count))))
            PerfChannel.fleet = fleet
            model.attach(fleet)
            return
        }
        #endif
        if let path = launch.invitesPath {
            load(URL(fileURLWithPath: path))
        } else {
            startBuiltInHub()
        }
    }

    private func makeClient(_ invites: String) throws -> any ClientAPI {
        // The Workspace Groups last seen, shown at the next start until their stores answer.
        let groupsCache = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent("Yahui/workspace-groups.json").path
        // The account usage settings last seen, so the assignments show before any machine answers.
        let usageCache = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent("Yahui/account-usage.json").path
        // What a start shows before the hubs answer (the machines, their catalogs), beside them.
        let kept = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent("Yahui/start-cache.json").path
        let live = try LiveClient(invites: invites, latencyTracing: model.debug.latencyTracing,
                                  coldStartMsAgo: ProcessStart.coldStartMsAgo(), groupsCachePath: groupsCache,
                                  accountUsageCachePath: usageCache, keptPath: kept.flatMap(KeptFile.prepared))
        #if DEBUG
        if launch.controlPath != nil {
            let f = FaultClient(live)
            fault = f
            return f
        }
        #endif
        return live
    }

    func load(_ url: URL) {
        do {
            let text = try String(contentsOf: url, encoding: .utf8)
            model.start(invites: text, source: url.path) { [weak self] invites in
                guard let self else { throw CancellationError() }
                return try self.makeClient(invites)
            }
        } catch {
            model.failed("Cannot read \(url.path): \(error.localizedDescription)")
        }
    }

    /// The bundled gateway as the app's hub; then the first-launch flow
    /// unless it was finished or dismissed before.
    func startBuiltInHub() {
        let gateway = BuiltInHub.gatewayURL(launch), home = BuiltInHub.homeURL(launch)
        let hub = BuiltInHub(gateway: gateway, home: home)
        self.hub = hub
        let store = MachineStore(manager: GatewayMachines(gateway: gateway, home: home))
        model.machineStore = store
        let gatewayHub = GatewayHub(gateway: gateway, home: home, launchAgentsDir: launch.launchAgentsDir,
                                    devicePort: launch.devicePort)
        let devices = DeviceStore(manager: gatewayHub)
        model.deviceStore = devices
        let remote = RemoteAccessStore(manager: gatewayHub)
        remote.appVersion = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String
        model.remoteAccess = remote
        model.connecting()
        Task { @MainActor [weak self] in
            guard let self else { return }
            switch await hub.start() {
            case .success(let invite):
                model.hubProblem = nil
                model.start(invites: invite, source: nil) { [weak self] invites in
                    guard let self else { throw CancellationError() }
                    return try self.makeClient(invites)
                }
                await store.refresh()
                await devices.refresh()
                // "Start at login" names this copy of the app (moved or updated: rewritten).
                if devices.loginItem.enabled && !devices.loginItem.upToDate { await devices.setLoginItem(true) }
                if storage.data(forKey: PreferenceKey.setupDone) == nil { store.beginSetup() }
            case .failure(let p):
                model.hubProblem = p
                model.failed(p.message)
            }
        }
    }

    /// The first-launch flow ended (finished or dismissed): not shown again.
    func setupEnded() {
        storage.set(Data("1".utf8), forKey: PreferenceKey.setupDone)
    }

    func chooseInvite() {
        let panel = NSOpenPanel()
        panel.allowedContentTypes = [.json, .plainText]
        panel.canChooseDirectories = false
        panel.message = "Choose a hub credential file (`yahui-gateway hub device add --generate-key`)."
        if panel.runModal() == .OK, let url = panel.url { load(url) }
    }

    /// About: the version, the build number (when the build was made) and the commit it was made from.
    func showAbout() {
        let info = Bundle.main.infoDictionary ?? [:]
        let version = info["CFBundleShortVersionString"] as? String ?? "dev"
        let build = info["CFBundleVersion"] as? String ?? "?"
        let commit = info["YahuiCommit"] as? String ?? "unknown"
        NSApp.orderFrontStandardAboutPanel(options: [
            .applicationName: "Yahui",
            .applicationVersion: version,
            .version: "\(build), commit \(commit)"
        ])
        NSApp.activate()
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    private var control: AnyObject?

    func applicationWillFinishLaunching(_ notification: Notification) {
        #if DEBUG
        // A check's stand-in for the system's appearance from launch on (`--appearance=light|dark`,
        // with `--control`), as the control channel's `appearance` sets it later: the app launches
        // in it, as on a system in that appearance. AppKit keeps some colours of the launch
        // appearance (`FullScreenTitlebarBackstop`).
        let arguments = CommandLine.arguments
        if LaunchConfiguration(arguments: arguments).controlPath != nil,
           let name = arguments.first(where: { $0.hasPrefix("--appearance=") })?.dropFirst("--appearance=".count) {
            AppAppearance.fakedSystem = ThemeAppearance(rawValue: String(name))
        }
        #endif
        // The theme's appearance before any window shows; it follows the preference from here on.
        AppAppearance.start()
    }

    func applicationDidFinishLaunching(_ notification: Notification) {
        let env = AppEnvironment.shared
        #if DEBUG
        if env.launch.controlPath != nil {
            PerfChannel.started = PerfChannel.processStart()
            PerfChannel.Meter.shared.install()
            PerfChannel.Meter.shared.launched = PerfChannel.Meter.now()
            PerfChannel.Meter.shared.rowsCheck = { !env.model.sidebar.tree.machines.isEmpty }
        }
        #endif
        env.start()
        #if DEBUG
        if let path = env.launch.controlPath { control = ControlChannel.start(path: path, env: env) }
        #endif
        NSApp.activate()
    }

    func applicationShouldTerminateAfterLastWindowClosed(_ sender: NSApplication) -> Bool { true }

    /// Quitting closes the displayed view and waits for it, so no view stays open on the source.
    func applicationShouldTerminate(_ sender: NSApplication) -> NSApplication.TerminateReply {
        AppEnvironment.shared.shell.shutdown()
        // The hub keeps running (devices, machines); an open Add Device
        // sheet's code is withdrawn.
        AppEnvironment.shared.model.deviceStore?.endAddDevice()
        // An open Test Run window: its test hub stops and its directory goes.
        AppEnvironment.shared.testRun.close(wait: true)
        return .terminateNow
    }
}
