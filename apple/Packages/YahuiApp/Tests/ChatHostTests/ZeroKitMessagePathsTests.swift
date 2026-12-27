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
/// a path it holds resolves under `/work` at the size it states, and reads as the same picture when it is a picture,
/// as text otherwise; any other path is not found.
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
        guard let file = found[link] else { throw FilesError(code: "not_found") }
        let scope = FileScope.link(terminalId: terminalId, conversationId: conversationId), path = "/work/" + link
        return ResolvedFile(root: FileRoot(scope: scope, dir: nil), scope: scope, path: path, absolute: path,
                            stat: FileStat(kind: "file", size: file.size, revision: "r1"))
    }
    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                   revision: String?) async throws -> FileChunk {
        guard let file = found[String(path.dropFirst("/work/".count))] else { throw FilesError(code: "not_found") }
        guard file.kind == "image" else {
            return FileChunk(root: FileRoot(scope: scope, dir: nil), path: path, kind: "text", mime: "text/plain", size: 4, revision: "r1",
                             offset: 0, nextOffset: 4, eof: true, text: "text")
        }
        return FileChunk(root: FileRoot(scope: scope, dir: nil), path: path, kind: "image", mime: "image/png", size: UInt64(Self.png.count),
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
        let clip = try #require(tiles.first { $0.id == "img:a1:1:1" })
        #expect(clip.label == "clip.mp4")
        #expect(clip.rectPt.width == clip.rectPt.height, "a written path's tile is a square, its file name on one line: \(clip.rectPt)")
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

    /// A Markdown image names a file, and is drawn by what the file is: a video as its tile in the image's place, a
    /// text file as a link, a picture as before; a file that does not exist keeps its failure box, and a picture that
    /// exists but cannot be shown opens as its file from a box as wide as its words need, its reason whole.
    static let imagesText = """
        The cut:

        ![The full cut, 87.5 s, 1080p60, with music](tiles/z-cut.mp4)

        ![The notes](tiles/z-notes.txt)

        ![The first cut, the one before the music was added](tiles/z-gone.mp4)

        ![The poster of the full cut at the size it was printed at](tiles/z-big.png)

        ![After](tiles/z-after.png)
        """
    static let imagesFound = [CheckedPath(link: "tiles/z-cut.mp4", kind: "video", size: 9000), CheckedPath(link: "tiles/z-notes.txt", kind: "text", size: 40),
                              CheckedPath(link: "tiles/z-big.png", kind: "image", size: ZeroKitMessagePaths.pictureCap + 1),
                              CheckedPath(link: "tiles/z-after.png", kind: "image", size: 4096)]

    @Test func anImageIsDrawnByWhatItsFileIs() async throws {
        let f = try Fixture(text: Self.imagesText, found: Self.imagesFound)
        let hits = try await f.settle { hits in
            hits.contains { $0.id == "img:a1:1:0" } && hits.contains { $0.id == "img:a1:4" } && hits.contains { $0.id == "img:a1:5" && $0.role == .image }
        }
        #expect(f.files.asked.first == ["tiles/z-cut.mp4", "tiles/z-notes.txt", "tiles/z-gone.mp4", "tiles/z-big.png", "tiles/z-after.png"],
                "the images' files asked about in the order written: \(f.files.asked)")

        let video = try #require(hits.first { $0.id == "img:a1:1:0" }, "the video as a tile in the image's place")
        #expect(video.role == .link && video.label == "The full cut, 87.5 s, 1080p60, with music", "labelled with the alt text")
        #expect(video.rectPt.width > 70 && video.rectPt.height > video.rectPt.width + 8 && video.rectPt.height < video.rectPt.width + 20,
                "its name on two lines: the tile is taller than a square by a line: \(video.rectPt)")
        #expect(f.controller.actionLinks[video.id] == "tiles/z-cut.mp4", "it opens the video as a written path's tile does")
        #expect(!hits.contains { $0.id.hasPrefix("img:a1:6") }, "no second tile of it under the message")

        let link = try #require(hits.first { $0.id.hasPrefix("link:") && $0.label == "The notes" }, "the text file as a link")
        #expect(f.controller.actionLinks[link.id] == "tiles/z-notes.txt")

        #expect(!hits.contains { $0.id == "img:a1:3" }, "a file that does not exist: its failure box opens nothing")

        let big = try #require(hits.first { $0.id == "img:a1:4" })
        #expect(f.controller.actionLinks[big.id] == "tiles/z-big.png", "a picture too large to show opens as its file")
        #expect(big.rectPt.width > CGFloat(ZeroKitChatController.imagePlaceholderW) && big.rectPt.width < 700,
                "its box as wide as its words need: \(big.rectPt)")

        #expect(hits.first { $0.id == "img:a1:5" }?.label == "After", "a picture as before")
        #expect(f.controller.mediaEntries().map(\.id) == ["img:a1:3", "img:a1:4", "img:a1:5"], "the viewer pages over images, not the video or the link")
        _ = try f.frame(shot: "image-files-mac-light")

        // The name's lines: the alt text on two, the second cut at its end; a short alt text and a file name on one.
        let atlas = try #require(f.controller.lastAtlas)
        typealias T = ZeroKitMarkdown.PathTile
        let two = ZeroKitChatController.pathTileName(T(link: "tiles/z-cut.mp4", isVideo: true, label: "The full cut, 87.5 s, 1080p60, with music"),
                                                     side: 96, atlas: atlas)
        #expect(two.count == 2 && two[0].hasPrefix("The full") && two[1].hasSuffix("…"), "\(two)")
        #expect(ZeroKitChatController.pathTileName(T(link: "tiles/z-cut.mp4", isVideo: true, label: "The cut"), side: 96, atlas: atlas) == ["The cut"])
        #expect(ZeroKitChatController.pathTileName(T(link: "tiles/the-full-cut-with-music-at-full-size.mp4", isVideo: true), side: 96, atlas: atlas)
                == ["the-full-cut-with-music-at-full-size.mp4"], "a written path's file name stays one line")
    }

    @Test func aFailureBoxShortensTheAltTextAndKeepsTheReason() {
        let alt = String(repeating: "The first cut, before the music ", count: 3), reason = "No longer available"
        let narrow = ZeroKitChatController.imageFailureLine(alt: alt, reason: reason, maxWidthPt: 300, atlas: nil)
        #expect(narrow.boxW == 300 && narrow.tail == " · No longer available")
        #expect(abs(narrow.nameW + Float(narrow.tail.count) * 6.5 + 20 - 300) < 0.01, "the alt text takes what the reason leaves: \(narrow)")
        let wide = ZeroKitChatController.imageFailureLine(alt: "Cut", reason: reason, maxWidthPt: 600, atlas: nil)
        #expect(wide.boxW == ZeroKitChatController.imagePlaceholderW && wide.nameW == 3 * 6.5, "short words: the placeholder's width, all of them")
        #expect(ZeroKitChatController.imageFailureLine(alt: "", reason: reason, maxWidthPt: 600, atlas: nil).name == "Image")
    }

    @Test func theParserMarksCodeSpansAndProseButNotCodeBlocksOrLinks() {
        let blocks = ZeroKitMarkdown.parse("See `tiles/a.png` and tiles/b.png.\n\n```\ntiles/c.png\n```\n\n[x](tiles/d.png) `w1:t2:p3`")
        #expect(ZeroKitMessagePaths.links(in: blocks) == ["tiles/a.png", "tiles/b.png"])
        let none = ZeroKitMarkdown.parse("See `tiles/a.png`", allowHerdr: false)
        #expect(ZeroKitMessagePaths.links(in: none).isEmpty, "only where written references are allowed")
    }
}
#endif
