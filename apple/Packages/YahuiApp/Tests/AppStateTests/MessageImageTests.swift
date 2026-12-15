import Foundation
import Testing
@testable import AppState

/// A files API over a fake machine: one workspace root, a resolve that canonicalises symlinks as
/// the source does, and a read that records the scope it was asked with.
final class FakeImageFiles: FilesAPI, @unchecked Sendable {
    let root = "/Users/example/proj"
    /// Absolute path → bytes; `links`: a symlink's absolute path → its canonical target.
    var files: [String: Data] = [:]
    var links: [String: String] = [:]
    var viewOnly = false
    /// Absolute path → the size its header states, on the chunk at offset 0 (as the source answers).
    var sizes: [String: (Int, Int)] = [:]
    var reads: [(FileScope, String)] = []
    var resolves: [String] = []

    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }
    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }

    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                      conversationId: String?) async throws -> ResolvedFile {
        resolves.append(link)
        let canon = links[link] ?? link
        guard let d = files[canon] else { throw FilesError(code: "not_found") }
        let stat = FileStat(kind: "file", size: UInt64(d.count), revision: "r")
        if canon.hasPrefix(root + "/") {
            let rel = String(canon.dropFirst(root.count + 1))
            return ResolvedFile(root: FileRoot(scope: .workspace("w1"), dir: root), scope: .workspace("w1"), path: rel, absolute: canon, stat: stat)
        }
        if viewOnly { throw FilesError(code: "forbidden") }
        let link = FileScope.link(terminalId: terminalId, conversationId: conversationId)
        return ResolvedFile(root: FileRoot(scope: link, dir: nil), scope: link, path: canon, absolute: canon, stat: stat)
    }

    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                   revision: String?) async throws -> FileChunk {
        reads.append((scope, path))
        let abs: String
        switch scope {
        case .workspace: abs = root + "/" + path
        case .link: abs = path
            if viewOnly && !abs.hasPrefix(root + "/") { throw FilesError(code: "forbidden") }
        }
        guard let d = files[links[abs] ?? abs] else { throw FilesError(code: "not_found") }
        if d.count > 10 * 1024 * 1024 { throw FilesError(code: "too_large") }
        let end = min(d.count, Int(offset) + Int(min(maxBytes ?? 262_144, 262_144)))
        // As the source answers: an SVG (or any other text) is text, an SVG typed `image/svg+xml`.
        if abs.hasSuffix(".svg") || abs.hasSuffix(".txt") {
            return FileChunk(root: FileRoot(scope: scope, dir: nil), path: path, kind: "text", mime: abs.hasSuffix(".svg") ? "image/svg+xml" : nil,
                             size: UInt64(d.count), revision: "r", offset: offset, nextOffset: UInt64(end), eof: end == d.count,
                             text: String(decoding: d.subdata(in: Int(offset)..<end), as: UTF8.self))
        }
        let wh = offset == 0 ? sizes[links[abs] ?? abs] : nil
        return FileChunk(root: FileRoot(scope: scope, dir: nil), path: path, kind: "image", mime: "image/png", size: UInt64(d.count),
                         revision: "r", offset: offset, nextOffset: UInt64(end), eof: end == d.count, data: d.subdata(in: Int(offset)..<end),
                         width: wh?.0, height: wh?.1)
    }
}

@Suite("Message images") @MainActor
struct MessageImageTests {
    let png = Data([0x89, 0x50, 0x4E, 0x47, 1, 2, 3])

    func model(_ f: FakeImageFiles) -> AppModel {
        let m = AppModel(storage: MemoryStorage())
        m.filesOverride = f
        return m
    }

    func read(_ m: AppModel, _ path: String, attachment: Bool = false, workspace: String? = "w1", cap: Int? = 4 << 20,
              sized: ((Int, Int) -> Void)? = nil) async -> MessageImage {
        await m.readMessageImage(machineId: "m", path: path, attachment: attachment, workspaceId: workspace, terminalId: "t1",
                                 conversationId: "c1", cap: cap, sized: sized)
    }

    /// An image read in more than one chunk whose first chunk states its size: that size is passed
    /// on once, right after the first chunk and before the next is read; the image still comes whole.
    @Test func aMultiChunkImagesSizeIsPassedOnAfterItsFirstChunk() async {
        let f = FakeImageFiles()
        let big = png + Data(repeating: 7, count: 300_000)
        f.files["/Users/example/proj/docs/plot.png"] = big
        f.sizes["/Users/example/proj/docs/plot.png"] = (1600, 900)
        // (width, height, chunks read when it came)
        var calls: [[Int]] = []
        let r = await read(model(f), "/Users/example/proj/docs/plot.png", sized: { w, h in calls.append([w, h, f.reads.count]) })
        #expect(calls == [[1600, 900, 1]])
        #expect(r == .image(big, mime: "image/png"))
        #expect(f.reads.count == 2)
        // An attachment read the same way.
        calls = []
        f.files["/Users/example/Desktop/shot.png"] = big
        f.sizes["/Users/example/Desktop/shot.png"] = (900, 1600)
        let a = await read(model(f), "/Users/example/Desktop/shot.png", attachment: true, cap: nil,
                           sized: { w, h in calls.append([w, h, f.reads.count]) })
        #expect(calls == [[900, 1600, 3]])
        #expect(a == .image(big, mime: "image/png"))
    }

    /// An image whose one chunk is its last: its bytes come with the size, so nothing is passed on.
    @Test func aOneChunkImagesSizeIsNotPassedOn() async {
        let f = FakeImageFiles()
        f.files["/Users/example/proj/docs/small.png"] = png
        f.sizes["/Users/example/proj/docs/small.png"] = (1600, 900)
        var calls = 0
        #expect(await read(model(f), "/Users/example/proj/docs/small.png", sized: { _, _ in calls += 1 }) == .image(png, mime: "image/png"))
        #expect(calls == 0)
    }

    /// A first chunk that states no size (another format, a header that does not read): nothing passed on.
    @Test func aFirstChunkWithoutASizePassesNothingOn() async {
        let f = FakeImageFiles()
        let big = png + Data(repeating: 7, count: 300_000)
        f.files["/Users/example/proj/docs/plot.png"] = big
        var calls = 0
        #expect(await read(model(f), "/Users/example/proj/docs/plot.png", sized: { _, _ in calls += 1 }) == .image(big, mime: "image/png"))
        #expect(f.reads.count == 2)
        #expect(calls == 0)
    }

    /// A Markdown image inside the workspace that no message attached: read in the workspace's scope.
    @Test func aWorkspaceImageIsReadInTheWorkspaceScope() async {
        let f = FakeImageFiles()
        f.files["/Users/example/proj/docs/shot.png"] = png
        #expect(await read(model(f), "/Users/example/proj/docs/shot.png") == .image(png, mime: "image/png"))
        #expect(f.reads.count == 1)
        #expect(f.reads[0].0 == .workspace("w1") && f.reads[0].1 == "docs/shot.png")
    }

    /// Outside the workspace (an image the agent made in /tmp): resolved as its link and read in the
    /// link scope at the canonical path, as a click on the link would; a read-only device is refused
    /// by the source, unread.
    @Test func aPathOutsideTheWorkspaceIsReadInTheLinkScope() async {
        let f = FakeImageFiles()
        f.files["/private/tmp/run/plot.png"] = png
        f.links["/tmp/run/plot.png"] = "/private/tmp/run/plot.png"
        #expect(await read(model(f), "/tmp/run/plot.png") == .image(png, mime: "image/png"))
        #expect(f.reads.count == 1)
        #expect(f.reads[0].0 == .link(terminalId: "t1", conversationId: "c1") && f.reads[0].1 == "/private/tmp/run/plot.png")
        // A symlink in the workspace that points out of it: read at its target, in the link scope.
        f.files["/Users/example/secret.png"] = png
        f.links["/Users/example/proj/out.png"] = "/Users/example/secret.png"
        #expect(await read(model(f), "/Users/example/proj/out.png") == .image(png, mime: "image/png"))
        #expect(f.reads[1].0 == .link(terminalId: "t1", conversationId: "c1") && f.reads[1].1 == "/Users/example/secret.png")
        // A read-only device: the source's own refusal.
        f.viewOnly = true
        f.reads = []
        #expect(await read(model(f), "/tmp/run/plot.png") == .failed("outside_workspace"))
        #expect(f.reads.isEmpty)
    }

    /// An SVG is text the source types `image/svg+xml`: read whole as an image of that type.
    @Test func anSVGIsReadAsAnImage() async {
        let f = FakeImageFiles()
        let svg = Data(#"<svg xmlns="http://www.w3.org/2000/svg"><script>x()</script></svg>"#.utf8)
        f.files["/private/tmp/run/chart.svg"] = svg
        #expect(await read(model(f), "/private/tmp/run/chart.svg") == .image(svg, mime: "image/svg+xml"))
    }

    /// A file that is not an image (text without an image type): one chunk read, then `not_image`.
    @Test func aFileThatIsNotAnImageIsNotReadOn() async {
        let f = FakeImageFiles()
        f.files["/Users/example/notes.txt"] = Data(repeating: 0x61, count: 600_000)
        #expect(await read(model(f), "/Users/example/notes.txt") == .failed("not_image"))
        #expect(f.reads.count == 1)
    }

    /// Another workspace than the pane's: read in that workspace's scope.
    @Test func anotherWorkspaceThanThePanesIsReadInItsScope() async {
        let f = FakeImageFiles()
        f.files["/Users/example/proj/a.png"] = png
        #expect(await read(model(f), "/Users/example/proj/a.png", workspace: "w2") == .image(png, mime: "image/png"))
        #expect(f.reads[0].0 == .workspace("w1"))
    }

    /// An attachment of this conversation: its own path in the link scope, wherever it lies.
    @Test func anAttachmentIsReadInTheLinkScope() async {
        let f = FakeImageFiles()
        f.files["/Users/example/Desktop/pic.png"] = png
        #expect(await read(model(f), "/Users/example/Desktop/pic.png", attachment: true, cap: nil) == .image(png, mime: "image/png"))
        #expect(f.resolves.isEmpty)
        #expect(f.reads[0].0 == .link(terminalId: "t1", conversationId: "c1"))
    }

    /// Larger than the thumbnail cap: not read at all; over the read limit: too large as well.
    @Test func overTheCapIsTooLargeWithoutReading() async {
        let f = FakeImageFiles()
        f.files["/Users/example/proj/big.png"] = Data(count: 5 << 20)
        #expect(await read(model(f), "/Users/example/proj/big.png") == .tooLarge)
        #expect(f.reads.isEmpty)
        f.files["/Users/example/huge.png"] = Data(count: 11 << 20)
        #expect(await read(model(f), "/Users/example/huge.png", attachment: true, cap: nil) == .tooLarge)
    }

    @Test func missingIsNotFound() async {
        let f = FakeImageFiles()
        #expect(await read(model(f), "/Users/example/proj/gone.png") == .failed("not_found"))
    }

    /// The session knows which paths its loaded items attach.
    @Test func theSessionKnowsItsAttachedPaths() {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "claude", generation: "g1", revision: "1")
        let items = [
            "i1": #"{"id":"i1","kind":"message","role":"user","blocks":[{"type":"image","path":"/Users/example/Desktop/pic.png"},{"type":"text","text":"see"}]}"#,
            "i2": #"{"id":"i2","kind":"message","role":"assistant","blocks":[{"type":"text","text":"![x](/Users/example/proj/a.png) \"path\""}]}"#,
        ]
        fake.itemJSON = items
        fake.stamps = ["i1": "1", "i2": "1"]
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        s.refresh()
        #expect(s.isAttached("/Users/example/Desktop/pic.png"))
        #expect(!s.isAttached("/Users/example/proj/a.png"))
        fake.stamps = ["i2": "1"]
        s.refresh()
        #expect(!s.isAttached("/Users/example/Desktop/pic.png"))
    }

    /// A tool result's image named only by its file (an image the agent viewed) is read as a
    /// message's path image is; the call's other paths (what it read, its locations) are not.
    @Test func aToolResultsImageFileIsAttached() {
        let fake = FakeConversation()
        fake.head = ConversationHeaderValue(conversationId: "c", agentKind: "codex", generation: "g1", revision: "1")
        fake.itemJSON = [
            "t1": #"{"id":"t1","kind":"tool_call","call_id":"k1","name":"view_image","tool_kind":"read","state":"succeeded","display":{"type":"read","path":"/Users/example/proj/shot.png","media":"image"},"locations":[{"path":"/Users/example/proj/loc.png"}],"images":[{"path":"/Users/example/Desktop/viewed.png"},{"content":{"id":"c1","version":"g","size":70},"mime":"image/png"}]}"#,
            "t2": #"{"id":"t2","kind":"tool_call","call_id":"k2","name":"Read","tool_kind":"read","state":"succeeded","display":{"type":"read","path":"/Users/example/other.png","media":"image"}}"#,
        ]
        fake.stamps = ["t1": "1", "t2": "1"]
        let s = ChatSession(machineId: "m", conversationId: "c", handle: fake)
        s.refresh()
        #expect(s.isAttached("/Users/example/Desktop/viewed.png"))
        for p in ["/Users/example/proj/shot.png", "/Users/example/proj/loc.png", "/Users/example/other.png"] { #expect(!s.isAttached(p), "\(p)") }
        #expect(ChatSession.attachedPaths(itemJSON: fake.itemJSON["t2"]!) == nil)
        // An item gone: its image no longer is.
        fake.stamps = ["t2": "1"]
        s.refresh()
        #expect(!s.isAttached("/Users/example/Desktop/viewed.png"))
    }

    /// An image's data URL is labelled by its real type: its bytes', else the `image/…` type its block declares.
    @Test func anImageIsLabelledByItsRealType() {
        let jpeg = Data([0xFF, 0xD8, 0xFF, 0xE0, 0, 0x10])
        let gif = Data("GIF89a".utf8)
        let webp = Data("RIFF\u{0}\u{0}\u{0}\u{0}WEBPVP8 ".utf8)
        let other = Data([0, 0, 0, 0x18, 0x66, 0x74, 0x79, 0x70, 0x68, 0x65, 0x69, 0x63])
        #expect(MessageImage.mime(png, declared: nil) == "image/png")
        #expect(MessageImage.mime(jpeg, declared: nil) == "image/jpeg")
        #expect(MessageImage.mime(gif, declared: "image/gif") == "image/gif")
        #expect(MessageImage.mime(webp, declared: nil) == "image/webp")
        // The bytes win over a wrong declaration.
        #expect(MessageImage.mime(jpeg, declared: "image/png") == "image/jpeg")
        // Bytes it does not know: the block's type, when it is an image type.
        #expect(MessageImage.mime(other, declared: "image/HEIC") == "image/heic")
        #expect(MessageImage.mime(other, declared: "image/svg+xml") == "image/svg+xml")
        for bad in [nil, "text/html", "image/", "image/png;base64,AAAA", "image/png\"><x"] {
            #expect(MessageImage.mime(other, declared: bad) == "application/octet-stream", "\(String(describing: bad))")
        }
    }
}
