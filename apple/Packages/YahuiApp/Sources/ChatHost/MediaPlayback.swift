import AVFoundation
import AppState
import CoreGraphics
import Foundation
import Observation

// Audio and video in the file viewer (docs/01-overview/01.04-files.md "Media streams"): the system player over
// the page's media area, fed by `files.stream` through a resource loader. Nothing is kept on disk and nothing
// listens on a port.

/// What `files.read` said about an audio or video file: every stream of its player is pinned to it.
struct MediaSource: Equatable, Sendable {
    var machineId: String
    var scope: FileScope
    var path: String
    var revision: String
    var mime: String
    var size: UInt64
}

/// A loading request as `MediaPlayback` answers it: AVFoundation's, or a test's.
protocol MediaLoad: AnyObject {
    /// The content information is asked for, and the types the asker takes (nil or empty: any).
    var wantsInfo: Bool { get }
    var allowedTypes: [String]? { get }
    func answerInfo(type: String, length: Int64)
    /// The bytes asked for (nil: none). `length` means nothing when `toEnd`.
    var asked: (offset: Int64, length: Int, toEnd: Bool)? { get }
    /// Where the bytes given to it so far end.
    var currentOffset: Int64 { get }
    func respond(_ bytes: Data)
    func finish()
    func fail(_ error: Error)
}

extension AVAssetResourceLoadingRequest: MediaLoad {
    var wantsInfo: Bool { contentInformationRequest != nil }
    var allowedTypes: [String]? { contentInformationRequest?.allowedContentTypes }
    func answerInfo(type: String, length: Int64) {
        guard let i = contentInformationRequest else { return }
        i.contentType = type
        i.contentLength = length
        i.isByteRangeAccessSupported = true
    }
    var asked: (offset: Int64, length: Int, toEnd: Bool)? {
        dataRequest.map { ($0.requestedOffset, $0.requestedLength, $0.requestsAllDataToEndOfResource) }
    }
    var currentOffset: Int64 { dataRequest?.currentOffset ?? 0 }
    // A request AVFoundation cancelled (or one already finished) is not answered any more.
    func respond(_ bytes: Data) { if !isCancelled && !isFinished { dataRequest?.respond(with: bytes) } }
    func finish() { if !isCancelled && !isFinished { finishLoading() } }
    func fail(_ error: Error) { if !isCancelled && !isFinished { finishLoading(with: error) } }
}

/// One player's bytes: the resource loader of its asset, on a `yahui-media:` URL (a scheme AVFoundation does not
/// load itself, so it asks this object for everything). The content information is answered at once from
/// `files.read`'s facts (the type, the size, byte ranges); each data request becomes one `files.stream` of the
/// bytes it still needs (`MediaRange`), answered as they arrive and finished after the last; a cancelled request
/// cancels its stream. AVFoundation bounds its own buffer (it cancels and asks again), so nothing is kept here.
/// Each request is held until it is finished or cancelled and is found by itself, never by an identity a freed
/// request could pass on to a new one. Everything runs on `queue`, AVFoundation's calls included.
final class MediaPlayback: NSObject, AVAssetResourceLoaderDelegate, @unchecked Sendable {
    let source: MediaSource
    /// The content type (`MediaType.uti`).
    let type: String
    /// Follows no reference to media outside the file (`AVAssetReferenceRestrictions.forbidAll`).
    let asset: AVURLAsset
    let queue = DispatchQueue(label: "yahui.media-playback")
    /// Whether the client a stream ran with is still the one attached: a replaced client's end is not an answer.
    private let attached: @MainActor @Sendable (any FilesAPI) -> Bool
    /// A stream found the file changed (`revision_conflict`): called once.
    private let changed: @MainActor @Sendable () -> Void
    private let lock = NSLock()
    private var refusal: FilesError?

    // On `queue`.
    private var api: (any FilesAPI)?
    private var loads: [Load] = []
    private var stale = false
    private var ended = false

    /// A data request and its stream. `turn` moves on whenever its stream is dropped (cancelled, another client,
    /// the end): what an older stream does after that is not the request's.
    private final class Load: @unchecked Sendable {
        let request: any MediaLoad
        var stream: (any FileStreamHandle)?
        var task: Task<Void, Never>?
        var turn = 0
        init(_ r: any MediaLoad) { request = r }
    }

    init(source: MediaSource, type: String, api: (any FilesAPI)?, attached: @escaping @MainActor @Sendable (any FilesAPI) -> Bool,
         changed: @escaping @MainActor @Sendable () -> Void) {
        self.source = source
        self.type = type
        self.api = api
        self.attached = attached
        self.changed = changed
        var u = URLComponents()
        u.scheme = "yahui-media"
        u.host = UUID().uuidString.lowercased()
        u.path = "/" + (source.path as NSString).lastPathComponent
        // Media only from the file itself: a QuickTime movie can name other files or URLs for its media, which the
        // system would otherwise read or fetch on this device, past `files.stream` and its checks.
        asset = AVURLAsset(url: u.url ?? URL(string: "yahui-media://media/")!,
                           options: [AVURLAssetReferenceRestrictionsKey: AVAssetReferenceRestrictions.forbidAll.rawValue])
        super.init()
        asset.resourceLoader.setDelegate(self, queue: queue)
    }

    deinit {
        for l in loads { l.stream?.cancel(); l.task?.cancel() }
    }

    /// A stream's own failure (the machine's refusal, a cut that did not heal): why the player then fails.
    var failure: FilesError? { lock.withLock { refusal } }

    func resourceLoader(_ resourceLoader: AVAssetResourceLoader,
                        shouldWaitForLoadingOfRequestedResource loadingRequest: AVAssetResourceLoadingRequest) -> Bool {
        load(loadingRequest)
        return true
    }

    func resourceLoader(_ resourceLoader: AVAssetResourceLoader, didCancel loadingRequest: AVAssetResourceLoadingRequest) {
        cancel(loadingRequest)
    }

    /// A loading request (on `queue`): the content information at once, the bytes through a stream.
    func load(_ r: any MediaLoad) {
        dispatchPrecondition(condition: .onQueue(queue))
        if r.wantsInfo {
            // A type the asker does not take would make finishing the request throw: not playable here.
            if let allowed = r.allowedTypes, !allowed.isEmpty, !allowed.contains(type) {
                r.fail(Self.error(FilesError(code: "not_playable")))
                return
            }
            r.answerInfo(type: type, length: Int64(clamping: source.size))
        }
        guard r.asked != nil else { r.finish(); return }
        if ended { r.fail(Self.error(FilesError(code: "closed"))); return }
        if stale { r.fail(Self.error(FilesError(code: "revision_conflict"))); return }
        let l = Load(r)
        loads.append(l)
        start(l)
    }

    /// AVFoundation no longer wants a request (on `queue`): its stream ends.
    func cancel(_ r: any MediaLoad) {
        dispatchPrecondition(condition: .onQueue(queue))
        guard let i = loads.firstIndex(where: { $0.request === r }) else { return }
        drop(loads.remove(at: i))
    }

    /// The client changed (`ViewerController.followClient`): each open request goes on with the new one from where
    /// its bytes got to; with none they wait for one.
    func use(_ api: (any FilesAPI)?) {
        queue.async { [self] in
            guard !ended else { return }
            self.api = api
            for l in loads { drop(l); start(l) }
        }
    }

    /// The player ended: every stream is cancelled, and a request still open fails.
    func end() {
        queue.async { [self] in
            ended = true
            let open = loads
            loads = []
            for l in open {
                drop(l)
                l.request.fail(Self.error(FilesError(code: "closed")))
            }
        }
    }

    /// The error a request fails with: the reason code, for AVFoundation and its logs.
    static func error(_ e: FilesError) -> NSError {
        NSError(domain: "yahui.files", code: 1, userInfo: [NSLocalizedDescriptionKey: e.message.isEmpty ? e.code : e.message, "code": e.code])
    }

    // MARK: - Streams (on `queue`)

    /// Opens the request's stream from where its bytes got to, with the client attached (none: it waits, `use`).
    private func start(_ l: Load) {
        guard let api, let asked = l.request.asked else { return }
        let range = MediaRange.plan(requestedOffset: asked.offset, requestedLength: asked.length, toEnd: asked.toEnd,
                                    currentOffset: l.request.currentOffset, size: source.size)
        if range.length == 0 { complete(l, nil); return }
        let s = source, turn = l.turn, attached = attached
        l.task = Task { [weak self] in
            do {
                let stream = try await api.filesStream(machineId: s.machineId, scope: s.scope, path: s.path, revision: s.revision,
                                                       offset: range.offset, length: range.length)
                guard await self?.attach(stream, l, turn) == true else { stream.cancel(); return }
                while let bytes = try await stream.next() {
                    guard await self?.give(bytes, l, turn) == true else { stream.cancel(); return }
                }
                await self?.done(l, turn, nil)
            } catch {
                // A replaced client's end is not the request's answer: it goes on with the next client (`use`).
                guard await attached(api) else { return }
                await self?.done(l, turn, error)
            }
        }
    }

    private func drop(_ l: Load) {
        l.turn += 1
        l.stream?.cancel()
        l.stream = nil
        l.task?.cancel()
        l.task = nil
    }

    /// The request still waits for this stream's bytes.
    private func holds(_ l: Load, _ turn: Int) -> Bool { l.turn == turn && loads.contains { $0 === l } }

    private func attach(_ stream: any FileStreamHandle, _ l: Load, _ turn: Int) async -> Bool {
        await onQueue {
            guard self.holds(l, turn) else { return false }
            l.stream = stream
            return true
        }
    }

    private func give(_ bytes: Data, _ l: Load, _ turn: Int) async -> Bool {
        await onQueue {
            guard self.holds(l, turn) else { return false }
            l.request.respond(bytes)
            return true
        }
    }

    private func done(_ l: Load, _ turn: Int, _ error: Error?) async {
        await onQueue { if self.holds(l, turn) { self.complete(l, error) } }
    }

    /// The request's last answer: finished, or failed with the reason.
    private func complete(_ l: Load, _ error: Error?) {
        loads.removeAll { $0 === l }
        l.turn += 1
        l.stream = nil
        l.task = nil
        guard let error else { l.request.finish(); return }
        let e = error as? FilesError ?? FilesError(code: "failed", message: "\(error)")
        if e.code == "revision_conflict" {
            if !stale {
                stale = true
                let c = changed
                Task { @MainActor in c() }
            }
        } else {
            lock.withLock { refusal = e }
        }
        l.request.fail(Self.error(e))
    }

    private func onQueue<T: Sendable>(_ body: @escaping @Sendable () -> T) async -> T {
        await withCheckedContinuation { c in queue.async { c.resume(returning: body()) } }
    }
}

/// A viewer's audio and video: one player per viewer, for the media tab the page shows (`mediaFrame`), over the
/// page's media area. Each media tab keeps what `files.read` said and where its playback got to. A tab the user
/// opened plays at once; restored, or shown again, it waits paused where it was. Leaving the tab ends its player
/// and its sound.
@MainActor @Observable public final class ViewerMedia {
    /// The player over the page: the tab it plays, and the page's media area in the web view's points from its top
    /// left (`mediaFrame`: CSS px times the page's own zoom).
    public struct Shown {
        public let tabId: String
        public let player: AVPlayer
        public var frame: CGRect
    }

    /// What the host view puts over the page (nil: nothing).
    public private(set) var shown: Shown?

    @ObservationIgnored private weak var model: AppModel?
    private let send: (String, [String: Any]) -> Void
    @ObservationIgnored private var tabs: [String: Tab] = [:]
    /// Tabs the user opened that have not been shown yet: they play once shown.
    @ObservationIgnored private var playOnShow: Set<String> = []
    @ObservationIgnored private var playing: Playing?
    @ObservationIgnored private var serial = 0

    /// A media tab: its read and where its playback got to.
    private struct Tab {
        var readId: String
        var source: MediaSource
        var position: CMTime?
    }

    /// The player shown.
    @MainActor private final class Playing {
        let serial: Int
        let tab: String
        let readId: String
        let player: AVPlayer
        let playback: MediaPlayback
        /// Plays once at its position.
        var play = false
        /// At its position (the remembered one sought to): its current time is where it got to.
        var settled = false
        /// Why it can't play, or that the file changed, was sent.
        var reported = false
        var observers: [NSKeyValueObservation] = []
        var notes: [NSObjectProtocol] = []
        init(serial: Int, tab: String, readId: String, player: AVPlayer, playback: MediaPlayback) {
            self.serial = serial; self.tab = tab; self.readId = readId; self.player = player; self.playback = playback
        }
    }

    init(model: AppModel?, send: @escaping (String, [String: Any]) -> Void) {
        self.model = model
        self.send = send
    }

    /// `files.read` called the tab's file audio or video: the page hears its facts (`fileMeta` kind `media`), its
    /// players stream at its revision. A player still shown for the tab's earlier read ends.
    func meta(tab: String, readId: String, file: FileRef, chunk c: FileChunk) {
        if playing?.tab == tab { stop() }
        let source = MediaSource(machineId: file.machineId, scope: file.scope, path: file.path, revision: c.revision,
                                 mime: c.mime ?? "", size: c.size)
        tabs[tab] = Tab(readId: readId, source: source, position: tabs[tab]?.position)
        var m: [String: Any] = ["tabId": tab, "readId": readId, "kind": "media", "size": c.size]
        if let t = c.mtimeMs { m["mtime"] = t }
        if let x = c.mime { m["mime"] = x }
        send("fileMeta", m)
    }

    /// `mediaFrame`: where the page's media area is now and for which tab (`tabId` null: none is shown).
    func frame(_ m: [String: Any]) {
        guard let tab = m["tabId"] as? String, let t = tabs[tab] else { stop(); return }
        func n(_ k: String) -> CGFloat { CGFloat((m[k] as? NSNumber)?.doubleValue ?? 0) }
        let rect = CGRect(x: n("x"), y: n("y"), width: n("width"), height: n("height"))
        if let p = playing, p.tab == tab, p.readId == t.readId {
            shown?.frame = rect
            return
        }
        stop()
        start(tab, t, rect)
    }

    /// The user opened the tab: it plays once shown, or now when it is shown already.
    func opened(_ tab: String) {
        if let p = playing, p.tab == tab { p.player.play() } else { playOnShow.insert(tab) }
    }

    /// The tabs were restored: none plays by itself.
    func restored() { playOnShow.removeAll() }

    /// The page reads the tab again (Reload, Try Again): a player playing it now plays on once it is shown again.
    func reading(_ tab: String) {
        if let p = playing, p.tab == tab, p.player.rate != 0 { playOnShow.insert(tab) }
    }

    /// The page's tabs now (`tabsChanged`): the player of a tab no longer among them ends.
    func closed(keeping ids: Set<String>) {
        if let p = playing, !ids.contains(p.tab) { stop() }
    }

    /// The client changed: the shown player's streams go on with the new one.
    func follow(_ api: (any FilesAPI)?) { playing?.playback.use(api) }

    /// The viewer closes (the phone's sheet): the player ends and nothing is kept.
    func end() {
        stop()
        tabs = [:]
        playOnShow = []
    }

    /// The shown player's loader (tests).
    var playback: MediaPlayback? { playing?.playback }

    /// The page's state for a player that can't play: a stream's refusal shows as a read's would (offline, not
    /// found, …; a changed file as `changed`); anything else, the player's own failure included, is `mediaFailed`.
    static func state(_ e: FilesError?) -> String {
        guard let e else { return "mediaFailed" }
        if e.code == "revision_conflict" { return "changed" }
        let s = ViewerController.state(e.code)
        return s == "error" || s == "tooLarge" || s == "binary" ? "mediaFailed" : s
    }

    // MARK: - The player

    private func start(_ tab: String, _ t: Tab, _ rect: CGRect) {
        guard let type = MediaType.uti(mime: t.source.mime) else {
            fail(tab: tab, readId: t.readId, nil)
            return
        }
        serial += 1
        let n = serial
        let playback = MediaPlayback(source: t.source, type: type, api: model?.filesAPI,
                                     attached: { [weak self] api in self?.model?.filesAPI === api },
                                     changed: { [weak self] in self?.changed(n) })
        let item = AVPlayerItem(asset: playback.asset)
        let player = AVPlayer(playerItem: item)
        let p = Playing(serial: n, tab: tab, readId: t.readId, player: player, playback: playback)
        p.play = playOnShow.remove(tab) != nil
        p.settled = t.position == nil
        let status: @MainActor @Sendable (AVPlayerItem.Status) -> Void = { [weak self] s in self?.status(n, s) }
        p.observers.append(item.observe(\.status, options: [.new]) { @Sendable item, _ in
            let s = item.status
            Task { @MainActor in status(s) }
        })
        let report: @MainActor @Sendable () -> Void = { [weak self] in self?.report(n) }
        p.notes.append(NotificationCenter.default.addObserver(forName: AVPlayerItem.failedToPlayToEndTimeNotification, object: item,
                                                              queue: nil) { @Sendable _ in Task { @MainActor in report() } })
        let asset = playback.asset
        Task {
            if let playable = try? await asset.load(.isPlayable), !playable { report() }
        }
        playing = p
        if p.play && p.settled { player.play() }
        shown = Shown(tabId: tab, player: player, frame: rect)
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setCategory(.playback, mode: .default, options: [])
        try? AVAudioSession.sharedInstance().setActive(true)
        #endif
    }

    /// Ends the shown player (its tab hidden, closed or read again, or another one shown), keeping where it got to.
    private func stop() {
        guard let p = playing else { return }
        playing = nil
        shown = nil
        if p.settled {
            let at = p.player.currentTime()
            if at.isNumeric { tabs[p.tab]?.position = at }
        }
        for o in p.observers { o.invalidate() }
        for o in p.notes { NotificationCenter.default.removeObserver(o) }
        p.player.pause()
        p.player.replaceCurrentItem(with: nil)
        p.playback.end()
        #if os(iOS)
        try? AVAudioSession.sharedInstance().setActive(false, options: .notifyOthersOnDeactivation)
        #endif
    }

    private func status(_ n: Int, _ s: AVPlayerItem.Status) {
        guard let p = playing, p.serial == n else { return }
        switch s {
        case .readyToPlay where !p.settled:
            // Where it got to before: sought once it can be, then played when it was opened to play.
            guard let at = tabs[p.tab]?.position, at.isNumeric else { settle(n); return }
            let done: @MainActor @Sendable () -> Void = { [weak self] in self?.settle(n) }
            p.player.seek(to: at, toleranceBefore: .zero, toleranceAfter: .zero) { @Sendable _ in Task { @MainActor in done() } }
        case .failed:
            report(n)
        default:
            break
        }
    }

    private func settle(_ n: Int) {
        guard let p = playing, p.serial == n, !p.settled else { return }
        p.settled = true
        if p.play { p.player.play() }
    }

    /// The shown player can't play (sent once): the page's state for why.
    private func report(_ n: Int) {
        guard let p = playing, p.serial == n, !p.reported else { return }
        p.reported = true
        fail(tab: p.tab, readId: p.readId, p.playback.failure)
    }

    /// A stream found the file changed: the page's changed banner (its Reload plays on from here at the new revision).
    private func changed(_ n: Int) {
        guard let p = playing, p.serial == n, !p.reported else { return }
        p.reported = true
        send("fileState", ["tabId": p.tab, "readId": p.readId, "state": "changed"])
    }

    private func fail(tab: String, readId: String, _ e: FilesError?) {
        var s: [String: Any] = ["tabId": tab, "readId": readId, "state": Self.state(e)]
        if let e, let d = ViewerController.detail(e) { s["detail"] = d }
        send("fileState", s)
    }
}
