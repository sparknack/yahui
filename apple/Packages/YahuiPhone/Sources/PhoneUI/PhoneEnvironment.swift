#if os(iOS)
import AppState
import BackgroundTasks
import Foundation
import LocalAuthentication
import Network
import Observation
import PhoneState
import Security
import SwiftUI
import UIKit
import UsageWidget
import YahuiBridge

/// PhoneState's pairing seam over the client library (YahuiBridge).
struct LibraryPairing: DevicePairing {
    func pair(text: String, deviceName: String, kind: String) async -> Result<String, PhonePairingFailure> {
        await pair(text: text, deviceName: deviceName, kind: kind) { _ in }
    }

    func pair(text: String, deviceName: String, kind: String,
              waiting: @escaping @Sendable (Int) -> Void) async -> Result<String, PhonePairingFailure> {
        switch await LivePairing.pair(text: text, deviceName: deviceName, kind: kind, waiting: waiting) {
        case .paired(let credential): .success(credential)
        case let .failed(code, detail): .failure(PhonePairingFailure.from(code: code, detail: detail))
        }
    }
}

/// Face ID, Touch ID, Optic ID or the passcode (device owner authentication).
enum DeviceOwnerAuth {
    static var kind: DeviceAuth {
        let c = LAContext()
        guard c.canEvaluatePolicy(.deviceOwnerAuthenticationWithBiometrics, error: nil) else { return .passcode }
        switch c.biometryType {
        case .faceID: return .faceID
        case .touchID: return .touchID
        case .opticID: return .opticID
        default: return .passcode
        }
    }

    /// Nil when the owner authenticated; else why not, in words.
    static func authenticate(_ reason: String) async -> String? {
        let c = LAContext()
        var error: NSError?
        guard c.canEvaluatePolicy(.deviceOwnerAuthentication, error: &error) else {
            return error?.localizedDescription ?? "This device has no passcode."
        }
        do {
            return try await c.evaluatePolicy(.deviceOwnerAuthentication, localizedReason: reason) ? nil : "Not authenticated."
        } catch {
            return error.localizedDescription
        }
    }
}

/// The paired hubs' credentials (addresses, pinned fingerprint, this
/// device's private key per hub) in the Keychain: this device only, never
/// synced, after first unlock (the app reconnects in the background of a
/// locked phone too).
public final class KeychainVault: InviteVault {
    let service: String
    let account = "invites"

    public init(service: String = "local.yahui.phone.invites") { self.service = service }

    private var query: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword, kSecAttrService as String: service, kSecAttrAccount as String: account]
    }

    public func load() -> String? {
        var q = query
        q[kSecReturnData as String] = true
        q[kSecMatchLimit as String] = kSecMatchLimitOne
        var out: CFTypeRef?
        guard SecItemCopyMatching(q as CFDictionary, &out) == errSecSuccess, let d = out as? Data else { return nil }
        return String(data: d, encoding: .utf8)
    }

    public func save(_ text: String) throws {
        let data = Data(text.utf8)
        let update = SecItemUpdate(query as CFDictionary, [kSecValueData as String: data] as CFDictionary)
        if update == errSecSuccess { return }
        var add = query
        add[kSecValueData as String] = data
        // The credentials hold this device's private keys: never synced,
        // never restored onto another device, readable after first unlock
        // (the app reconnects in the background of a locked phone).
        add[kSecAttrAccessible as String] = kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly
        add[kSecAttrSynchronizable as String] = kCFBooleanFalse
        let s = SecItemAdd(add as CFDictionary, nil)
        guard s == errSecSuccess else {
            // The system's words for the status, which the pairing screen shows.
            let why = SecCopyErrorMessageString(s, nil) as String?
            throw NSError(domain: NSOSStatusErrorDomain, code: Int(s), userInfo: why.map { [NSLocalizedDescriptionKey: $0] } ?? [:])
        }
    }

    public func clear() { SecItemDelete(query as CFDictionary) }
}

/// The process-wide objects of the iPhone app: the shared AppModel (stores
/// and the client), the phone's navigation, and the invite vault.
@MainActor @Observable public final class PhoneEnvironment {
    public let model: AppModel
    public let nav: PhoneNavigation
    /// The workspaces shown last and their panes (the pane switcher's recent capsules; this device only).
    public let recents: RecentWorkspaces
    /// The terminals, one set for the process (Ghostty runtime, session surfaces and views),
    /// shared by the iPhone's screens and the iPad's window (`PhoneTerminals.shell`).
    public let terminals: PhoneTerminals
    /// The file viewer of the phone's sheet (made when first shown).
    @ObservationIgnored var viewerStorage: AnyObject?
    /// The same, drawn by ZeroKit (made when first shown).
    @ObservationIgnored var zeroKitViewerStorage: AnyObject?
    /// The Changes sheet's workspace while it shows (ChangesSheet.swift).
    public var changesSheet: WorkspaceRef?
    @ObservationIgnored let vault: InviteVault
    @ObservationIgnored let storage: PreferenceStorage
    /// What the paired invites name (no tokens), for Settings.
    public private(set) var invites: [InviteSummary] = []
    /// When the app last came back to the foreground (the connection sheet's note).
    public private(set) var foregroundedAt: Date?
    /// The iPad's window is shown (regular width: PadRoot), not the iPhone's screens. A change
    /// (the Duo folded or unfolded, a window narrowed or widened) hands over what the other
    /// layout opens on: the focused pane (`WindowState.handOver`; the window follows Herdr's
    /// zoom, the iPhone's screens do not), the workspace moved to in the window
    /// (`PhoneNavigation.layoutChanged`), and the shared terminal view (`PhoneTerminals`).
    public var showsWindow = false {
        didSet {
            guard showsWindow != oldValue else { return }
            model.window.handOver(toWindow: showsWindow, displayed: model.displayedTab)
            handOverSettings(toWindow: showsWindow)
            nav.layoutChanged(toWindow: showsWindow, sidebarTab: sidebarTab)
            terminals.windowShown(showsWindow)
        }
    }

    /// Require Face ID (default off).
    public let lock: AppLock
    /// Settings › Tailscale: the device's own Tailscale node (off by default; offered when the build has it).
    public let tailnet: TailnetSettings
    /// Settings › Network debug: the capsule's numbers (off: nothing runs).
    public let netCapsule: NetCapsuleStore
    @ObservationIgnored private var pathMonitor: NWPathMonitor?
    @ObservationIgnored private var lastPath: String?
    /// The background task that keeps the connections for a while in the background.
    @ObservationIgnored private let backgroundTime: BackgroundTime

    public init(storage: PreferenceStorage, vault: InviteVault) {
        self.storage = storage
        self.vault = vault
        backgroundTime = BackgroundTime(
            begin: { expired in
                // The system calls the handler on the main thread.
                let id = UIApplication.shared.beginBackgroundTask(withName: "Connections") {
                    MainActor.assumeIsolated { expired() }
                }
                return id == .invalid ? nil : id.rawValue
            },
            end: { UIApplication.shared.endBackgroundTask(UIBackgroundTaskIdentifier(rawValue: $0)) })
        lock = AppLock(storage: storage)
        let pad = UIDevice.current.userInterfaceIdiom == .pad
        tailnet = TailnetSettings(node: LiveTailnet(), storage: storage,
                                  defaultName: { TailnetSettings.hostname(deviceName: storage.load(String.self, forKey: "phone.deviceName"), pad: pad) },
                                  prepare: PhoneEnvironment.tailnetDirectory)
        // The iPhone's own default terminal size; the iPad keeps the Mac's.
        model = AppModel(storage: storage, windowId: "phone",
                         terminalFontSize: UIDevice.current.userInterfaceIdiom == .phone ? TerminalPreferences.phoneDefaultSize : nil)
        // The iPhone's screens (one pane at a time, chosen on the phone: no maximize, no Herdr
        // zoom) until the window shows (`showsWindow`), which follows Herdr's zoom.
        model.window.followsSharedZoom = false
        // The agent choice of New Tab, Split and Start Agent… (AgentPickTouchSheet: the
        // iPhone's medium sheet, the iPad's form sheet); no ⌥ to invert it.
        model.offersAgentPick = true
        // A web link (`AppModel.openLink`): Safari or the default browser, the mail app for mailto.
        model.openExternal = { UIApplication.shared.open($0) }
        nav = PhoneNavigation(storage: storage)
        recents = RecentWorkspaces(storage: storage)
        // Project icons from GitHub: fetched and cached by this device only.
        let prefs = model.preferences
        var fetcher: any IconFetching = GitHubAvatarFetcher(size: 66)
        #if DEBUG
        // UI tests (YAHUI_UITEST_ICONS): a drawn image instead of GitHub (nothing leaves the simulator).
        if ProcessInfo.processInfo.environment["YAHUI_UITEST_ICONS"] != nil {
            fetcher = StubIconFetcher()
            // What an earlier run with the real fetcher cached (a failure included) does not count.
            if let c = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first {
                try? FileManager.default.removeItem(at: c.appendingPathComponent("project-icons", isDirectory: true))
            }
        }
        #endif
        model.projectIcons = ProjectIconStore(
            directory: FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
                .appendingPathComponent("project-icons", isDirectory: true),
            fetcher: fetcher, enabled: { MainActor.assumeIsolated { prefs.projectIconsFromGitHub } })
        terminals = PhoneTerminals(model: model)
        // Latency traces describe this device so (Settings › Latency debug); the network follows the path.
        model.traces.device = (UIDevice.current.userInterfaceIdiom == .pad ? "ipad" : "iphone",
                               TraceBook.buildWord(Bundle.main.infoDictionary), nil)
        let m = model
        // The library's links, events and probes (wire bytes; hub, machine and relay-leg round trips).
        let capsule = NetCapsuleStore(storage: storage, source: { m.client as? any NetworkDebugSource },
                                      context: { (m.connection.hubs, m.connection.machines) },
                                      probing: { m.client as? any NetProbing })
        #if DEBUG
        if ProcessInfo.processInfo.environment["YAHUI_UITEST_NETDEBUG"] != nil { capsule.enabled = true }
        #endif
        netCapsule = capsule
        // The pane modes the user chose come back with the stack.
        for (k, v) in nav.modes {
            let parts = k.split(separator: "/", maxSplits: 1).map(String.init)
            if parts.count == 2, let mode = PaneMode(rawValue: v) { model.chats.setMode(mode, machineId: parts[0], paneId: parts[1]) }
        }
        // What is on screen as chat: the iPad's window, else the pane screen's pane.
        model.onScreenReader = { [weak self] in self?.onScreen() ?? .nothing }
        // The panes looked at, for `terminal.seen`: the iPad's window, else the pane screen's pane.
        model.seenScopeReader = { [weak self] in
            guard let self else { return nil }
            return PhoneOnScreen.seenScope(self.model, lock: self.lock, window: self.showsWindow, workspace: self.nav.workspace)
        }
        // A Herdr address's pane: on the iPhone's screens in place of the shown workspace, with the Pane menu's way
        // back (PaneJump.swift); the iPad's window selects it as any other pick (no way back there).
        model.paneJump = { [weak self] to, from in
            guard let self, !self.showsWindow else { return false }
            self.nav.jump(to: to, from: from, model: self.model)
            return true
        }
        model.jumpOffersReturn = { [weak self] in self?.showsWindow == false }
        // The node reached `running` or left it: the hubs are dialled again at once, with or without their
        // `tailnet:` candidates. Started now when Settings › Tailscale is on.
        tailnet.onRunningChanged = { [weak self] in self?.model.client?.recheckConnections() }
        let node = tailnet
        Task { await node.launched() }
    }

    /// The node's state directory under Application Support (`name`: `tailnet/default`,
    /// `tailnet/custom-…`): made when missing, readable after the first unlock (the app reconnects in the
    /// background of a locked device), and left out of backups (a restored device signs in again). Never
    /// deleted: another control server is another directory.
    nonisolated static func tailnetDirectory(_ name: String) throws -> String {
        let fm = FileManager.default
        let support = try fm.url(for: .applicationSupportDirectory, in: .userDomainMask, appropriateFor: nil, create: true)
        let dir = support.appendingPathComponent(name, isDirectory: true)
        try fm.createDirectory(at: dir, withIntermediateDirectories: true)
        for var url in [support.appendingPathComponent("tailnet", isDirectory: true), dir] {
            try fm.setAttributes([.protectionKey: FileProtectionType.completeUntilFirstUserAuthentication], ofItemAtPath: url.path)
            var values = URLResourceValues()
            values.isExcludedFromBackup = true
            try url.setResourceValues(values)
        }
        return dir.path
    }

    /// The chat on screen (`AppModel.onScreenReader`).
    private func onScreen() -> OnScreen {
        PhoneOnScreen.of(model, lock: lock, window: showsWindow, workspace: nav.workspace)
    }

    public var paired: Bool { !invites.isEmpty }

    /// The usage widget's file, written with every account usage reading.
    private let usageWidget = UsageWidgetFeed()

    // What is presented over either layout: kept here, not in the layout's own views, so the iPhone's screens and the
    // window present the same thing when one takes the other's place (a fold, a window narrowed or widened).
    /// Settings' pushed pages on iPhone.
    var settingsPath: [SettingsPage] = []
    /// Settings' chosen page in the window.
    var settingsPage: SettingsPage? = .machines
    /// Settings is up: the sheet over the iPhone's Home (the lists' gear), the cover over the window.
    var settingsShown = false
    /// The pairing sheet is up (Home's Pair button with no invite, the window's Open Invite).
    var pairingShown = false
    /// The connection sheet is up (the status slot's pill).
    var connectionShown = false

    /// Settings' place handed to the other layout (`SettingsHandOver`): the page pushed on iPhone is the window's
    /// chosen page, and back.
    private func handOverSettings(toWindow: Bool) {
        if toWindow {
            settingsPage = SettingsHandOver.chosen(pushed: settingsPath, chosen: settingsPage, first: .machines)
        } else {
            settingsPath = SettingsHandOver.pushed(chosen: settingsPage, pushed: settingsPath, ownPages: SettingsPage.ownPages)
        }
    }

    /// The usage widget's background refresh (`UsageWidgetRefresh`): the client starts when it had ended, else its
    /// links are checked; the wait ends with the first reading newer than the file's (the feed writes it and reloads
    /// the widget) or at the limit; then the next wake is asked for. True: a newer reading was written.
    public func refreshUsageWidget() async -> Bool {
        let before = UsageSnapshotFile.url.flatMap(UsageSnapshotFile.read).flatMap(UsageWidgetRefresh.newest)
        let writes = usageWidget.writes()
        if model.client == nil {
            start()
        } else {
            tailnet.wake { [weak self] in self?.model.client?.recheckConnections() }
        }
        let got = await UsageWidgetRefresh.reading(in: writes, newerThan: before, limit: UsageWidgetRefresh.limit)
        scheduleUsageRefresh()
        return got != nil
    }

    /// The background refresh task's identifier (`UsageWidgetRefresh.identifier`), which the app registers.
    public static var usageRefreshTask: String { UsageWidgetRefresh.identifier ?? "" }

    /// Asks the system for the next background refresh of the usage widget; nil when asked, else why not (the
    /// Simulator has no background tasks).
    @discardableResult func scheduleUsageRefresh() -> String? {
        guard let id = UsageWidgetRefresh.identifier, UsageSnapshotFile.url != nil else { return "no task or group in this build" }
        let request = BGAppRefreshTaskRequest(identifier: id)
        request.earliestBeginDate = Date().addingTimeInterval(UsageWidgetRefresh.interval)
        do {
            try BGTaskScheduler.shared.submit(request)
            return nil
        } catch {
            return "\(error)"
        }
    }

    /// Debug builds with `YAHUI_CTL` (UI tests): the shown chat page answers scripts.
    public func startDebugBridge() {
        #if DEBUG
        PhoneDebugBridge.start(env: self)
        #endif
    }

    /// Starts the client from the kept invites, or shows the pairing state.
    public func start() {
        usageWidget.watch(model)
        #if DEBUG
        // UI tests (YAHUI_UITEST_DEMO): a made-up fleet instead of a hub (DemoClient).
        if ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO"] != nil {
            model.start(invites: "", source: nil) { _ in DemoClient() }
            return
        }
        #endif
        // Also before pairing: a pairing through the device's own Tailscale node needs it awake.
        watchNetwork()
        guard let text = vault.load(), let summaries = try? Pairing.summaries(text) else {
            invites = []
            model.noInvite()
            return
        }
        invites = summaries
        // Every hub credential the client uses (machine hubs from the Mac's
        // directory included), so machines stay reachable without the Mac.
        model.onHubCredentials = { [weak self] all in self?.keepAll(all) }
        let tracing = model.debug.latencyTracing
        // The Workspace Groups last seen, shown at the next start until their stores answer.
        let groupsCache = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent("workspace-groups.json").path
        let usageCache = FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?
            .appendingPathComponent("account-usage.json").path
        let kept = Self.keptPath.flatMap(KeptFile.prepared)
        model.start(invites: text, source: nil) {
            try LiveClient(invites: $0, platform: "apple-ios", latencyTracing: tracing, coldStartMsAgo: ProcessStart.coldStartMsAgo(),
                           groupsCachePath: groupsCache, accountUsageCachePath: usageCache, keptPath: kept)
        }
    }

    /// Pairs with a credential (merged with the ones kept) and reconnects.
    /// The pairing flow ends here; a pasted credential (test harnesses:
    /// `yahui-gateway hub device add --generate-key`) too.
    public func pair(_ text: String) throws(PairingError) {
        try Pairing.keep(text, in: vault)
        start()
    }

    /// A pairing screen's model: the library pairs, the credential is kept.
    public func pairingFlow() -> PhonePairingFlow {
        let model = Self.modelIdentifier
        return PhonePairingFlow(pairer: LibraryPairing(), deviceName: DeviceName.proposed(model: model),
                                kind: DeviceName.kind(model: model), tailnetState: { [weak self] in self?.tailnet.nodeState }) { [weak self] credential in
            guard let self else { return }
            do { try self.pair(credential) } catch { throw error }
        }
    }

    /// The client's credentials replace the kept ones (no restart: the
    /// running client has them already). Never empty: a failed read keeps
    /// what is there.
    private func keepAll(_ all: String) {
        guard let found = try? Pairing.summaries(all), !found.isEmpty else { return }
        try? vault.save(all)
    }

    /// `hw.machine` (e.g. `iPhone17,1`): no entitlement needed.
    static var modelIdentifier: String {
        if let sim = ProcessInfo.processInfo.environment["SIMULATOR_MODEL_IDENTIFIER"] { return sim }
        var u = utsname()
        uname(&u)
        return withUnsafeBytes(of: &u.machine) { raw in
            String(decoding: raw.prefix { $0 != 0 }, as: UTF8.self)
        }
    }

    /// This device's name as the Macs it paired with show it (Settings).
    public var deviceName: String? { storage.load(String.self, forKey: "phone.deviceName") }

    /// The name used at pairing (shown in Settings afterwards).
    public func rememberDeviceName(_ name: String) {
        storage.save(DeviceName.cleaned(name, model: Self.modelIdentifier), forKey: "phone.deviceName")
    }

    /// Renames this device on every Mac it paired with (not on machine
    /// hubs: they get the name with their Mac's next registry copy).
    public func renameDevice(_ name: String) async -> Bool {
        let n = DeviceName.cleaned(name, model: Self.modelIdentifier)
        guard let client = model.client, let text = vault.load(),
              let arr = try? JSONSerialization.jsonObject(with: Data(text.utf8)) as? [[String: Any]] else { return false }
        let primaries = Set(arr.filter { ($0["manager"] as? String ?? "").isEmpty }.compactMap { $0["gateway_id"] as? String })
        var ok = false
        for h in model.connection.hubs where primaries.contains(h.gatewayId) {
            do { try await client.renameThisDevice(hubIndex: h.index, name: n); ok = true } catch {}
        }
        if ok { storage.save(n, forKey: "phone.deviceName") }
        return ok
    }

    /// Wi-Fi joined or left, VPN (Tailscale) up or down: the device's own
    /// Tailscale node (when on) rebinds and looks at its links, then the
    /// library re-dials what is down and probes what is up, on every address.
    private func watchNetwork() {
        guard pathMonitor == nil else { return }
        let m = NWPathMonitor()
        m.pathUpdateHandler = { [weak self] path in
            let key = "\(path.status)|" + path.availableInterfaces.map { "\($0.name)" }.joined(separator: ",")
            let network = path.status != .satisfied ? nil
                : path.usesInterfaceType(.wifi) ? "wifi" : path.usesInterfaceType(.cellular) ? "cellular"
                : path.usesInterfaceType(.wiredEthernet) ? "wired" : "other"
            let preload = PreloadNetwork.of(satisfied: path.status == .satisfied, expensive: path.isExpensive, constrained: path.isConstrained)
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.model.traces.device?.network = network
                self.model.preloads.network = preload
                if let last = self.lastPath, last != key { self.tailnet.wake { self.model.client?.recheckConnections() } }
                self.lastPath = key
            }
        }
        m.start(queue: DispatchQueue(label: "yahui.path"))
        pathMonitor = m
    }

    /// Unpairs one hub paired here (with the machine hubs its directory gave) and reconnects
    /// with what is left; the last one: nothing is kept and the app is not paired.
    public func unpair(gatewayId: String) {
        if let text = vault.load(), let rest = Pairing.removing(gatewayId: gatewayId, from: text) {
            try? vault.save(rest)
        } else {
            vault.clear()
            nav.popToHome()
        }
        // What the device kept of the hub goes with it, also when it was the last one (no client
        // starts then to do it).
        if let path = Self.keptPath {
            let left = (try? Pairing.summaries(vault.load() ?? "")) ?? []
            KeptFile.retainHubs(path: path, gatewayIds: left.map(\.gatewayId))
        }
        start()
    }

    /// The file of what a start shows before the hubs answer, beside the groups cache.
    static var keptPath: String? {
        FileManager.default.urls(for: .cachesDirectory, in: .userDomainMask).first?.appendingPathComponent("start-cache.json").path
    }

    /// Into the background: the time iOS gives (about 30 s) keeps the
    /// connections, so a short switch to another app comes back to a live
    /// screen (BackgroundTime).
    public func enteredBackground() {
        // Nothing is on screen.
        model.window.windowVisible = false
        // Home's list leaves its edit state (Reorder): the app comes back to the list at rest.
        nav.endReorder()
        // Latency traces: the actions under way are left.
        model.traces.backgrounded()
        backgroundTime.enteredBackground()
        // The usage widget's next background refresh.
        scheduleUsageRefresh()
    }

    /// Active again: restarts a client that ended. Back from the
    /// background, the device's own Tailscale node (when on) rebinds its
    /// sockets first, then the links are checked at once (what died while the
    /// app was suspended is dialled again without waiting) and the screens keep
    /// what they showed unless it is still down after a short grace
    /// (`AppModel.resumed`); else everything is re-read.
    public func becameActive() {
        foregroundedAt = Date()
        // On screen again, before the links are checked (`AppModel.resumed`).
        model.window.windowVisible = true
        guard backgroundTime.becameActive() else {
            if model.client == nil, paired { start() } else { model.refreshAll() }
            return
        }
        tailnet.wake {
            if model.client == nil, paired { start(); return }
            // Latency traces: `app.foreground`, its reconnect included (begun before the links are checked).
            model.traces.foregrounded()
            model.resumed()
        }
    }

    /// Selections that point at nothing any more are dropped once the catalogs are current.
    public func prune() {
        let catalogs = model.catalog.catalogs
        let current = model.connection.discoverySettled && !catalogs.isEmpty
            && model.catalog.watched.allSatisfy { catalogs[$0].map { !$0.stale } ?? false }
        nav.followGroups(model.sidebar.groupIDs, current: current)
        guard current else { return }
        let open = nav.paths.values.flatMap { $0.compactMap { r -> WorkspaceRef? in if case .workspace(let w) = r { return w }; return nil } }
        let known = HomeModel.knownWorkspaces(model: model, open: open)
        nav.prune(knownWorkspaces: known, knownRows: model.sidebar.navigationRows, current: current)
    }

    /// The groups of the Groups tab (Home on iPhone, and in the iPad's sidebar).
    var tabGroups: [SidebarGroupRow] { model.sidebar.shape.groups }

    /// The list the iPad's sidebar shows.
    var sidebarTab: HomeTab { nav.sidebarTab(grouped: model.preferences.groupProjects, groups: tabGroups.map(\.id)) }

    /// The window shows its selected workspace (picked in its sidebar, or reached another way):
    /// the iPhone's screens open on it after a fold, from the list the sidebar shows.
    func followWindow() {
        guard let ref = model.window.selectedWorkspace else { return }
        nav.followWindow(ref, sidebarTab: sidebarTab)
    }

    /// The pane's mode as shown (chat or terminal), and the user's choice.
    public func mode(_ machineId: String, _ paneId: String) -> PaneMode { model.paneMode(machineId, paneId) }

    /// The user's choice; the navigation keeps it (it follows the model's choices, PhoneRoot).
    public func setMode(_ mode: PaneMode, _ machineId: String, _ paneId: String) {
        model.chats.setMode(mode, machineId: machineId, paneId: paneId)
    }
}
#if DEBUG
/// UI tests: an owner's picture drawn here (a 64 px square in a colour from the name), never fetched.
struct StubIconFetcher: IconFetching {
    func fetch(owner: String, etag: String?) async -> IconFetch {
        let hue = CGFloat(abs(owner.hashValue % 360)) / 360
        let img = UIGraphicsImageRenderer(size: CGSize(width: 64, height: 64)).image { ctx in
            UIColor(hue: hue, saturation: 0.7, brightness: 0.8, alpha: 1).setFill()
            ctx.fill(CGRect(x: 0, y: 0, width: 64, height: 64))
        }
        guard let png = img.pngData() else { return .failed }
        return .image(png, etag: nil)
    }
}
#endif
#endif
