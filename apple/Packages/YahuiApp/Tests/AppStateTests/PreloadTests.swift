import Foundation
import Testing
@testable import AppState

// Preloading neighbouring panes' conversations (03.03 §8.2): which, in what
// order, one at a time after what is shown loaded, and the hand-over to the
// ordinary watch of a pane being opened.

/// A conversation watch that records what was read from it.
final class PreloadFake: ConversationHandle, @unchecked Sendable {
    let name: String
    var head: ConversationHeaderValue?
    /// Id → revision of the items held; `heads`: those held as heads.
    var stamps: [String: String] = [:]
    var heads: Set<String> = []
    /// The `since` of each `itemChanges` call.
    var sinces: [UInt64?] = []
    var sent: [String] = []
    var closed = false
    private let stream: AsyncStream<ConversationSignal>
    private let continuation: AsyncStream<ConversationSignal>.Continuation
    private var iterator: AsyncStream<ConversationSignal>.AsyncIterator?

    init(_ name: String, title: String? = nil) {
        self.name = name
        let (s, c) = AsyncStream<ConversationSignal>.makeStream()
        stream = s
        continuation = c
        head = ConversationHeaderValue(conversationId: name, agentKind: "claude", generation: "g1", revision: "1")
        head?.title = title ?? name
    }

    func emit(_ s: ConversationSignal) { continuation.yield(s) }
    func next() async -> ConversationSignal? {
        if iterator == nil { iterator = stream.makeAsyncIterator() }
        return await iterator?.next()
    }
    func header() -> ConversationHeaderValue? { head }
    func itemStamps() -> [String: ItemStampValue] {
        Dictionary(uniqueKeysWithValues: stamps.map { ($0.key, ItemStampValue(revision: $0.value, head: heads.contains($0.key))) })
    }
    func itemChanges(since: UInt64?) -> ItemChangesValue {
        sinces.append(since)
        return ItemChangesValue(token: 7, full: since == nil, stamps: itemStamps())
    }
    func items(ids: [String]) -> [String] { ids.map { "{\"id\":\"\($0)\",\"from\":\"\(name)\"}" } }
    func loadEarlier(limit: UInt32?) async throws -> Int { 0 }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        ContentChunkValue(data: Data(name.utf8), nextOffset: 0, eof: true, size: 0)
    }
    func outbox() -> [OutboxEntryValue] { [] }
    func sendPrompt(_ text: String) async throws -> SentValue { sent.append(text); return SentValue(commandId: "c1", receipt: "delivered") }
    func stop() async throws -> SentValue { SentValue(commandId: "c2", receipt: "delivered") }
    func steer() async throws -> SentValue { SentValue(commandId: "c3", receipt: "delivered") }
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        SentValue(commandId: "c4", receipt: "delivered")
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {}
    func dismiss(commandId: String) {}
    func close() { closed = true; continuation.finish() }
}

@MainActor
private func turns(_ n: Int = 20) async { for _ in 0..<n { await Task.yield() } }

@Suite("Preload policy")
struct PreloadPolicyTests {
    typealias Pane = PreloadScene.Pane
    typealias Tab = PreloadScene.Tab

    /// t1 [p1 a, p2 b], t2 [p3 c (current), p4 d, p5 a terminal], t3 [p6 e, p7 f (current)]; t2 displayed.
    static let scene = PreloadScene(machineId: "m", reachable: true, tabs: [
        Tab(id: "t1", panes: [Pane(id: "p1", conversationId: "a"), Pane(id: "p2", conversationId: "b")], current: nil),
        Tab(id: "t2", panes: [Pane(id: "p3", conversationId: "c"), Pane(id: "p4", conversationId: "d"), Pane(id: "p5", conversationId: nil)],
            current: "p3"),
        Tab(id: "t3", panes: [Pane(id: "p6", conversationId: "e"), Pane(id: "p7", conversationId: "f")], current: "p7")
    ], displayedTab: "t2")

    func ids(_ ts: [PreloadTarget]) -> [String] { ts.map(\.conversationId) }

    @Test func unmeteredTakesTheTabsOtherPanesThenEachOtherTabsCurrentPane() {
        let plan = PreloadPolicy.plan(scene: Self.scene, network: .unmetered, watched: [], ended: [])
        #expect(ids(plan) == ["d", "f", "a"], "the next tab before the previous; a tab without a current pane: its first")
        #expect(plan.allSatisfy { $0.machineId == "m" })
    }

    @Test func cellularWithTheSettingOnTakesOnlyTheCurrentTabsPanes() {
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .cellular, reducedOnCellular: true, watched: [], ended: [])) == ["d"])
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .cellular, watched: [], ended: [])) == ["d"], "on by default")
    }

    @Test func cellularWithTheSettingOffTakesWhatWiFiTakes() {
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .cellular, reducedOnCellular: false, watched: [], ended: [])) == ["d", "f", "a"])
    }

    @Test func lowDataModeIsReducedWhateverTheSetting() {
        for setting in [true, false] {
            #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .constrained, reducedOnCellular: setting, watched: [], ended: [])) == ["d"])
        }
    }

    @Test func aPreloadIsAsDeepAsAnOrdinaryOpen() {
        // The bridge reads max(limit, the ordinary watch's first limit): never less deep than an ordinary open.
        #expect(PreloadPolicy.limit == ConversationPaging.first(visibleHeight: 0))
        #expect(PreloadPolicy.limit >= 60)
    }

    @Test func nothingOfflineUnreachableOrWithoutAWorkspace() {
        #expect(PreloadPolicy.plan(scene: Self.scene, network: .offline, watched: [], ended: []).isEmpty)
        var down = Self.scene
        down.reachable = false
        #expect(PreloadPolicy.plan(scene: down, network: .unmetered, watched: [], ended: []).isEmpty)
        #expect(PreloadPolicy.plan(scene: nil, network: .unmetered, watched: [], ended: []).isEmpty)
    }

    @Test func watchedEndedAndTheShownConversationAreLeftOut() {
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .unmetered, watched: ["m/d"], ended: ["m/f"])) == ["a"])
        // The other tab's current pane shows the conversation the displayed pane shows.
        var same = Self.scene
        same.tabs[2].panes[1].conversationId = "c"
        #expect(ids(PreloadPolicy.plan(scene: same, network: .unmetered, watched: [], ended: [])) == ["d", "a"])
    }

    func t(_ c: String, _ m: String = "m") -> PreloadTarget { PreloadTarget(machineId: m, conversationId: c) }

    @Test func theHoveredPaneComesFirst() {
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .unmetered, hovered: t("x"), watched: [], ended: [])) == ["x", "d", "f", "a"])
        // Hovering a tab whose current pane is planned anyway moves it to the front.
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .unmetered, hovered: t("a"), watched: [], ended: [])) == ["a", "d", "f"])
        // The pane shown now, or one watched already, is not preloaded.
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .unmetered, hovered: t("c"), watched: [], ended: [])) == ["d", "f", "a"])
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .unmetered, hovered: t("x"), watched: ["m/x"], ended: [])) == ["d", "f", "a"])
        // Another machine's pane (a sidebar row) counts while this machine is unreachable.
        var down = Self.scene
        down.reachable = false
        #expect(PreloadPolicy.plan(scene: down, network: .unmetered, hovered: t("y", "m2"), watched: [], ended: []) == [t("y", "m2")])
        #expect(PreloadPolicy.plan(scene: Self.scene, network: .offline, hovered: t("x"), watched: [], ended: []).isEmpty)
    }

    @Test func thePaneJustLeftComesNextAndOlderVisitsLast() {
        let recent = [t("r1"), t("r2", "m2"), t("r3"), t("r4")]
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .unmetered, hovered: t("x"), recent: recent, watched: [], ended: []))
                == ["x", "r1", "d", "f", "a", "r2", "r3"], "at most three recent panes")
        // A recent pane planned anyway keeps its most likely place, once.
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .unmetered, recent: [t("f"), t("d")], watched: [], ended: [])) == ["f", "d", "a"])
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .unmetered, recent: [t("r1")], watched: ["m/r1"], ended: [])) == ["d", "f", "a"])
    }

    @Test func fewerPreloadsKeepTheHoveredPaneAndTheCurrentTab() {
        let recent = [t("r1"), t("r2")]
        for network in [PreloadNetwork.cellular, .constrained] {
            #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: network, hovered: t("x"), recent: recent, watched: [], ended: [])) == ["x", "d"])
        }
        #expect(ids(PreloadPolicy.plan(scene: Self.scene, network: .cellular, reducedOnCellular: false, hovered: t("x"), recent: recent,
                                       watched: [], ended: [])) == ["x", "r1", "d", "f", "a", "r2"])
    }

    @Test func nearestGoesOutwardsTheLaterFirst() {
        #expect(PreloadPolicy.nearest(around: 2, count: 5) == [2, 3, 1, 4, 0])
        #expect(PreloadPolicy.nearest(around: 0, count: 3) == [0, 1, 2])
        #expect(PreloadPolicy.nearest(around: 0, count: 0).isEmpty)
    }

    @Test func onlyAfterWhatIsShownLoadedAndOneAtATime() {
        let plan = [PreloadTarget(machineId: "m", conversationId: "d"), PreloadTarget(machineId: "m", conversationId: "f")]
        #expect(PreloadPolicy.next(plan: plan, open: [], inFlight: false, visibleLoaded: false) == nil)
        #expect(PreloadPolicy.next(plan: plan, open: [], inFlight: true, visibleLoaded: true) == nil)
        #expect(PreloadPolicy.next(plan: plan, open: ["m/d"], inFlight: false, visibleLoaded: true)?.conversationId == "f")
        #expect(PreloadPolicy.next(plan: plan, open: ["m/d", "m/f"], inFlight: false, visibleLoaded: true) == nil)
    }

    @Test func visibleIsLoadedWhenEachReadItsStateOrEnded() {
        #expect(PreloadPolicy.visibleLoaded(visible: [], loaded: [], closed: []))
        #expect(!PreloadPolicy.visibleLoaded(visible: ["m/c", "m/x"], loaded: ["m/c"], closed: []))
        #expect(PreloadPolicy.visibleLoaded(visible: ["m/c", "m/x"], loaded: ["m/c"], closed: ["m/x"]))
    }

    @Test func networkKinds() {
        #expect(PreloadNetwork.of(satisfied: true, expensive: false, constrained: false) == .unmetered)
        #expect(PreloadNetwork.of(satisfied: true, expensive: true, constrained: false) == .cellular)
        #expect(PreloadNetwork.of(satisfied: true, expensive: false, constrained: true) == .constrained, "Low Data Mode")
        #expect(PreloadNetwork.of(satisfied: true, expensive: true, constrained: true) == .constrained)
        #expect(PreloadNetwork.of(satisfied: false, expensive: false, constrained: false) == .offline)
    }
}

@Suite("Preload store") @MainActor
struct PreloadStoreTests {
    let d = PreloadTarget(machineId: "m", conversationId: "d")
    let f = PreloadTarget(machineId: "m", conversationId: "f")

    func store(_ opened: @escaping (PreloadTarget) -> PreloadFake) -> PreloadStore {
        let s = PreloadStore()
        s.open = { opened($0) }
        return s
    }

    @Test func oneRequestAtATimeTheNextAfterTheSnapshot() async {
        var fakes: [String: PreloadFake] = [:]
        let s = store { t in let x = PreloadFake(t.conversationId); fakes[t.conversationId] = x; return x }
        s.apply(plan: [d, f], visibleLoaded: false)
        #expect(fakes.isEmpty, "nothing before what is shown has loaded")
        s.apply(plan: [d, f], visibleLoaded: true)
        s.apply(plan: [d, f], visibleLoaded: true)
        #expect(Array(fakes.keys) == ["d"])
        #expect(s.inFlight == "m/d")
        fakes["d"]?.emit(.snapshot)
        await settle { s.inFlight == nil }
        s.apply(plan: [d, f], visibleLoaded: true)
        #expect(Set(fakes.keys) == ["d", "f"])
    }

    @Test func aPreloadNoLongerPlannedCloses() async {
        var fakes: [String: PreloadFake] = [:]
        let s = store { t in let x = PreloadFake(t.conversationId); fakes[t.conversationId] = x; return x }
        s.apply(plan: [d], visibleLoaded: true)
        s.apply(plan: [f], keep: ["m/d"], visibleLoaded: true)
        #expect(fakes["d"]?.closed == false, "kept: the displayed tab's pane may be about to take it")
        s.apply(plan: [], visibleLoaded: true)
        #expect(fakes["d"]?.closed == true)
        #expect(s.feeds.isEmpty && s.inFlight == nil)
    }

    @Test func anEvictedPreloadIsNotPreloadedAgainUntilFocused() async {
        var opens = 0
        let fake = PreloadFake("d")
        let s = store { _ in opens += 1; return fake }
        s.apply(plan: [d], visibleLoaded: true)
        fake.emit(.snapshot)
        fake.emit(.closed("evicted"))
        await settle { s.ended.contains("m/d") }
        #expect(s.feeds.isEmpty)
        s.apply(plan: [d], visibleLoaded: true)
        #expect(opens == 1)
        s.focused("m/d")
        s.apply(plan: [d], visibleLoaded: true)
        #expect(opens == 2)
    }

    @Test func aRefusedOpenEndsItsPreload() {
        let s = PreloadStore()
        s.open = { _ in throw ChatSendError(code: "not_supported", message: "") }
        s.apply(plan: [d], visibleLoaded: true)
        #expect(s.ended == ["m/d"])
        #expect(s.feeds.isEmpty && s.inFlight == nil)
    }

    @Test func anOpenedPaneTakesItsPreloadAndItsRefreshCountsOnceItsOwnWatchLoaded() async {
        let pre = PreloadFake("d")
        let s = store { _ in pre }
        s.apply(plan: [d], visibleLoaded: true)
        let ordinary = PreloadFake("ordinary")
        let h = s.handOver(machineId: "m", conversationId: "d", ordinary: ordinary)
        #expect(h != nil)
        #expect(s.feeds.isEmpty && s.inFlight == nil)
        #expect(s.handOver(machineId: "m", conversationId: "f", ordinary: ordinary) == nil, "no preload: the ordinary watch alone")
        s.refreshed(machineId: "m", conversationId: "d")
        #expect(!s.loaded.contains("m/d"), "the preloaded state drawn: its own watch has not loaded")
        ordinary.emit(.snapshot)
        await settle { (h as? HandoverHandle)?.handedOver == true }
        s.refreshed(machineId: "m", conversationId: "d")
        #expect(s.loaded.contains("m/d"))
        s.unreachable("m")
        #expect(s.loaded.isEmpty, "unreachable: loaded again only by the next snapshot")
        _ = h
    }
}

@Suite("Preload hand-over") @MainActor
struct HandoverTests {
    @Test func drawsThePreloadUntilTheOrdinaryWatchHasItsSnapshot() async {
        let pre = PreloadFake("pre", title: "preloaded")
        pre.stamps = ["i1": "3"]
        let ordinary = PreloadFake("ordinary", title: "watched")
        ordinary.stamps = ["i1": "3", "i2": "4"]
        let h = HandoverHandle(preload: pre, ordinary: ordinary)
        #expect(h.header()?.title == "preloaded")
        #expect(h.items(ids: ["i1"]) == [#"{"id":"i1","from":"pre"}"#])
        _ = h.itemChanges(since: nil)
        _ = h.itemChanges(since: 7)
        #expect(pre.sinces == [nil, 7])
        // The preload ending (evicted to make room for this very watch) is not the pane's end.
        h.fromPreload(.closed("evicted"))
        h.fromPreload(.patched)
        ordinary.emit(.outbox)
        ordinary.emit(.snapshot)
        var got: [ConversationSignal] = []
        for _ in 0..<3 { if let s = await h.next() { got.append(s) } }
        #expect(got == [.patched, .outbox, .snapshot])
        #expect(h.handedOver)
        #expect(pre.closed, "closed once the ordinary watch holds its own")
        #expect(h.header()?.title == "watched")
        // The first read after asks for every item: the preload's token means nothing here.
        _ = h.itemChanges(since: 7)
        _ = h.itemChanges(since: 7)
        #expect(ordinary.sinces == [nil, 7])
        h.fromPreload(.patched)
        ordinary.emit(.patched)
        #expect(await h.next() == .patched)
        _ = try? await h.sendPrompt("hi")
        #expect(ordinary.sent == ["hi"] && pre.sent.isEmpty)
        h.close()
        #expect(ordinary.closed)
    }

    @Test func aSessionOpenedOnAPreloadDrawsItAtOnce() async {
        let pre = PreloadFake("pre", title: "preloaded")
        pre.stamps = ["i1": "3"]
        let ordinary = PreloadFake("ordinary", title: "watched")
        ordinary.stamps = ["i1": "3"]
        let s = ChatSession(machineId: "m", conversationId: "d", handle: HandoverHandle(preload: pre, ordinary: ordinary))
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        #expect(s.header?.title == "preloaded")
        let first = pushes.compactMap { if case let .apply(_, u, _) = $0 { return u } else { return nil } }
        #expect(first == [[#"{"id":"i1","from":"pre"}"#]])
        pushes = []
        ordinary.emit(.snapshot)
        await settle { s.header?.title == "watched" }
        let after = pushes.compactMap { if case let .apply(_, u, r) = $0 { return u.count + r.count } else { return nil } }
        #expect(after.allSatisfy { $0 == 0 }, "the same revision: nothing pushed again")
        #expect(pre.closed)
        s.close()
    }

    /// The ordinary watch's snapshot carries whole an item the preload held as its head, at the same revision:
    /// the view gets the whole item at the hand-over, and only that item.
    @Test func aWholeItemInPlaceOfThePreloadsHeadIsPushedAtTheHandOver() async {
        let pre = PreloadFake("pre", title: "preloaded")
        pre.stamps = ["i1": "3", "i2": "3"]
        pre.heads = ["i1"]
        let ordinary = PreloadFake("ordinary", title: "watched")
        ordinary.stamps = ["i1": "3", "i2": "3"]
        let s = ChatSession(machineId: "m", conversationId: "d", handle: HandoverHandle(preload: pre, ordinary: ordinary))
        var pushes: [ChatPush] = []
        s.sink = { pushes.append($0) }
        pushes = []
        ordinary.emit(.snapshot)
        await settle { s.header?.title == "watched" }
        let after = pushes.compactMap { if case let .apply(_, u, _) = $0 { return u } else { return nil } }.flatMap { $0 }
        #expect(after == [#"{"id":"i1","from":"ordinary"}"#])
        s.close()
    }
}

@Suite("Preload setting") @MainActor
struct PreloadSettingTests {
    @Test func reducedPreloadOnCellularIsOnByDefaultAndPersists() {
        let storage = MemoryStorage()
        let p = AppPreferences(storage: storage)
        #expect(p.reducedPreloadOnCellular)
        var told = 0
        p.onReducedPreload = { told += 1 }
        p.reducedPreloadOnCellular = false
        #expect(told == 1)
        #expect(!AppPreferences(storage: storage).reducedPreloadOnCellular)
        // Saved by a build before the setting: on.
        storage.set(Data(#"{"showAgentStatus":false}"#.utf8), forKey: PreferenceKey.appearance)
        #expect(AppPreferences(storage: storage).reducedPreloadOnCellular)
        #expect(L10n.t("settings.reducedPreloadOnCellular") == "Fewer preloads on cellular")
    }
}

@Suite("Preload in the window") @MainActor
struct PreloadWindowTests {
    /// w1: t1 [p1 conv-1, p2 conv-2], t2 [p3 conv-3]; t2 displayed.
    func model() async -> (FakeClient, AppModel) {
        let c = managedClient { cat in
            cat.terminals[0].chatBinding = .bound(conversationId: "conv-1", token: "t", agentKind: "claude", agentName: nil)
            cat.terminals[1].chatBinding = .bound(conversationId: "conv-2", token: "t", agentKind: "claude", agentName: nil)
            cat.terminals[2].chatBinding = .bound(conversationId: "conv-3", token: "t", agentKind: "claude", agentName: nil)
        }
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.window.selectTab("t2", in: "w1")
        return (c, m)
    }

    @Test func theOtherTabsCurrentPaneAfterTheShownPaneLoaded() async {
        let (c, m) = await model()
        var opened: [String: PreloadFake] = [:]
        m.preloads.open = { t in let x = PreloadFake(t.conversationId); opened[t.conversationId] = x; return x }
        m.planPreloads()
        await turns()
        #expect(opened.isEmpty, "the shown pane has not loaded")
        let shown = PreloadFake("conv-3")
        c.conversation = shown
        let s = m.chatSession("m1", "p3")
        shown.emit(.snapshot)
        await settle { opened["conv-1"] != nil }
        #expect(Array(opened.keys) == ["conv-1"], "t1's current pane (its first); p2 is not current")
        // Cellular with "Fewer preloads on cellular" (the default): only the current tab's panes; the other tab's preload closes.
        #expect(m.preferences.reducedPreloadOnCellular)
        m.preloads.network = .cellular
        await settle { opened["conv-1"]?.closed == true }
        #expect(m.preloads.feeds.isEmpty)
        // The setting off: cellular preloads what Wi-Fi does; opening t1 hands it over.
        m.preferences.reducedPreloadOnCellular = false
        await settle { opened["conv-1"]?.closed == false && m.preloads.feeds["m1/conv-1"] != nil }
        let pre = opened["conv-1"]!
        pre.head?.title = "preloaded"
        pre.emit(.snapshot)
        let ordinary = PreloadFake("conv-1-watch", title: "watched")
        c.conversation = ordinary
        m.window.selectTab("t1", in: "w1")
        let opening = m.chatSession("m1", "p1")
        opening?.refresh()
        #expect(opening?.header?.title == "preloaded", "drawn at once from the preload")
        #expect(m.preloads.feeds["m1/conv-1"] == nil)
        ordinary.emit(.snapshot)
        await settle { opening?.header?.title == "watched" }
        #expect(pre.closed)
        #expect(opening?.header?.title == "watched")
        _ = s
    }

    @Test func aHoveredSidebarRowIsPreloadedNext() async {
        let (c, m) = await model()
        var opened: [String: PreloadFake] = [:]
        m.preloads.open = { t in let x = PreloadFake(t.conversationId); opened[t.conversationId] = x; return x }
        let shown = PreloadFake("conv-3")
        c.conversation = shown
        _ = m.chatSession("m1", "p3")
        shown.emit(.snapshot)
        await settle { opened["conv-1"] != nil }
        // The pointer rests on the agent row of p2 (t1, not its current pane): it is next, one request at a time.
        m.hoverPreload(row: SidebarRow(id: "n-a2", kind: .agent, title: "claude", machineId: "m1", runtimeId: "r1", terminalId: "x2"))
        #expect(m.preloads.hovered == PreloadHover(machineId: "m1", paneId: "p2"))
        await turns()
        #expect(opened["conv-2"] == nil, "conv-1 waits for its snapshot")
        opened["conv-1"]?.emit(.snapshot)
        await settle { opened["conv-2"] != nil }
        #expect(m.preloads.feeds["m1/conv-1"] != nil, "conv-1 stays planned")
    }

    /// A pane switched between its chat and its terminal is planned again: while it shows its
    /// terminal its conversation's preload closes, once it shows its chat again it is preloaded.
    @Test func aPaneSwitchedBetweenChatAndTerminalIsPlannedAgain() async {
        let (c, m) = await model()
        var opened: [String: PreloadFake] = [:]
        m.preloads.open = { t in let x = PreloadFake(t.conversationId); opened[t.conversationId] = x; return x }
        let shown = PreloadFake("conv-3")
        c.conversation = shown
        let s = m.chatSession("m1", "p3")
        shown.emit(.snapshot)
        await settle { opened["conv-1"] != nil }
        let first = opened.removeValue(forKey: "conv-1")
        m.chats.setMode(.terminal, machineId: "m1", paneId: "p1")
        await settle { first?.closed == true }
        #expect(first?.closed == true, "t1's current pane shows its terminal")
        #expect(m.preloads.feeds["m1/conv-1"] == nil)
        m.chats.setMode(.chat, machineId: "m1", paneId: "p1")
        await settle { opened["conv-1"] != nil }
        #expect(opened["conv-1"] != nil && m.preloads.feeds["m1/conv-1"] != nil, "its chat again")
        _ = s
    }
}
