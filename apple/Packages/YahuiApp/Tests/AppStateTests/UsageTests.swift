import Foundation
import Testing
@testable import AppState

/// The sidebar footer's usage meters (design usagemeter):
/// which providers, what each meter draws, its tooltip and when it ticks,
/// and the readings reaching the store on the library's change event.
@MainActor @Suite struct UsageTests {
    static let now = Date(timeIntervalSince1970: 1_900_000_000)
    static func at(_ s: TimeInterval) -> Date { now.addingTimeInterval(s) }

    static func codex(_ machine: String = "m1", short: Double? = 40, weekly: Double? = 12,
                      shortReset: TimeInterval = 3 * 3600 + 12 * 60, weeklyReset: TimeInterval = 4 * 86_400 + 6 * 3600) -> ProviderUsageInfo {
        // The source's order: weekly first, so the meter's order is its own.
        ProviderUsageInfo(machineId: machine, agentKind: "codex", windows: [
            RateLimitWindowInfo(window: "10080m", usedPercent: weekly, resetsAt: at(weeklyReset), observedAt: at(-60)),
            RateLimitWindowInfo(window: "300m", usedPercent: short, resetsAt: at(shortReset), observedAt: at(-60))
        ], observedAt: at(-60))
    }

    @Test func windowsAreNamedAndOrderedShortFirst() {
        #expect(UsageMeters.name("300m") == "5-hour")
        #expect(UsageMeters.name("10080m") == "Weekly")
        #expect(UsageMeters.name("1440m") == "Daily")
        #expect(UsageMeters.name("90m") == "90-minute")
        #expect(UsageMeters.name("five_hour") == "5-hour")
        #expect(UsageMeters.name("seven_day") == "Weekly")
        #expect(UsageMeters.name("primary") == "primary", "a name that says no length stays")
        let w = ["seven_day", "primary", "10080m", "five_hour", "secondary", "60m"].map { RateLimitWindowInfo(window: $0, usedPercent: 1) }
        #expect(UsageMeters.ordered(w).map(\.window) == ["60m", "five_hour", "seven_day", "10080m", "primary", "secondary"])
    }

    @Test func noTextUnderEightyThenTheWorstPercentThenDanger() {
        let calm = UsageMeters.state(Self.codex(short: 79.9, weekly: 41), now: Self.now)
        #expect(calm.bars.map(\.name) == ["5-hour", "Weekly"], "the short window on top")
        #expect(calm.bars.map(\.percent) == [79.9, 41])
        #expect(calm.bars.map(\.level) == [.normal, .normal])
        #expect(calm.label == nil && calm.level == .normal)

        let near = UsageMeters.state(Self.codex(short: 41, weekly: 86), now: Self.now)
        #expect(near.bars.map(\.level) == [.normal, .attention], "only that bar")
        #expect(near.label == "86%" && near.level == .attention)

        let both = UsageMeters.state(Self.codex(short: 99.7, weekly: 88), now: Self.now)
        #expect(both.label == "99%", "the worst; rounded down, so 100% only at the limit")

        let limit = UsageMeters.state(Self.codex(short: 100, weekly: 97), now: Self.now)
        #expect(limit.bars.map(\.level) == [.danger, .attention])
        #expect(limit.label == "100%" && limit.level == .danger)

        let weeklyOnly = ProviderUsageInfo(machineId: "m1", agentKind: "claude",
                                           windows: [RateLimitWindowInfo(window: "seven_day", usedPercent: 30)])
        #expect(UsageMeters.state(weeklyOnly, now: Self.now).bars.map(\.name) == ["Weekly"], "one bar")
        let unknown = ProviderUsageInfo(machineId: "m1", agentKind: "codex", windows: [RateLimitWindowInfo(window: "300m", usedPercent: nil)])
        #expect(UsageMeters.state(unknown, now: Self.now).bars.first?.percent == 0)
        #expect(UsageMeters.level(80) == .attention && UsageMeters.level(100) == .danger && UsageMeters.level(79.99) == .normal)
    }

    @Test func aWindowWhoseResetPassedReadsEmpty() {
        let p = Self.codex(short: 95, weekly: 50, shortReset: 120)
        let before = UsageMeters.state(p, now: Self.now)
        #expect(before.label == "95%" && before.resetWindows.isEmpty)
        let after = UsageMeters.state(p, now: Self.at(120))
        #expect(after.bars[0].reset && after.bars[0].percent == 0 && after.bars[0].level == .normal)
        #expect(after.label == nil && after.level == .normal, "the weekly window alone is calm")
        #expect(after.resetWindows == ["300m"])
        #expect(UsageMeters.ring([p], now: Self.at(120))?.window == "10080m", "the ring skips a reset window")
    }

    /// The period mark: how far into its period a window is, from its reset time and its period; no mark without
    /// either; at the start once the reset passed, until a newer reading.
    @Test func thePeriodMarkSitsAtTheElapsedShareOfThePeriod() {
        func w(left: TimeInterval?, period: TimeInterval?) -> RateLimitWindowInfo {
            RateLimitWindowInfo(window: "seven_day", usedPercent: 10, resetsAt: left.map(Self.at), period: period)
        }
        let week: TimeInterval = 7 * 86_400, day: TimeInterval = 86_400, five: TimeInterval = 5 * 3600
        #expect(UsageMeters.elapsed(w(left: 2 * day, period: week), now: Self.now) == 5.0 / 7.0, "7 days, 2 left: 5/7")
        #expect(UsageMeters.elapsed(w(left: 3600, period: five), now: Self.now) == 0.8, "5 hours, 1 left")
        #expect(UsageMeters.elapsed(w(left: 6 * 3600, period: day), now: Self.now) == 0.75, "a day, 6 hours left")
        #expect(UsageMeters.elapsed(w(left: 2 * day, period: nil), now: Self.now) == nil, "no period: no mark")
        #expect(UsageMeters.elapsed(w(left: nil, period: week), now: Self.now) == nil, "no reset time: no mark")
        #expect(UsageMeters.elapsed(w(left: 2 * day, period: 0), now: Self.now) == nil)
        #expect(UsageMeters.elapsed(w(left: 8 * day, period: week), now: Self.now) == 0, "a reset more than a period ahead")
        // The reset passes: the mark goes to the start; the next reading's new reset time moves it on.
        let old = w(left: 60, period: five)
        #expect(UsageMeters.elapsed(old, now: Self.at(60)) == 0)
        #expect(UsageMeters.elapsed(old, now: Self.at(600)) == 0, "not rolled forward")
        let next = RateLimitWindowInfo(window: "seven_day", usedPercent: 1, resetsAt: Self.at(60 + five), period: five)
        #expect(UsageMeters.elapsed(next, now: Self.at(600)) == 540 / five, "the new period's small value")

        // The meter's bars and the card's rows carry it.
        let p = ProviderUsageInfo(machineId: "m1", agentKind: "codex", windows: [
            RateLimitWindowInfo(window: "10080m", usedPercent: 12, resetsAt: Self.at(2 * day), period: week),
            RateLimitWindowInfo(window: "300m", usedPercent: 40, resetsAt: Self.at(3600), period: five),
            RateLimitWindowInfo(window: "Monthly", usedPercent: 3, resetsAt: Self.at(day))
        ])
        #expect(UsageMeters.state(p, now: Self.now).bars.map(\.elapsed) == [0.8, 5.0 / 7.0, nil])
        #expect(UsageMeters.rows(p, now: Self.now, clock: { _ in "" }).map(\.elapsed) == [0.8, 5.0 / 7.0, nil])
        #expect(UsageMeters.state(p, now: Self.at(3600)).bars.map(\.elapsed).first == 0, "the bar emptied, the mark at the start")
        #expect(UsageMeters.rows(p, now: Self.at(3600), clock: { _ in "" }).map(\.elapsed).first == 0)
    }

    /// A session reading whose windows name quota groups is one meter per group, the groups this device hides left
    /// out; one without groups stays one meter.
    @Test func aSessionReadingIsOneMeterPerQuotaGroup() {
        let p = ProviderUsageInfo(machineId: "m1", agentKind: "codex", account: "a", windows: [
            RateLimitWindowInfo(window: "300m", usedPercent: 10, group: "a", groupName: "Group A"),
            RateLimitWindowInfo(window: "300m", usedPercent: 20, group: "b", groupName: "Group B"),
            RateLimitWindowInfo(window: "10080m", usedPercent: 30, group: "a", groupName: "Group A")
        ])
        let gs = UsageMeters.groups(p, hidden: [])
        #expect(gs.map(\.group) == ["a", "b"], "first appearance")
        #expect(gs.map { $0.windows.map(\.usedPercent) } == [[10, 30], [20]])
        #expect(Set(gs.map(\.id)).count == 2 && gs.allSatisfy { $0.account == "a" })
        #expect(gs.map { UsageMeters.title($0, among: gs, machineName: { $0 }) } == ["Codex · Group A", "Codex · Group B"])
        #expect(UsageMeters.groups(p, hidden: [AccountUsageRules.groupKey("Codex", "a")]).map(\.group) == ["b"])
        #expect(UsageMeters.groups(p, hidden: [AccountUsageRules.groupKey("codex", "a"), AccountUsageRules.groupKey("codex", "b")]).isEmpty)
        let plain = Self.codex()
        #expect(UsageMeters.groups(plain, hidden: [AccountUsageRules.groupKey("codex", "a")]) == [plain], "no group: unchanged")
    }

    @Test func theTooltipListsEachWindowAndWhenItWasRead() {
        let clock: (Date) -> String = { "T\(Int($0.timeIntervalSince(Self.now)))" }
        #expect(UsageMeters.lines(Self.codex(), now: Self.now, machineName: { _ in "mac" }, clock: clock) == [
            "5-hour · 40% · resets in 3h 12m, T11520",
            "Weekly · 12% · resets in 4d 6h, T367200",
            "Updated T-60"
        ])
        let reset = UsageMeters.lines(Self.codex(shortReset: -5), now: Self.now, machineName: { _ in "mac" }, clock: clock)
        #expect(reset[0] == "5-hour · reset at T-5")
        // Rounded up: never "0m" while time is left.
        #expect(UsageMeters.countdown(45) == "45s")
        #expect(UsageMeters.countdown(0.2) == "1s")
        #expect(UsageMeters.countdown(60) == "1m")
        #expect(UsageMeters.countdown(61) == "2m")
        #expect(UsageMeters.countdown(3 * 3600 + 11 * 60 + 1) == "3h 12m")
        // 4d 5h 59m 30s as one literal: Swift 6.2.3 gives up type-checking the sum of literals.
        #expect(UsageMeters.countdown(367_170) == "4d 6h")

        // Now is Sunday 2030-03-17 17:46:40 UTC.
        let utc = TimeZone(identifier: "UTC")!, gb = Locale(identifier: "en_GB")
        #expect(UsageMeters.clockText(Self.at(600), now: Self.now, locale: gb, timeZone: utc) == "17:56", "the time alone today")
        #expect(UsageMeters.clockText(Self.at(3 * 86_400), now: Self.now, locale: gb, timeZone: utc).contains("Wed"),
                "the weekday within the week")
    }

    @Test func theMachineIsNamedOnlyWhenTheSameAgentShowsTwice() {
        let label: (String) -> String = { ["m1": "mac", "m2": "build-box"][$0] ?? "Unknown machine" }
        let a = Self.codex("m1"), b = Self.codex("m2")
        let claude = ProviderUsageInfo(machineId: "m2", agentKind: "claude", windows: [RateLimitWindowInfo(window: "five_hour", usedPercent: 1)])
        #expect(UsageMeters.title(a, among: [a, claude], machineName: label) == "Codex")
        #expect(UsageMeters.title(b, among: [a, b], machineName: label) == "Codex on build-box")
        #expect(UsageMeters.title(a, among: [a, b], machineName: label) == "Codex on mac")
    }

    /// One meter per account: the same agent kind and `account` read on
    /// several machines is one reading (the newest), standing for all of
    /// them; readings without an account stay per machine.
    @Test func oneAccountReadOnSeveralMachinesIsOneMeter() {
        func r(_ m: String, _ kind: String = "codex", account: String?, short: Double, at: TimeInterval?) -> ProviderUsageInfo {
            ProviderUsageInfo(machineId: m, agentKind: kind, account: account,
                              windows: [RateLimitWindowInfo(window: "300m", usedPercent: short, observedAt: at.map(Self.at))],
                              observedAt: at.map(Self.at))
        }
        let readings = [r("m1", account: "a", short: 40, at: -60), r("m2", account: "a", short: 45, at: -10),
                        r("m3", account: "b", short: 5, at: -5), r("m4", account: nil, short: 7, at: -1),
                        r("m5", account: nil, short: 8, at: -1), r("m6", "Codex", account: "a", short: 30, at: nil),
                        r("m6", "claude", account: "a", short: 1, at: -1)]
        let a = UsageMeters.accounts(readings)
        #expect(a.map(\.machineIds) == [["m1", "m2", "m6"], ["m3"], ["m4"], ["m5"], ["m6"]])
        #expect(a[0].windows.first?.usedPercent == 45 && a[0].machineId == "m2", "the newest of the account's readings; untimed never wins")
        #expect(a.map(\.agentKind) == ["codex", "codex", "codex", "codex", "claude"], "another agent kind is another account")
        #expect(Set(a.map(\.id)).count == a.count)

        let label: (String) -> String = { ["m1": "mac", "m2": "build-box", "m3": "studio"][$0] ?? "Unknown machine" }
        #expect(UsageMeters.title(a[0], among: a, machineName: label) == "Codex on mac, build-box, Unknown machine",
                "another Codex meter shows; a machine never named here is never its id")
        #expect(UsageMeters.title(a[0], among: [a[0], a[4]], machineName: label) == "Codex")
        #expect(UsageMeters.machinesText(a[1], machineName: label) == "studio")

        // The footer's choice: one meter for the account, counting its agents on every machine.
        func cat(_ m: String, _ kinds: [String]) -> CatalogSnapshot {
            CatalogSnapshot(machineId: m, workspaces: [WorkspaceInfo(id: "w", runtimeId: "r1", label: "w", order: 0, tabIds: [])],
                            terminals: kinds.enumerated().map { i, k in
                                var x = TerminalInfo(id: "\(m)-\(i)", runtimeId: "r1", live: true, agentKind: k, paneIds: [], workspaceId: "w")
                                x.status = "idle"
                                return x
                            })
        }
        let shown = UsageMeters.chosen([r("m1", account: "a", short: 40, at: -60), r("m2", account: "a", short: 45, at: -10),
                                        r("m3", account: "b", short: 5, at: -5), r("m3", "claude", account: nil, short: 1, at: -1)],
                                       catalogs: [cat("m1", ["codex"]), cat("m2", ["codex"]), cat("m3", ["claude", "codex"])])
        #expect(shown.map(\.machineIds) == [["m1", "m2"], ["m3"], ["m3"]], "two agents on the shared account first")
        #expect(shown.first?.windows.first?.usedPercent == 45)
    }

    /// The hover card's rows: name, bar, percent and reset per window, shortest first.
    @Test func theCardHasABarAndAPercentPerWindow() {
        let clock: (Date) -> String = { "@\(Int($0.timeIntervalSince(Self.now)))" }
        let rows = UsageMeters.rows(Self.codex(short: 86, weekly: 12), now: Self.now, clock: clock)
        #expect(rows.map(\.name) == ["5-hour", "Weekly"])
        #expect(rows[0].percent == 86 && rows[0].percentText == "86%" && rows[0].level == .attention)
        #expect(rows[0].detail == "resets in 3h 12m, @11520")
        let reset = UsageMeters.rows(Self.codex(shortReset: -5), now: Self.now, clock: clock)
        #expect(reset[0].percent == 0 && reset[0].percentText == nil && reset[0].detail == "reset at @-5")
    }

    /// The default choice: providers with a reading whose agents run in the
    /// open workspaces, most agents first, up to three.
    @Test func theProvidersOfTheAgentsInOpenWorkspacesMostAgentsFirst() {
        func t(_ id: String, _ kind: String?, pane: String? = nil, ws: String? = nil, live: Bool = true) -> TerminalInfo {
            var x = TerminalInfo(id: id, runtimeId: "r1", live: live, agentKind: kind, paneIds: pane.map { [$0] } ?? [], workspaceId: ws)
            x.status = "idle"
            return x
        }
        let m1 = CatalogSnapshot(
            machineId: "m1", workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "a", order: 0, tabIds: ["t1"])],
            panes: [PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("c1")),
                    PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("c2"))],
            terminals: [t("c1", "codex", pane: "p1"), t("c2", "Codex", pane: "p2"), t("c3", "claude", ws: "w1"),
                        t("c4", "pi", ws: "gone"), t("c5", "pi", ws: "gone"), t("c6", "opencode", ws: "w1", live: false),
                        t("c7", nil, ws: "w1")])
        let m2 = CatalogSnapshot(
            machineId: "m2", workspaces: [WorkspaceInfo(id: "w9", runtimeId: "r1", label: "b", order: 0, tabIds: [])],
            terminals: [t("d1", "codex", ws: "w9"), t("d2", "omp", ws: "w9")])
        func p(_ m: String, _ k: String) -> ProviderUsageInfo {
            ProviderUsageInfo(machineId: m, agentKind: k, windows: [RateLimitWindowInfo(window: "300m", usedPercent: 1)])
        }
        // The library's order: by machine, then agent kind.
        let readings = [p("m1", "claude"), p("m1", "codex"), p("m1", "opencode"), p("m1", "pi"), p("m2", "codex"), p("m2", "omp"), p("m3", "codex")]
        let ids = { (ps: [ProviderUsageInfo]) in ps.map { "\($0.machineId) \($0.agentKind)" } }
        #expect(ids(UsageMeters.chosen(readings, catalogs: [m1, m2])) == ["m1 codex", "m1 claude", "m2 codex"],
                "two Codex agents first; then one agent each, in the library's order; at most three")
        #expect(ids(UsageMeters.chosen(readings, catalogs: [m2, m1], limit: 10)) == ["m1 codex", "m1 claude", "m2 codex", "m2 omp"],
                "no reading of a closed workspace's pi, an exited opencode, or a machine with no agent")
        #expect(UsageMeters.chosen([p("m2", "pi")], catalogs: [m1, m2]).isEmpty, "a provider with no agent open")
        #expect(UsageMeters.chosen([], catalogs: [m1]).isEmpty, "no meter before the first reading")
    }

    /// Ticks where the words change (`countdown` rounds up), never every second
    /// but in a countdown's last minute.
    @Test func itTicksAtTheCountdownsMinutesAndTheResets() {
        func one(_ reset: TimeInterval) -> ProviderUsageInfo {
            ProviderUsageInfo(machineId: "m1", agentKind: "codex",
                              windows: [RateLimitWindowInfo(window: "300m", usedPercent: 1, resetsAt: Self.at(reset))])
        }
        let p = one(3 * 3600 + 12 * 60 + 30)
        #expect(UsageMeters.nextTick(after: Self.now, [p]) == Self.at(30), "the countdown's next whole minute")
        #expect(UsageMeters.nextTick(after: Self.at(30), [p]) == Self.at(90))
        #expect(UsageMeters.countdown(Self.at(3 * 3600 + 12 * 60 + 30).timeIntervalSince(Self.at(30))) == "3h 12m")
        #expect(UsageMeters.countdown(Self.at(3 * 3600 + 12 * 60 + 30).timeIntervalSince(Self.at(30.5))) == "3h 12m")
        #expect(UsageMeters.countdown(Self.at(3 * 3600 + 12 * 60 + 30).timeIntervalSince(Self.at(90))) == "3h 11m", "changes at the tick")
        let soon = one(61)
        #expect(UsageMeters.nextTick(after: Self.now, [soon]) == Self.at(1), "into the last minute")
        #expect(UsageMeters.nextTick(after: Self.at(1), [soon]) == Self.at(2), "then each second")
        #expect(UsageMeters.nextTick(after: Self.at(60.5), [soon]) == Self.at(61), "the reset itself")
        #expect(UsageMeters.nextTick(after: Self.now, [soon, p]) == Self.at(1), "the soonest of every window")
        #expect(UsageMeters.nextTick(after: Self.now, [one(-1), one(0)]) == nil, "nothing ahead: no ticks")
    }

    /// The ticks as a TimelineView's schedule: a TimelineView moves to a date of its schedule only when the schedule
    /// has a date after it, so the last reset is followed by a date that never comes, and the reset is drawn.
    @Test func theTimelineGoesOnPastTheLastResetSoTheResetIsDrawn() {
        let p = ProviderUsageInfo(machineId: "m1", agentKind: "claude",
                                  windows: [RateLimitWindowInfo(window: "five_hour", usedPercent: 60, resetsAt: Self.at(2.5))])
        let dates = Array(UsageMeters.timeline(from: Self.now) { UsageMeters.nextTick(after: $0, [p]) })
        #expect(dates == [Self.now, Self.at(0.5), Self.at(1.5), Self.at(2.5), .distantFuture],
                "each second of the last one, the reset, then a date that never comes")
        #expect(Array(UsageMeters.timeline(from: Self.now) { _ in nil }) == [Self.now, .distantFuture], "nothing ahead")
    }

    @Test func theSlotShowsMetersWhenWellOneRingWhileReconnectingNothingOffline() {
        #expect(UsageMeters.slot(.healthy) == .meters)
        #expect(UsageMeters.slot(.reconnecting("build-box")) == .ring)
        #expect(UsageMeters.slot(.offline) == .hidden)
        #expect(UsageMeters.slot(.notConnected) == .hidden)
        let ring = UsageMeters.ring([Self.codex("m1", short: 20, weekly: 30), Self.codex("m2", short: 86, weekly: 10)], now: Self.now)
        #expect(ring?.percent == 86 && ring?.level == .attention, "the worst window of the shown providers")
        #expect(UsageMeters.date("2030-01-01T10:00:00.5Z") == Date(timeIntervalSince1970: 1_893_492_000.5))
        #expect(UsageMeters.date("2030-01-01T10:00:00Z") == Date(timeIntervalSince1970: 1_893_492_000))
        #expect(UsageMeters.date("soon") == nil && UsageMeters.date(nil) == nil)
    }

    /// The readings come on the library's change event: a usage-only change
    /// reads `usage()` and nothing else, and the footer's choice follows
    /// the catalog.
    @Test func readingsArriveOnTheChangeEventAlone() async {
        let c = Fixture.client()
        c.usageList = [Self.codex("m1"), ProviderUsageInfo(machineId: "m1", agentKind: "claude",
                                                             windows: [RateLimitWindowInfo(window: "five_hour", usedPercent: 50)])]
        let m = await startedModel(c)
        await settle { m.catalog.catalog("m1") != nil && !m.usage.shown.isEmpty }
        #expect(m.usage.providers.count == 2)
        #expect(m.usage.shown.map(\.agentKind) == ["claude"], "the fixture runs one Claude agent and no Codex")

        let refreshes = m.refreshCount
        let catalogReads = c.calls.count
        c.usageList = [ProviderUsageInfo(machineId: "m1", agentKind: "claude", windows: [RateLimitWindowInfo(window: "five_hour", usedPercent: 90)])]
        c.send(.usage)
        await settle { m.usage.providers.count == 1 }
        #expect(m.usage.shown.first?.windows.first?.usedPercent == 90)
        #expect(m.refreshCount == refreshes, "nothing else is read")
        #expect(c.calls.count == catalogReads)

        // A Codex agent opens: its reading shows, the one with more agents first.
        c.usageList = [Self.codex("m1"), ProviderUsageInfo(machineId: "m1", agentKind: "claude",
                                                             windows: [RateLimitWindowInfo(window: "five_hour", usedPercent: 90)])]
        c.send(.usage)
        await settle { m.usage.providers.count == 2 }
        await change(c, m) { cat in
            cat.terminals[0].agentKind = "codex"
            cat.terminals[2].agentKind = "codex"
        }
        await settle { m.usage.shown.count == 2 }
        #expect(m.usage.shown.map(\.agentKind) == ["codex", "claude"])

        m.stop()
        #expect(m.usage.providers.isEmpty && m.usage.shown.isEmpty)
    }
}
