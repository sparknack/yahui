#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import DesignSystem
import Foundation
import ImageIO
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A machine's files for the paths of a message: `files.check` answers what `found` holds (and records each request);
/// any path resolves under `/work` and reads as the same picture.
final class PathFiles: FilesAPI, @unchecked Sendable {
    private let lock = NSLock()
    private let found: [String: CheckedPath]
    private var requests: [[String]] = []
    var asked: [[String]] { lock.withLock { requests } }

    init(_ found: [CheckedPath]) { self.found = Dictionary(uniqueKeysWithValues: found.map { ($0.link, $0) }) }

    static let png: Data = {
        let w = 240, h = 160
        let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: w * 4, space: CGColorSpaceCreateDeviceRGB(),
                            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
        ctx.setFillColor(CGColor(red: 0.93, green: 0.95, blue: 0.98, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
        for i in 0..<6 {
            ctx.setFillColor(CGColor(red: 0.25 + 0.1 * CGFloat(i), green: 0.55, blue: 0.85, alpha: 1))
            ctx.fill(CGRect(x: 12 + i * 37, y: 20 + (i % 2) * 40, width: 30, height: 90))
        }
        let out = NSMutableData()
        let dest = CGImageDestinationCreateWithData(out, "public.png" as CFString, 1, nil)!
        CGImageDestinationAddImage(dest, ctx.makeImage()!, nil)
        CGImageDestinationFinalize(dest)
        return out as Data
    }()

    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }
    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                      conversationId: String?) async throws -> ResolvedFile {
        let scope = FileScope.link(terminalId: terminalId, conversationId: conversationId), path = "/work/" + link
        return ResolvedFile(root: FileRoot(scope: scope, dir: nil), scope: scope, path: path, absolute: path,
                            stat: FileStat(kind: "file", size: UInt64(Self.png.count), revision: "r1"))
    }
    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                   revision: String?) async throws -> FileChunk {
        FileChunk(root: FileRoot(scope: scope, dir: nil), path: path, kind: "image", mime: "image/png", size: UInt64(Self.png.count),
                  revision: "r1", offset: 0, nextOffset: UInt64(Self.png.count), eof: true, data: Self.png)
    }
    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }
    func filesCheck(machineId: String, links: [String], workspaceId: String?, terminalId: String?,
                    conversationId: String?) async -> [CheckedPath] {
        lock.withLock { requests.append(links) }
        return links.compactMap { found[$0] }
    }
}

/// Written paths in the ZeroKit chat: plain text until the machine says they exist, then links where they stand;
/// verified pictures and videos as tiles under the message (none twice, at most six places, "+N"). The client library's
/// candidate rule is stood in for by one that takes only paths under `tiles/`, so no other suite's text is touched.
@Suite("ZeroKit message paths", .serialized)
@MainActor
struct ZeroKitMessagePathsTests {
    static let rule: @Sendable (String, Bool) -> [PathCandidate] = { text, codeSpan in
        let ns = text as NSString
        if codeSpan { return text.hasPrefix("tiles/") ? [PathCandidate(start: 0, length: ns.length, link: text)] : [] }
        let re = try! NSRegularExpression(pattern: #"(?<![\w/])tiles/[\w./-]*\w"#)
        return re.matches(in: text, range: NSRange(location: 0, length: ns.length)).map {
            PathCandidate(start: $0.range.location, length: $0.range.length, link: ns.substring(with: $0.range))
        }
    }

    init() { MessagePaths.candidates = Self.rule }

    @MainActor final class Fixture {
        let files: PathFiles
        let model = AppModel(storage: MemoryStorage())
        let controller: ZeroKitChatController
        let canvas: ZeroKitCanvasView

        init(text: String, found: [CheckedPath]) throws {
            files = PathFiles(found)
            model.filesOverride = files
            controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
            controller.theme = Theme.system(for: .light)
            let item: [String: Any] = [
                "id": "a1", "position": "100", "revision": "1", "kind": "assistant_message",
                "blocks": [["type": "text", "body": ["text": text]]]
            ]
            let json = String(decoding: try JSONSerialization.data(withJSONObject: item), as: UTF8.self)
            controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Paths"}}"#, upserts: [json], removed: []))
            canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 720, height: 600)))
            canvas.isLightMode = true
            canvas.controller = controller
            controller.canvasView = canvas
            canvas.layoutSubtreeIfNeeded()
            controller.isAutoFollow = false
            controller.scroll.snapTo(0)
        }

        /// The hit regions of one frame (`shot`: also as a PNG into `YAHUI_PATH_SHOTS_DIR` when set).
        func frame(shot: String? = nil) throws -> [HitRegion] {
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            if let shot, let dir = ProcessInfo.processInfo.environment["YAHUI_PATH_SHOTS_DIR"], !dir.isEmpty,
               let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: dir).appendingPathComponent(shot + ".png") as CFURL,
                                                          "public.png" as CFString, 1, nil) {
                CGImageDestinationAddImage(dest, snap.image, nil)
                CGImageDestinationFinalize(dest)
            }
            return snap.scene.hitRegions
        }

        func links(_ hits: [HitRegion]) -> Set<String> { Set(hits.filter { $0.id.hasPrefix("link:") }.compactMap(\.label)) }

        /// Frames until `done` holds for one (at most about two seconds).
        func settle(_ done: ([HitRegion]) -> Bool) async throws -> [HitRegion] {
            var hits = try frame()
            for _ in 0..<100 where !done(hits) {
                try await Task.sleep(for: .milliseconds(20))
                hits = try frame()
            }
            return hits
        }
    }

    static let text = "The picture is `tiles/after.png`, the clip tiles/clip.mp4, and tiles/gone.txt is gone; `tiles/src` is a folder."
    static let found = [CheckedPath(link: "tiles/after.png", kind: "image", size: 4096), CheckedPath(link: "tiles/clip.mp4", kind: "video", size: 9000),
                        CheckedPath(link: "tiles/src", kind: "dir", size: 0)]

    @Test func aPathIsALinkOnceItsMachineSaysItExists() async throws {
        let f = try Fixture(text: Self.text, found: Self.found)
        let first = try f.frame()
        #expect(f.links(first).isEmpty, "nothing verified yet: plain text")
        #expect(!first.contains { $0.id.hasPrefix("img:a1:") }, "no tiles yet")

        let hits = try await f.settle { f.links($0).count == 2 }
        #expect(f.links(hits) == ["tiles/after.png", "tiles/clip.mp4"], "a missing file and a folder stay text: \(f.links(hits))")
        #expect(f.files.asked == [["tiles/after.png", "tiles/clip.mp4", "tiles/gone.txt", "tiles/src"]], "one check, in the order written")
        let link = try #require(hits.first { $0.id.hasPrefix("link:") && $0.label == "tiles/after.png" })
        #expect(f.controller.actionLinks[link.id] == "tiles/after.png", "opened as an explicit link to it")

        // The picture and the video as tiles under the message: the picture once read is a picture of the viewer.
        let tiles = try await f.settle { $0.contains { $0.id == "img:a1:1:0" && $0.role == .image } }
        #expect(tiles.first { $0.id == "img:a1:1:0" }?.role == .image)
        #expect(tiles.first { $0.id == "img:a1:1:1" }?.label == "clip.mp4")
        #expect(f.controller.actionLinks["img:a1:1:1"] == "tiles/clip.mp4", "the video's tile opens its link (the player)")
        #expect(f.controller.mediaEntries().map(\.id) == ["img:a1:1:0"], "the viewer pages over the picture")
        _ = try f.frame(shot: "paths-mac-light")
    }

    @Test func askedOncePerShowingAndAMissingPathAgainWhenShownAgain() async throws {
        let f = try Fixture(text: Self.text, found: Self.found)
        _ = try await f.settle { f.links($0).count == 2 }
        _ = try f.frame()
        #expect(f.files.asked.count == 1, "asked once while the message stays shown: \(f.files.asked)")
        let row = try #require(f.controller.cachedRows.first { $0.entry.id == "a1" })
        f.controller.askShownPaths([])
        f.controller.askShownPaths([row])
        try await Task.sleep(for: .milliseconds(50))
        #expect(f.files.asked.count == 2 && f.files.asked.last == ["tiles/gone.txt"], "shown again: only the missing one: \(f.files.asked)")
    }

    @Test func morePicturesThanPlacesEndInAPlusTile() async throws {
        let names = (1...8).map { "tiles/p\($0).png" }
        let f = try Fixture(text: names.map { "`\($0)`" }.joined(separator: " "),
                            found: names.map { CheckedPath(link: $0, kind: "image", size: 2048) })
        let hits = try await f.settle { $0.contains { $0.id == "img:a1:1:more" } }
        #expect((0..<5).allSatisfy { i in hits.contains { $0.id == "img:a1:1:\(i)" } }, "five tiles")
        #expect(!hits.contains { $0.id == "img:a1:1:5" })
        #expect(hits.first { $0.id == "img:a1:1:more" }?.label == "+3")
        var opened: String?
        f.controller.onPresentMedia = { entries, i in opened = entries[i].id }
        f.controller.handleAction(id: "img:a1:1:more", pointPt: .zero, modifiers: [], clickCount: 1)
        #expect(opened == "img:a1:1:5", "the first hidden picture in the viewer")
    }

    @Test func tilesForVerifiedPicturesAndVideosOnly() {
        typealias M = ZeroKitMarkdown
        func path(_ link: String) -> M.InlineNode { .text(link, M.InlineStyle(isCode: true, target: .path(link: link))) }
        let blocks: [M.Block] = [
            .paragraph(inlines: [path("tiles/a.png:3"), .text(" and ", .plain), path("tiles/b.png"), path("tiles/c.mp4"), path("tiles/d.png"),
                                 path("tiles/e.txt"), path("tiles/big.png"), path("tiles/a.png"), path("tiles/f"), path("tiles/s.wav")]),
            .image(source: .localPath(path: "./tiles/b.png", mime: nil, name: nil), alt: "b"),
        ]
        let rows: [(String, String, UInt64)] = [
            ("tiles/a.png:3", "image", 10), ("tiles/b.png", "image", 10), ("tiles/c.mp4", "video", 10), ("tiles/d.png", "image", 10),
            ("tiles/e.txt", "text", 10), ("tiles/big.png", "image", ZeroKitMessagePaths.pictureCap + 1), ("tiles/a.png", "image", 10),
            ("tiles/f", "dir", 0), ("tiles/s.wav", "audio", 10),
        ]
        let kinds = Dictionary(uniqueKeysWithValues: rows.map { ($0.0, CheckedPath(link: $0.0, kind: $0.1, size: $0.2)) })
        let tiles = ZeroKitMessagePaths.tiles(blocks: blocks, shownPaths: ["tiles/d.png"], verified: { kinds[$0] })
        #expect(tiles == [M.PathTile(link: "tiles/a.png:3", isVideo: false), M.PathTile(link: "tiles/c.mp4", isVideo: true)],
                "not the image the message shows, not its attachment, not text, a folder, audio, a picture over the cap, nor a file twice")
        #expect(tiles.first?.path == "tiles/a.png")
        #expect(ZeroKitMessagePaths.tiles(blocks: blocks, shownPaths: [], verified: { _ in nil }).isEmpty, "nothing verified: no tiles")

        #expect(M.PathTile.withoutSuffix("src/main.rs:12:3") == "src/main.rs")
        #expect(M.PathTile.withoutSuffix("src/main.rs:12") == "src/main.rs")
        #expect(M.PathTile.withoutSuffix("a:b") == "a:b")
        let many = (1...40).map { path("tiles/n\($0).txt") }
        #expect(ZeroKitMessagePaths.links(in: [.paragraph(inlines: many)]).count == MessagePaths.perMessage)
    }

    @Test func theParserMarksCodeSpansAndProseButNotCodeBlocksOrLinks() {
        let blocks = ZeroKitMarkdown.parse("See `tiles/a.png` and tiles/b.png.\n\n```\ntiles/c.png\n```\n\n[x](tiles/d.png) `w1:t2:p3`")
        #expect(ZeroKitMessagePaths.links(in: blocks) == ["tiles/a.png", "tiles/b.png"])
        let none = ZeroKitMarkdown.parse("See `tiles/a.png`", allowHerdr: false)
        #expect(ZeroKitMessagePaths.links(in: none).isEmpty, "only where written references are allowed")
    }
}
#endif
