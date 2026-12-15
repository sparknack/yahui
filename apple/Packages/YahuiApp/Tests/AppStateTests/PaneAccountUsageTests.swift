import Foundation
import Testing
@testable import AppState

/// Account usage on touch (protocol/account-usage.md › What the client shows): the
/// block of the pane's account in the context popover, one case per row of the
/// rule's table; the list of every agent (the iPad's Info tab) and the popover's
/// entry over it (All Agents, or Other Agents without the pane's kind); the
/// ring's rule; the kinds this device hides. Constructed data:
/// `AccountUsageTests.info()` reads Claude Code on m2 (one account), Antigravity
/// CLI on m2 (two accounts), Codex on m3 (offline), and Grok Build nowhere.
@MainActor @Suite struct PaneAccountUsageTests {
    typealias P = PaneAccountUsage
    /// `AccountUsageTests.now`: the fixture's windows reset an hour after it.
    static let now = Date(timeIntervalSince1970: 1_900_000_000)
    static func at(_ s: TimeInterval) -> Date { now.addingTimeInterval(s) }

    static func pane(_ kind: String?, on machine: String? = "m2", session: [RateLimitWindowInfo] = [],
                     info: AccountUsageInfo? = nil, hidden: Set<String> = []) -> P {
        AccountUsageRules.pane(kind: kind, machineId: machine, session: session, info: info ?? AccountUsageTests.info(), hidden: hidden,
                               labels: AccountUsageTests.labels, now: Self.now,
                               clock: { "@\(Int($0.timeIntervalSince(Self.now)))" })
    }

    /// A Codex session's own windows, observed `age` seconds ago.
    static func session(age: TimeInterval = 60, short: Double = 40) -> [RateLimitWindowInfo] {
        [RateLimitWindowInfo(window: "10080m", usedPercent: 12, resetsAt: at(86_400), observedAt: at(-age)),
         RateLimitWindowInfo(window: "300m", usedPercent: short, resetsAt: at(1800), observedAt: at(-age))]
    }

    static func windows(_ b: P.Block?) -> P.Windows? {
        switch b {
        case .session(_, let w)?, .account(_, let w)?: return w
        default: return nil
        }
    }

    static func caseOf(_ b: P.Block?) -> String {
        switch b {
        case .session?: return "session"
        case .account?: return "account"
        case .unconfirmed?: return "unconfirmed"
        case .status?: return "status"
        case nil: return "nothing"
        }
    }

    // MARK: The block, one test per row of the table

    @Test func aSessionWithItsOwnReadingIsHeadedAsThisSession() {
        let q = Self.pane("codex", on: "m1", session: Self.session())
        #expect(Self.caseOf(q.block) == "session")
        #expect(q.block?.heading == P.Heading(kind: "codex", title: "This Session"))
        let w = Self.windows(q.block)
        #expect(w?.rows.map(\.name) == ["5-hour", "Weekly"], "shortest first, as the meters")
        #expect(w?.rows.map(\.percentText) == ["40%", "12%"])
        #expect(w?.rows.first?.detail == "resets in 30m, @1800")
        #expect(w?.updated == nil, "a minute old: no time")
        #expect(q.session == w, "the Info tab draws it first")
        #expect(q.nextTick(after: Self.now) == Self.at(60), "the countdowns' next minute")
    }

    @Test func aSessionReadingOlderThanTheFreshnessShowsWhenItWasObserved() {
        let old = Self.pane("codex", on: "m1", session: Self.session(age: AccountUsageRules.sessionFreshness + 1))
        #expect(Self.windows(old.block)?.updated == "Updated @-601")
        let fresh = Self.pane("codex", on: "m1", session: Self.session(age: AccountUsageRules.sessionFreshness))
        #expect(Self.windows(fresh.block)?.updated == nil, "only older than the freshness")
    }

    @Test func oneAccountIsHeadedByTheAgentAndTheAccountNeverAsThisSession() {
        let q = Self.pane("claude")
        #expect(Self.caseOf(q.block) == "account")
        #expect(q.block?.heading == P.Heading(kind: "claude", title: "Claude Code", account: "user@example.com", plan: "Max 5x"),
                "read on the pane's own machine: no machine named")
        #expect(Self.windows(q.block)?.rows.map(\.percentText) == ["12%", "41%"])
        #expect(Self.windows(q.block)?.updated == nil)
        #expect(q.session == nil, "not this session's reading")
    }

    @Test func severalAccountsAreNotConfirmedAndNoneIsTheCurrentOne() {
        let q = Self.pane("agy")
        guard case .unconfirmed(let h, let n, let text)? = q.block else { Issue.record("\(String(describing: q.block))"); return }
        #expect(n == 2 && text == "Not confirmed which of 2 accounts this session uses")
        #expect(h == P.Heading(kind: "agy", title: "Antigravity CLI"), "no account in the heading")
        #expect(Self.windows(q.block) == nil, "no windows")
        let agy = q.agents.first { $0.id == "agy" }
        #expect(agy?.accounts.map(\.label) == ["first@example.com", "second@example.com"], "the accounts are in the list")
        #expect(agy?.accounts.map { $0.windows.rows.map(\.percentText) } == [["70%"], ["0%"]])
    }

    @Test func aReadKindWhoseReadingIsNotOkShowsItsState() {
        let q = Self.pane("codex", on: "m1")
        guard case .status(let h, let text)? = q.block else { Issue.record("\(String(describing: q.block))"); return }
        #expect(text == "studio is offline", "the existing status text")
        #expect(h == P.Heading(kind: "codex", title: "Codex", machine: "studio"))
        var waiting = AccountUsageTests.info()
        waiting.agents[0].reading = nil
        guard case .status(_, let w)? = Self.pane("claude", info: waiting).block else { Issue.record("no status"); return }
        #expect(w == "Waiting for the first reading", "assigned with no reading yet")
    }

    @Test func aKindReadNowhereShowsNothing() {
        #expect(Self.pane("grok").block == nil, "off")
        #expect(Self.pane("pi").block == nil, "no source can read it")
        #expect(Self.pane("grok").agents.map(\.id) == ["claude", "agy", "codex"], "the list stays")
    }

    // MARK: The pane, the list, the device's setting

    @Test func aPaneWithoutAnAgentHasNoBlock() {
        #expect(Self.pane(nil, session: Self.session()).block == nil)
        #expect(Self.pane("", session: Self.session()).block == nil)
        #expect(Self.pane(nil).agents.map(\.id) == ["claude", "agy", "codex"], "the settings' order")
    }

    @Test func theListPutsThePanesKindFirstThenTheSettingsOrder() {
        let q = Self.pane("Codex", on: "m1")
        #expect(q.agents.map(\.id) == ["codex", "claude", "agy"], "the pane's kind matched whatever its case")
        #expect(q.agents.map(\.heading.title) == ["Codex", "Claude Code", "Antigravity CLI"])
        #expect(q.agents.map(\.heading.machine) == ["studio", "build-box", "build-box"], "every agent names its machine")
        #expect(q.agents[0].status == "studio is offline" && q.agents[0].accounts.isEmpty, "a reading not ok: its state only")
        let claude = q.agents[1]
        #expect(claude.status == nil && claude.accounts.map(\.label) == ["user@example.com"] && claude.accounts.map(\.plan) == ["Max 5x"])
        #expect(claude.accounts[0].windows.rows.map(\.name) == ["5-hour", "Weekly"])
        #expect(!q.agents.contains { $0.id == "grok" }, "a kind read nowhere is not listed")
    }

    @Test func aReadingMachineOtherThanThePanesIsNamed() {
        #expect(Self.pane("claude", on: "m1").block?.heading.machine == "build-box")
        #expect(Self.pane("claude", on: nil).block?.heading.machine == "build-box", "the pane's machine not known")
        #expect(Self.pane("claude", on: "m2").block?.heading.machine == nil, "the pane's own machine")
        var unlabeled = AccountUsageTests.info()
        unlabeled.agents[0].assignment?.machineId = "m9"
        #expect(Self.pane("claude", info: unlabeled).block?.heading.machine == "Unknown machine", "a machine never named: never its id")
    }

    @Test func theSessionReadingWinsAndTheAccountReadingStaysInTheList() {
        let q = Self.pane("claude", session: [RateLimitWindowInfo(window: "five_hour", usedPercent: 30, resetsAt: Self.at(600),
                                                                  observedAt: Self.at(-5))])
        #expect(Self.caseOf(q.block) == "session")
        #expect(Self.windows(q.block)?.rows.map(\.percentText) == ["30%"])
        #expect(q.agents.first?.id == "claude")
        #expect(q.agents.first?.accounts.first?.windows.rows.map(\.percentText) == ["12%", "41%"], "the account's own reading")
    }

    @Test func aHiddenKindHidesItsBlockAndItsListEntry() {
        let q = Self.pane("claude", hidden: ["claude"])
        #expect(q.block == nil)
        #expect(q.agents.map(\.id) == ["agy", "codex"])
        #expect(Self.pane("claude", session: Self.session(), hidden: ["claude"]).block == nil, "its session's reading too")
        #expect(Self.pane("codex", on: "m1", hidden: ["Codex"]).agents.map(\.id) == ["claude", "agy"], "whatever its case")
    }

    // MARK: The popover's entry under the block

    /// A block of the kind's one account shows its reading whole: the entry is Other Agents, without that kind;
    /// the list the Info tab draws keeps it.
    @Test func anAccountBlockLeavesItsKindOutOfOtherAgents() {
        let q = Self.pane("claude")
        #expect(Self.caseOf(q.block) == "account")
        #expect(q.entry == .otherAgents && q.entry.title == "Other Agents")
        #expect(q.entryAgents.map(\.id) == ["agy", "codex"], "the others, in the settings' order")
        #expect(q.agents.map(\.id) == ["claude", "agy", "codex"], "the whole list stays")
    }

    /// A block of the kind's state (offline here): the same, whatever the kind's case.
    @Test func aStatusBlockLeavesItsKindOutOfOtherAgents() {
        let q = Self.pane("Codex", on: "m1")
        #expect(Self.caseOf(q.block) == "status")
        #expect(q.entry == .otherAgents)
        #expect(q.entryAgents.map(\.id) == ["claude", "agy"])
    }

    /// This session's own reading, a reading not confirmed, or no block: All Agents, the whole list, the pane's
    /// kind first.
    @Test func otherBlocksKeepAllAgents() {
        let session = Self.pane("claude", session: Self.session())
        #expect(Self.caseOf(session.block) == "session")
        #expect(session.entry == .allAgents && session.entry.title == "All Agents")
        #expect(session.entryAgents.map(\.id) == ["claude", "agy", "codex"], "the account's own reading in the list")
        let unconfirmed = Self.pane("agy")
        #expect(unconfirmed.entry == .allAgents && unconfirmed.entryAgents.map(\.id) == ["agy", "claude", "codex"])
        let none = Self.pane("grok")
        #expect(none.block == nil && none.entry == .allAgents && none.entryAgents.map(\.id) == ["claude", "agy", "codex"])
        let hidden = Self.pane("claude", hidden: ["claude"])
        #expect(hidden.entry == .allAgents && hidden.entryAgents.map(\.id) == ["agy", "codex"])
    }

    /// Other Agents with no other agent read: no entry (the block alone).
    @Test func noOtherAgentNoEntry() {
        let q = Self.pane("claude", hidden: ["agy", "codex"])
        #expect(Self.caseOf(q.block) == "account")
        #expect(q.entryAgents.isEmpty, "no entry")
        #expect(q.agents.map(\.id) == ["claude"])
        #expect(q.hasContent, "the block offers the ring")
    }

    @Test func theRingIsOfferedWhenThereIsABlockOrAnAgentToShow() {
        #expect(!Self.pane("codex", info: .empty).hasContent, "nothing read, no session reading")
        #expect(Self.pane("codex", session: Self.session(), info: .empty).hasContent, "the session's own reading")
        #expect(Self.pane(nil).hasContent, "no agent in the pane, but agents read")
        #expect(!Self.pane("claude", hidden: ["claude", "agy", "codex"]).hasContent, "everything read is hidden")
    }

    @Test func everyKindIsShownByDefaultAndTheSwitchIsKept() {
        let storage = MemoryStorage()
        let p = AppPreferences(storage: storage)
        #expect(p.hiddenUsageAgents.isEmpty && p.showsUsage("claude") && p.showsUsage("a-new-kind"))
        p.setUsageShown("Codex", false)
        p.setUsageShown("agy", false)
        p.setUsageShown("agy", true)
        #expect(!p.showsUsage("codex") && p.showsUsage("agy"))
        let again = AppPreferences(storage: storage)
        #expect(again.hiddenUsageAgents == ["codex"], "kept on this device")
        again.setUsageShown("codex", true)
        #expect(AppPreferences(storage: storage).hiddenUsageAgents.isEmpty)

        let earlier = MemoryStorage()
        earlier.set(Data(#"{"showHooks":true}"#.utf8), forKey: PreferenceKey.appearance)
        let e = AppPreferences(storage: earlier)
        #expect(e.showHooks && e.hiddenUsageAgents.isEmpty, "saved without the setting: every kind shown, the rest kept")
    }
}
