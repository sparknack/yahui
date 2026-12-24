#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import DesignSystem
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A user's message is drawn as it was typed: each line break starts a line, a blank line keeps a line's height
/// (at the start and inside; the break ending the text adds none), spaces stay, long lines still wrap. The same
/// for the record's message and the sent bubble before it, which measure the same.
@Suite("ZeroKit user message line breaks", .serialized)
@MainActor
struct ZeroKitUserBreaksTests {
    /// A text line of a user's bubble, its paragraph's top room, the gap between two paragraphs, the text's top inset
    /// and the bubble's padding above and below.
    static let lineH: Float = 19.5
    static let paraTop: Float = 3
    static let paraGap: Float = 2
    static let textTop: Float = 10
    static let pad: Float = 20

    /// A bubble of `lines` text lines in one paragraph per entry of `paragraphs`.
    static func bubbleH(_ paragraphs: [Int]) -> Float {
        paragraphs.reduce(0) { $0 + paraTop + Float($1) * lineH } + Float(paragraphs.count - 1) * paraGap + pad
    }

    static func userItem(_ id: String, _ texts: [String]) -> String {
        let obj: [String: Any] = ["id": id, "position": "500", "revision": "1", "kind": "user_message",
                                  "blocks": texts.map { ["type": "text", "body": ["text": $0]] }]
        return String(data: try! JSONSerialization.data(withJSONObject: obj), encoding: .utf8)!
    }

    @MainActor final class Harness {
        let c = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let canvas: ZeroKitCanvasView
        let viewport: CGSize
        var now: CFTimeInterval = 1000
        var hits: [HitRegion] = []

        init(width: CGFloat = 720, height: CGFloat = 1100) throws {
            viewport = CGSize(width: width, height: height)
            c.theme = Theme.system(for: .light)
            c.showMessageTimes = false
            c.applyPush(.apply(headerJSON: ZeroKitOutboxRowsTests.header(working: false), upserts: [], removed: []))
            canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
            canvas.isLightMode = true
            canvas.controller = c
            c.canvasView = canvas
            canvas.layoutSubtreeIfNeeded()
            c.snapToLatest()
        }

        /// The message as the record shows it (`recorded`), else as a bubble sent from the box; its row's id.
        static func message(_ texts: [String], recorded: Bool, width: CGFloat = 720) throws -> (Harness, String) {
            let h = try Harness(width: width)
            if recorded {
                h.c.applyPush(.apply(headerJSON: ZeroKitOutboxRowsTests.header(working: false), upserts: [userItem("u1", texts)], removed: []))
                return (h, "u1")
            }
            return (h, h.c.beginSend(texts.joined(separator: "\n\n"), attachments: []))
        }

        func draw(shot: String? = nil) throws {
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2)
            for _ in 0..<90 { _ = c.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now); now += 1.0 / 60.0 }
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2)
            hits = snap.scene.hitRegions
            if let shot { save(snap.image, shot) }
        }

        func bubble(_ id: String) throws -> CGRect { try #require(hits.first { $0.id == "msg:\(id)" }, "the bubble of \(id)").rectPt }

        /// Row `id`'s drawn text lines: their text and top from the bubble's top.
        func lines(_ id: String) throws -> [(text: String, y: Float)] {
            let top = Float(try bubble(id).minY)
            return c.textSelection.lines.filter { $0.blockID == id }.sorted { $0.rectPt.minY < $1.rectPt.minY }
                .map { ($0.text, Float($0.rectPt.minY) - top) }
        }

        func open(_ id: String) throws {
            c.handleAction(id: "user-more:\(id)", pointPt: .zero, modifiers: [], clickCount: 1)
            try draw()
        }

        /// The picture cut to the bubble's band, saved when `YAHUI_BREAKS_SHOTS_DIR` is set.
        private func save(_ image: CGImage, _ name: String) {
            guard let dir = ProcessInfo.processInfo.environment["YAHUI_BREAKS_SHOTS_DIR"], !dir.isEmpty else { return }
            let s = CGFloat(image.height) / viewport.height
            let band = hits.filter { $0.id.hasPrefix("msg:") }.map(\.rectPt).reduce(CGRect.null) { $0.union($1) }
            let cut = band.isNull ? CGRect(origin: .zero, size: viewport) : band.insetBy(dx: -12, dy: -12).intersection(CGRect(origin: .zero, size: viewport))
            let px = CGRect(x: 0, y: cut.minY * s, width: CGFloat(image.width), height: cut.height * s).integral
            guard let part = image.cropping(to: px),
                  let ctx = CGContext(data: nil, width: part.width, height: part.height, bitsPerComponent: 8, bytesPerRow: 0,
                                      space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
            ctx.setFillColor(CGColor(red: 1, green: 1, blue: 1, alpha: 1))
            ctx.fill(CGRect(x: 0, y: 0, width: part.width, height: part.height))
            ctx.draw(part, in: CGRect(x: 0, y: 0, width: part.width, height: part.height))
            guard let flat = ctx.makeImage(), let png = ZeroKitRichBlockRasterizer.encodePNG(flat) else { return }
            try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
            try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
        }
    }

    struct Case: CustomStringConvertible {
        let name: String
        let texts: [String]
        /// The drawn lines' texts and their line number in the bubble's single paragraph (lines of a later text
        /// block are numbered on from the earlier ones).
        let lines: [(String, Int)]
        /// Text lines per paragraph (one paragraph: text blocks in a row read as one text with a blank line between).
        let paragraphs: [Int]
        let plain: String
        var description: String { name }
    }

    static let cases: [Case] = [
        Case(name: "1-one-break", texts: ["First line\nSecond line"],
             lines: [("First line", 0), ("Second line", 1)], paragraphs: [2], plain: "First line\nSecond line"),
        Case(name: "2a-one-blank", texts: ["First paragraph\n\nSecond paragraph"],
             lines: [("First paragraph", 0), ("Second paragraph", 2)], paragraphs: [3], plain: "First paragraph\n\nSecond paragraph"),
        Case(name: "2b-three-blank", texts: ["One\n\n\n\nTwo"],
             lines: [("One", 0), ("Two", 4)], paragraphs: [5], plain: "One\n\n\n\nTwo"),
        Case(name: "3a-edges", texts: ["\nMiddle line\n"],
             lines: [("Middle line", 1)], paragraphs: [2], plain: "\nMiddle line\n"),
        Case(name: "3b-space-line", texts: ["Before\n   \nAfter"],
             lines: [("Before", 0), ("   ", 1), ("After", 2)], paragraphs: [3], plain: "Before\n   \nAfter"),
        Case(name: "4-spaces", texts: ["Steps:\n  - first\n    nested   code"],
             lines: [("Steps:", 0), ("  - first", 1), ("    nested   code", 2)], paragraphs: [3], plain: "Steps:\n  - first\n    nested   code"),
        Case(name: "6-crlf", texts: ["Alpha\r\nBeta\r\n\r\nGamma"],
             lines: [("Alpha", 0), ("Beta", 1), ("Gamma", 3)], paragraphs: [4], plain: "Alpha\nBeta\n\nGamma"),
        Case(name: "7-blocks", texts: ["Block one\nline two", "Block two"],
             lines: [("Block one", 0), ("line two", 1), ("Block two", 3)], paragraphs: [4], plain: "Block one\nline two\n\nBlock two"),
    ]

    /// Each case, recorded and sent: its lines where they were typed, the bubble's height, the copied text, and the
    /// two forms measure the same. Before: every line was its own paragraph (5 points more between lines), blank
    /// lines were dropped, a "\r" stayed at a line's end, and the plain copy put a blank line after every line.
    @Test(arguments: cases)
    func aMessageKeepsItsLines(_ k: Case) throws {
        var measured: [(Float, [Float])] = []
        for recorded in [true, false] {
            let (h, id) = try Harness.message(k.texts, recorded: recorded)
            try h.draw(shot: "\(k.name)-\(recorded ? "recorded" : "sent")")
            let drawn = try h.lines(id)
            let bubble = try h.bubble(id)
            let form = recorded ? "recorded" : "sent"
            print("\(k.name) \(form): bubble \(bubble.height), lines \(drawn.map { "\($0.text.debugDescription)@\($0.y)" })")
            #expect(drawn.map(\.text) == k.lines.map(\.0), "\(form) texts")
            // Lines of a later text block sit one paragraph gap and top room lower.
            var blockStart = 0, extra: Float = 0
            let want = k.lines.map { line -> Float in
                var used = 0
                for (b, n) in k.paragraphs.enumerated() {
                    if line.1 < used + n { blockStart = b; break }
                    used += n
                }
                extra = Float(blockStart) * (Self.paraTop + Self.paraGap)
                return Self.textTop + extra + Float(line.1) * Self.lineH
            }
            #expect(drawn.map(\.y) == want, "\(form) line tops")
            #expect(Float(bubble.height) == Self.bubbleH(k.paragraphs), "\(form) bubble height")
            if recorded {
                let copied = try #require(h.c.messageCopyBodies["msg:\(id)"])
                #expect(copied.plain == k.plain, "the plain copy: \(copied.plain.debugDescription)")
                #expect(copied.markdown == k.texts.joined(separator: "\n\n"), "the Markdown copy")
            }
            measured.append((Float(bubble.height), drawn.map(\.y)))
        }
        #expect(measured[0] == measured[1], "the sent bubble measures as the recorded message")
    }

    /// A line longer than the bubble still wraps, and the break after it starts the next line under the wrapped part.
    @Test func aLongLineWrapsAndTheBreakStillStartsALine() throws {
        let long = Array(repeating: "wrap", count: 60).joined(separator: " ")
        let (h, id) = try Harness.message(["\(long)\nNext"], recorded: true, width: 520)
        try h.draw(shot: "8-wrap-recorded")
        let drawn = try h.lines(id)
        #expect(drawn.count >= 3, "\(drawn.map(\.text))")
        #expect(drawn.last?.text == "Next")
        #expect(drawn.map(\.y) == drawn.indices.map { Self.textTop + Float($0) * Self.lineH })
    }

    static let prose = ["Plain prose one", "plain prose two"]
    /// A long message that looks like Markdown: a heading, a list, a fenced block, prose lines broken by single breaks.
    static let markdownLong = (["# Plan", "", prose[0], prose[1], "", "- first item", "- second item", "", "```", "let x = 1", "```", ""]
        + (1...14).map { "line \($0)" }).joined(separator: "\n")
    static let plainLong = (1...24).map { $0 % 6 == 0 ? "" : "row \($0)" }.joined(separator: "\n")

    /// A long Markdown message, folded and opened: its forms stay (heading, list, code), and a single break between
    /// prose lines is still a line break. Before: "Plain prose one plain prose two" was one line.
    @Test func aLongMarkdownMessageKeepsItsBreaks() throws {
        for recorded in [true, false] {
            let form = recorded ? "recorded" : "sent"
            let (h, id) = try Harness.message([Self.markdownLong], recorded: recorded)
            try h.draw(shot: "5a-markdown-folded-\(form)")
            for open in [false, true] {
                if open { try h.open(id); try h.draw(shot: "5a-markdown-open-\(form)") }
                let drawn = try h.lines(id)
                print("5a \(form) open=\(open): \(drawn.map { "\($0.text.debugDescription)@\($0.y)" })")
                let texts = drawn.map(\.text)
                #expect(texts.contains("Plan") && texts.contains { $0.hasSuffix("first item") }, "\(form) forms: \(texts)")
                if open { #expect(texts.contains("let x = 1"), "\(form) the code: \(texts)") }
                let one = try #require(drawn.first { $0.text == Self.prose[0] }, "\(form) open=\(open): \(texts)")
                let two = try #require(drawn.first { $0.text == Self.prose[1] }, "\(form) open=\(open): \(texts)")
                #expect(two.y - one.y == Self.lineH, "\(form): the break is a line break")
                if open { #expect(texts.contains("line 14")) }
            }
            if recorded {
                let copied = try #require(h.c.messageCopyBodies["msg:\(id)"])
                #expect(copied.markdown == Self.markdownLong)
            }
        }
    }

    /// A long message that does not look like Markdown, folded (its first lines) and opened: every line, blank ones
    /// with their height. Before: blank lines were dropped and every line was 5 points further down.
    @Test func aLongPlainMessageKeepsItsBlankLines() throws {
        let rows = Self.plainLong.components(separatedBy: "\n")
        for recorded in [true, false] {
            let form = recorded ? "recorded" : "sent"
            let (h, id) = try Harness.message([Self.plainLong], recorded: recorded)
            try h.draw(shot: "5b-plain-folded-\(form)")
            let folded = try h.lines(id)
            let shown = rows.prefix(ZeroKitChatTimeline.userPreviewLines).enumerated().filter { !$0.element.isEmpty }
            #expect(folded.map(\.text) == shown.map(\.element), "\(form) folded")
            #expect(folded.map(\.y) == shown.map { Self.textTop + Float($0.offset) * Self.lineH }, "\(form) folded tops")
            try h.open(id)
            try h.draw(shot: "5b-plain-open-\(form)")
            let opened = try h.lines(id)
            let all = rows.enumerated().filter { !$0.element.isEmpty }
            #expect(opened.map(\.text) == all.map(\.element), "\(form) opened")
            #expect(opened.map(\.y) == all.map { Self.textTop + Float($0.offset) * Self.lineH }, "\(form) opened tops")
        }
    }
}
#endif
