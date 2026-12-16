import AppState
import AVFoundation
import Foundation
import Testing
@testable import ChatHost

/// Audio and video in the viewer (MediaPlayback.swift): the read stops at the file's facts, the player's streams
/// end with its tab and go on with a new client from where their bytes got to, and what it can't play reaches the
/// page as a state. Before, a media file's first chunk was sent as text (`fileMeta` kind text and a `fileChunk`),
/// and there was no player.
extension ViewerClientTests {
    /// One stream of the fake machine: the test gives it bytes or a failure; it waits until then or its cancel.
    final class FakeStream: FileStreamHandle, @unchecked Sendable {
        /// `offset+length@revision` (`end`: to the end of the file).
        let asked: String
        private let lock = NSLock()
        private var queued: [Result<Data?, Error>] = []
        private var waiter: CheckedContinuation<Data?, Error>?
        private var cancelled = false
        init(asked: String) { self.asked = asked }

        var isCancelled: Bool { lock.withLock { cancelled } }

        func next() async throws -> Data? {
            try await withCheckedThrowingContinuation { (c: CheckedContinuation<Data?, Error>) in
                let now: Result<Data?, Error>? = lock.withLock {
                    if cancelled { return .success(nil) }
                    if !queued.isEmpty { return queued.removeFirst() }
                    waiter = c
                    return nil
                }
                if let now { c.resume(with: now) }
            }
        }
        func cancel() { push(.success(nil), cancelling: true) }
        func give(_ d: Data) { push(.success(d)) }
        func fail(_ code: String) { push(.failure(FilesError(code: code))) }
        /// The range's last byte was given (`next` gives nil, as the library's stream does).
        func end() { push(.success(nil)) }

        private func push(_ r: Result<Data?, Error>, cancelling: Bool = false) {
            let w: CheckedContinuation<Data?, Error>? = lock.withLock {
                if cancelling { cancelled = true }
                if let w = waiter { waiter = nil; return w }
                if !cancelling { queued.append(r) }
                return nil
            }
            w?.resume(with: r)
        }
    }

    /// A machine with one audio or video file: `files.read` gives its facts (no bytes); each `files.stream` is a
    /// `FakeStream`, or refused with `refuse`.
    final class MediaFiles: FilesAPI, @unchecked Sendable {
        let mime: String
        static let size: UInt64 = 1_000_000
        private let lock = NSLock()
        private var log: [String] = []
        private var handed: [FakeStream] = []
        private var refusing: String?
        init(mime: String = "video/mp4", refuse: String? = nil) { self.mime = mime; refusing = refuse }

        var reads: [String] { lock.withLock { log } }
        var streams: [FakeStream] { lock.withLock { handed } }
        func stream(_ asked: String) -> FakeStream? { streams.first { $0.asked == asked } }

        func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }
        func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                          conversationId: String?) async throws -> ResolvedFile { throw FilesError(code: "not_found") }
        func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
        func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                       revision: String?) async throws -> FileChunk {
            lock.withLock { log.append("\(offset)@\(revision ?? "-")") }
            return FileChunk(root: FileRoot(scope: scope, dir: nil), path: path, kind: "media", mime: mime, size: Self.size, revision: "r1",
                             offset: offset, nextOffset: offset, eof: true)
        }
        func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }
        func filesStream(machineId: String, scope: FileScope, path: String, revision: String, offset: UInt64,
                         length: UInt64?) async throws -> any FileStreamHandle {
            let s = FakeStream(asked: "\(offset)+\(length.map { String($0) } ?? "end")@\(revision)")
            let code: String? = lock.withLock {
                if refusing == nil { handed.append(s) }
                return refusing
            }
            if let code { throw FilesError(code: code) }
            return s
        }
    }

    /// A loading request as AVFoundation makes one, for bytes `offset ..< offset + length`: what it was given and
    /// how it ended (`finished`, or the reason code it failed with).
    final class FakeLoad: MediaLoad, @unchecked Sendable {
        let asked: (offset: Int64, length: Int, toEnd: Bool)?
        let wantsInfo = false
        let allowedTypes: [String]? = nil
        private let lock = NSLock()
        private var bytes = Data()
        private var ended: String?
        init(offset: Int64, length: Int) { asked = (offset, length, false) }

        var currentOffset: Int64 { lock.withLock { (asked?.offset ?? 0) + Int64(bytes.count) } }
        var given: Int { lock.withLock { bytes.count } }
        var end: String? { lock.withLock { ended } }
        func answerInfo(type: String, length: Int64) {}
        func respond(_ b: Data) { lock.withLock { bytes.append(b) } }
        func finish() { lock.withLock { ended = "finished" } }
        func fail(_ error: Error) { lock.withLock { ended = (error as NSError).userInfo["code"] as? String ?? "\(error)" } }
    }

    static func frame(_ tab: String?, width: Double = 320) -> [String: Any] {
        guard let tab else { return ["type": "mediaFrame", "tabId": NSNull()] }
        return ["type": "mediaFrame", "tabId": tab, "x": 0, "y": 40, "width": width, "height": 180]
    }

    /// A media tab the user opened (the panel's open, handed to the page once it is ready), read (`r1`) with `files`
    /// attached; shown by the page (`mediaFrame`) unless `show` is false.
    static func mediaTab(_ files: MediaFiles, show: Bool = true) async -> (ViewerController, Page, String, AppModel) {
        let model = AppModel(storage: MemoryStorage())
        model.filesOverride = files
        model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "clips/demo.mp4"), preview: false)
        let tab = model.filePanel.pendingOpen!.tabId
        let (v, page) = viewer(model)
        v.receive(["type": "requestRead", "tabId": tab, "readId": "r1"])
        await until { page.answers("r1").contains("fileMeta") }
        if show { v.receive(frame(tab)) }
        return (v, page, tab, model)
    }

    /// A wait for what AVFoundation does on its own (its loading requests, the item's failure).
    static func until(seconds: Double, _ done: () -> Bool) async {
        let end = Date().addingTimeInterval(seconds)
        while !done() && Date() < end { try? await Task.sleep(for: .milliseconds(20)) }
    }

    @Test func aMediaFilesReadIsItsFactsWithNoChunk() async {
        let files = MediaFiles()
        let (v, page, _, model) = await Self.mediaTab(files, show: false)
        await Self.settle()
        #expect(page.answers("r1") == ["fileMeta"], "the facts, no chunk")
        #expect(page.values("fileMeta", "kind", "r1") as? [String] == ["media"])
        #expect(page.values("fileMeta", "mime", "r1") as? [String] == ["video/mp4"])
        #expect((page.values("fileMeta", "size", "r1").first as? NSNumber)?.uint64Value == MediaFiles.size)
        #expect(files.reads == ["0@-"], "one read: the bytes come through the player's streams")
        #expect(v.media.shown == nil, "no player before the page shows the media area")
        withExtendedLifetime(model) { v.closeAll() }
    }

    /// The player is made for the media area the page shows and follows it; another tab shown or none ends it.
    @Test func thePlayerFollowsThePagesMediaArea() async throws {
        let (v, _, tab, model) = await Self.mediaTab(MediaFiles())
        let shown = try #require(v.media.shown, "the page shows the media area: a player over it")
        #expect(shown.tabId == tab)
        #expect(shown.frame == CGRect(x: 0, y: 40, width: 320, height: 180))
        v.receive(Self.frame(tab, width: 400))
        #expect(v.media.shown?.player === shown.player, "a resize moves the player, it is not a new one")
        #expect(v.media.shown?.frame.width == 400)
        v.receive(Self.frame(nil))
        #expect(v.media.shown == nil, "no media area shown: no player")
        withExtendedLifetime(model) { v.closeAll() }
    }

    /// Opened by the user it plays at once; shown again after another tab, or restored, it is paused.
    @Test func anOpenedTabPlaysAndIsPausedWhenShownAgain() async throws {
        let (v, _, tab, model) = await Self.mediaTab(MediaFiles())
        let first = try #require(v.media.shown?.player)
        #expect(first.rate != 0, "opened by the user: it plays at once")
        v.receive(Self.frame(nil))
        v.receive(Self.frame(tab))
        let again = try #require(v.media.shown?.player)
        #expect(again !== first, "a new player for the tab shown again")
        #expect(again.rate == 0, "shown again: paused")
        withExtendedLifetime(model) { v.closeAll() }
    }

    @Test func aRestoredTabIsPaused() async throws {
        let (v, _, tab, model) = await Self.mediaTab(MediaFiles(), show: false)
        v.show(key: "A/t/other")
        v.receive(Self.frame(tab))
        let player = try #require(v.media.shown?.player)
        #expect(player.rate == 0, "restored: it does not play by itself")
        withExtendedLifetime(model) { v.closeAll() }
    }

    @Test func closingTheTabEndsItsPlayerAndCancelsItsStreams() async throws {
        let files = MediaFiles()
        let (v, _, _, model) = await Self.mediaTab(files)
        let playback = try #require(v.media.playback)
        let load = FakeLoad(offset: 100, length: 50)
        playback.queue.sync { playback.load(load) }
        await Self.until { files.stream("100+50@r1") != nil }
        #expect(files.stream("100+50@r1") != nil, "a request's bytes, at the revision the read gave: \(files.streams.map(\.asked))")

        v.receive(["type": "tabsChanged", "tabs": [Any]()])
        await Self.until { files.streams.allSatisfy(\.isCancelled) && load.end != nil }
        #expect(v.media.shown == nil, "the player ends with its tab")
        let ended = files.streams.allSatisfy(\.isCancelled)
        #expect(ended, "every stream of the player ends: \(files.streams.map(\.asked))")
        #expect(load.end == "closed")
        withExtendedLifetime(model) { v.closeAll() }
    }

    /// The viewer closes (the phone's sheet: Done, a swipe down) and the same file is opened again: the page forgets its
    /// tabs as the host does, so the file is read anew and plays. Before, the page kept the tab, read and shown, and
    /// showed it again without a read, while the host had forgotten that read: no player, an empty sheet.
    @Test func aFileOpenedAgainAfterTheViewerClosedIsReadAnewAndPlays() async throws {
        let files = MediaFiles()
        let (v, page, _, model) = await Self.mediaTab(files)
        #expect(v.media.shown?.player.rate != 0, "opened: it plays")
        page.sent = []
        v.closeAll()
        #expect(v.media.shown == nil, "the player ends with the viewer")
        #expect(page.sent.contains("yahuiViewer.setTabs({\"tabs\":[]})"), "the page closes its tabs too: \(page.sent)")
        // The page's answer (no tabs), then the same file opened again, as the sheet's next open does.
        v.receive(["type": "tabsChanged", "tabs": [Any]()])
        model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "clips/demo.mp4"), preview: false)
        let again = try #require(model.filePanel.pendingOpen)
        v.open(again)
        #expect(page.count("openFile", tab: again.tabId) == 1)
        // A page without the tab makes it anew and reads it.
        v.receive(["type": "requestRead", "tabId": again.tabId, "readId": "r2"])
        await Self.until { page.answers("r2").contains("fileMeta") }
        #expect(files.reads == ["0@-", "0@-"], "read anew: \(files.reads)")
        v.receive(Self.frame(again.tabId))
        let player = try #require(v.media.shown?.player, "a player for the file opened again")
        #expect(player.rate != 0, "opened by the user: it plays")
        withExtendedLifetime(model) { v.closeAll() }
    }

    /// The client replaced while a request's bytes stream: the old client's end is not the request's answer, and it
    /// goes on with the new client from where its bytes got to, at the same revision.
    @Test func aNewClientsStreamsGoOnFromWhereTheBytesGotTo() async throws {
        let old = MediaFiles()
        let (v, _, _, model) = await Self.mediaTab(old)
        let playback = try #require(v.media.playback)
        let load = FakeLoad(offset: 100, length: 50)
        playback.queue.sync { playback.load(load) }
        await Self.until { old.stream("100+50@r1") != nil }
        let first = try #require(old.stream("100+50@r1"))
        first.give(Data(repeating: 7, count: 20))
        await Self.until { load.given == 20 }

        let new = MediaFiles()
        model.filesOverride = new
        first.fail("runtime_offline")
        await Self.settle()
        #expect(load.end == nil, "a replaced client's end is not the request's answer")
        v.followClient()
        await Self.until { new.stream("120+30@r1") != nil }
        let second = try #require(new.stream("120+30@r1"), "with the new client: \(new.streams.map(\.asked))")
        await Self.until { old.streams.allSatisfy(\.isCancelled) }
        let oldEnded = old.streams.allSatisfy(\.isCancelled)
        #expect(oldEnded, "the old client's streams end")
        second.give(Data(repeating: 7, count: 30))
        second.end()
        await Self.until { load.end != nil }
        #expect(load.end == "finished")
        #expect(load.given == 50)
        withExtendedLifetime(model) { v.closeAll() }
    }

    /// The player's asset takes media only from the file itself: a QuickTime movie can name other files or URLs for
    /// its media, which would have this device read its own files or fetch those URLs.
    @Test func thePlayersAssetFollowsNoReferenceOutOfTheFile() async throws {
        let (v, _, _, model) = await Self.mediaTab(MediaFiles(mime: "video/quicktime"))
        let item = try #require(v.media.shown?.player.currentItem)
        let asset = try #require(item.asset as? AVURLAsset)
        #expect(asset.url.scheme == "yahui-media")
        #expect(asset.referenceRestrictions == .forbidAll)
        withExtendedLifetime(model) { v.closeAll() }
    }

    /// A type with none here (one the source never names, a playlist's): "Couldn't play" at once, no player, no stream.
    @Test(arguments: ["video/x-unknown-to-this-device", "application/vnd.apple.mpegurl"])
    func aTypeThisDeviceCantPlayShowsCouldntPlay(mime: String) async {
        let files = MediaFiles(mime: mime)
        let (v, page, _, model) = await Self.mediaTab(files)
        #expect(page.values("fileState", "state", "r1") as? [String] == ["mediaFailed"])
        #expect(v.media.shown == nil)
        await Self.settle()
        #expect(files.streams.isEmpty)
        withExtendedLifetime(model) { v.closeAll() }
    }

    /// The machine refuses the player's streams: once AVFoundation gives the item up, the page shows why as a read's
    /// refusal would, or "Couldn't play" for a reason with no screen of its own.
    @Test(arguments: [("failed", "mediaFailed"), ("runtime_offline", "offline")])
    func aRefusedStreamReachesThePage(code: String, state: String) async {
        let (v, page, _, model) = await Self.mediaTab(MediaFiles(refuse: code))
        await Self.until(seconds: 15) { page.answers("r1").contains("fileState") }
        #expect(page.values("fileState", "state", "r1") as? [String] == [state])
        withExtendedLifetime(model) { v.closeAll() }
    }

    /// A stream finds the file changed: the page's changed banner (once), never "Couldn't play"; later requests fail
    /// at once without a stream.
    @Test func aChangedFileShowsAsChanged() async throws {
        let files = MediaFiles()
        let (v, page, _, model) = await Self.mediaTab(files)
        let playback = try #require(v.media.playback)
        let load = FakeLoad(offset: 100, length: 50)
        playback.queue.sync { playback.load(load) }
        await Self.until { files.stream("100+50@r1") != nil }
        try #require(files.stream("100+50@r1")).fail("revision_conflict")
        await Self.until { page.answers("r1").contains("fileState") }
        await Self.settle()
        #expect(page.values("fileState", "state", "r1") as? [String] == ["changed"])
        #expect(load.end == "revision_conflict")
        let later = FakeLoad(offset: 200, length: 10)
        playback.queue.sync { playback.load(later) }
        #expect(later.end == "revision_conflict", "the revision is gone: no stream asked for")
        #expect(files.stream("200+10@r1") == nil)
        withExtendedLifetime(model) { v.closeAll() }
    }

    @Test func whatAPlayersFailureShowsOnThePage() {
        #expect(ViewerMedia.state(nil) == "mediaFailed")
        #expect(ViewerMedia.state(FilesError(code: "revision_conflict")) == "changed")
        #expect(ViewerMedia.state(FilesError(code: "runtime_offline")) == "offline")
        #expect(ViewerMedia.state(FilesError(code: "no_route")) == "offline")
        #expect(ViewerMedia.state(FilesError(code: "not_found")) == "notFound")
        #expect(ViewerMedia.state(FilesError(code: "permission_denied")) == "permissionDenied")
        #expect(ViewerMedia.state(FilesError(code: "forbidden")) == "forbidden")
        #expect(ViewerMedia.state(FilesError(code: "not_media")) == "mediaFailed")
        #expect(ViewerMedia.state(FilesError(code: "resource_limit")) == "mediaFailed")
        #expect(ViewerMedia.state(FilesError(code: "failed")) == "mediaFailed")
    }
}
