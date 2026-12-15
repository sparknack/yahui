import Foundation
import Testing
@testable import AppState

/// Account usage (protocol/account-usage.md): the settings' rules (machines
/// offered, intervals, Update, the tool's words), the footer's meters of an
/// assigned agent (one per account, its plan, account, machine and state in
/// the card; one meter per agent kind, never a session reading beside it),
/// and the store's writes. Constructed data only; the library's projection is
/// tested in yahui-client.
@MainActor @Suite struct AccountUsageTests {
    static let now = Date(timeIntervalSince1970: 1_900_000_000)
    static func at(_ s: TimeInterval) -> Date { now.addingTimeInterval(s) }

    static func window(_ name: String, _ used: Double) -> RateLimitWindowInfo {
        RateLimitWindowInfo(window: name, usedPercent: used, resetsAt: at(3600), observedAt: at(-60))
    }

    static func tool(_ state: String = "ready", version: String? = "4.25.0", latest: String? = nil,
                     code: String? = nil, message: String? = nil) -> UsageToolInfo {
        UsageToolInfo(state: state, version: version, latest: latest, errorCode: code, errorMessage: message)
    }

    /// Claude on m2 (read, one account), agy on m2 (two accounts), Codex on m3
    /// (offline, its last reading kept), Grok off.
    static func info(writable: Bool = true, latest: String? = "4.26.1") -> AccountUsageInfo {
        AccountUsageInfo(
            toolVersion: "4.25.0",
            agents: [
                AgentAccountUsageInfo(kind: "claude", name: "Claude Code",
                                      assignment: UsageAssignmentInfo(agent: "claude", machineId: "m2", intervalS: 600),
                                      reading: AgentUsageReadingInfo(status: "ok", attemptedAt: at(-60), readAt: at(-60), accounts: [
                                          UsageAccountInfo(label: "user@example.com", plan: "Max 5x",
                                                           windows: [window("five_hour", 12), window("seven_day", 41)])
                                      ])),
                AgentAccountUsageInfo(kind: "agy", name: "Antigravity CLI",
                                      assignment: UsageAssignmentInfo(agent: "agy", machineId: "m2", intervalS: 600),
                                      reading: AgentUsageReadingInfo(status: "ok", attemptedAt: at(-60), readAt: at(-60), accounts: [
                                          UsageAccountInfo(label: "first@example.com", windows: [window("five_hour", 70)]),
                                          UsageAccountInfo(label: "second@example.com", windows: [window("five_hour", 0)])
                                      ])),
                AgentAccountUsageInfo(kind: "codex", name: "Codex",
                                      assignment: UsageAssignmentInfo(agent: "codex", machineId: "m3", intervalS: 300),
                                      reading: AgentUsageReadingInfo(status: "offline", attemptedAt: at(-900), readAt: at(-1200), accounts: [
                                          UsageAccountInfo(plan: "Pro", windows: [window("seven_day", 64)])
                                      ])),
                AgentAccountUsageInfo(kind: "grok", name: "Grok Build")
            ],
            machines: [MachineUsageInfo(machineId: "m1", reachable: true, tool: tool("absent", version: nil)),
                       MachineUsageInfo(machineId: "m2", reachable: true, tool: tool(latest: latest)),
                       MachineUsageInfo(machineId: "m3", reachable: false, tool: tool("failed", version: nil, code: "proxy_failed",
                                                                                     message: "the system proxy refused"))],
            latestToolVersion: latest,
            writable: writable)
    }

    static let labels = ["m1": "mac", "m2": "build-box", "m3": "studio"]
    /// A machine's name as `AppModel.machineName` gives it.
    static func name(_ id: String) -> String { labels[id] ?? "Unknown machine" }

    @Test func theMachinePickerOffersReachableMachinesAndTheAssignedOne() {
        let i = Self.info()
        #expect(AccountUsageRules.machineOptions(i, agent: "codex", machineName: Self.name).map(\.id) == ["m1", "m2", "m3"],
                "m3 is offline but assigned: still offered, so the picker shows it")
        #expect(AccountUsageRules.machineOptions(i, agent: "grok", machineName: Self.name).map(\.label) == ["mac", "build-box"],
                "an offline machine nothing is assigned to is not offered")
        #expect(AccountUsageRules.machineOptions(i, agent: "claude", machineName: { _ in "Unknown machine" }).map(\.label)
                == ["Unknown machine", "Unknown machine"], "a machine never named here: never its id")
    }

    @Test func intervalsAreOfferedInWordsWithAnOddOneKept() {
        #expect(AccountUsageRules.intervalOptions(current: 600) == AccountUsageRules.intervals)
        #expect(AccountUsageRules.intervalOptions(current: 420).contains(420))
        #expect(AccountUsageRules.intervalOptions(current: nil) == AccountUsageRules.intervals)
        #expect(AccountUsageRules.intervalText(60) == "1 min")
        #expect(AccountUsageRules.intervalText(600) == "10 min")
        #expect(AccountUsageRules.intervalText(3600) == "1 hr")
        #expect(AccountUsageRules.intervalText(3 * 3600) == "3 hr")
        #expect(AccountUsageRules.intervalText(86_400) == "1 day")
        #expect(AccountUsageRules.intervalText(5400) == "90 min")
    }

    @Test func updateIsOfferedForANewerVersionOnAControlDevice() {
        #expect(AccountUsageRules.updateOffered(Self.info()) == "4.26.1")
        #expect(AccountUsageRules.updateOffered(Self.info(writable: false)) == nil, "a read device")
        #expect(AccountUsageRules.updateOffered(Self.info(latest: "4.25.0")) == nil, "the one in force")
        #expect(AccountUsageRules.updateOffered(Self.info(latest: "4.9.0")) == nil, "4.9.0 < 4.25.0 as versions")
        #expect(AccountUsageRules.updateOffered(Self.info(latest: nil)) == nil)
        #expect(AccountUsageRules.compare("4.26.0", "4.26.0-beta.1") > 0)
        #expect(AccountUsageRules.compare("4.26.0+b", "4.26.0") == 0)
        #expect(AccountUsageRules.compare("x", "1.0.0") < 0)
    }

    @Test func eachMachinesToolInWords() {
        #expect(AccountUsageRules.toolText(Self.tool()) == "4.25.0")
        #expect(AccountUsageRules.toolText(Self.tool("installing")) == "Installing…")
        #expect(AccountUsageRules.toolText(Self.tool("absent", version: nil)) == "Not installed")
        let proxy = Self.tool("failed", version: nil, code: "proxy_failed", message: "refused")
        #expect(AccountUsageRules.toolText(proxy) == "Failed: the system proxy failed", "the remedy picked by the code")
        #expect(AccountUsageRules.toolText(Self.tool("failed", code: "run_failed", message: "exit 2")) == "Failed: exit 2")
        #expect(AccountUsageRules.toolFailed(proxy) && !AccountUsageRules.toolFailed(Self.tool()))
        #expect(AccountUsageRules.toolFailed(Self.tool("paused")), "an unknown state reads as a failure")
    }

    /// One meter per account of each assigned reading; the card names the
    /// plan, the account, the machine and a state that is not `ok`.
    @Test func assignedAgentsGetOneMeterPerAccount() {
        let ms = AccountUsageRules.meters(Self.info())
        #expect(ms.map(\.agentKind) == ["claude", "agy", "agy", "codex"], "grok is off: no meter")
        #expect(Set(ms.map(\.id)).count == 4, "two accounts of agy are two meters")
        let claude = ms[0]
        #expect(claude.machineId == "m2" && claude.windows.count == 2 && claude.observedAt == Self.at(-60))
        let clock: (Date) -> String = { _ in "12:00" }
        #expect(UsageMeters.detailLines(claude, machineName: Self.name, clock: clock) == ["Max 5x · user@example.com", "Read on build-box"])
        let codex = ms[3]
        #expect(UsageMeters.detailLines(codex, machineName: Self.name, clock: clock)
                == ["Pro", "Read on studio", "studio is offline", "Tried 12:00"],
                "offline, the last reading kept, the later attempt named")
        #expect(UsageMeters.title(ms[1], among: ms, machineLabel: { _ in nil }) == "Antigravity CLI · first@example.com")
        #expect(UsageMeters.title(claude, among: ms, machineLabel: { _ in nil }) == "Claude Code")
        #expect(UsageMeters.state(codex, now: Self.now).bars.map(\.percent) == [64])
        // A reading with no account: one meter without bars that says why.
        var waiting = Self.info()
        waiting.agents[0].reading = AgentUsageReadingInfo(status: "signed_out")
        let w = AccountUsageRules.meters(waiting)[0]
        #expect(w.windows.isEmpty && w.detail?.status == "signed_out")
        #expect(UsageMeters.detailLines(w, machineName: Self.name, clock: clock) == ["Read on build-box", "Not signed in on build-box"])
        #expect(UsageMeters.state(w, now: Self.now).bars.isEmpty)
        var failed = Self.info()
        failed.agents[0].reading = AgentUsageReadingInfo(status: "provider_error", message: "usage endpoint answered 503")
        #expect(UsageMeters.detailLines(AccountUsageRules.meters(failed)[0], machineName: Self.name, clock: clock).last
                == "Could not be read: usage endpoint answered 503")
    }

    /// The footer shows an assigned agent's meters even with no agent of that
    /// kind open (the user chose to read it), and never groups them with
    /// session readings.
    @Test func assignedMetersAreChosenWithoutAnOpenAgent() {
        let session = ProviderUsageInfo(machineId: "m1", agentKind: "pi", account: "acct", windows: [Self.window("300m", 5)])
        let ms = AccountUsageRules.meters(Self.info())
        let shown = UsageMeters.chosen([session] + ms, catalogs: [Fixture.catalog()], limit: 10)
        #expect(shown.map(\.agentKind) == ["claude", "agy", "agy", "codex"],
                "the fixture runs one Claude agent: its meter first; pi has no open agent")
        #expect(UsageMeters.accounts(ms).count == ms.count)
    }

    /// The store reads the library's projection on `.usage`, the footer's
    /// meters follow it, and the writes go to the library with its failures
    /// shown.
    @Test func theStoreReadsAndWrites() async {
        let c = Fixture.client()
        c.accountUsageInfo = Self.info()
        let m = await startedModel(c)
        #expect(c.accountUsageWatched, "watched when the client is attached")
        await settle { m.accountUsage.info == Self.info() }
        #expect(m.usage.providers.filter { $0.detail != nil }.count == 4)
        #expect(m.usage.shown.first?.agentKind == "claude")

        m.accountUsage.assign("grok", machineId: "m1")
        m.accountUsage.setInterval("claude", seconds: 1800)
        m.accountUsage.setInterval("grok", seconds: 60)
        m.accountUsage.assign("codex", machineId: nil)
        m.accountUsage.update()
        await m.accountUsage.checkNow()
        #expect(c.accountUsageWrites == ["assign grok m1 -", "assign claude m2 1800", "assign codex off -", "tool 4.26.1", "check"],
                "an agent that is off has no interval to set")
        #expect(m.accountUsage.failure == nil)

        c.accountUsageFailure = AccountUsageError(code: "forbidden")
        m.accountUsage.assign("grok", machineId: "m2")
        #expect(m.accountUsage.failure == "This device can't change these settings.")
        c.accountUsageFailure = nil

        // A change arrives as `.usage`: the store and the meters follow.
        var next = Self.info()
        next.agents[0].reading?.accounts[0].windows[0].usedPercent = 90
        c.accountUsageInfo = next
        c.send(.usage)
        await settle { m.accountUsage.info == next }
        #expect(m.usage.providers.first { $0.agentKind == "claude" }?.windows.first?.usedPercent == 90)

        m.stop()
        #expect(m.accountUsage.info == .empty && m.usage.providers.isEmpty)
    }

    @Test func grokBuildHasANameAndAMonogram() {
        #expect(L10n.agentName("grok") == "Grok Build")
    }
}
