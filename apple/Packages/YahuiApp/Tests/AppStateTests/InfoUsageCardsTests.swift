import Foundation
import Testing
@testable import AppState

/// The iPad inspector's Info tab draws account usage as text rows of one height (`AccountUsageRules.infoCards`): the
/// session's own reading first as This Session, then one card per agent, the pane's first; per account its label and
/// plan, per quota group its name, and a row per window, or the reading's state. Constructed data:
/// `AccountUsageTests.info()` (Claude Code on m2, one account; Antigravity CLI on m2, one account with two quota
/// groups; Codex on m3, offline; Grok Build nowhere), whose windows reset an hour after `now`; the clock reads
/// "@<seconds from now>".
@MainActor @Suite struct InfoUsageCardsTests {
    typealias T = PaneAccountUsageTests

    static func cards(_ kind: String?, on machine: String? = "m2", session: [RateLimitWindowInfo] = [],
                      info: AccountUsageInfo? = nil, hidden: Set<String> = [], hiddenGroups: Set<String> = []) -> [InfoUsageCard] {
        AccountUsageRules.infoCards(T.pane(kind, on: machine, session: session, info: info, hidden: hidden, hiddenGroups: hiddenGroups))
    }

    /// A card's rows as "title | value".
    static func lines(_ c: InfoUsageCard?) -> [String] {
        (c?.rows ?? []).map { "\($0.title) | \($0.value ?? "-")" }
    }

    @Test func theSessionsOwnReadingComesFirstThenEveryAgentThePanesFirst() {
        let cs = Self.cards("codex", on: "m1", session: T.session())
        #expect(cs.map(\.id) == ["session", "codex", "claude", "agy"])
        #expect(cs[0].rows.first == InfoUsageRow(id: "session", style: .heading, kind: "codex", title: "This Session"),
                "the pane's agent's mark, no machine")
        #expect(Self.lines(cs[0]) == ["This Session | -", "5-hour | 40% · resets in 30m", "Weekly | 12% · resets in 1d 0h"])
        #expect(Self.lines(cs[1]) == ["Codex | studio", "studio is offline | -"], "a reading not ok: its state only")
        #expect(cs[1].rows.map(\.style) == [.heading, .note])
        #expect(Self.lines(cs[2]) == ["Claude Code | build-box", "user@example.com | Max 5x",
                                      "5-hour | 12% · resets in 1h 0m", "Weekly | 41% · resets in 1h 0m"])
        #expect(cs[2].rows.map(\.style) == [.heading, .account, .window, .window])
        let ids = cs.flatMap { $0.rows.map(\.id) }
        #expect(Set(ids).count == ids.count, "every row its own identity: \(ids)")
    }

    @Test func severalAccountsEachWithTheirLabelAndNoneMarkedAsTheSessions() {
        let cs = Self.cards("codex", on: "m1", info: AccountUsageTests.codexTwoAccounts())
        #expect(cs.map(\.id) == ["codex", "claude", "agy"], "no session reading: no This Session")
        #expect(Self.lines(cs[0]) == ["Codex | studio", "first@example.com | -", "5-hour | 70% · resets in 1h 0m",
                                      "second@example.com | -", "5-hour | 0% · resets in 1h 0m"])
        #expect(cs[0].rows.filter { $0.style == .account }.map(\.id) == ["codex.0", "codex.1"])
        #expect(!cs.flatMap(\.rows).contains { $0.title == "This Session" })
    }

    /// A quota group's name heads its windows; its rows' identities carry the group, so the same window of two groups
    /// stays two rows.
    @Test func eachQuotaGroupIsHeadedByItsName() {
        let cs = Self.cards("agy")
        #expect(Self.lines(cs[0]) == ["Antigravity CLI | build-box",
                                      "Gemini Models | -", "5-hour | 0% · resets in 1h 0m", "Weekly | 58% · resets in 1h 0m",
                                      "Claude and GPT models | -", "5-hour | 32% · resets in 1h 0m", "Weekly | 10% · resets in 1h 0m"])
        #expect(cs[0].rows.map(\.style) == [.heading, .group, .window, .window, .group, .window, .window], "no label or plan: no account row")
        #expect(cs[0].rows.map(\.id) == ["agy", "agy.0.gemini-models", "agy.0.gemini-models.five_hour", "agy.0.gemini-models.seven_day",
                                         "agy.0.claude-and-gpt-models", "agy.0.claude-and-gpt-models.five_hour",
                                         "agy.0.claude-and-gpt-models.seven_day"])
        let ids = cs.flatMap { $0.rows.map(\.id) }
        #expect(Set(ids).count == ids.count, "\(ids)")
        let one = Self.cards("agy", hiddenGroups: [T.gemini])
        #expect(Self.lines(one[0]) == ["Antigravity CLI | build-box", "Claude and GPT models | -",
                                       "5-hour | 32% · resets in 1h 0m", "Weekly | 10% · resets in 1h 0m"], "a hidden group is gone")
        #expect(Self.cards("agy", hiddenGroups: [T.gemini, T.claudeGPT]).map(\.id) == ["claude", "codex"], "both hidden: no card")
        // The session's own windows of a group: the same rows under This Session.
        let s = Self.cards("agy", session: AccountUsageTests.agyWindows(), hiddenGroups: [T.claudeGPT]).first
        #expect(s?.rows.map(\.id) == ["session", "session.gemini-models", "session.gemini-models.five_hour", "session.gemini-models.seven_day"])
    }

    @Test func aWindowIsOneLineWithoutTheClockTime() {
        let cs = Self.cards("claude", session: T.session())
        let values = cs.flatMap(\.rows).filter { $0.style == .window }.compactMap(\.value)
        #expect(!values.isEmpty && !values.contains { $0.contains("@") }, "no clock time: \(values)")

        var info = AccountUsageTests.info()
        info.agents[0].reading?.accounts[0].windows = [
            RateLimitWindowInfo(window: "five_hour", usedPercent: 90, resetsAt: T.at(-10)),
            RateLimitWindowInfo(window: "seven_day", usedPercent: 85, resetsAt: T.at(3600)),
            RateLimitWindowInfo(window: "opus", usedPercent: 100),
        ]
        let claude = Self.cards("claude", info: info).first { $0.id == "claude" }
        let windows = claude?.rows.filter { $0.style == .window } ?? []
        #expect(windows.map(\.value) == ["reset at @-10", "85% · resets in 1h 0m", "100%"], "a passed reset says when")
        #expect(windows.map(\.level) == [.normal, .attention, .danger], "its ink from 80 %")
    }

    @Test func anAccountIsNamedByItsLabelElseItsPlan() {
        var info = AccountUsageTests.info()
        info.agents[0].reading?.accounts[0].label = nil
        #expect(Self.lines(Self.cards("claude", info: info).first).dropFirst().first == "Max 5x | -")
        info.agents[0].reading?.accounts[0].plan = nil
        let rows = Self.cards("claude", info: info).first?.rows ?? []
        #expect(rows.map(\.style) == [.heading, .window, .window], "neither: its windows alone")
    }

    @Test func aStaleSessionReadingSaysWhenItWasObserved() {
        let s = Self.cards("codex", on: "m1", session: T.session(age: AccountUsageRules.sessionFreshness + 1)).first
        #expect(s?.id == "session")
        #expect(s?.rows.last == InfoUsageRow(id: "session.updated", style: .note, title: "Updated @-601"))
    }

    @Test func nothingToShowIsNoCard() {
        #expect(Self.cards("codex", info: .empty).isEmpty, "nothing read, no session reading: no section")
        #expect(Self.cards("claude", hidden: ["claude", "agy", "codex"]).isEmpty, "everything read is hidden")
        #expect(Self.cards(nil, session: T.session()).map(\.id) == ["claude", "agy", "codex"], "no agent in the pane: no This Session")
        #expect(Self.cards("claude", hidden: ["claude"]).map(\.id) == ["agy", "codex"], "a hidden agent has no card")
    }
}
