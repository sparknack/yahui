import Foundation

// Preloading neighbouring panes' conversations (03.03 §8.2): the panes the
// user is likely to open next are watched ahead of need in the surface view,
// as deep as a pane opened ordinarily (users scroll up a lot), one request at
// a time, only after what is shown has loaded. What opens on a click (a fold's
// members, a row's whole item) is never preloaded. Opening one draws the
// preloaded state at once and hands over to an ordinary watch once that has
// its snapshot.
//
// The policy (which conversations, in which order, whether to start one now)
// is pure; `PreloadStore` only opens and closes watches; `AppModel.planPreloads`
// reads the window into the policy's inputs.

/// The network as preloading sees it.
public enum PreloadNetwork: Equatable, Sendable {
    /// Wi-Fi, Ethernet.
    case unmetered
    /// Cellular or a personal hotspot (an expensive interface).
    case cellular
    /// Low Data Mode.
    case constrained
    case offline

    /// From the system's path: its status, `isExpensive`, `isConstrained`.
    public static func of(satisfied: Bool, expensive: Bool, constrained: Bool) -> PreloadNetwork {
        guard satisfied else { return .offline }
        return constrained ? .constrained : expensive ? .cellular : .unmetered
    }
}

/// A pane the pointer rests on (a tab's current pane, a sidebar row's pane).
public struct PreloadHover: Equatable, Sendable {
    public var machineId: String
    public var paneId: String
    public init(machineId: String, paneId: String) { self.machineId = machineId; self.paneId = paneId }
}

/// A conversation on a machine: one to preload, one on screen (`OnScreen`).
public struct PreloadTarget: Equatable, Hashable, Sendable {
    public var machineId: String
    public var conversationId: String
    public var key: String { Self.key(machineId, conversationId) }
    /// The conversation's key, as `ChatStore` keys its sessions.
    public static func key(_ machineId: String, _ conversationId: String) -> String { "\(machineId)/\(conversationId)" }

    public init(machineId: String, conversationId: String) {
        self.machineId = machineId; self.conversationId = conversationId
    }
}

/// The selected workspace as the window shows it (each tab: `AppModel.sceneTab`; what is on screen
/// reads only the displayed tab).
public struct PreloadScene: Equatable, Sendable {
    public struct Pane: Equatable, Sendable {
        public var id: String
        /// The conversation its chat shows; nil: not an agent pane shown in chat.
        public var conversationId: String?
        public init(id: String, conversationId: String?) { self.id = id; self.conversationId = conversationId }
    }

    public struct Tab: Equatable, Sendable {
        public var id: String
        /// In the tab's order.
        public var panes: [Pane]
        /// The tab's current (focused) pane.
        public var current: String?
        public init(id: String, panes: [Pane], current: String?) { self.id = id; self.panes = panes; self.current = current }
    }

    public var machineId: String
    /// The machine is reachable and its catalog current.
    public var reachable: Bool
    /// In the tab strip's order.
    public var tabs: [Tab]
    public var displayedTab: String?

    public init(machineId: String, reachable: Bool, tabs: [Tab], displayedTab: String?) {
        self.machineId = machineId; self.reachable = reachable; self.tabs = tabs; self.displayedTab = displayedTab
    }
}

public enum PreloadPolicy {
    /// The fewest view entries a preload reads. The bridge reads as deep as
    /// an ordinary open (`ConversationPaging.first`: five screens of the
    /// view's height), so a preloaded pane scrolls up as far before it reads
    /// more; fewer preloads read as deep (only fewer panes).
    public static let limit: UInt32 = ConversationPaging.floor

    /// How many of the panes visited last (the pane just left first) are preloaded.
    public static let recentCount = 3

    /// The conversations to keep preloaded, most likely to be opened next
    /// first (preloading predicts the next action so nothing stutters):
    /// 1. the pane or tab the pointer hovers (`hovered`: about to be clicked);
    /// 2. the pane just left (`recent[0]`: switching back must draw from cache);
    /// 3. the displayed tab's other panes, nearest its current pane first;
    /// 4. the current pane of each other tab, nearest tab first (the next before the previous);
    /// 5. the other recently visited panes (up to `recentCount` in all), most recent first.
    /// Fewer preloads (Low Data Mode, and cellular while `reducedOnCellular`,
    /// the setting "Fewer preloads on cellular", on by default): only 1 and 3.
    /// `hovered` and `recent` name reachable conversations (any machine);
    /// the scene counts only while its machine is reachable. Never a
    /// conversation watched already (`watched`), one whose preload ended for
    /// good (`ended`), or the displayed tab's current pane; nothing offline.
    public static func plan(scene: PreloadScene?, network: PreloadNetwork, reducedOnCellular: Bool = true,
                            hovered: PreloadTarget? = nil, recent: [PreloadTarget] = [],
                            watched: Set<String>, ended: Set<String>) -> [PreloadTarget] {
        guard network != .offline else { return [] }
        let reduced = network == .constrained || (network == .cellular && reducedOnCellular)
        var out: [PreloadTarget] = []
        var seen = Set<String>()
        let scene = scene?.reachable == true ? scene : nil
        let shownIndex = scene?.tabs.firstIndex { $0.id == scene?.displayedTab }
        if let scene, let i = shownIndex {
            let shown = scene.tabs[i]
            if let c = shown.panes.first(where: { $0.id == shown.current })?.conversationId {
                seen.insert(PreloadTarget.key(scene.machineId, c))
            }
        }
        func add(_ t: PreloadTarget?) {
            guard let t, !watched.contains(t.key), !ended.contains(t.key), seen.insert(t.key).inserted else { return }
            out.append(t)
        }
        func add(_ pane: PreloadScene.Pane?) {
            guard let scene, let c = pane?.conversationId else { return }
            add(PreloadTarget(machineId: scene.machineId, conversationId: c))
        }
        let recent = Array(recent.prefix(recentCount))
        add(hovered)
        if !reduced { add(recent.first) }
        if let scene, let shownIndex {
            let shown = scene.tabs[shownIndex]
            let at = shown.panes.firstIndex { $0.id == shown.current } ?? 0
            for i in nearest(around: at, count: shown.panes.count) where shown.panes[i].id != shown.current { add(shown.panes[i]) }
            if !reduced {
                for i in nearest(around: shownIndex, count: scene.tabs.count) where i != shownIndex {
                    let tab = scene.tabs[i]
                    add(tab.panes.first { $0.id == (tab.current ?? tab.panes.first?.id) })
                }
            }
        }
        if !reduced { for t in recent.dropFirst() { add(t) } }
        return out
    }

    /// Indices `0..<count` by distance from `around`, the later one first at the same distance.
    static func nearest(around: Int, count: Int) -> [Int] {
        guard count > 0 else { return [] }
        var out = [around]
        var d = 1
        while out.count < count {
            if around + d < count { out.append(around + d) }
            if around - d >= 0 { out.append(around - d) }
            d += 1
        }
        return out
    }

    /// Whether what is shown has loaded: every visible conversation read
    /// its state since its machine was last unreachable (after a reconnect:
    /// its new snapshot), or its watch ended. Nothing visible: loaded.
    public static func visibleLoaded(visible: Set<String>, loaded: Set<String>, closed: Set<String>) -> Bool {
        visible.allSatisfy { closed.contains($0) || loaded.contains($0) }
    }

    /// The next preload to start: the first planned one not open, only once
    /// what is shown has loaded and while no other preload waits for its snapshot.
    public static func next(plan: [PreloadTarget], open: Set<String>, inFlight: Bool, visibleLoaded: Bool) -> PreloadTarget? {
        guard visibleLoaded, !inFlight else { return nil }
        return plan.first { !open.contains($0.key) }
    }
}

/// One preload watch: its handle, pumped on the main actor to whoever listens.
@MainActor public final class PreloadFeed {
    public let handle: any ConversationHandle
    var listener: ((ConversationSignal) -> Void)?
    private var pump: Task<Void, Never>?

    init(handle: any ConversationHandle, listener: @escaping (ConversationSignal) -> Void) {
        self.handle = handle
        self.listener = listener
        let h = handle
        pump = Task { @MainActor [weak self] in
            while let s = await h.next() {
                guard let self else { return }
                self.listener?(s)
            }
        }
    }

    func close() {
        listener = nil
        pump?.cancel()
        pump = nil
        handle.close()
    }
}

/// The preload watches of a window: opens what the policy asks for, closes
/// what it no longer does, hands a preload over to the ordinary watch of a
/// pane being opened.
@MainActor public final class PreloadStore {
    /// Opens a preload watch (`agent.watch` with `view: surface`, `preload: true`, `limit`); set from the client.
    public var open: ((PreloadTarget) throws -> any ConversationHandle)?
    /// Runs the planning (`AppModel.planPreloads`); `schedule()` calls it once per main-actor turn.
    public var plan: (() -> Void)?
    public var network: PreloadNetwork = .unmetered {
        didSet { if network != oldValue { schedule() } }
    }
    /// The preloads open now, by conversation key.
    public private(set) var feeds: [String: PreloadFeed] = [:]
    /// The preload waiting for its snapshot (one request at a time).
    public private(set) var inFlight: String?
    /// Preloads that ended for good (`evicted`, `resource_limit`, a refusal): not
    /// preloaded again until the pane is focused.
    public private(set) var ended: Set<String> = []
    /// The pane the pointer rested on last (a tab, a sidebar row). It stays until another is
    /// hovered, so a click shortly after leaving it still finds its preload.
    public var hovered: PreloadHover? {
        didSet { if hovered != oldValue { schedule() } }
    }
    /// The watched conversations that read their state (a snapshot or a
    /// patch) since their machine was last unreachable.
    public private(set) var loaded: Set<String> = []
    /// The handles drawing a preload for an opened pane, until their ordinary watch has its snapshot.
    private var handovers: [String: Weak] = [:]
    private var scheduled = false

    private final class Weak {
        weak var handle: HandoverHandle?
        init(_ h: HandoverHandle) { handle = h }
    }

    public init() {}

    public func schedule() {
        guard !scheduled else { return }
        scheduled = true
        Task { @MainActor [weak self] in
            guard let self else { return }
            self.scheduled = false
            self.plan?()
        }
    }

    /// The machine is unreachable: what its conversations hold is not loaded
    /// any more until each reads its state again (its watch's next snapshot).
    public func unreachable(_ machineId: String) {
        loaded = loaded.filter { !$0.hasPrefix(machineId + "/") }
    }

    /// A watched conversation read its state (a snapshot or a patch). The
    /// preloaded state an opened pane draws first does not count: its own
    /// watch has not loaded yet.
    public func refreshed(machineId: String, conversationId: String) {
        let k = PreloadTarget.key(machineId, conversationId)
        if let w = handovers[k] {
            if w.handle?.handedOver == false { return }
            handovers.removeValue(forKey: k)
        }
        guard loaded.insert(k).inserted else { return }
        schedule()
    }

    /// The focused pane's conversation: a preload that ended for it may be tried again later.
    public func focused(_ key: String) { ended.remove(key) }

    /// Closes what `plan` no longer lists (except `keep`: the displayed
    /// tab's conversations, whose pane may be about to take its preload),
    /// then starts the next preload if it may.
    public func apply(plan targets: [PreloadTarget], keep: Set<String> = [], visibleLoaded: Bool) {
        let wanted = Set(targets.map(\.key)).union(keep)
        for (k, f) in feeds where !wanted.contains(k) {
            f.close()
            feeds.removeValue(forKey: k)
            if inFlight == k { inFlight = nil }
        }
        guard let t = PreloadPolicy.next(plan: targets.filter { !ended.contains($0.key) }, open: Set(feeds.keys),
                                         inFlight: inFlight != nil, visibleLoaded: visibleLoaded),
              let open else { return }
        let k = t.key
        do {
            let h = try open(t)
            feeds[k] = PreloadFeed(handle: h) { [weak self] s in self?.on(k, s) }
            inFlight = k
        } catch {
            ended.insert(k)
            schedule()
        }
    }

    private func on(_ key: String, _ s: ConversationSignal) {
        switch s {
        case .snapshot:
            guard inFlight == key else { return }
            inFlight = nil
            schedule()
        case .closed:
            // Ended for good (`evicted`, `resource_limit`, refused): the library does not watch again.
            feeds.removeValue(forKey: key)?.close()
            ended.insert(key)
            if inFlight == key { inFlight = nil }
            schedule()
        case .patched, .lagged, .outbox, .resync:
            break
        }
    }

    /// The pane showing `key` is opened: its preload (if any) leaves the store,
    /// and the returned handle draws the preloaded state until `ordinary` has
    /// its snapshot, then closes the preload.
    public func handOver(machineId: String, conversationId: String, ordinary: any ConversationHandle) -> (any ConversationHandle)? {
        let k = PreloadTarget.key(machineId, conversationId)
        guard let f = feeds.removeValue(forKey: k) else { return nil }
        if inFlight == k {
            inFlight = nil
            schedule()
        }
        let handle = HandoverHandle(preload: f.handle, ordinary: ordinary, keep: f)
        f.listener = { [weak handle] s in handle?.fromPreload(s) }
        handovers[k] = Weak(handle)
        return handle
    }

    public func closeAll() {
        for f in feeds.values { f.close() }
        feeds = [:]
        inFlight = nil
        ended = []
        loaded = []
        handovers = [:]
    }
}

/// A pane opened on a preloaded conversation: draws the preload's state at
/// once, while the ordinary watch starts; once that watch has its snapshot,
/// every read goes to it (the first one asks for every item) and the preload
/// closes. The reader is never dropped in between: the preload ends only
/// after the ordinary watch holds its own. Everything else (sends, pages,
/// commands) goes to the ordinary watch.
public final class HandoverHandle: ConversationHandle, @unchecked Sendable {
    private let preload: any ConversationHandle
    private let ordinary: any ConversationHandle
    /// The preload's feed, kept alive while its signals come here.
    private let keep: AnyObject?
    private let lock = NSLock()
    private var switched = false
    private var wholeNext = false
    private let stream: AsyncStream<ConversationSignal>
    private let continuation: AsyncStream<ConversationSignal>.Continuation
    private var iterator: AsyncStream<ConversationSignal>.AsyncIterator?
    private var pump: Task<Void, Never>?

    public init(preload: any ConversationHandle, ordinary: any ConversationHandle, keep: AnyObject? = nil) {
        self.preload = preload
        self.ordinary = ordinary
        self.keep = keep
        let (s, c) = AsyncStream<ConversationSignal>.makeStream()
        stream = s
        continuation = c
        let o = ordinary
        pump = Task { [weak self] in
            while let s = await o.next() { self?.fromOrdinary(s) }
            self?.continuation.finish()
        }
    }

    public var handedOver: Bool { lock.withLock { switched } }

    /// The preload's signals until the hand-over. Its end is not the pane's:
    /// the state drawn stays until the ordinary watch has its own.
    func fromPreload(_ s: ConversationSignal) {
        guard !lock.withLock({ switched }) else { return }
        switch s {
        case .snapshot, .patched, .lagged: continuation.yield(s)
        case .closed, .resync, .outbox: break
        }
    }

    func fromOrdinary(_ s: ConversationSignal) {
        let first: Bool = lock.withLock {
            if switched { return false }
            guard s == .snapshot else { return false }
            switched = true
            wholeNext = true
            return true
        }
        if first { preload.close() }
        if first || handedOver {
            continuation.yield(s)
            return
        }
        // Before its snapshot: only the end of the ordinary watch and its outbox matter.
        switch s {
        case .closed, .outbox: continuation.yield(s)
        default: break
        }
    }

    private var reads: any ConversationHandle { handedOver ? ordinary : preload }

    public func next() async -> ConversationSignal? {
        if iterator == nil { iterator = stream.makeAsyncIterator() }
        return await iterator?.next()
    }

    public func header() -> ConversationHeaderValue? { reads.header() }
    public func itemStamps() -> [String: ItemStampValue] { reads.itemStamps() }

    public func itemChanges(since: UInt64?) -> ItemChangesValue {
        let (to, whole) = lock.withLock { () -> (Bool, Bool) in
            let w = wholeNext
            wholeNext = false
            return (switched, w)
        }
        // The preload's token means nothing to the ordinary watch's item log.
        return to ? ordinary.itemChanges(since: whole ? nil : since) : preload.itemChanges(since: since)
    }

    public func items(ids: [String]) -> [String] { reads.items(ids: ids) }

    public func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        try await reads.readContent(id: id, version: version, size: size, offset: offset, maxBytes: maxBytes)
    }

    public func loadEarlier(limit: UInt32?) async throws -> Int { try await ordinary.loadEarlier(limit: limit) }
    /// Into the watch whose state is drawn: the preload's until the hand-over.
    public func loadItems(ids: [String], runs: [String], head: Bool, since: String?) async throws -> Int {
        try await reads.loadItems(ids: ids, runs: runs, head: head, since: since)
    }
    public func outbox() -> [OutboxEntryValue] { ordinary.outbox() }
    public func sendPrompt(_ text: String) async throws -> SentValue { try await ordinary.sendPrompt(text) }
    public func stop() async throws -> SentValue { try await ordinary.stop() }
    public func steer() async throws -> SentValue { try await ordinary.steer() }
    public func editQueued(text: String) async throws -> (SentValue, [TakenBackValue]) { try await ordinary.editQueued(text: text) }
    public func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        try await ordinary.answer(requestId: requestId, optionId: optionId, text: text, answers: answers)
    }
    public func check(commandId: String) async throws { try await ordinary.check(commandId: commandId) }
    public func resolve(commandId: String) async throws { try await ordinary.resolve(commandId: commandId) }
    public func dismiss(commandId: String) { ordinary.dismiss(commandId: commandId) }
    public func retry(commandId: String) async throws -> SentValue { try await ordinary.retry(commandId: commandId) }
    public func commandsJSON() async throws -> String { try await ordinary.commandsJSON() }
    public func rereadJSON(itemId: String) async throws -> String { try await ordinary.rereadJSON(itemId: itemId) }
    public func setSetting(category: String, value: String) async throws -> SentValue {
        try await ordinary.setSetting(category: category, value: value)
    }
    public func verifySession() async throws -> SentValue { try await ordinary.verifySession() }
    public func attachmentPolicy() -> AttachmentPolicy? { ordinary.attachmentPolicy() }
    public func attachFile(path: String) throws -> any AttachmentUpload { try ordinary.attachFile(path: path) }
    public func attachBytes(name: String, data: Data) throws -> any AttachmentUpload { try ordinary.attachBytes(name: name, data: data) }
    public func sendPrompt(_ text: String, attachments: [String]) async throws -> SentValue {
        try await ordinary.sendPrompt(text, attachments: attachments)
    }
    public func sendPrompt(_ text: String, attachments: [String], force: Bool) async throws -> SentValue {
        try await ordinary.sendPrompt(text, attachments: attachments, force: force)
    }
    public func sendAnyway(commandId: String) async throws -> SentValue { try await ordinary.sendAnyway(commandId: commandId) }

    public func close() {
        pump?.cancel()
        preload.close()
        ordinary.close()
        continuation.finish()
    }
}

// MARK: - The window's inputs

extension AppModel {
    /// The selected workspace's tabs and panes as preloading reads them.
    func preloadScene() -> PreloadScene? {
        guard let ref = window.selectedWorkspace else { return nil }
        let m = ref.machineId
        let reachable = (connection.machine(m)?.reachable ?? false) && catalog.catalog(m)?.stale == false
        return PreloadScene(machineId: m, reachable: reachable, tabs: tabs.map { sceneTab(m, $0) }, displayedTab: displayedTab?.id)
    }

    /// A tab as the window shows it: its panes in order, the conversation each draws as chat, its focused pane.
    func sceneTab(_ machineId: String, _ tab: TabInfo) -> PreloadScene.Tab {
        PreloadScene.Tab(id: tab.id, panes: tab.paneIds.map { PreloadScene.Pane(id: $0, conversationId: chatConversation(machineId, $0)) },
                         current: window.focusedPane(in: tab))
    }

    /// Reads the window into the policy and lets the store open and close
    /// preloads. Runs after each flush, window change, session refresh, pane
    /// mode change and network change (`preloads.schedule()`).
    public func planPreloads() {
        let scene = preloadScene()
        let watched = Set(chats.sessionKeys)
        var visible = Set<String>()
        var tab = Set<String>()
        var closed = Set<String>()
        if let scene {
            let m = scene.machineId
            if !scene.reachable { preloads.unreachable(m) }
            let shown = scene.tabs.first { $0.id == scene.displayedTab }
            // Visible: the displayed tab's current pane and its panes watched already (every plate on a Mac or iPad).
            for p in shown?.panes ?? [] {
                guard let c = p.conversationId else { continue }
                let k = PreloadTarget.key(m, c)
                tab.insert(k)
                if p.id == shown?.current { preloads.focused(k) }
                guard p.id == shown?.current || watched.contains(k) else { continue }
                visible.insert(k)
                if chats.existing(m, c)?.closedReason != nil { closed.insert(k) }
            }
            if !scene.reachable { tab = [] }
        }
        let hovered = preloads.hovered.flatMap { reachableTarget($0.machineId, $0.paneId) }
        let plan = PreloadPolicy.plan(scene: scene, network: preloads.network, reducedOnCellular: preferences.reducedPreloadOnCellular,
                                      hovered: hovered, recent: recentPreloadTargets(),
                                      watched: watched, ended: preloads.ended)
        let loaded = PreloadPolicy.visibleLoaded(visible: visible, loaded: preloads.loaded, closed: closed)
        preloads.apply(plan: plan, keep: tab, visibleLoaded: loaded)
    }

    /// The conversation a pane's chat shows, while its machine is reachable; nil otherwise.
    func reachableTarget(_ machineId: String, _ paneId: String) -> PreloadTarget? {
        guard connection.machine(machineId)?.reachable == true, catalog.catalog(machineId)?.stale == false,
              let c = chatConversation(machineId, paneId) else { return nil }
        return PreloadTarget(machineId: machineId, conversationId: c)
    }

    /// The panes focused before the current one (Back / Forward's history), most recent first,
    /// each conversation once, at most `PreloadPolicy.recentCount`.
    func recentPreloadTargets() -> [PreloadTarget] {
        let here = history.current
        var out: [PreloadTarget] = []
        var seen = Set<String>()
        for l in history.entries.reversed() where l != here {
            guard let t = reachableTarget(l.machineId, l.paneId), seen.insert(t.key).inserted else { continue }
            out.append(t)
            if out.count == PreloadPolicy.recentCount { break }
        }
        return out
    }

    /// The pointer rests on a tab of the tab strip: its current pane is preloaded first.
    public func hoverPreload(tab: TabInfo) {
        guard let ref = window.selectedWorkspace, let pane = window.focusedPane(in: tab) else { return }
        preloads.hovered = PreloadHover(machineId: ref.machineId, paneId: pane)
    }

    /// The pointer rests on a sidebar row: an agent's pane, or a workspace's displayed tab's current pane.
    public func hoverPreload(row: SidebarRow) {
        guard let m = row.machineId, let c = catalog.catalog(m) else { return }
        switch row.kind {
        case .agent:
            guard let t = row.terminalId, let pane = c.terminal(t)?.paneIds.first else { return }
            preloads.hovered = PreloadHover(machineId: m, paneId: pane)
        case .workspace:
            guard let w = row.workspaceId, c.workspace(w) != nil,
                  let tab = displayedTab(of: WorkspaceRef(machineId: m, workspaceId: w)), let pane = window.focusedPane(in: tab) else { return }
            preloads.hovered = PreloadHover(machineId: m, paneId: pane)
        default:
            return
        }
    }
}
