import Foundation
import Testing
@testable import AppState

// Settings › Remote Access › Set up a relay (docs/02-gateway/02.08, "contract for the Mac app"): the
// prompt for the user's coding agent instead of command lists; Cloudflare | Own server, Operator | Join
// someone else's; the status that refreshes by itself; the member's text for the operator; the manual URL
// with Check; rotation, upgrade and removal as prompts or direct buttons.

/// `yahui-gateway relay prompt | show | setup | check | rotate | remove` as the app reads them (JSON parsed
/// as the app parses it), with a relay that accepts or refuses this Mac.
final class FakeRelayCLI: RelayManaging, @unchecked Sendable {
    var kind = "cloudflare", role = "operator"
    var configured = false, pending = false, rotating = false
    var url: String?
    /// The relay accepts this Mac's (current) hash; and the new one while rotating.
    var accepts = false, acceptsNew = false
    var refusal: String?
    var version = "0.0.5 (abc)", gatewayVersion: String? = "0.0.5 (abc)"
    var binaryError: String?
    var unreachable = false
    var state: String?
    private(set) var calls: [String] = []
    let hash = String(repeating: "a", count: 64), newHash = String(repeating: "b", count: 64)

    var show: [String: Any] {
        var v: [String: Any] = ["event": "relay", "kind": kind, "configured": configured, "pending": pending,
                                "rotating": rotating, "guide": "/h/relay/relay-setup.md"]
        if let url { v["url"] = url }
        if let state { v["state"] = state }
        if kind == "selfhost" {
            v["role"] = role
            v["label"] = "Test Mac"
            if role == "member", pending || configured {
                let hs = rotating ? [newHash, hash] : [hash]
                v["send_to_operator"] = "Please add my Mac to your Yahui relay at \(url ?? "").\nLabel: Test Mac\nHash: \(hs.joined(separator: ","))"
            }
            if role == "operator" {
                v["kit_dir"] = "/h/relay/selfhost"
                v["copy_command"] = "scp -rp '/h/relay/selfhost' me@server:yahui-relay"
                if let binaryError { v["binary_error"] = binaryError }
            }
        } else {
            v["deploy_command"] = "cf deploy --secrets-file '/h/hub/relay-secrets.json'"
        }
        return v
    }

    func relay() async -> Result<RelaySetting, SetupProblem> { .success(RelaySetting.parse(show)!) }

    func relayPrompt(kind k: RelayKind, role r: RelayRole, url u: String?, domain: String?, ssh: String?, arch: String?,
                     task: String) async -> Result<RelayPrompt, SetupProblem> {
        var c = "prompt --kind \(k.rawValue) --task \(task)"
        if k == .selfhost { c += " --role \(r.rawValue)" }
        if let u { c += " --url \(u)" }
        if let domain { c += " --domain \(domain)" }
        if let ssh { c += " --ssh \(ssh)" }
        if let arch { c += " --arch \(arch)" }
        calls.append(c)
        if task == "setup" {
            kind = k.rawValue
            role = r.rawValue
            if !configured { pending = true }
            if let u { url = u }
        } else if !configured && !pending {
            return .failure(SetupProblem(code: "no_relay", message: "No relay is set up.", remedy: "Set one up first."))
        }
        let goal = task == "setup" ? (k == .cloudflare ? "Set up a Yahui relay in my Cloudflare account" : r == .member
                                      ? "Join the Yahui relay at \(u ?? "")" : "Set up a self-hosted Yahui relay on my own server")
            : "\(task.capitalized) my Yahui relay"
        let text = "\(goal) and connect this Mac to it.\nFollow the guide /h/relay/relay-setup.md, section \"3. Own server (operator)\".\nDone when relay check shows \"credential_accepted\": true."
        return .success(RelayPrompt.parse(["event": "relay_prompt", "kind": kind, "role": role, "task": task, "prompt": text,
                                           "guide": "/h/relay/relay-setup.md", "section": "3. Own server (operator)",
                                           "guide_url": "https://github.com/zhengbuqian/yahui/blob/master/docs/guides/relay-setup.md#3-own-server-operator",
                                           "ask_user": ["dns"], "relay": show])!)
    }

    func setUpRelay(url u: String) async -> Result<RelaySetting, SetupProblem> {
        calls.append("setup \(u)")
        url = u
        configured = true
        pending = false
        state = accepts ? "connected" : "unauthorized"
        return .success(RelaySetting.parse(show)!)
    }

    func checkRelay(url u: String?) async -> Result<RelayCheck, SetupProblem> {
        calls.append("check" + (u.map { " --url \($0)" } ?? ""))
        if unreachable { return .failure(SetupProblem(code: "unreachable", message: "relay: no HTTP answer")) }
        let member = kind == "selfhost" && role == "member"
        var setUp = false
        if member, accepts, !configured, u == nil {
            configured = true
            pending = false
            setUp = true
        }
        if accepts && configured && !rotating { state = "connected" }
        var v: [String: Any] = ["event": "relay_check", "kind": kind, "version": accepts ? version : "", "protocol": accepts ? 1 : 0,
                                "credential_accepted": accepts, "compatible": true, "set_up": setUp,
                                "status": accepts ? "accepted" : member ? "not_accepted_yet" : "not_accepted"]
        if kind == "selfhost" { v["role"] = role }
        if let gatewayVersion { v["gateway_version"] = gatewayVersion }
        if !accepts, let refusal { v["refusal_message"] = refusal }
        return .success(RelayCheck.parse(v)!)
    }

    func rotateRelay(finish: Bool) async -> Result<RelaySetting, SetupProblem> {
        calls.append(finish ? "rotate --finish" : "rotate")
        if finish {
            guard acceptsNew else {
                return .failure(SetupProblem(code: "not_accepted", message: "The relay does not accept the new credential yet.",
                                             remedy: "Send the text to the operator again."))
            }
            rotating = false
        } else {
            rotating = true
        }
        return .success(RelaySetting.parse(show)!)
    }

    func removeRelayReporting() async -> Result<RelayRemoval?, SetupProblem> {
        calls.append("remove")
        let member = kind == "selfhost" && role == "member"
        let reminder: String? = kind == "selfhost"
            ? (member ? "Ask the relay's operator to remove this Mac (label Test Mac, hash aaaaaaaa)."
               : "Yahui no longer uses your relay. It still runs on your server until you stop it.") : nil
        configured = false
        pending = false
        rotating = false
        state = nil
        url = nil
        return .success(reminder.flatMap { RelayRemoval.parse(["event": "relay", "kind": kind, "reminder": $0]) })
    }

    func setRelayAccess(machineId: String, on: Bool) async -> Result<Void, SetupProblem> {
        calls.append("relay \(machineId) \(on)")
        return .success(())
    }
}

@MainActor @Suite struct RemoteAccessSetupTests {
    @Test func cloudflareShowsThePromptAndTheGuideNeverCommands() async {
        let relay = FakeRelayCLI()
        let s = RemoteAccessStore(manager: relay)
        await s.refresh()
        #expect(relay.calls == ["prompt --kind cloudflare --task setup"], "the page opens with the set-up prompt")
        let p = try! #require(s.prompt)
        #expect(p.prompt.contains("Cloudflare") && p.prompt.contains("relay-setup.md"))
        #expect(!p.prompt.contains(relay.hash), "never a hash or the credential in the prompt")
        #expect(s.guide == "/h/relay/relay-setup.md")
        #expect(s.guideLink?.absoluteString == "https://github.com/zhengbuqian/yahui/blob/master/docs/guides/relay-setup.md#3-own-server-operator",
                "Open Guide opens the GitHub link")
        // The prompt made the credential (`pending`): a set-up begun is no relay yet, and says so.
        #expect(s.setting.pending)
        #expect(s.status == .notSetUp, "a set-up begun is no relay yet")
        #expect(s.statusText == "No relay")
        #expect(L10n.t("relay.prompt.paste") == "Paste this into your coding agent; it will set up the relay and connect this Mac.")
        // The agent deployed and set it up; the page sees it by itself.
        relay.accepts = true
        _ = await relay.setUpRelay(url: "https://yahui-relay.example.workers.dev")
        await s.refresh()
        #expect(s.status == .connected("yahui-relay.example.workers.dev"))
        #expect(s.statusText == "Connected · yahui-relay.example.workers.dev")
    }

    @Test func theManualFallbackChecksThenUses() async {
        let relay = FakeRelayCLI()
        let s = RemoteAccessStore(manager: relay)
        await s.refresh()
        s.manualURL = "https://203.0.113.9"
        await s.checkManual()
        #expect(s.problem?.message == L10n.t("relay.urlNeedsDomain"))
        s.manualURL = "https://relay.example.com/"
        await s.checkManual()
        #expect(relay.calls.last == "check --url https://relay.example.com")
        #expect(s.problem?.code == "not_accepted")
        #expect(s.manualCheck?.credentialAccepted == false)
        await s.useManual()
        #expect(!relay.calls.contains { $0.hasPrefix("setup") }, "Use This Relay only once the relay accepts this Mac")
        relay.accepts = true
        await s.checkManual()
        #expect(s.problem == nil && s.manualCheck?.credentialAccepted == true)
        await s.useManual()
        #expect(relay.calls.last == "setup https://relay.example.com")
        #expect(s.setting.configured && s.status == .connected("relay.example.com"))
    }

    @Test func anOperatorsFieldsGoIntoThePrompt() async {
        let relay = FakeRelayCLI()
        let s = RemoteAccessStore(manager: relay)
        await s.refresh()
        await s.choose(kind: .selfhost)
        #expect(relay.calls.last == "prompt --kind selfhost --task setup --role operator --arch x86_64")
        // A page refresh read before the choice (the relay still pending as Cloudflare) does not undo it.
        relay.kind = "cloudflare"
        await s.refresh()
        #expect(s.kind == .selfhost && s.role == .operator)
        relay.kind = "selfhost"
        s.urlText = "relay.example.com"
        s.sshText = "me@relay.example.com"
        s.arch = "aarch64"
        await s.makePrompt()
        #expect(relay.calls.last == "prompt --kind selfhost --task setup --role operator --domain relay.example.com --ssh me@relay.example.com --arch aarch64")
        s.urlText = "https://relay.example.com"
        await s.makePrompt()
        #expect(relay.calls.last == "prompt --kind selfhost --task setup --role operator --url https://relay.example.com --ssh me@relay.example.com --arch aarch64")
        // Typing: the prompt follows a moment after it stops (one call).
        let n = relay.calls.count
        s.typingPause = .milliseconds(20)
        s.sshText = "root@relay.example.com"; s.fieldsChanged()
        let first = s.typedPrompt
        s.sshText = "root@relay.example.net"; s.fieldsChanged()
        await first?.value
        await s.typedPrompt?.value
        #expect(relay.calls.count == n + 1)
        #expect(relay.calls.last?.contains("--ssh root@relay.example.net") == true)
        // No Linux gateway in this build: a problem for an operator.
        relay.binaryError = "no Linux gateway"
        await s.refresh()
        #expect(s.setting.selfhost?.binaryError != nil)
    }

    @Test func aMemberJoinsWaitsAndIsSetUpByItself() async {
        let relay = FakeRelayCLI()
        relay.refusal = "Ask Ana for access: ana@example.com"
        let s = RemoteAccessStore(manager: relay)
        await s.refresh()
        await s.choose(kind: .selfhost)
        await s.choose(role: .member)
        #expect(!(relay.calls.last ?? "").contains("--role member"), "no join without the relay's URL")
        #expect(s.prompt == nil && s.sendToOperator == nil)
        s.urlText = "relay.friend.example"
        await s.makePrompt()
        #expect(relay.calls.last == "prompt --kind selfhost --task setup --role member --url https://relay.friend.example")
        let text = try! #require(s.sendToOperator)
        #expect(text.contains("Label: Test Mac") && text.contains("Hash: \(relay.hash)"))
        // Waiting for the operator: the status says so, with the operator's message.
        await s.refresh(autoCheck: true)
        #expect(relay.calls.last == "check")
        #expect(s.status == .notAcceptedYet("Ask Ana for access: ana@example.com"))
        #expect(s.statusText == "Not accepted yet: the operator has not added this Mac. “Ask Ana for access: ana@example.com”")
        #expect(s.problem == nil, "the page's own check shows no problem; the status says it")
        // Not again within 30 s.
        let n = relay.calls.filter { $0 == "check" }.count
        await s.refresh(autoCheck: true)
        #expect(relay.calls.filter { $0 == "check" }.count == n)
        // The operator added it: the next check sets it up, without a click.
        relay.accepts = true
        await s.check(quiet: true)
        #expect(s.setting.configured && s.status == .connected("relay.friend.example"))
    }

    @Test func aMemberRotatesAndRemovesDirectly() async {
        let relay = FakeRelayCLI()
        relay.kind = "selfhost"; relay.role = "member"; relay.configured = true; relay.accepts = true
        relay.url = "https://relay.friend.example"; relay.state = "connected"
        let s = RemoteAccessStore(manager: relay)
        await s.refresh()
        #expect(s.kind == .selfhost && s.setting.role == .member && s.role == .member)
        await s.beginRotation()
        #expect(s.setting.rotating)
        #expect(s.sendToOperator?.contains("\(relay.newHash),\(relay.hash)") == true, "both hashes while rotating")
        await s.finishRotation()
        #expect(s.problem?.code == "not_accepted" && s.problem?.remedy != nil)
        relay.acceptsNew = true
        await s.finishRotation()
        #expect(s.problem == nil && !s.setting.rotating)
        s.askRemoval()
        #expect(s.confirmingRemoval && !relay.calls.contains("remove"))
        await s.confirmRemoval()
        #expect(s.lastRemoval?.reminder.contains("operator") == true)
        #expect(L10n.t("relay.removeMessage.member").contains("Ask the operator"))
    }

    @Test func anOperatorRotatesUpgradesAndRemovesByPrompt() async {
        let relay = FakeRelayCLI()
        relay.kind = "selfhost"; relay.configured = true; relay.accepts = true
        relay.url = "https://relay.example.com"; relay.state = "connected"
        let s = RemoteAccessStore(manager: relay)
        await s.refresh()
        for task in ["rotate", "upgrade", "remove"] {
            let p = await s.taskPrompt(task)
            #expect(relay.calls.last == "prompt --kind selfhost --task \(task) --role operator")
            #expect(p?.hasPrefix(task.capitalized) == true && s.prompt?.task == task)
        }
        #expect(!relay.calls.contains { $0.hasPrefix("rotate") || $0 == "remove" }, "the agent rotates and removes, not the page")
        // Remove from this Mac only: the server keeps running.
        await s.confirmRemoval()
        #expect(s.lastRemoval?.reminder.contains("still runs on your server") == true)
        #expect(L10n.t("relay.selfhost.removeMessage").contains("only forgets the relay on this Mac"))
        // No relay at all: the task prompts are refused in words.
        let none = RemoteAccessStore(manager: FakeRelayCLI())
        await none.taskPrompt("rotate")
        #expect(none.problem?.code == "no_relay")
    }

    /// Like with like: the relay's build against the build of the gateway that checked (the kit copies its
    /// binary); the same build is never due (a dev relay looked out of date against the app's bundle version).
    @Test func upgradeComparesTheRelaysBuildWithTheGateways() async {
        let relay = FakeRelayCLI()
        relay.kind = "selfhost"; relay.configured = true; relay.accepts = true; relay.url = "https://relay.example.com"
        relay.version = "0.0.1-dev (d8aa4b25752f)"; relay.gatewayVersion = "0.0.1-dev (d8aa4b25752f)"
        let s = RemoteAccessStore(manager: relay)
        s.appVersion = "0.0.5"
        await s.refresh()
        await s.check()
        #expect(!s.upgradeDue, "the same build, whatever the app's bundle version")
        relay.gatewayVersion = "0.0.1-dev (1bcc85c00000)"
        await s.check()
        #expect(s.upgradeDue)
        relay.version = "0.0.1-dev (1bcc85c00000)"
        await s.check()
        #expect(!s.upgradeDue)
    }

    @Test func ownServerWordsNeverQuota() {
        let busy = RelayLink.overQuota.title(for: .selfhost)
        #expect(busy == "The relay is busy (its limits or too many refused attempts).")
        #expect(RelayLink.unauthorized.title(for: .selfhost) == "The relay does not accept this Mac's credential: copy the prompt to fix it.")
        #expect(RelayLink.unauthorized.title(for: .selfhost, role: .member) == "The operator does not accept this Mac (any more).")
        for w in [busy, L10n.t("relay.selfhost.removeMessage"), L10n.t("relay.removeMessage.member"), L10n.t("relay.status.notAcceptedYet")] {
            #expect(!w.lowercased().contains("quota") && !w.contains("Cloudflare"), "\(w)")
        }
        #expect(RelayKind.selfhost.title == "Own server")
        #expect(RelayRole.operator.title == "Operator" && RelayRole.member.title == "Join someone else's")
    }

    @Test func anUnreachableRelayIsAProblemOnlyWhenAsked() async {
        let relay = FakeRelayCLI()
        relay.configured = true; relay.url = "https://r.example.workers.dev"; relay.unreachable = true
        let s = RemoteAccessStore(manager: relay)
        await s.refresh()
        await s.check(quiet: true)
        #expect(s.problem == nil)
        await s.check()
        #expect(s.problem?.code == "unreachable")
    }

    @Test func urlsNeedADomainWithHTTPS() {
        for u in ["https://203.0.113.7", "https://203.0.113.7:8443/x", "https://[2001:db8::1]", "http://127.0.0.1:8080", "http://localhost",
                  "http://relay.example.com"] {
            guard case .failure(let p) = RemoteAccessStore.normalize(u, testing: false) else { Issue.record("\(u) accepted"); continue }
            #expect(p.message == L10n.t("relay.urlNeedsDomain"), "\(u)")
        }
        if case .failure = RemoteAccessStore.normalize("https://203.0.113.7", testing: true) { Issue.record("test mode takes an IP") }
        if case .failure = RemoteAccessStore.normalize("http://127.0.0.1:8080", testing: true) { Issue.record("test mode takes local http") }
        if case .failure = RemoteAccessStore.normalize("https://relay.example.com/", testing: false) { Issue.record("a domain is fine") }
        if case .success = RemoteAccessStore.normalize("relay.example.com", testing: false) { Issue.record("no scheme") }
    }

    @Test func machineSwitch() async {
        let relay = FakeRelayCLI()
        let s = RemoteAccessStore(manager: relay)
        await s.setRelayAccess(machineId: "m1", on: false)
        #expect(relay.calls.first == "relay m1 false")
    }
}
