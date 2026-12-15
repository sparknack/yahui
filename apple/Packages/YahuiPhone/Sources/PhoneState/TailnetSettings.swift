import AppState
import Foundation
import Observation
#if canImport(CryptoKit)
import CryptoKit
#endif

// Settings › Tailscale (docs/02-gateway/02.09): the device's own Tailscale node. The node is in the
// client library, which dials through it by itself once it is running; this keeps the setting, starts
// and stops the node and follows its status. Foundation and AppState only (tested with a fake node).

@MainActor @Observable public final class TailnetSettings {
    public nonisolated static let enabledKey = "phone.tailnet"
    public nonisolated static let controlKey = "phone.tailnetControl"
    public nonisolated static let nameKey = "phone.tailnetName"

    /// This build has the node (not a Mac or test build): the page is offered only then.
    public let offered: Bool
    /// Use Tailscale (off by default): the node runs while it is on.
    public private(set) var enabled: Bool
    /// The control server's URL as typed; empty: Tailscale's. Changed only while off.
    public private(set) var controlURL: String
    /// The node's name as the user set it, a DNS label; empty: the default. Changed only while off.
    public private(set) var customName: String
    /// The name the node was last started with.
    private var startedName: String?
    /// The node's status as it last reported it.
    public private(set) var status: TailnetInfo
    /// The last start, sign-in or sign-out that failed, in the node's words.
    public private(set) var failure: String?
    /// The sign-in page in the system's web authentication session: opened by Sign In…, ended once the state
    /// leaves `needs_login` and when the session ends by itself (`sessionEnded`). The background leaves it
    /// open: a sign-in confirmed in another app is finished back on the same page.
    public private(set) var signInSession: SignInSession?
    /// Runs when the node reaches `running` and when it leaves it: the hubs are checked again at once,
    /// with or without their `tailnet:` candidates.
    @ObservationIgnored public var onRunningChanged: (() -> Void)?

    @ObservationIgnored private let node: any TailnetNode
    @ObservationIgnored private let storage: PreferenceStorage
    /// The node's default name, read when it starts (`hostname(deviceName:pad:)` in the app).
    @ObservationIgnored private let fallbackName: () -> String
    /// Makes the state directory (a name from `directoryName`) and gives its absolute path.
    @ObservationIgnored private let prepare: (String) throws -> String
    /// The status loop while the setting is on (`follow`); cancelled with the model.
    @ObservationIgnored nonisolated(unsafe) private var following: Task<Void, Never>?
    @ObservationIgnored private var launchedOnce = false
    /// Sign In was tapped and the node has no page yet: it is shown when it comes.
    @ObservationIgnored private var wantsPage = false
    /// The id of the last session opened.
    @ObservationIgnored private var lastSession = 0

    /// One sign-in session: the page it shows, and an id that tells it from the sessions before it, so the
    /// end of one already replaced or ended is not taken for the end of the one open now.
    public struct SignInSession: Equatable, Sendable {
        public let id: Int
        public let page: URL
    }

    public init(node: any TailnetNode, storage: PreferenceStorage, defaultName: @escaping () -> String,
                prepare: @escaping (String) throws -> String) {
        let available = node.available
        self.node = node; self.storage = storage; fallbackName = defaultName; self.prepare = prepare
        offered = available
        enabled = storage.load(Bool.self, forKey: Self.enabledKey) ?? false
        controlURL = storage.load(String.self, forKey: Self.controlKey) ?? ""
        customName = storage.load(String.self, forKey: Self.nameKey) ?? ""
        status = available ? node.status() : TailnetInfo()
    }

    deinit { following?.cancel() }

    /// What to show as wrong: a failed action, else the node's own last failure.
    public var problem: String? { failure ?? (status.error.isEmpty ? nil : status.error) }

    /// The control server and the node's name can be changed: only while the setting is off.
    public var editable: Bool { !enabled }

    /// The node's name when the user set none, read now.
    public var defaultName: String { fallbackName() }

    /// The name the node takes at its next start: the user's, else the default.
    public var name: String { customName.isEmpty ? defaultName : customName }

    /// The name field's placeholder: the default name; while on, the name the node was started with.
    public var namePlaceholder: String { enabled ? (startedName ?? defaultName) : defaultName }

    /// The node's state; nil when this build has no node (a pairing that reached no tailnet address
    /// words its remedy by it).
    public var nodeState: TailnetInfo.State? { offered ? status.state : nil }

    /// The node's state in a word or two, the same on Settings › Tailscale and in the pairing screen's
    /// Tailscale row: Off, Starting, Sign In, Waiting for approval, or the tailnet's domain once running.
    public var stateWords: String {
        switch status.state {
        case .off: PL10n.t("tailnet.state.off")
        case .starting: PL10n.t("tailnet.state.starting")
        case .needsLogin: PL10n.t("tailnet.state.needsLogin")
        case .needsApproval: PL10n.t("tailnet.state.needsApproval")
        case .running: status.tailnet
        }
    }

    /// At app launch, once: starts the node when the setting is on.
    public func launched() async {
        guard offered, !launchedOnce else { return }
        launchedOnce = true
        if enabled { await start() }
    }

    /// Use Tailscale on (starts the node) or off (stops it; its identity stays, so on again needs no
    /// new sign-in).
    public func setEnabled(_ on: Bool) async {
        guard offered, on != enabled else { return }
        enabled = on
        storage.save(on, forKey: Self.enabledKey)
        if on {
            await start()
        } else {
            failure = nil
            endSession()
            // The status loop ends once it has taken the node's `off`.
            node.stop()
        }
    }

    /// Another control server (empty: Tailscale's), while off. It is another identity, in its own
    /// directory; the old one is kept.
    public func setControlURL(_ url: String) {
        guard editable, url != controlURL else { return }
        controlURL = url
        storage.save(url, forKey: Self.controlKey)
    }

    /// The node's name as typed, while off: kept as a DNS label (`dnsLabel`); nothing left clears it, and
    /// the default applies. It is passed at the next start.
    public func setCustomName(_ typed: String) {
        let label = Self.dnsLabel(typed)
        guard editable, label != customName else { return }
        customName = label
        storage.save(label, forKey: Self.nameKey)
    }

    /// Sign In…: the node's sign-in page in a new session; the node is asked for one when it has none. A
    /// session still taken for open is replaced, so one the system took away without ending it is not in the
    /// way.
    public func signIn() async {
        guard status.state == .needsLogin else { return }
        failure = nil
        signInSession = nil
        wantsPage = true
        if showPage(status) { return }
        do {
            try await node.login()
        } catch {
            failure = Self.words(error)
            wantsPage = false
        }
    }

    /// The session `id` ended by itself: Cancel, in the page or in the system's prompt before it, or it could
    /// not be shown. Nothing opens again until Sign In…. The end of a session already replaced or ended
    /// changes nothing.
    public func sessionEnded(_ id: Int) {
        guard signInSession?.id == id else { return }
        endSession()
    }

    /// No session, and none opens when a page comes.
    private func endSession() {
        signInSession = nil
        wantsPage = false
    }

    /// Sign Out: the node leaves the tailnet and waits for a sign-in again.
    public func signOut() async {
        guard status.state == .running || status.state == .needsApproval else { return }
        failure = nil
        do { try await node.logout() } catch { failure = Self.words(error) }
    }

    /// Back from the background, or a network path change: the node (when on) rebinds its sockets and
    /// looks at its links again, then `check` checks the hubs' links.
    public func wake(then check: () -> Void) {
        if offered && enabled { node.wake() }
        check()
    }

    // MARK: - Names

    /// The state directory under Application Support: `tailnet/default` for Tailscale's control server,
    /// `tailnet/custom-<the first 16 hex digits of the URL's SHA-256>` for another one.
    public nonisolated static func directoryName(control: String) -> String {
        let url = control.trimmingCharacters(in: .whitespacesAndNewlines)
        return url.isEmpty ? "tailnet/default" : "tailnet/custom-" + digest16(url)
    }

    nonisolated static func digest16(_ s: String) -> String {
        #if canImport(CryptoKit)
        return SHA256.hash(data: Data(s.utf8)).prefix(8).map { String(format: "%02x", $0) }.joined()
        #else
        // Builds without CryptoKit (Linux, tests only): FNV-1a, still one name per URL.
        var h: UInt64 = 0xcbf2_9ce4_8422_2325
        for b in s.utf8 { h = (h ^ UInt64(b)) &* 0x0000_0100_0000_01b3 }
        return String(format: "%016llx", h)
        #endif
    }

    /// The node's default name in the tailnet: `yahui-` and the device name as a DNS label (`dnsLabel`, at
    /// most 63 characters in all); `yahui-iphone` or `yahui-ipad` when nothing of the name is left.
    public nonisolated static func hostname(deviceName: String?, pad: Bool) -> String {
        let prefix = "yahui-"
        let label = dnsLabel(deviceName ?? "", limit: 63 - prefix.count)
        return prefix + (label.isEmpty ? (pad ? "ipad" : "iphone") : label)
    }

    /// `text` as a DNS label of at most `limit` characters: lowercase ASCII letters, digits and hyphens.
    /// Accents are folded; spaces, dots, underscores and hyphens between other characters become one
    /// hyphen; other characters are dropped; no hyphen at either end. Empty when nothing is left.
    public nonisolated static func dnsLabel(_ text: String, limit: Int = 63) -> String {
        var label = ""
        var gap = false
        for c in text.folding(options: .diacriticInsensitive, locale: nil).lowercased() {
            if c.isASCII, c.isLetter || c.isNumber {
                if gap, !label.isEmpty { label.append("-") }
                gap = false
                label.append(c)
            } else if c == " " || c == "-" || c == "_" || c == "." {
                gap = true
            }
        }
        label = String(label.prefix(limit))
        while label.hasSuffix("-") { label.removeLast() }
        return label
    }

    // MARK: - The node

    private func start() async {
        failure = nil
        let control = controlURL.trimmingCharacters(in: .whitespacesAndNewlines)
        let directory: String
        do {
            directory = try prepare(Self.directoryName(control: control))
        } catch {
            failure = error.localizedDescription
            return
        }
        let host = name
        startedName = host
        follow()
        var e: String?
        do {
            try await node.start(directory: directory, hostname: host, controlURL: control)
        } catch {
            e = Self.words(error)
        }
        // Turned off while it started: the stop issued then may have come before the start took
        // effect, so it is stopped again.
        guard enabled else {
            node.stop()
            return
        }
        failure = e
    }

    /// Applies each status the node reports (the only place `status` changes, so they never go back),
    /// while the setting is on: started with the node, it ends once the setting is off and it has taken
    /// the node's `off` (on again before that keeps it). One loop at a time; none while off.
    private func follow() {
        guard following == nil else { return }
        let node = self.node
        following = Task { [weak self] in
            var seen = self?.status.seq ?? 0
            while !Task.isCancelled {
                let s = await node.nextStatus(seen: seen)
                guard let self, !Task.isCancelled else { return }
                seen = s.seq
                if s != self.status { self.apply(s) }
                if !self.enabled && s.state == .off {
                    self.following = nil
                    return
                }
            }
        }
    }

    func apply(_ s: TailnetInfo) {
        let wasRunning = status.state == .running
        status = s
        if s.state != .needsLogin {
            endSession()
        } else if wantsPage {
            showPage(s)
        }
        if (s.state == .running) != wasRunning { onRunningChanged?() }
    }

    /// Opens a session on the status's sign-in page when none is open; whether one is open now. Only a web
    /// page: the session takes nothing else.
    @discardableResult private func showPage(_ s: TailnetInfo) -> Bool {
        if signInSession == nil, let u = URL(string: s.authURL), ["http", "https"].contains(u.scheme?.lowercased() ?? "") {
            lastSession += 1
            signInSession = SignInSession(id: lastSession, page: u)
        }
        return signInSession != nil
    }

    /// Why a node call failed, in the node's words.
    private static func words(_ error: any Error) -> String {
        (error as? TailnetFailure)?.message ?? "\(error)"
    }
}
