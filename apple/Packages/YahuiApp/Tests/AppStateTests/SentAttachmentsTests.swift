import Foundation
import Testing
@testable import AppState

/// The images and attachments of this device's recent sends (docs/01-overview/01.07 "Shown at once"):
/// keyed by machine and the attachment's path (images) or command (sends), the least recently used
/// going first past the limits, a whole copy never replaced by a smaller one.
@Suite("Sent attachments") @MainActor
struct SentAttachmentsTests {
    // A 2×2 PNG.
    let png = Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=")!

    func image(_ n: Int, full: Bool = true) -> SentImage { SentImage(dataUrl: "data:image/png;base64," + String(repeating: "A", count: n), full: full) }

    @Test func keyedByMachineAndPath() {
        let c = SentAttachments()
        c.putImage(machineId: "machine-a", path: "/s/att_1/one.png", image(10))
        #expect(c.image(machineId: "machine-a", path: "/s/att_1/one.png") == image(10))
        #expect(c.image(machineId: "machine-b", path: "/s/att_1/one.png") == nil, "another machine's path is another file")
        #expect(c.image(machineId: "machine-a", path: "/s/att_2/one.png") == nil)
        let list = [SentAttachment(attachmentId: "att_1", name: "one.png", size: 70, mime: "image/png", path: "/s/att_1/one.png"),
                    SentAttachment(attachmentId: "att_2", name: "notes.md", size: 9, mime: "text/markdown", path: "/s/att_2/notes.md")]
        c.putSend(machineId: "machine-a", commandId: "c1", list)
        #expect(c.send(machineId: "machine-a", commandId: "c1") == list)
        #expect(c.send(machineId: "machine-b", commandId: "c1") == nil)
        // The page's blocks: as the record's, in the order sent.
        let p = c.pagePayload(machineId: "machine-a", commandIds: ["c1"], paths: ["/s/att_1/one.png"])
        let sends = p["sends"] as? [[String: Any]], imgs = p["images"] as? [[String: Any]]
        let blocks = sends?.first?["blocks"] as? [[String: Any]]
        #expect(blocks?.map { $0["type"] as? String } == ["image", "file"])
        #expect(blocks?.map { $0["attachment_id"] as? String } == ["att_1", "att_2"])
        #expect(imgs?.map { $0["path"] as? String } == ["/s/att_1/one.png"])
        #expect(imgs?.first?["full"] as? Bool == true)
        #expect((c.pagePayload(machineId: "machine-b")["images"] as? [Any])?.isEmpty == true)
    }

    @Test func evictsLeastRecentlyUsedByCountAndBytes() {
        let c = SentAttachments(maxImages: 3, maxBytes: 1000, maxSends: 2)
        let size = image(100).bytes
        for i in 1...3 { c.putImage(machineId: "m", path: "/p\(i)", image(100)) }
        _ = c.image(machineId: "m", path: "/p1")   // used: now the most recent
        c.putImage(machineId: "m", path: "/p4", image(100))
        #expect(c.image(machineId: "m", path: "/p2") == nil, "the least recently used went")
        #expect(c.image(machineId: "m", path: "/p1") != nil)
        #expect(c.bytes == 3 * size)
        // Bytes: one large image pushes out older ones until they fit.
        c.putImage(machineId: "m", path: "/big", image(1000 - 2 * size - 40))
        #expect(c.bytes <= 1000)
        #expect(c.image(machineId: "m", path: "/big") != nil)
        // Larger than the whole limit: not kept.
        c.putImage(machineId: "m", path: "/huge", image(2000))
        #expect(c.image(machineId: "m", path: "/huge") == nil)
        // Sends: the oldest goes.
        let a = [SentAttachment(attachmentId: "att_1", name: "a", size: 1, mime: nil, path: "/a")]
        for id in ["c1", "c2", "c3"] { c.putSend(machineId: "m", commandId: id, a) }
        #expect(c.send(machineId: "m", commandId: "c1") == nil)
        #expect(c.send(machineId: "m", commandId: "c3") == a)
    }

    @Test func wholeCopyNotReplacedBySmaller() {
        let c = SentAttachments()
        c.putImage(machineId: "m", path: "/x", image(50))
        c.putImage(machineId: "m", path: "/x", image(10, full: false))
        #expect(c.image(machineId: "m", path: "/x") == image(50))
        c.putImage(machineId: "m", path: "/y", image(10, full: false))
        c.putImage(machineId: "m", path: "/y", image(50))
        #expect(c.image(machineId: "m", path: "/y") == image(50), "a whole copy replaces a smaller one")
        #expect(c.bytes == 2 * image(50).bytes)
    }

    @Test func wholeOrSmallerCopy() {
        let whole = SentImage.make(png, mime: "image/png")
        #expect(whole?.full == true)
        #expect(whole?.dataUrl == "data:image/png;base64," + png.base64EncodedString())
        // Above the limit for a whole copy: a JPEG of it.
        let small = SentImage.make(png, mime: "image/png", fullMax: 10, edge: 64)
        #expect(small?.full == false)
        #expect(small?.dataUrl.hasPrefix("data:image/jpeg;base64,") == true)
        #expect(SentImage.make(Data(repeating: 7, count: 64), mime: "image/png", fullMax: 10) == nil, "not an image")
    }
}
