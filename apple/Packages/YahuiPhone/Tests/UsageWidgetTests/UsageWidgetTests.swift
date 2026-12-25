import AppState
import Foundation
import Testing
@testable import UsageWidget

// The usage widget's file, choice, faces and timeline (made-up readings).

private let t0 = Date(timeIntervalSince1970: 1_800_000_000)

private func w(_ window: String, _ used: Double?, resets: TimeInterval?, period: TimeInterval? = nil) -> UsageSnapshot.Window {
    UsageSnapshot.Window(window: window, usedPercent: used, resetsAt: resets.map { t0.addingTimeInterval($0) }, period: period)
}

private func provider(_ kind: String, status: String = "ok", readAt: Date? = t0, _ meters: [[UsageSnapshot.Window]]) -> UsageSnapshot.Provider {
    UsageSnapshot.Provider(kind: kind, name: kind.capitalized, status: status, readAt: readAt, meters: meters)
}

@Suite struct UsageWidgetFileTests {
    @Test func theFileRoundTrips() throws {
        let s = UsageSnapshot(writtenAt: t0.addingTimeInterval(0.25), providers: [
            provider("claude", [[w("five_hour", 40.5, resets: 7200, period: 18_000), w("seven_day", 62, resets: 3 * 86_400)]]),
            provider("grok", status: "signed_out", readAt: nil, [])])
        let url = FileManager.default.temporaryDirectory.appendingPathComponent("usage-widget-\(UUID().uuidString).json")
        try UsageSnapshotFile.write(s, to: url)
        #expect(UsageSnapshotFile.read(url) == s)
        try Data("not json".utf8).write(to: url)
        #expect(UsageSnapshotFile.read(url) == nil)
    }

    /// The projection as the widget's data: assigned and read agents in the settings' order, without the kinds and
    /// the quota groups this device hides; a reading without accounts keeps its state.
    @Test func theSnapshotIsTheShownProjection() {
        func win(_ name: String, _ used: Double, group: String? = nil) -> RateLimitWindowInfo {
            RateLimitWindowInfo(window: name, usedPercent: used, resetsAt: t0.addingTimeInterval(3600), observedAt: t0, group: group, groupName: group)
        }
        func ok(_ accounts: [UsageAccountInfo]) -> AgentUsageReadingInfo { AgentUsageReadingInfo(status: "ok", readAt: t0, accounts: accounts) }
        func asg(_ k: String) -> UsageAssignmentInfo { UsageAssignmentInfo(agent: k, machineId: "m", intervalS: 600) }
        let info = AccountUsageInfo(agents: [
            AgentAccountUsageInfo(kind: "claude", name: "Claude Code", assignment: asg("claude"),
                                  reading: ok([UsageAccountInfo(windows: [win("five_hour", 40), win("seven_day", 62)])])),
            AgentAccountUsageInfo(kind: "codex", name: "Codex", assignment: asg("codex"),
                                  reading: ok([UsageAccountInfo(windows: [win("300m", 10)])])),
            AgentAccountUsageInfo(kind: "agy", name: "Antigravity CLI", assignment: asg("agy"),
                                  reading: ok([UsageAccountInfo(windows: [win("five_hour", 55, group: "a"), win("five_hour", 32, group: "b")])])),
            AgentAccountUsageInfo(kind: "grok", name: "Grok Build", assignment: asg("grok"),
                                  reading: AgentUsageReadingInfo(status: "signed_out")),
            AgentAccountUsageInfo(kind: "other", name: "Not Read"),
        ])
        let s = UsageSnapshot.make(info, shown: { $0 != "codex" }, hiddenGroups: [AccountUsageRules.groupKey("agy", "b")], now: t0)
        #expect(s.providers.map(\.kind) == ["claude", "agy", "grok"])
        #expect(s.providers[0].name == "Claude Code")
        #expect(s.providers[0].meters.map { $0.map(\.window) } == [["five_hour", "seven_day"]])
        #expect(s.providers[1].meters.map { $0.map(\.usedPercent) } == [[55]])
        #expect(s.providers[2].status == "signed_out" && s.providers[2].meters.isEmpty)
    }
}

@Suite struct UsageWidgetChoiceTests {
    @Test func atMostThreeInPickOrder() {
        var c = UsageWidgetChoice()
        let picked = [c.toggle("claude"), c.toggle("agy"), c.toggle("codex")]
        #expect(picked == [true, true, true])
        #expect(c.full)
        let fourth = c.toggle("grok")
        #expect(!fourth, "a fourth pick is refused")
        #expect(c.kinds == ["claude", "agy", "codex"])
        let out = c.toggle("agy")
        #expect(out, "a chosen one taps out")
        let again = c.toggle("grok")
        #expect(again)
        #expect(c.kinds == ["claude", "codex", "grok"])
        #expect(UsageWidgetChoice(["a", "b", "a", "c", "d"]).kinds == ["a", "b", "c"])
    }

    @Test func rowsAndDragKeepTheOrder() {
        let ps = ["claude", "codex", "agy", "grok"].map { provider($0, []) }
        var c = UsageWidgetChoice(["agy", "claude"])
        #expect(c.rows(ps).map(\.kind) == ["agy", "claude", "codex", "grok"])
        // Claude dragged above agy.
        c.move(c.rows(ps).map(\.kind), from: [1], to: 0)
        #expect(c.kinds == ["claude", "agy"])
        // An unchosen row dragged between them stays unchosen.
        c.move(c.rows(ps).map(\.kind), from: [3], to: 1)
        #expect(c.kinds == ["claude", "agy"])
    }

    @Test func shownFallsBackToTheFirstThree() {
        let ps = ["claude", "codex", "agy", "grok"].map { provider($0, []) }
        #expect(UsageWidgetChoice().shown(ps).map(\.kind) == ["claude", "codex", "agy"])
        #expect(UsageWidgetChoice(["grok", "claude"]).shown(ps).map(\.kind) == ["grok", "claude"])
        #expect(UsageWidgetChoice(["gone"]).shown(ps).map(\.kind) == ["claude", "codex", "agy"], "none chosen has a reading")
    }

    @Test func keptInTheGroupDefaults() throws {
        let d = try #require(UserDefaults(suiteName: "usage-widget-test-\(UUID().uuidString)"))
        #expect(UsageWidgetChoice.load(d).kinds.isEmpty)
        UsageWidgetChoice(["agy", "claude"]).save(d)
        #expect(UsageWidgetChoice.load(d).kinds == ["agy", "claude"])
    }
}

@Suite struct UsageWidgetFaceTests {
    @Test func theFigureIsTheWindowNearestItsLimit() {
        let f = UsageWidgetFace.of(provider("claude", [[w("seven_day", 62, resets: 86_400), w("five_hour", 40.7, resets: 7200)]]), at: t0)
        #expect(f.figure == 62)
        #expect(f.bars.map(\.name) == ["5-hour", "Weekly"], "shortest first, as the app's meters")
        #expect(f.resetsAt == t0.addingTimeInterval(86_400))
        #expect(f.level == .normal)
        // A tie: the shorter window.
        let tie = UsageWidgetFace.of(provider("c", [[w("five_hour", 50, resets: 100), w("seven_day", 50, resets: 900)]]), at: t0)
        #expect(tie.resetsAt == t0.addingTimeInterval(100))
        // Two meters (accounts, quota groups): the one nearest its limit, its two windows.
        let two = UsageWidgetFace.of(provider("agy", [[w("five_hour", 10, resets: 60)], [w("five_hour", 85, resets: 120), w("seven_day", 3, resets: 900)]]), at: t0)
        #expect(two.figure == 85 && two.level == .attention && two.bars.count == 2)
        #expect(UsageWidgetFace.of(provider("x", [[w("five_hour", 100, resets: 60)]]), at: t0).level == .danger)
        // At most two bars.
        #expect(UsageWidgetFace.of(provider("x", [[w("300m", 1, resets: 60), w("1440m", 2, resets: 60), w("10080m", 3, resets: 60)]]), at: t0).bars.count == 2)
    }

    /// The lead bar is the window that gives the figure; only it takes its level's colour.
    @Test func theLeadBarIsTheFiguresWindowAndAloneColoured() {
        let f = UsageWidgetFace.of(provider("codex", [[w("seven_day", 90, resets: 86_400), w("five_hour", 85, resets: 7200)]]), at: t0)
        #expect(f.bars.map(\.name) == ["5-hour", "Weekly"])
        #expect(f.lead == 1 && f.figure == 90)
        #expect(f.bars[0].level == .attention, "the 5-hour window is near its limit too")
        #expect(f.level(ofBar: 0) == .normal && f.level(ofBar: 1) == .attention)
        // A tie: the shorter window leads.
        #expect(UsageWidgetFace.of(provider("c", [[w("five_hour", 50, resets: 100), w("seven_day", 50, resets: 900)]]), at: t0).lead == 0)
        // Every window reset: no lead, every bar quiet.
        let reset = UsageWidgetFace.of(provider("c", [[w("five_hour", 95, resets: -10), w("seven_day", 99, resets: -5)]]), at: t0)
        #expect(reset.lead == nil && reset.figure == 0)
        #expect(reset.bars.indices.map { reset.level(ofBar: $0) } == [.normal, .normal])
    }

    @Test func statesAreShortWordsWithoutBars() {
        let words = ["signed_out", "offline", "waiting", "installing", "provider_error", "tool_failed", "something"]
            .map { UsageWidgetFace.of(provider("x", status: $0, [[w("five_hour", 40, resets: 60)]]), at: t0) }
        #expect(words.map(\.state) == ["Signed out", "Offline", "Waiting", "Waiting", "Unreadable", "Unreadable", "Unreadable"])
        #expect(words.allSatisfy { $0.bars.isEmpty && $0.figure == nil })
        #expect(UsageWidgetFace.of(provider("x", [[w("five_hour", 40, resets: 60)]]), at: t0).state == nil)
    }

    @Test func noReadingIsAnEmptyEntry() {
        #expect(UsageWidgetEntry.at(t0, snapshot: nil, choice: UsageWidgetChoice()).faces.isEmpty)
        #expect(UsageWidgetEntry.timeline(snapshot: nil, choice: UsageWidgetChoice(), now: t0).entries.map(\.date) == [t0])
    }

    /// The bars keep the period mark where the app's bars have it; a window whose reset passed has none.
    @Test func theBarsKeepThePeriodMark() throws {
        let f = UsageWidgetFace.of(provider("claude", [[w("five_hour", 42, resets: 14_400, period: 18_000),
                                                         w("seven_day", 63, resets: 181_440, period: 604_800)]]), at: t0)
        let marks = f.bars.map(\.elapsed)
        #expect(marks.count == 2)
        let five = try #require(marks[0]), week = try #require(marks[1])
        #expect(abs(five - 0.2) < 1e-9 && abs(week - 0.7) < 1e-9)
        let reset = UsageWidgetFace.of(provider("c", [[w("five_hour", 95, resets: -10, period: 18_000),
                                                       w("seven_day", 50, resets: 86_400, period: 604_800)]]), at: t0)
        #expect(reset.bars[0].reset && reset.bars[0].elapsed == nil, "a reset window has no mark")
        #expect(reset.bars[1].elapsed != nil)
        // Without a period: no mark.
        #expect(UsageWidgetFace.of(provider("c", [[w("five_hour", 5, resets: 600)]]), at: t0).bars[0].elapsed == nil)
    }
}

@Suite struct UsageWidgetTimelineTests {
    /// One entry per coming reset (each once) and one when the reading turns old; at a reset its bar is empty.
    @Test func oneEntryPerComingReset() {
        let s = UsageSnapshot(writtenAt: t0, providers: [
            provider("claude", readAt: t0.addingTimeInterval(-600), [[w("five_hour", 90, resets: 7200), w("seven_day", 62, resets: 3 * 86_400)]]),
            provider("codex", [[w("300m", 20, resets: 7200), w("10080m", 5, resets: -60)]])])
        let (entries, cut) = UsageWidgetEntry.timeline(snapshot: s, choice: UsageWidgetChoice(), now: t0)
        #expect(entries.map { $0.date.timeIntervalSince(t0) } == [0, 1200, 7200, 259_200.0], "no period: no mark steps")
        #expect(!cut)
        #expect(entries[0].faces[0].figure == 90 && !entries[0].stale)
        #expect(entries[1].stale && entries[1].readAt == t0.addingTimeInterval(-600), "old from 30 minutes on")
        let atReset = entries[2].faces[0]
        #expect(atReset.bars.map(\.percent) == [0, 62] && atReset.bars[0].reset)
        #expect(atReset.figure == 62 && atReset.resetsAt == t0.addingTimeInterval(3 * 86_400))
        #expect(entries[3].faces[0].figure == 0, "every window reset: the bars are empty")
        // A window already reset reads empty from the first entry.
        #expect(entries[0].faces[1].bars.map(\.percent) == [20, 0])
    }

    @Test func staleFromThirtyMinutes() {
        let p = [provider("claude", readAt: t0, [])]
        #expect(!UsageWidgetTimeline.stale(p, at: t0.addingTimeInterval(29 * 60)))
        #expect(UsageWidgetTimeline.stale(p, at: t0.addingTimeInterval(30 * 60)))
        #expect(!UsageWidgetTimeline.stale([provider("claude", readAt: nil, [])], at: t0))
    }

    /// The steps: a 62nd of the window's period, under one point of the narrowest bar.
    @Test func theMarkStepIsOnePointOfItsPeriod() {
        #expect(abs(UsageWidgetTimeline.step(period: 5 * 3600) - 290.32) < 0.01, "a five-hour window: about 4.8 minutes")
        #expect(abs(UsageWidgetTimeline.step(period: 7 * 86_400) - 9754.84) < 0.01, "a seven-day window: about 2.7 hours")
    }

    private func gaps(_ dates: [Date]) -> [TimeInterval] { zip(dates.dropFirst(), dates).map { $0.timeIntervalSince($1) } }

    /// A five-hour window an hour before its reset: a step at most every 290 s up to the reset, then nothing (the
    /// mark has left), and the moment the reading turns old.
    @Test func aFiveHourWindowStepsUntilItsReset() {
        let s = UsageSnapshot(writtenAt: t0, providers: [provider("claude", [[w("five_hour", 40, resets: 3600, period: 18_000)]])])
        let (dates, cut) = UsageWidgetTimeline.dates(s.providers, now: t0)
        let step = UsageWidgetTimeline.step(period: 18_000)
        #expect(!cut)
        #expect(dates.first == t0 && dates.last == t0.addingTimeInterval(3600))
        #expect(dates.count == 15, "now, 12 steps, the old moment, the reset")
        #expect(dates.contains(t0.addingTimeInterval(1800)))
        #expect(gaps(dates).allSatisfy { $0 > 0 && $0 <= step + 1e-6 })
        #expect(abs(dates[1].timeIntervalSince(t0) - step) < 1e-6)
        // The mark moves along the entries, never more than one point behind.
        let entries = UsageWidgetEntry.timeline(snapshot: s, choice: UsageWidgetChoice(), now: t0).entries
        let marks: [Double] = entries.dropLast().compactMap { $0.faces[0].bars[0].elapsed }
        let moves: [Double] = zip(marks.dropFirst(), marks).map { $0 - $1 }
        #expect(marks.count == 14)
        #expect(moves.allSatisfy { $0 > 0 && $0 * 62 <= 1 + 1e-6 })
        #expect(entries.last?.faces[0].bars[0].elapsed == nil, "at its reset the bar empties and loses its mark")
    }

    /// A seven-day window three days before its reset: a step about every 2.7 hours; the five-hour window beside it
    /// sets the pace until its own reset.
    @Test func aSevenDayWindowStepsSlowly() {
        let week = [provider("claude", readAt: t0.addingTimeInterval(-3600), [[w("seven_day", 63, resets: 3 * 86_400, period: 604_800)]])]
        let (dates, cut) = UsageWidgetTimeline.dates(week, now: t0)
        let step = UsageWidgetTimeline.step(period: 604_800)
        #expect(!cut && dates.count == 28, "now, 26 steps, the reset (the reading is old already)")
        #expect(gaps(dates).allSatisfy { $0 > 0 && $0 <= step + 1e-6 })
        let both = [provider("claude", readAt: t0.addingTimeInterval(-3600), [[w("five_hour", 10, resets: 3600, period: 18_000),
                                                                               w("seven_day", 63, resets: 3 * 86_400, period: 604_800)]])]
        let d = UsageWidgetTimeline.dates(both, now: t0).dates
        let five = UsageWidgetTimeline.step(period: 18_000)
        #expect(d.filter { $0 <= t0.addingTimeInterval(3600) }.count == 14 && gaps(d.filter { $0 <= t0.addingTimeInterval(3600) }).allSatisfy { $0 <= five + 1e-6 })
        #expect(gaps(d).allSatisfy { $0 <= step + 1e-6 } && d.last == t0.addingTimeInterval(3 * 86_400))
    }

    /// More steps than `maxEntries`: the dates end at the last step that fits, and the timeline is marked cut, so the
    /// widget asks for a new one there.
    @Test func cutShortAtTheBound() {
        let ps = [provider("claude", [[w("five_hour", 10, resets: 17_000, period: 18_000), w("seven_day", 63, resets: 6 * 86_400, period: 604_800)]])]
        let (dates, cut) = UsageWidgetTimeline.dates(ps, now: t0)
        #expect(cut && dates.count == UsageWidgetTimeline.maxEntries)
        #expect(gaps(dates).allSatisfy { $0 > 0 && $0 <= UsageWidgetTimeline.step(period: 604_800) + 1e-6 }, "no gap before a later reset")
        #expect(dates.last! < t0.addingTimeInterval(6 * 86_400))
    }
}

@Suite struct UsageWidgetAgeTests {
    /// One label for the widget: the oldest shown reading's time, also while it is fresh.
    @Test func oneLabelForTheOldestShownReading() {
        let s = UsageSnapshot(writtenAt: t0, providers: [
            provider("claude", readAt: t0.addingTimeInterval(-60), []),
            provider("codex", readAt: t0.addingTimeInterval(-300), []),
            provider("agy", readAt: nil, []),
            provider("grok", readAt: t0.addingTimeInterval(-7200), [])])
        let e = UsageWidgetEntry.at(t0, snapshot: s, choice: UsageWidgetChoice())
        #expect(e.faces.count == 3)
        #expect(e.readAt == t0.addingTimeInterval(-300) && !e.stale, "shown while fresh; the fourth is not shown")
        #expect(UsageWidgetEntry.at(t0, snapshot: s, choice: UsageWidgetChoice(["grok", "claude"])).readAt == t0.addingTimeInterval(-7200))
        #expect(UsageWidgetEntry.at(t0, snapshot: s, choice: UsageWidgetChoice(["claude"])).readAt == t0.addingTimeInterval(-60))
    }

    @Test func noLabelWithoutAReading() {
        #expect(UsageWidgetEntry.at(t0, snapshot: nil, choice: UsageWidgetChoice()).readAt == nil)
        let s = UsageSnapshot(writtenAt: t0, providers: [provider("grok", status: "signed_out", readAt: nil, [])])
        #expect(UsageWidgetEntry.at(t0, snapshot: s, choice: UsageWidgetChoice()).readAt == nil)
    }
}

@Suite struct UsageWidgetLayoutTests {
    /// Two or three providers: one gap above, between and below, counted from the widget's edges (the margins in).
    @Test func evenGapsFromTheEdges() {
        let ys = EvenColumn.offsets([50, 50], height: 138, top: 16, bottom: 16)
        let gap = (138 + 32 - 100) / 3.0
        #expect(abs(ys[0] - (gap - 16)) < 0.001 && abs(ys[1] - (gap - 16 + 50 + gap)) < 0.001)
        // The space below the last block, the margin in, is the same gap.
        #expect(abs(138 + 16 - (ys[1] + 50) - gap) < 0.001)
        let three = EvenColumn.offsets([18, 18, 18], height: 138, top: 16, bottom: 16)
        #expect(three.count == 3 && abs((three[1] - three[0]) - (three[2] - three[1])) < 0.001 && abs(three[0] + 16 - (three[1] - three[0] - 18)) < 0.001)
        // No room for a gap as large as the margins: from the top, the space left between.
        #expect(EvenColumn.offsets([60, 60], height: 130, top: 16, bottom: 16) == [0, 70])
    }
}

@Suite struct UsageWidgetRefreshTests {
    private func snapshot(readAt: Date?) -> UsageSnapshot {
        UsageSnapshot(writtenAt: t0, providers: [provider("claude", readAt: readAt, [])])
    }

    /// The wait ends with the first snapshot holding a reading newer than the file's; older ones are passed over.
    @Test func endsWithTheFirstNewerReading() async {
        let (stream, c) = AsyncStream.makeStream(of: UsageSnapshot.self)
        c.yield(snapshot(readAt: t0))
        c.yield(snapshot(readAt: t0.addingTimeInterval(60)))
        let clock = ContinuousClock(), start = clock.now
        let got = await UsageWidgetRefresh.reading(in: stream, newerThan: t0, limit: .seconds(5))
        #expect(got.flatMap(UsageWidgetRefresh.newest) == t0.addingTimeInterval(60))
        #expect(clock.now - start < .seconds(1))
        // No file yet: any reading.
        let (first, c1) = AsyncStream.makeStream(of: UsageSnapshot.self)
        c1.yield(snapshot(readAt: t0))
        #expect(await UsageWidgetRefresh.reading(in: first, newerThan: nil, limit: .seconds(5)) != nil)
    }

    /// No newer reading: the wait ends at its limit, and the task within 20 s.
    @Test func endsAtTheLimit() async {
        let (stream, c) = AsyncStream.makeStream(of: UsageSnapshot.self)
        c.yield(snapshot(readAt: t0))
        let clock = ContinuousClock(), start = clock.now
        #expect(await UsageWidgetRefresh.reading(in: stream, newerThan: t0, limit: .milliseconds(200)) == nil)
        let took = clock.now - start
        #expect(took >= .milliseconds(200) && took < .seconds(2))
        #expect(UsageWidgetRefresh.limit < .seconds(20))
        #expect(UsageWidgetRefresh.interval < UsageWidgetTimeline.staleAfter)
        withExtendedLifetime(c) {}
    }
}
