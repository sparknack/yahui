import Foundation
import Observation

// Settings › Remote Access (step 3, docs/02-gateway/02.08-relay.md): a relay in the owner's Cloudflare
// account, on their own server (operator), or on someone else's (member). The owner's coding agent sets it
// up from a prompt (`yahui-gateway relay prompt`) and the guide the gateway ships (`relay-setup.md`); Yahui
// never holds Cloudflare credentials and the credential never leaves this Mac (only its SHA-256). The work
// is the bundled gateway's (`relay prompt | show | setup | check | rotate | remove`, YahuiMac's
// GatewayHub); these are the states shown.

/// Where the relay runs (`relay show` `kind`; docs/02-gateway/02.08 "Self-hosted relay").
public enum RelayKind: String, Equatable, Sendable, CaseIterable {
    /// The Worker in the owner's Cloudflare account (the default).
    case cloudflare
    /// `yahui-gateway relay serve` on the owner's own server.
    case selfhost

    public init(word: String?) { self = word.flatMap(RelayKind.init(rawValue:)) ?? .cloudflare }
    public var title: String { L10n.t(self == .cloudflare ? "relay.kind.cloudflare" : "relay.kind.selfhost") }
}

/// The relay listener of a hub, as `hub.status` words it.
public enum RelayLink: String, Equatable, Sendable {
    case off
    case connecting
    case connected
    /// The relay refused the credential (its secret is not set yet, or was
    /// rotated away).
    case unauthorized
    /// Cloudflare's free quota is used up for today (or a rate limit).
    case overQuota = "over_quota"
    case failed

    public init(word: String?) { self = word.flatMap(RelayLink.init(rawValue:)) ?? .off }

    public var title: String {
        switch self {
        case .off: L10n.t("relay.link.off")
        case .connecting: L10n.t("relay.link.connecting")
        case .connected: L10n.t("relay.link.connected")
        case .unauthorized: L10n.t("relay.link.unauthorized")
        case .overQuota: L10n.t("relay.link.overQuota")
        case .failed: L10n.t("relay.link.failed")
        }
    }

    /// Something the owner should see (and maybe act on).
    public var isProblem: Bool { self == .unauthorized || self == .overQuota || self == .failed }

    /// The state in words for a relay of `kind`: a self-hosted relay has no quota (its `over_quota` is its
    /// limits or refused attempts) and takes its credentials from a file on the server.
    public func title(for kind: RelayKind, role: RelayRole = .operator) -> String {
        guard kind == .selfhost else { return title }
        switch self {
        case .overQuota: return L10n.t("relay.selfhost.busy")
        case .unauthorized: return L10n.t(role == .member ? "relay.member.unauthorized" : "relay.selfhost.unauthorized")
        default: return title
        }
    }
}

/// What `relay remove` says: a self-hosted relay keeps running on the server; a member asks the operator
/// to remove its entry.
public struct RelayRemoval: Equatable, Sendable {
    public var reminder: String
    public var stopCommand: String?
    public var stopCommandSystemd: String?
    public init(reminder: String, stopCommand: String? = nil, stopCommandSystemd: String? = nil) {
        self.reminder = reminder; self.stopCommand = stopCommand; self.stopCommandSystemd = stopCommandSystemd
    }

    public static func parse(_ v: [String: Any]) -> RelayRemoval? {
        guard v["event"] as? String == "relay", let r = v["reminder"] as? String else { return nil }
        return RelayRemoval(reminder: r, stopCommand: v["stop_command"] as? String,
                            stopCommandSystemd: v["stop_command_systemd"] as? String)
    }
}

/// A self-hosted relay's kit and the commands the owner runs (never the credential).
public struct SelfhostKit: Equatable, Sendable {
    public var domain: String?
    public var kitDir: String?
    public var kitError: String?
    /// The app carries no Linux gateway for the server: shown as a problem.
    public var binaryError: String?
    public var arch: String
    public var ssh: String?
    public var copyCommand: String?
    public var startCommand: String?
    public var startCommandSystemd: String?
    /// `printf '%s\n' <hash> [<old hash>] | ssh … 'cat > …/credentials'`: hashes only.
    public var credentialsCommand: String?
    public var upgradeCommand: String?
    public var logsCommand: String?
    public var stopCommand: String?
    public var stopCommandSystemd: String?

    public init(domain: String? = nil, kitDir: String? = nil, kitError: String? = nil, binaryError: String? = nil,
                arch: String = "x86_64", ssh: String? = nil, copyCommand: String? = nil, startCommand: String? = nil,
                startCommandSystemd: String? = nil, credentialsCommand: String? = nil, upgradeCommand: String? = nil,
                logsCommand: String? = nil, stopCommand: String? = nil, stopCommandSystemd: String? = nil) {
        self.domain = domain; self.kitDir = kitDir; self.kitError = kitError; self.binaryError = binaryError
        self.arch = arch; self.ssh = ssh; self.copyCommand = copyCommand; self.startCommand = startCommand
        self.startCommandSystemd = startCommandSystemd; self.credentialsCommand = credentialsCommand
        self.upgradeCommand = upgradeCommand; self.logsCommand = logsCommand; self.stopCommand = stopCommand
        self.stopCommandSystemd = stopCommandSystemd
    }

    static func parse(_ v: [String: Any]) -> SelfhostKit {
        SelfhostKit(domain: v["domain"] as? String, kitDir: v["kit_dir"] as? String, kitError: v["kit_error"] as? String,
                    binaryError: v["binary_error"] as? String, arch: v["arch"] as? String ?? "x86_64", ssh: v["ssh"] as? String,
                    copyCommand: v["copy_command"] as? String, startCommand: v["start_command"] as? String,
                    startCommandSystemd: v["start_command_systemd"] as? String,
                    credentialsCommand: (v["credentials_command"] as? String) ?? (v["secret_command"] as? String),
                    upgradeCommand: v["upgrade_command"] as? String, logsCommand: v["logs_command"] as? String,
                    stopCommand: v["stop_command"] as? String, stopCommandSystemd: v["stop_command_systemd"] as? String)
    }
}

/// The relay as `relay show` reports it (never the credential itself).
public struct RelaySetting: Equatable, Sendable {
    public var configured: Bool
    /// The credential is made but no URL is set yet (before the first deploy).
    public var pending: Bool
    public var url: String?
    /// SHA-256 of the credential (what the Worker stores).
    public var credentialHash: String?
    /// A new credential waits for `rotate --finish`.
    public var rotating: Bool
    /// The command that gives the Worker the hashes it accepts (a deploy
    /// with the secrets file).
    public var secretCommand: String?
    /// `cf deploy --secrets-file '…'` and its `--dry-run`, and `cf auth login`.
    public var deployCommand: String
    public var dryRunCommand: String?
    public var loginCommand: String
    /// `npm ci` in the owner's relay folder (the project the app carries,
    /// copied to its home); nil for a gateway without the project.
    public var installCommand: String?
    public var link: RelayLink
    public var error: String?
    public var kind: RelayKind = .cloudflare
    /// A self-hosted relay: this Mac's part (operator or member).
    public var role: RelayRole = .operator
    /// This Mac's label in the relay's users file.
    public var label: String?
    /// A member: the text to send to the operator (its label and hashes; never the credential).
    public var sendToOperator: String?
    /// The bundled guide (`relay-setup.md`) next to the files it names.
    public var guide: String?
    /// The self-hosted relay's kit (kind `selfhost` only; its commands are for the guide, not shown).
    public var selfhost: SelfhostKit?

    public init(configured: Bool = false, pending: Bool = false, url: String? = nil, credentialHash: String? = nil,
                rotating: Bool = false, secretCommand: String? = nil, deployCommand: String = RelaySetting.defaultDeploy,
                dryRunCommand: String? = nil, loginCommand: String = RelaySetting.defaultLogin,
                installCommand: String? = nil, link: RelayLink = .off, error: String? = nil) {
        self.configured = configured; self.pending = pending; self.url = url; self.credentialHash = credentialHash
        self.rotating = rotating; self.secretCommand = secretCommand; self.deployCommand = deployCommand
        self.dryRunCommand = dryRunCommand; self.loginCommand = loginCommand; self.installCommand = installCommand
        self.link = link; self.error = error
    }

    public static let defaultDeploy = "cf deploy"
    public static let defaultLogin = "cf auth login"
    public static let none = RelaySetting()

    /// The relay's host for one line ("yahui-relay.example.workers.dev").
    public var host: String? { url.map { DeviceRoute.host("relay:\($0)") } }

    /// From `yahui-gateway relay show|setup|rotate` (`{"event":"relay",…}`).
    public static func parse(_ v: [String: Any]) -> RelaySetting? {
        guard v["event"] as? String == "relay" else { return nil }
        var r = RelaySetting(configured: v["configured"] as? Bool ?? false, pending: v["pending"] as? Bool ?? false,
                            url: v["url"] as? String,
                            credentialHash: v["credential_sha256"] as? String, rotating: v["rotating"] as? Bool ?? false,
                            secretCommand: v["secret_command"] as? String,
                            deployCommand: v["deploy_command"] as? String ?? defaultDeploy,
                            dryRunCommand: v["dry_run_command"] as? String,
                            loginCommand: v["login_command"] as? String ?? defaultLogin,
                            installCommand: v["install_command"] as? String,
                            link: RelayLink(word: v["state"] as? String), error: v["error"] as? String)
        r.kind = RelayKind(word: v["kind"] as? String)
        r.role = RelayRole(word: v["role"] as? String)
        r.label = v["label"] as? String
        r.sendToOperator = v["send_to_operator"] as? String
        r.guide = v["guide"] as? String
        if r.kind == .selfhost, r.role == .operator { r.selfhost = SelfhostKit.parse(v) }
        return r
    }
}

extension RelayCheck {
    /// From `yahui-gateway relay check` (`{"event":"relay_check",…}`).
    public static func parse(_ v: [String: Any]) -> RelayCheck? {
        guard v["event"] as? String == "relay_check" else { return nil }
        let proto = (v["protocol"] as? NSNumber)?.intValue
        // Protocol 0: not known (a self-hosted relay that refused the credential tells nothing): still compatible.
        let compatible = proto == 0 ? true : (v["compatible"] as? Bool ?? false)
        var c = RelayCheck(version: v["version"] as? String ?? "", compatible: compatible,
                           credentialAccepted: v["credential_accepted"] as? Bool ?? false,
                           kind: RelayKind(word: v["kind"] as? String), protocolVersion: proto)
        c.gatewayVersion = v["gateway_version"] as? String
        c.status = v["status"] as? String
        c.refusalMessage = v["refusal_message"] as? String
        c.setUp = v["set_up"] as? Bool ?? false
        c.url = v["url"] as? String
        return c
    }
}

/// What `relay check` learned from the deployed Worker.
public struct RelayCheck: Equatable, Sendable {
    public var version: String
    public var compatible: Bool
    public var credentialAccepted: Bool
    public var kind: RelayKind
    /// The relay's protocol (0: not known).
    public var protocolVersion: Int?
    /// The build of the gateway that checked ("0.0.5 (commit)", the kit's binary is of it).
    public var gatewayVersion: String?
    /// `accepted` | `not_accepted` | `not_accepted_yet` (a member the operator has not added).
    public var status: String?
    /// The relay operator's message to a refused client (self-hosted, public).
    public var refusalMessage: String?
    /// A member just set up by this check (the operator added it).
    public var setUp = false
    public var url: String?
    public init(version: String, compatible: Bool = true, credentialAccepted: Bool, kind: RelayKind = .cloudflare,
                protocolVersion: Int? = nil) {
        self.version = version; self.compatible = compatible; self.credentialAccepted = credentialAccepted
        self.kind = kind; self.protocolVersion = protocolVersion
    }
}

/// This Mac's part in a self-hosted relay (`relay show` `role`).
public enum RelayRole: String, Equatable, Sendable, CaseIterable {
    /// This Mac runs the server ("I run the server").
    case `operator`
    /// This Mac joins someone else's relay ("Someone else runs it").
    case member

    public init(word: String?) { self = word.flatMap(RelayRole.init(rawValue:)) ?? .operator }
    public var title: String { L10n.t(self == .operator ? "relay.role.operator" : "relay.role.member") }
}

/// What `relay prompt` prints (`{"event":"relay_prompt",…}`): the prompt for the owner's coding agent,
/// the bundled guide, and the relay's state after it prepared (or joined).
public struct RelayPrompt: Equatable, Sendable {
    public var kind: RelayKind
    public var role: RelayRole
    /// `setup` | `rotate` | `upgrade` | `remove`.
    public var task: String
    public var prompt: String
    public var guide: String?
    /// The guide's GitHub link with the section's anchor (`guide_url`): what Open Guide opens.
    public var guideURL: String?
    public var section: String?
    public var askUser: [String]
    public var relay: RelaySetting?

    public init(kind: RelayKind = .cloudflare, role: RelayRole = .operator, task: String = "setup", prompt: String,
                guide: String? = nil, section: String? = nil, askUser: [String] = [], relay: RelaySetting? = nil) {
        self.kind = kind; self.role = role; self.task = task; self.prompt = prompt; self.guide = guide
        self.section = section; self.askUser = askUser; self.relay = relay
    }

    public static func parse(_ v: [String: Any]) -> RelayPrompt? {
        guard v["event"] as? String == "relay_prompt", let p = v["prompt"] as? String else { return nil }
        var relay = (v["relay"] as? [String: Any]).flatMap(RelaySetting.parse)
        if relay?.guide == nil, let g = v["guide"] as? String { relay?.guide = g }
        var r = RelayPrompt(kind: RelayKind(word: v["kind"] as? String), role: RelayRole(word: v["role"] as? String),
                            task: v["task"] as? String ?? "setup", prompt: p, guide: v["guide"] as? String,
                            section: v["section"] as? String, askUser: v["ask_user"] as? [String] ?? [], relay: relay)
        r.guideURL = v["guide_url"] as? String
        return r
    }
}

/// The relay's management (the bundled gateway; a fake in tests).
public protocol RelayManaging: AnyObject, Sendable {
    func relay() async -> Result<RelaySetting, SetupProblem>
    /// `relay prompt --kind K [--role R] [--url U | --domain D] [--ssh T] [--arch A] [--task T]`: prepares the
    /// set-up (or joins, for a member with a URL) and prints the prompt.
    func relayPrompt(kind: RelayKind, role: RelayRole, url: String?, domain: String?, ssh: String?, arch: String?,
                     task: String) async -> Result<RelayPrompt, SetupProblem>
    /// Uses the relay at `url` (`relay setup --url`).
    func setUpRelay(url: String) async -> Result<RelaySetting, SetupProblem>
    /// `relay check [--url U]`: the relay answers and takes this Mac's credential (a member is set up by it
    /// once accepted).
    func checkRelay(url: String?) async -> Result<RelayCheck, SetupProblem>
    /// A new credential beside the old one; `finish`: everyone moves to it (a member's direct buttons).
    func rotateRelay(finish: Bool) async -> Result<RelaySetting, SetupProblem>
    /// `relay remove`, with what it says (a reminder for a self-hosted relay).
    func removeRelayReporting() async -> Result<RelayRemoval?, SetupProblem>
    /// "Reachable through relay" for one added machine.
    func setRelayAccess(machineId: String, on: Bool) async -> Result<Void, SetupProblem>
}

/// Settings › Remote Access › Set up a relay (docs/02-gateway/02.08, "contract for the Mac app"): the
/// owner's coding agent sets the relay up from a prompt and the bundled guide; the page shows the prompt,
/// the state (refreshing by itself), a manual URL with Check as the fallback, and rotation, upgrade and
/// removal as prompts (direct buttons where no server is touched). It never lists per-step commands.
@MainActor @Observable public final class RemoteAccessStore {
    /// The state under the prompt, in the order a set-up goes through.
    public enum Status: Equatable, Sendable {
        /// No relay on this Mac's hub: none set up (a set-up begun, with its credential made, is none
        /// yet: devices are given no relay until it is set up).
        case notSetUp
        /// Set up; the hub's listener is not connected yet (or is off).
        case waiting
        /// A member the operator has not added yet (with the operator's refusal message, if any).
        case notAcceptedYet(String?)
        /// In use (the relay's host).
        case connected(String)
        /// The listener's state is a problem (in words for the kind and role).
        case problem(String)
    }

    @ObservationIgnored public let manager: any RelayManaging
    public private(set) var setting: RelaySetting = .none
    public private(set) var lastCheck: RelayCheck?
    public var problem: SetupProblem?
    public private(set) var busy = false
    public private(set) var loaded = false
    /// What is chosen on the page (taken from the relay once one is configured).
    public private(set) var chosenKind: RelayKind = .cloudflare
    public private(set) var role: RelayRole = .operator
    /// Operator: "Domain or URL"; member: "Relay URL" (required to join).
    public var urlText = ""
    /// Operator: the server's ssh target (`user@host`, optional) and architecture.
    public var sshText = ""
    public var arch = "x86_64"
    /// The prompt shown (set-up, or the task last asked for) and the member's text for the operator.
    public private(set) var prompt: RelayPrompt?
    /// The manual fallback: a URL and Check; Use This Relay once it takes the credential.
    public var manualURL = ""
    public private(set) var manualCheck: RelayCheck?
    /// Asks before the relay is forgotten on this Mac.
    public var confirmingRemoval = false
    /// After removing a relay: what `relay remove` said (a self-hosted relay keeps running; a member asks
    /// the operator to remove the entry).
    public private(set) var lastRemoval: RelayRemoval?
    /// This Yahui's version (an upgrade of a self-hosted relay is due when its build differs).
    public var appVersion: String?
    @ObservationIgnored private var promptTask: Task<Void, Never>?
    @ObservationIgnored private var lastAutoCheck: Date?

    public init(manager: any RelayManaging) { self.manager = manager }

    /// A relay in use: its kind; else what is chosen on the page (a refresh in flight never undoes a choice).
    public var kind: RelayKind { setting.configured ? setting.kind : chosenKind }

    /// The member's text for the operator (from the join, or the relay as shown since).
    public var sendToOperator: String? { setting.sendToOperator ?? prompt?.relay?.sendToOperator }

    /// The bundled guide (`relay-setup.md`).
    public var guide: String? { prompt?.guide ?? setting.guide }
    /// What Open Guide opens: the guide's GitHub link (with the section), else the bundled copy.
    public var guideLink: URL? {
        if let u = prompt?.guideURL.flatMap(URL.init(string:)) { return u }
        return guide.map { URL(fileURLWithPath: $0) }
    }

    /// The relay on the owner's server runs another build than the gateway whose binary the kit copies.
    public var upgradeDue: Bool {
        guard kind == .selfhost, setting.role == .operator, setting.configured, let c = lastCheck, !c.version.isEmpty else { return false }
        if let g = c.gatewayVersion, !g.isEmpty { return c.version != g }
        guard let app = appVersion else { return false }
        return !c.version.hasPrefix(app) && !app.hasPrefix(c.version)
    }

    /// The relay's state in words for its kind and role (never quota wording for a self-hosted relay).
    public var linkText: String { setting.link.title(for: kind, role: setting.role) }

    public var status: Status {
        if setting.configured {
            if setting.link == .connected { return .connected(setting.host ?? setting.url ?? "") }
            if setting.link.isProblem {
                var text = linkText
                if setting.role == .member, setting.link == .unauthorized, let m = lastCheck?.refusalMessage { text += " “\(m)”" }
                return .problem(text)
            }
            return .waiting
        }
        if kind == .selfhost, role == .member, lastCheck?.status == "not_accepted_yet" {
            return .notAcceptedYet(lastCheck?.refusalMessage)
        }
        return .notSetUp
    }

    /// The status in one line.
    public var statusText: String {
        switch status {
        case .notSetUp: L10n.t("relay.status.notSetUp")
        case .waiting: L10n.t("relay.status.waiting")
        case .notAcceptedYet(let m): L10n.t("relay.status.notAcceptedYet") + (m.map { " “\($0)”" } ?? "")
        case .connected(let host): L10n.t("relay.status.connected", host)
        case .problem(let t): t
        }
    }

    /// One line for the section ("Connected · relay.example.com").
    public var summary: String {
        guard setting.configured, let host = setting.host else { return L10n.t("relay.summary.none") }
        return "\(linkText) · \(host)"
    }

    /// Cloudflare | Own server.
    public func choose(kind k: RelayKind) async {
        guard k != chosenKind || prompt == nil else { return }
        chosenKind = k
        lastCheck = nil
        await makePrompt()
    }

    /// Operator | Join someone else's.
    public func choose(role r: RelayRole) async {
        guard r != role || prompt == nil else { return }
        role = r
        lastCheck = nil
        await makePrompt()
    }

    /// A field changed: the prompt again, a moment after the typing stops.
    public func fieldsChanged() {
        promptTask?.cancel()
        let delay = typingPause
        promptTask = Task { [weak self] in
            try? await Task.sleep(for: delay)
            guard !Task.isCancelled else { return }
            await self?.makePrompt()
        }
    }

    /// How long typing pauses before the prompt follows.
    @ObservationIgnored var typingPause: Duration = .milliseconds(600)
    /// The prompt that follows typing, while it waits or runs (tests await it instead of sleeping).
    var typedPrompt: Task<Void, Never>? { promptTask }

    /// The set-up prompt for what is chosen and typed (`relay prompt`). A member needs the relay's URL first.
    public func makePrompt() async {
        let k = chosenKind
        let r: RelayRole = k == .selfhost ? role : .operator
        var url: String?, domain: String?
        let typed = urlText.trimmingCharacters(in: .whitespacesAndNewlines)
        if k == .selfhost, !typed.isEmpty {
            if typed.contains("://") {
                switch Self.normalize(typed) {
                case .failure(let p): problem = p; return
                case .success(let u): url = u
                }
            } else if r == .member {
                switch Self.normalize("https://" + typed) {
                case .failure(let p): problem = p; return
                case .success(let u): url = u
                }
            } else {
                domain = typed
            }
        }
        if k == .selfhost, r == .member, url == nil {
            prompt = nil
            problem = nil
            return
        }
        let ssh = sshText.trimmingCharacters(in: .whitespaces)
        busy = true
        switch await manager.relayPrompt(kind: k, role: r, url: url, domain: domain,
                                         ssh: k == .selfhost && r == .operator && !ssh.isEmpty ? ssh : nil,
                                         arch: k == .selfhost && r == .operator ? arch : nil, task: "setup") {
        case .success(let p):
            prompt = p
            problem = nil
            if let s = p.relay { setting = s }
        case .failure(let p):
            problem = p
        }
        busy = false
    }

    /// Copy prompt to rotate | upgrade | remove: the same box shows it; returns it for the Copy.
    @discardableResult
    public func taskPrompt(_ task: String) async -> String? {
        busy = true
        defer { busy = false }
        switch await manager.relayPrompt(kind: kind, role: setting.role, url: nil, domain: nil, ssh: nil, arch: nil, task: task) {
        case .success(let p):
            prompt = p
            problem = nil
            return p.prompt
        case .failure(let p):
            problem = p
            return nil
        }
    }

    /// `relay show` (the page calls it every 5 s while shown), plus `relay check` every 30 s while a relay
    /// waits (a member is set up by it once the operator added it).
    public func refresh(autoCheck: Bool = false) async {
        if case .success(let s) = await manager.relay() {
            setting = s
            // The kind and role follow the relay when one is in use, and on the page's first load (a set-up
            // begun earlier); never later for a pending one: a show that was read before the owner chose
            // another kind would undo the choice (seen in the walkthrough).
            if !loaded || s.configured {
                if s.configured || s.pending {
                    chosenKind = s.kind
                    role = s.role
                }
                if urlText.isEmpty, let u = s.url { urlText = u }
                if let k = s.selfhost {
                    if sshText.isEmpty, let ssh = k.ssh { sshText = ssh }
                    arch = k.arch
                }
            }
        }
        if !loaded {
            loaded = true
            if !setting.configured { await makePrompt() }
        }
        if autoCheck, setting.link != .connected, setting.configured || setting.pending || (kind == .selfhost && role == .member && sendToOperator != nil),
           lastAutoCheck.map({ Date().timeIntervalSince($0) >= 30 }) ?? true {
            lastAutoCheck = Date()
            await check(quiet: true)
        }
    }

    /// The URL as the gateway takes it, or why not: `https://` and a domain name (an IP address or plain
    /// `http://` only in the debug test mode), no spaces.
    /// Debug test mode only (the Mac app started with its control socket): an IP address and local
    /// http:// are taken, so the walkthrough can run a relay on this Mac.
    nonisolated(unsafe) public static var acceptsTestURLs = false

    public static func normalize(_ text: String, testing: Bool = acceptsTestURLs) -> Result<String, SetupProblem> {
        var u = text.trimmingCharacters(in: .whitespacesAndNewlines)
        while u.hasSuffix("/") { u.removeLast() }
        let bad = SetupProblem(code: "bad_url", message: L10n.t("relay.badUrl"), remedy: L10n.t("relay.badUrlRemedy"))
        // A relay is reached by a domain name over HTTPS (its certificate names the domain).
        let needsDomain = SetupProblem(code: "bad_url", message: L10n.t("relay.urlNeedsDomain"), remedy: L10n.t("relay.urlNeedsDomainRemedy"))
        let rest: Substring
        if u.hasPrefix("https://") {
            rest = u.dropFirst("https://".count)
            if !testing, Self.isIPAddress(rest) { return .failure(needsDomain) }
        } else if u.hasPrefix("http://") {
            guard testing else { return .failure(needsDomain) }
            rest = u.dropFirst("http://".count)
            let host = rest.split(whereSeparator: { $0 == "/" || $0 == ":" }).first.map(String.init) ?? ""
            guard ["localhost", "127.0.0.1", "[::1]"].contains(host) else { return .failure(bad) }
        } else {
            return .failure(bad)
        }
        guard !rest.isEmpty, !rest.contains(where: { $0.isWhitespace || $0 == "#" }) else { return .failure(bad) }
        return .success(u)
    }

    /// The host of `rest` (after the scheme) is an IPv4 or IPv6 literal.
    static func isIPAddress(_ rest: Substring) -> Bool {
        if rest.hasPrefix("[") { return true }
        let host = rest.split(whereSeparator: { $0 == "/" || $0 == ":" }).first.map(String.init) ?? ""
        let parts = host.split(separator: ".", omittingEmptySubsequences: false)
        return parts.count == 4 && parts.allSatisfy { !$0.isEmpty && $0.allSatisfy(\.isNumber) }
    }

    private func act(_ f: () async -> SetupProblem?) async {
        busy = true
        problem = await f()
        busy = false
        await refresh()
    }

    /// Check (`relay check`): the relay answers and takes the credential; `quiet`: the page's own
    /// refresh (a problem is not shown for it, the status line says it).
    public func check(quiet: Bool = false) async {
        if !quiet { busy = true }
        switch await manager.checkRelay(url: nil) {
        case .success(let c):
            lastCheck = c
            if !quiet { problem = Self.problem(of: c) }
        case .failure(let p):
            if !quiet { problem = p }
        }
        if !quiet { busy = false }
        await refresh()
    }

    /// The manual fallback's Check (`relay check --url U`).
    public func checkManual() async {
        switch Self.normalize(manualURL) {
        case .failure(let p): problem = p
        case .success(let u):
            manualURL = u
            busy = true
            switch await manager.checkRelay(url: u) {
            case .success(let c):
                manualCheck = c
                problem = Self.problem(of: c)
            case .failure(let p):
                manualCheck = nil
                problem = p
            }
            busy = false
            await refresh()
        }
    }

    /// Use This Relay (`relay setup --url U`), offered once the manual Check reports the credential accepted.
    public func useManual() async {
        guard manualCheck?.credentialAccepted == true else { return }
        let u = manualURL
        await act { if case .failure(let p) = await manager.setUpRelay(url: u) { return p }; return nil }
        manualCheck = nil
    }

    private static func problem(of c: RelayCheck) -> SetupProblem? {
        if !c.compatible {
            return SetupProblem(code: "incompatible", message: L10n.t("relay.incompatible", c.version),
                                remedy: L10n.t(c.kind == .selfhost ? "relay.upgradePrompt" : "relay.redeploy"))
        }
        if !c.credentialAccepted, c.status != "not_accepted_yet" {
            return SetupProblem(code: "not_accepted", message: L10n.t("relay.notAccepted"),
                                remedy: c.refusalMessage.map { "“\($0)”" } ?? L10n.t("relay.notAcceptedRemedy"))
        }
        return nil
    }

    /// Member: Rotate (`relay rotate`): the new text for the operator.
    public func beginRotation() async {
        lastCheck = nil
        await act { if case .failure(let p) = await manager.rotateRelay(finish: false) { return p }; return nil }
    }

    /// Member: Finish (`relay rotate --finish`) once the operator added the new hash.
    public func finishRotation() async {
        await act { if case .failure(let p) = await manager.rotateRelay(finish: true) { return p }; return nil }
    }

    public func askRemoval() { confirmingRemoval = true }

    /// Remove from this Mac only (`relay remove`; a member's Remove too).
    public func confirmRemoval() async {
        confirmingRemoval = false
        lastCheck = nil
        var removal: RelayRemoval?
        await act {
            switch await manager.removeRelayReporting() {
            case .failure(let p): return p
            case .success(let r): removal = r; return nil
            }
        }
        lastRemoval = removal
        prompt = nil
        // A member joins again only with a URL typed anew; the others get a fresh set-up prompt.
        urlText = ""
        await makePrompt()
    }

    public func setRelayAccess(machineId: String, on: Bool) async {
        await act { if case .failure(let p) = await manager.setRelayAccess(machineId: machineId, on: on) { return p }; return nil }
    }
}
