#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import Foundation
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// A user's bubble is as wide as its widest drawn content and no wider: the longest text line, a picture as it is
/// drawn (fitted to the bubble's limit and its height limit), the attachments' row. A picture still read, or one
/// that cannot be, is drawn as a placeholder of a fixed width; the bubble goes from it to the picture's width by the
/// rows' curve, in the steps its height grows in.
@Suite("ZeroKit user bubble width", .serialized)
@MainActor
struct ZeroKitBubbleWidthTests {
    typealias Harness = ZeroKitUserBreaksTests.Harness
    /// The bubble's room beside its content: 16 on each side, and 4 the content's width is padded by.
    static let room: CGFloat = 36

    /// A picture of `w`×`h` pixels (drawn at half that in points) held as this device sent it, under a path of its
    /// own; its image block.
    static func picture(_ w: Int, _ h: Int, held: Bool = true) -> [String: Any] {
        let path = "/Users/example/pictures/\(w)x\(h)-\(UUID().uuidString).png"
        if held {
            let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0,
                                space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
            ctx.setFillColor(CGColor(red: 0.35, green: 0.55, blue: 0.85, alpha: 1))
            ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
            ctx.setFillColor(CGColor(red: 0.95, green: 0.8, blue: 0.3, alpha: 1))
            ctx.fill(CGRect(x: w / 4, y: h / 4, width: w / 2, height: h / 2))
            let png = ZeroKitRichBlockRasterizer.encodePNG(ctx.makeImage()!)!
            SentAttachments.shared.putImage(machineId: "m1", path: path,
                                            SentImage(dataUrl: "data:image/png;base64," + png.base64EncodedString(), full: true))
        }
        return ["type": "image", "path": path, "name": "picture.png", "mime": "image/png"]
    }

    static func text(_ s: String) -> [String: Any] { ["type": "text", "body": ["text": s]] }

    static let longText = Array(repeating: "a long line of words that wraps", count: 12).joined(separator: " ")

    /// The message recorded with `blocks`, drawn once (its pictures still read), then, `read`, again after its pictures
    /// were read.
    static func message(_ blocks: [[String: Any]], read: Bool, shot: String) async throws -> (Harness, CGRect) {
        let h = try Harness()
        let obj: [String: Any] = ["id": "u1", "position": "500", "revision": "1", "kind": "user_message", "blocks": blocks]
        let item = String(data: try JSONSerialization.data(withJSONObject: obj), encoding: .utf8)!
        h.c.applyPush(.apply(headerJSON: ZeroKitOutboxRowsTests.header(working: false), upserts: [item], removed: []))
        try h.draw(shot: read ? nil : shot)
        if read {
            try await Self.read(h)
            try h.draw(shot: shot)
        }
        return (h, try h.bubble("u1"))
    }

    /// Waits until the pictures' reads have ended and the controller has taken them.
    static func read(_ h: Harness) async throws {
        for _ in 0..<30 { try await Task.sleep(for: .milliseconds(20)) }
        _ = h
    }

    /// The column's width at the harness's 720 pt: the view less its gutters, within the message width.
    static func column(_ h: Harness) -> CGFloat { max(180, min(720 - 48, h.c.columnTextMaxWidth ?? .infinity)) }

    /// Before: every bubble holding a picture was the widest a bubble may be (column − 64).
    @Test func aPictureAloneHugsThePicture() async throws {
        let (h, b) = try await Self.message([Self.picture(600, 400)], read: true, shot: "1-picture")
        #expect(b.width == 300 + Self.room, "picture only: \(b.width), the widest \(Self.column(h) - 64)")
    }

    /// A tall picture is fitted to its height limit (320): 340×900 pt is drawn 121 wide.
    @Test func aTallPictureHugsItsFittedWidth() async throws {
        let (_, b) = try await Self.message([Self.picture(680, 1800)], read: true, shot: "1b-tall-picture")
        #expect(b.width == 121 + Self.room, "tall picture: \(b.width)")
    }

    @Test func aPictureAndAShortLineHugThePicture() async throws {
        let (_, b) = try await Self.message([Self.picture(600, 400), Self.text("Here it is.")], read: true, shot: "2-picture-short-line")
        #expect(b.width == 300 + Self.room, "picture and a short line: \(b.width)")
    }

    /// A long text still wraps at the bubble's limit: the bubble is the text's.
    @Test func aPictureAndALongTextWrapAtTheLimit() async throws {
        let (h, b) = try await Self.message([Self.picture(600, 400), Self.text(Self.longText)], read: true, shot: "3-picture-long-text")
        let (_, textOnly) = try await Self.message([Self.text(Self.longText)], read: false, shot: "3-long-text-only")
        let widest = Self.column(h) - 64
        #expect(b.width == textOnly.width, "picture and a long text: \(b.width), the text alone \(textOnly.width)")
        #expect(b.width > widest - 40 && b.width <= widest, "\(b.width), the widest \(widest)")
    }

    @Test func twoPicturesHugTheWider() async throws {
        let (_, b) = try await Self.message([Self.picture(400, 300), Self.picture(600, 400)], read: true, shot: "4-two-pictures")
        #expect(b.width == 300 + Self.room, "two pictures: \(b.width)")
    }

    /// While a picture is read, and when it cannot be, the bubble is its placeholder's width (280).
    @Test func loadingAndFailedHugThePlaceholder() async throws {
        let (h, loading) = try await Self.message([Self.picture(600, 400)], read: false, shot: "5a-loading")
        #expect(loading.width == 280 + Self.room, "loading: \(loading.width), the widest \(Self.column(h) - 64)")
        let (_, failed) = try await Self.message([Self.picture(600, 400, held: false)], read: true, shot: "5b-failed")
        #expect(failed.width == 280 + Self.room, "failed: \(failed.width)")
    }

    /// A picture read in its placeholder's place: the bubble's width goes from the placeholder's to the picture's by
    /// the rows' curve, in the steps its height grows in; the frame the picture arrives in shows the bubble as it was.
    /// Before: the bubble was the widest a bubble may be before and after the picture came.
    @Test func thePicturesArrivalMovesTheWidthWithTheHeight() async throws {
        let (h, loading) = try await Self.message([Self.picture(680, 1800)], read: false, shot: "6-arrival-0")
        try await Self.read(h)
        var widths: [CGFloat] = []
        var heights: [CGFloat] = []
        for i in 0...40 {
            if i > 0 { _ = h.c.step(dt: 1.0 / 60.0, viewportPt: h.viewport, now: h.now); h.now += 1.0 / 60.0 }
            let snap = try h.canvas.captureHeadlessSnapshot(scaleOverride: 2)
            h.hits = snap.scene.hitRegions
            let b = try h.bubble("u1")
            widths.append(b.width)
            heights.append(b.height)
        }
        print("arrival: widths \(widths), heights \(heights)")
        let to: CGFloat = 121 + Self.room
        #expect(widths[0] == loading.width, "the frame of the arrival: \(widths[0])")
        #expect(abs(widths[1] - CGFloat(ZeroKitRowGrowth.next(Float(loading.width), to: Float(to), dt: 1.0 / 60.0))) < 0.5, "one step in: \(widths[1])")
        #expect(widths[6] < loading.width - 20 && widths[6] > to + 5, "on its way: \(widths[6])")
        #expect(widths.last == to)
        // The width and the height are the same share of their way at every step.
        let (w0, h0, h1) = (loading.width, heights[0], heights.last!)
        for i in 1..<12 where abs(h1 - h0) > 1 {
            #expect(abs((widths[i] - w0) / (to - w0) - (heights[i] - h0) / (h1 - h0)) < 0.05, "step \(i)")
        }
    }

    /// A message sent from the box with a picture and a short line, before the record shows it: its bubble draws the
    /// picture as the record's message will (from the copy this device holds), as wide as the picture, and the
    /// record's message taking its place changes neither its width nor its height.
    /// Before: the sent bubble drew the picture as a chip, as wide as its line, and widened when the record came.
    @Test func aSentPictureIsDrawnAsItsRecordWillDrawIt() async throws {
        let h = try Harness()
        let picture = Self.picture(600, 400)
        let path = try #require(picture["path"] as? String)
        let sid = h.c.beginSend("Here it is.", attachments: [SentAttachment(attachmentId: "att-1", name: "picture.png", size: 2048,
                                                                            mime: "image/png", path: path)])
        try h.draw()
        try await Self.read(h)
        try h.draw(shot: "7a-sent-picture")
        let sent = try h.bubble(sid)
        #expect(sent.width == 300 + Self.room, "the sent bubble: \(sent.width)")
        let obj: [String: Any] = ["id": "u1", "position": "500", "revision": "1", "kind": "user_message",
                                  "blocks": [Self.text("Here it is."), picture]]
        let item = String(data: try JSONSerialization.data(withJSONObject: obj), encoding: .utf8)!
        h.c.applyPush(.apply(headerJSON: ZeroKitOutboxRowsTests.header(working: false), upserts: [item], removed: []))
        try h.draw(shot: "7b-sent-picture-recorded")
        let bubbles = h.hits.filter { $0.id.hasPrefix("msg:") }
        #expect(bubbles.map(\.id) == ["msg:u1"], "the record's message in the bubble's place")
        let recorded = try #require(bubbles.first).rectPt
        #expect(recorded.width == sent.width && recorded.height == sent.height,
                "sent \(sent.size), recorded \(recorded.size)")
    }
}
#endif
