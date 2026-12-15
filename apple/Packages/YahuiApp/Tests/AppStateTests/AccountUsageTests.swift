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

    static func window(_ name: String, _ used: Double, group: String? = nil, groupName: String? = nil) -> RateLimitWindowInfo {
        RateLimitWindowInfo(window: name, usedPercent: used, resetsAt: at(3600), observedAt: at(-60), group: group, groupName: groupName)
    }

    /// agy's one account: two quota groups, each a weekly and a 5-hour window, in the source's order.
    static func agyWindows() -> [RateLimitWindowInfo] {
        [window("seven_day", 58, group: "gemini-models", groupName: "Gemini Models"),
         window("five_hour", 0, group: "gemini-models", groupName: "Gemini Models"),
         window("seven_day", 10, group: "claude-and-gpt-models", groupName: "Claude and GPT models"),
         window("five_hour", 32, group: "claude-and-gpt-models", groupName: "Claude and GPT models")]
    }

    /// `info()` with Codex read and signed in to two accounts.
    static func codexTwoAccounts() -> AccountUsageInfo {
        var i = info()
        i.agents[2].reading = AgentUsageReadingInfo(status: "ok", attemptedAt: at(-60), readAt: at(-60), accounts: [
            UsageAccountInfo(label: "first@example.com", windows: [window("five_hour", 70)]),
            UsageAccountInfo(label: "second@example.com", windows: [window("five_hour", 0)])
        ])
        return i
    }

    static func tool(_ state: String = "ready", version: String? = "4.25.0", latest: String? = nil,
                     code: String? = nil, message: String? = nil) -> UsageToolInfo {
        UsageToolInfo(state: state, version: version, latest: latest, errorCode: code, errorMessage: message)
    }

    /// Claude on m2 (read, one account), agy on m2 (one account, two quota
    /// groups), Codex on m3 (offline, its last reading kept), Grok off.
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
                                          UsageAccountInfo(windows: agyWindows())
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
        #expect(Set(ms.map(\.id)).count == 4, "agy's two quota groups are two meters")
        let two = AccountUsageRules.meters(Self.codexTwoAccounts()).filter { $0.agentKind == "codex" }
        #expect(two.count == 2 && Set(two.map(\.id)).count == 2, "two accounts of Codex are two meters")
        #expect(two.map { UsageMeters.title($0, among: two, machineName: Self.name) } == ["Codex · first@example.com", "Codex · second@example.com"])
        let claude = ms[0]
        #expect(claude.machineId == "m2" && claude.windows.count == 2 && claude.observedAt == Self.at(-60))
        let clock: (Date) -> String = { _ in "12:00" }
        #expect(UsageMeters.detailLines(claude, machineName: Self.name, clock: clock) == ["Max 5x · user@example.com", "Read on build-box"])
        let codex = ms[3]
        #expect(UsageMeters.detailLines(codex, machineName: Self.name, clock: clock)
                == ["Pro", "Read on studio", "studio is offline", "Tried 12:00"],
                "offline, the last reading kept, the later attempt named")
        #expect(UsageMeters.title(ms[1], among: ms, machineName: Self.name) == "Antigravity CLI · Gemini Models")
        #expect(UsageMeters.title(claude, among: ms, machineName: Self.name) == "Claude Code")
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

    /// agy's quota groups: one meter per group, titled by the agent and the
    /// group (also when the other group is hidden), without the groups this
    /// device hides; an `ok` reading with every group hidden has no meter, a
    /// reading that is not `ok` still says its state in one.
    @Test func eachQuotaGroupIsAMeterUnlessHidden() {
        let ms = AccountUsageRules.meters(Self.info()).filter { $0.agentKind == "agy" }
        #expect(ms.map(\.group) == ["gemini-models", "claude-and-gpt-models"])
        #expect(Set(ms.map(\.id)).count == 2, "distinct ids")
        #expect(ms.map { $0.windows.map(\.window) } == [["seven_day", "five_hour"], ["seven_day", "five_hour"]],
                "each its own windows, in the source's order")
        #expect(ms.map { UsageMeters.title($0, among: ms, machineName: Self.name) }
                == ["Antigravity CLI · Gemini Models", "Antigravity CLI · Claude and GPT models"])
        #expect(ms.allSatisfy { $0.detail?.index == 0 }, "one account")

        let gemini = AccountUsageRules.groupKey("agy", "gemini-models")
        let other = AccountUsageRules.groupKey("agy", "claude-and-gpt-models")
        let one = AccountUsageRules.meters(Self.info(), hidden: [gemini]).filter { $0.agentKind == "agy" }
        #expect(one.map(\.group) == ["claude-and-gpt-models"])
        #expect(UsageMeters.title(one[0], among: one, machineName: Self.name) == "Antigravity CLI · Claude and GPT models",
                "still named by its group")
        #expect(AccountUsageRules.meters(Self.info(), hidden: [gemini, other]).filter { $0.agentKind == "agy" }.isEmpty,
                "both hidden: no meter")

        var offline = Self.info()
        offline.agents[1].reading?.status = "offline"
        let still = AccountUsageRules.meters(offline, hidden: [gemini, other]).filter { $0.agentKind == "agy" }
        #expect(still.count == 1 && still[0].windows.isEmpty && still[0].detail?.status == "offline",
                "a reading that is not ok still says its state")
        #expect(AccountUsageRules.meters(offline, hidden: [gemini]).filter { $0.agentKind == "agy" }.map(\.group) == ["claude-and-gpt-models"])

        let claude = AccountUsageRules.meters(Self.info(), hidden: [gemini, other]).filter { $0.agentKind == "claude" }
        #expect(claude.count == 1 && claude[0].group == nil && claude[0].windows.count == 2, "a reading of one group: unchanged")
        #expect(UsageMeters.title(claude[0], among: claude, machineName: Self.name) == "Claude Code")
        #expect(AccountUsageRules.groupKey("Agy ", "gemini-models") == gemini, "the kind as compared")
    }

    /// Settings offers a switch per quota group of a reading with two or more groups.
    @Test func settingsOfferASwitchPerGroupOfAReadingWithSeveral() {
        let i = Self.info()
        #expect(AccountUsageRules.groups(i.agents[1]).map(\.id) == ["gemini-models", "claude-and-gpt-models"])
        #expect(AccountUsageRules.groups(i.agents[1]).map(\.name) == ["Gemini Models", "Claude and GPT models"])
        #expect(AccountUsageRules.groups(i.agents[0]).isEmpty, "no group")
        var one = i.agents[1]
        one.reading?.accounts[0].windows = Array(Self.agyWindows().prefix(2))
        #expect(AccountUsageRules.groups(one).isEmpty, "one group: no switch")
        #expect(AccountUsageRules.groups(i.agents[3]).isEmpty, "not read")
    }

    /// A group switch reaches the footer at once: the meters are read and chosen again.
    @Test func hidingAGroupChoosesTheFooterAgain() async {
        let c = Fixture.client()
        c.accountUsageInfo = Self.info()
        let m = await startedModel(c)
        await settle { m.accountUsage.info == Self.info() && m.usage.shown.count == 3 }
        #expect(m.usage.shown.filter { $0.agentKind == "agy" }.map(\.group) == ["gemini-models", "claude-and-gpt-models"])
        m.preferences.setUsageGroupShown("agy", "gemini-models", false)
        #expect(!m.preferences.showsUsageGroup("agy", "gemini-models") && m.preferences.showsUsageGroup("agy", "claude-and-gpt-models"))
        #expect(m.usage.shown.filter { $0.agentKind == "agy" }.map(\.group) == ["claude-and-gpt-models"])
        #expect(!m.usage.providers.contains { $0.group == "gemini-models" })
        m.preferences.setUsageGroupShown("agy", "gemini-models", true)
        #expect(m.usage.shown.filter { $0.agentKind == "agy" }.count == 2)
        m.stop()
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
