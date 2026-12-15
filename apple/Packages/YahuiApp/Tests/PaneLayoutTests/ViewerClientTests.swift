import AppState
import Foundation
import Testing
@testable import ChatHost

/// The viewer's reads follow the client, as the Files tree and the Changes list do. Tabs restored
/// before there was a client said "This file is no longer known here." (a file) or "This machine's
/// Yahui is too old to show changes." (a diff), and nothing read them again. Now they wait in their
/// loading state and read once the client is attached; with a new client the reads not finished go on
/// with it (one cut off between two chunks from where it got to), a replaced client's late answer is
/// not shown, a read's own failure stays, and the watches and shown diffs move to the new client.
@MainActor @Suite("Viewer follows the client")
struct ViewerClientTests {
    /// What the controller sent to the page.
    final class Page {
        var sent: [String] = []

        private func calls() -> [(name: String, body: [String: Any])] {
            sent.compactMap { js in
                guard js.hasPrefix("yahuiViewer."), let open = js.firstIndex(of: "("), js.hasSuffix(")") else { return nil }
                let json = js[js.index(after: open)..<js.index(before: js.endIndex)]
                guard let o = (try? JSONSerialization.jsonObject(with: Data(json.utf8))) as? [String: Any] else { return nil }
                return (name: String(js[js.index(js.startIndex, offsetBy: 12)..<open]), body: o)
            }
        }

        /// The calls that answered the read `readId`, by name.
        func answers(_ readId: String) -> [String] { calls().filter { $0.body["readId"] as? String == readId }.map(\.name) }

        /// The read's `name` calls' `key` values, in order.
        func values(_ name: String, _ key: String, _ readId: String) -> [Any] {
            calls().filter { $0.name == name && $0.body["readId"] as? String == readId }.compactMap { $0.body[key] }
        }

        /// The text the read's chunks carried, joined.
        func text(_ readId: String) -> String { values("fileChunk", "text", readId).compactMap { $0 as? String }.joined() }

        func count(_ name: String, tab: String) -> Int { calls().filter { $0.name == name && $0.body["tabId"] as? String == tab }.count }
    }

    final class Watcher: FileWatchHandle, @unchecked Sendable {
        let cont: AsyncStream<FileWatchEvent>.Continuation
        var it: AsyncStream<FileWatchEvent>.Iterator
        var closed = false
        init() { let (s, c) = AsyncStream<FileWatchEvent>.makeStream(); it = s.makeAsyncIterator(); cont = c }
        func next() async -> FileWatchEvent? { await it.next() }
        func close() { closed = true; cont.finish() }
        func revision(_ r: String) { cont.yield(.changed(FileStat(kind: "file", size: 6, revision: r))) }
    }

    /// A client's files API: `content` (text, or an image's bytes) in chunks of `chunk` bytes at revision `r1`,
    /// each answered at once; a read from offset `holdFrom` on waits for `release()` and then fails as a read
    /// cut off by its client's end does; `refuse`: every read is refused with that code (the read's own
    /// failure). The reads asked (`offset@revision`) and the watches it handed out are kept.
    final class Files: FilesAPI, @unchecked Sendable {
        private let lock = NSLock()
        private var held: [CheckedContinuation<Void, Never>] = []
        private var handed: [Watcher] = []
        private var log: [String] = []
        let content: Data
        let kind: String
        let chunk: Int
        var holdFrom: UInt64?
        var refuse: String?

        init(content: Data = Data("hello\n".utf8), kind: String = "text", chunk: Int = 1 << 20) {
            self.content = content; self.kind = kind; self.chunk = chunk
        }

        var heldCount: Int { lock.withLock { held.count } }
        var watches: [Watcher] { lock.withLock { handed } }
        var asked: [String] { lock.withLock { log } }

        func release() {
            let h = lock.withLock { let h = held; held = []; return h }
            for c in h { c.resume() }
        }

        func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }
        func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                          conversationId: String?) async throws -> ResolvedFile { throw FilesError(code: "not_found") }
        func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
        func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                       revision: String?) async throws -> FileChunk {
            let (hold, code) = lock.withLock {
                log.append("\(offset)@\(revision ?? "-")")
                return (holdFrom.map { offset >= $0 } ?? false, refuse)
            }
            if hold {
                await withCheckedContinuation { c in lock.withLock { held.append(c) } }
                throw FilesError(code: "no_route")
            }
            if let code { throw FilesError(code: code) }
            let end = min(content.count, Int(offset) + chunk)
            let part = content.subdata(in: Int(offset)..<end)
            return FileChunk(root: FileRoot(scope: scope, dir: nil), path: path, kind: kind, mime: kind == "image" ? "image/png" : nil,
                             size: UInt64(content.count), revision: "r1", offset: offset, nextOffset: UInt64(end), eof: end == content.count,
                             text: kind == "text" ? String(decoding: part, as: UTF8.self) : nil, data: kind == "image" ? part : nil)
        }
        func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? {
            let w = Watcher()
            lock.withLock { handed.append(w) }
            return w
        }
    }

    /// One workspace's Changes listing `a.txt`, whose new side is at `newRevision`.
    final class Changes: ChangesHandle, @unchecked Sendable {
        static let file = ChangedFile(path: "a.txt", section: "unstaged", status: "modified")
        let newRevision: String
        var opened: [String] = []
        let cont: AsyncStream<ChangesEvent>.Continuation
        var it: AsyncStream<ChangesEvent>.Iterator
        init(newRevision: String) {
            self.newRevision = newRevision
            let (s, c) = AsyncStream<ChangesEvent>.makeStream(); it = s.makeAsyncIterator(); cont = c
        }
        var diff: FileDiff {
            FileDiff(file: Self.file, old: .loaded(SideContent(text: "a\n", revision: "o1")), new: .loaded(SideContent(text: "b\n", revision: newRevision)))
        }
        func status() -> GitStatus? { GitStatus(comparison: "uncommitted", files: [Self.file]) }
        func loading() -> Bool { false }
        func load() {}
        func setComparison(_ comparison: String, base: String?) {}
        func file(section: String, path: String) -> FileLoad? { opened.contains(section + ":" + path) ? .loaded(diff) : nil }
        func open(section: String, path: String) -> FileLoad? { opened.append(section + ":" + path); return .loaded(diff) }
        func prefetch(_ count: UInt32) {}
        func patch(section: String, path: String) async throws -> GitPatch { GitPatch(patch: "") }
        func next() async -> ChangesEvent? { await it.next() }
        func close() { cont.finish() }
    }

    final class Git: GitAPI, @unchecked Sendable {
        let handle: Changes
        init(newRevision: String = "n1") { handle = Changes(newRevision: newRevision) }
        func changes(machineId: String, workspaceId: String) -> (any ChangesHandle)? { handle }
        func readSide(machineId: String, workspaceId: String, side: GitSide) async throws -> SideContent { SideContent(text: "") }
        func gitDiff(machineId: String, workspaceId: String, file: ChangedFile, mergeBase: String?) async throws -> GitPatch { GitPatch(patch: "") }
    }

    /// A viewer whose page is the test: the page loading in its web view does not talk to it.
    static func viewer(_ model: AppModel) -> (ViewerController, Page) {
        let v = ViewerController(model: model, platform: "mac")
        v.webView.configuration.userContentController.removeScriptMessageHandler(forName: "yahui")
        let page = Page()
        v.evaluated = { page.sent.append($0) }
        v.receive(["type": "ready"])
        return (v, page)
    }

    /// Time for anything in flight to arrive (before checking that nothing did).
    static func settle() async { try? await Task.sleep(for: .milliseconds(200)) }

    static func until(_ done: () -> Bool) async {
        for _ in 0..<400 where !done() { try? await Task.sleep(for: .milliseconds(5)) }
    }

    /// The viewer is drawn over the panes before its page is ready: what the host says then is not sent
    /// (nothing is before `ready`), so once the page is ready it is told whether the viewer is over the
    /// panes, after `init`. Its button reads Restore there, not Maximize.
    @Test func thePageIsToldWhetherTheViewerIsOverThePanesOnceReady() {
        for over in [true, false] {
            let model = AppModel(storage: MemoryStorage())
            model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "a.txt"), preview: false)
            if over { model.filePanel.setMode(.maximized) }
            #expect(model.filePanel.showsOver == over)
            let v = ViewerController(model: model, platform: "mac")
            v.webView.configuration.userContentController.removeScriptMessageHandler(forName: "yahui")
            let page = Page()
            v.evaluated = { page.sent.append($0) }
            v.setMaximized(over)
            #expect(page.sent.isEmpty, "the page is not ready")
            v.receive(["type": "ready"])
            let told = page.sent.firstIndex(of: "yahuiViewer.setMaximized(\(over))")
            let initAt = page.sent.firstIndex { $0.hasPrefix("yahuiViewer.init(") }
            #expect(told != nil && initAt != nil && initAt! < told!, "over the panes: \(over); sent \(page.sent)")
        }
    }

    @Test func aFileTabWaitsForTheClientAndReadsOnceItIsAttached() async {
        let model = AppModel(storage: MemoryStorage())
        model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "a.txt"), preview: false)
        let tab = model.filePanel.pendingOpen!.tabId
        let (v, page) = Self.viewer(model)
        v.receive(["type": "requestRead", "tabId": tab, "readId": "r1"])
        await Self.settle()
        #expect(page.answers("r1").isEmpty, "no client yet: the tab waits in its loading state, no failure made up")

        model.filesOverride = Files()
        v.followClient()
        await Self.until { page.answers("r1").contains("fileChunk") }
        #expect(page.answers("r1") == ["fileMeta", "fileChunk"], "read once the client is attached")

        // A tab the panel does not know: its failure at once (an answer).
        v.receive(["type": "requestRead", "tabId": "gone", "readId": "r2"])
        #expect(page.answers("r2") == ["fileState"])
    }

    @Test func aReadRunsAgainWithANewClientAndTheOldOnesLateAnswerIsNotShown() async {
        let model = AppModel(storage: MemoryStorage())
        let old = Files()
        old.holdFrom = 0
        model.filesOverride = old
        model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "a.txt"), preview: false)
        let tab = model.filePanel.pendingOpen!.tabId
        let (v, page) = Self.viewer(model)
        v.receive(["type": "requestRead", "tabId": tab, "readId": "r1"])
        await Self.until { old.heldCount == 1 }
        #expect(old.heldCount == 1, "the read waits on the old client")

        // The client replaced; the old one's read ends as it goes away, before the window follows.
        model.filesOverride = Files()
        old.release()
        await Self.settle()
        #expect(page.answers("r1").isEmpty, "the old client's failure is not the tab's answer")

        v.followClient()
        await Self.until { page.answers("r1").contains("fileChunk") }
        #expect(page.answers("r1") == ["fileMeta", "fileChunk"], "read again with the new client")
    }

    /// A read the client's replacement cuts off between two chunks: the old client's end fails the chunk on
    /// its way, before or after the window follows the new client. That failure is not the tab's answer;
    /// the read goes on with the new client from where it got to, pinned to the revision it began with.
    @Test(arguments: [false, true]) func aReadCutOffBetweenTwoChunksGoesOnWithTheNewClient(followFirst: Bool) async {
        let model = AppModel(storage: MemoryStorage())
        let text = Data("hello world\n".utf8)
        let old = Files(content: text, chunk: 6)
        old.holdFrom = 6
        model.filesOverride = old
        model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "a.txt"), preview: false)
        let tab = model.filePanel.pendingOpen!.tabId
        let (v, page) = Self.viewer(model)
        v.receive(["type": "requestRead", "tabId": tab, "readId": "r1"])
        await Self.until { old.heldCount == 1 }
        #expect(page.answers("r1") == ["fileMeta", "fileChunk"], "the first chunk shown, the second on its way")

        let new = Files(content: text, chunk: 6)
        model.filesOverride = new
        if followFirst { v.followClient() }
        old.release()
        await Self.settle()
        if !followFirst {
            #expect(page.answers("r1") == ["fileMeta", "fileChunk"], "the old client's failure is not the tab's answer")
            v.followClient()
        }
        await Self.until { page.answers("r1").count == 3 }
        await Self.settle()
        #expect(page.answers("r1") == ["fileMeta", "fileChunk", "fileChunk"], "no failure: the rest from the new client")
        #expect(page.text("r1") == "hello world\n")
        #expect(new.asked == ["6@r1"], "from where it got to, at the revision it began with")
    }

    /// An image is sent whole at the end: the bytes read before the cut stay, the rest comes from the new client.
    @Test func anImageCutOffBetweenTwoChunksIsWholeFromTheNewClient() async {
        let model = AppModel(storage: MemoryStorage())
        let png = Data([0x89, 0x50, 0x4E, 0x47, 1, 2, 3, 4, 5, 6])
        let old = Files(content: png, kind: "image", chunk: 4)
        old.holdFrom = 4
        model.filesOverride = old
        model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "a.png"), preview: false)
        let tab = model.filePanel.pendingOpen!.tabId
        let (v, page) = Self.viewer(model)
        v.receive(["type": "requestRead", "tabId": tab, "readId": "r1"])
        await Self.until { old.heldCount == 1 }

        let new = Files(content: png, kind: "image", chunk: 4)
        model.filesOverride = new
        old.release()
        await Self.settle()
        #expect(page.answers("r1") == ["fileMeta"], "the old client's failure is not the tab's answer")
        v.followClient()
        await Self.until { page.answers("r1").contains("imageSource") }
        #expect(page.answers("r1") == ["fileMeta", "imageSource"])
        #expect(page.values("imageSource", "url", "r1").first as? String == "data:image/png;base64," + png.base64EncodedString())
        #expect(new.asked == ["4@r1", "8@r1"])
    }

    /// A read's own failure is its answer: one the attached client gives stays, a new client does not ask
    /// again; a read cut off by a replacement shows the failure the new client gives (the file gone meanwhile).
    @Test func aReadsOwnFailureStaysAFailure() async {
        let model = AppModel(storage: MemoryStorage())
        let gone = Files()
        gone.refuse = "not_found"
        model.filesOverride = gone
        model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "a.txt"), preview: false)
        let tab = model.filePanel.pendingOpen!.tabId
        let (v, page) = Self.viewer(model)
        v.receive(["type": "requestRead", "tabId": tab, "readId": "r1"])
        await Self.until { page.answers("r1").contains("fileState") }
        #expect(page.values("fileState", "state", "r1") as? [String] == ["notFound"])
        let next = Files()
        model.filesOverride = next
        v.followClient()
        await Self.settle()
        #expect(page.answers("r1") == ["fileState"], "answered: not asked again with a new client")
        #expect(next.asked.isEmpty)

        let text = Data("hello world\n".utf8)
        let old = Files(content: text, chunk: 6)
        old.holdFrom = 6
        model.filesOverride = old
        v.followClient()
        v.receive(["type": "requestRead", "tabId": tab, "readId": "r2"])
        await Self.until { old.heldCount == 1 }
        let deleted = Files(content: text, chunk: 6)
        deleted.refuse = "not_found"
        model.filesOverride = deleted
        old.release()
        v.followClient()
        await Self.until { page.answers("r2").contains("fileState") }
        #expect(page.answers("r2") == ["fileMeta", "fileChunk", "fileState"])
        #expect(page.values("fileState", "state", "r2") as? [String] == ["notFound"], "the new client's answer, not the old one's end")
    }

    @Test func watchesMoveToANewClientFromTheRevisionLastSeen() async {
        let model = AppModel(storage: MemoryStorage())
        let old = Files()
        model.filesOverride = old
        model.filePanel.open(FileRef(machineId: "A", scope: .workspace("w"), path: "a.txt"), preview: false)
        let tab = model.filePanel.pendingOpen!.tabId
        let (v, page) = Self.viewer(model)
        v.receive(["type": "requestRead", "tabId": tab, "readId": "r1"])
        await Self.until { page.answers("r1").contains("fileChunk") }
        #expect(old.watches.count == 1)
        old.watches.first?.revision("r1")
        await Self.settle()
        #expect(page.count("fileChanged", tab: tab) == 0)

        let new = Files()
        model.filesOverride = new
        v.followClient()
        #expect(old.watches.first?.closed == true, "the old client's watch ends")
        #expect(new.watches.count == 1, "the tab is watched with the new client")
        new.watches.first?.revision("r2")
        await Self.until { page.count("fileChanged", tab: tab) == 1 }
        #expect(page.count("fileChanged", tab: tab) == 1, "changed while the client was replaced")
        #expect(page.answers("r1") == ["fileMeta", "fileChunk"], "an answered read is not read again")
    }

    @Test func aDiffTabWaitsForTheClientAndFollowsANewOnesChanges() async {
        let model = AppModel(storage: MemoryStorage())
        model.openChange(machineId: "A", workspaceId: "w", file: Changes.file, pinned: true)
        let tab = model.filePanel.pendingOpen!.tabId
        let (v, page) = Self.viewer(model)
        v.receive(["type": "requestRead", "tabId": tab, "readId": "d1", "diff": true])
        await Self.settle()
        #expect(page.answers("d1").isEmpty, "no client yet: the tab waits in its loading state, nothing is too old")

        model.gitOverride = Git()
        v.followClient()
        #expect(page.answers("d1").first == "diffMeta", "read once the client is attached")

        // A new client: the shown diff's file is opened in its Changes, so its sides follow.
        let newer = Git(newRevision: "n2")
        model.gitOverride = newer
        v.followClient()
        newer.handle.cont.yield(.loaded)
        await Self.until { newer.handle.opened == ["unstaged:a.txt"] }
        #expect(newer.handle.opened == ["unstaged:a.txt"])
        newer.handle.cont.yield(.fileLoaded(section: "unstaged", path: "a.txt"))
        await Self.until { page.count("fileChanged", tab: tab) == 1 }
        #expect(page.count("fileChanged", tab: tab) == 1, "the sides changed while the client was replaced")
    }
}
