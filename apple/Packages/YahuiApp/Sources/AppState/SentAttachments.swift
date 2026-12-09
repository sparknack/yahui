import Foundation
import ImageIO

// What this device just sent with a prompt (docs/01-overview/01.07 "Shown at once"): the
// attachments of a few recent sends by command, and their images as this device holds them, by the
// path the machine gave the attachment (`AttachmentInfo.path`, the `path` the record's image block
// carries). The page draws a send's images from these at once, before and after its record arrives,
// instead of reading them back from the machine. Kept in memory only, for a few recent sends.

/// One attachment of a send as the record will show it (an `image` or `file` block of the user message).
public struct SentAttachment: Hashable, Sendable {
    public var attachmentId: String
    public var name: String
    public var size: UInt64
    public var mime: String?
    public var path: String
    public init(attachmentId: String, name: String, size: UInt64, mime: String?, path: String) {
        self.attachmentId = attachmentId; self.name = name; self.size = size; self.mime = mime; self.path = path
    }
    public var isImage: Bool { (mime ?? "").hasPrefix("image/") }
    /// The block for the page (as the record's: `type`, `name`, `size`, `mime`, `path`, `attachment_id`).
    public var block: [String: Any] {
        var b: [String: Any] = ["type": isImage ? "image" : "file", "name": name, "size": size, "path": path, "attachment_id": attachmentId]
        if let mime { b["mime"] = mime }
        return b
    }
}

/// An image of a send: a data URL, the file's own bytes (`full`) or a smaller copy of a large one.
public struct SentImage: Hashable, Sendable {
    public var dataUrl: String
    public var full: Bool
    public init(dataUrl: String, full: Bool) { self.dataUrl = dataUrl; self.full = full }
    public var bytes: Int { dataUrl.utf8.count }

    /// The image whole up to `fullMax` bytes; larger, a JPEG of at most `edge` pixels on its long side;
    /// nil when it cannot be decoded.
    public static func make(_ data: Data, mime: String, fullMax: Int = 3 * 1024 * 1024, edge: Int = 1600) -> SentImage? {
        if data.count <= fullMax { return SentImage(dataUrl: "data:\(mime);base64," + data.base64EncodedString(), full: true) }
        guard let src = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: edge,
                                     kCGImageSourceCreateThumbnailWithTransform: true]
        guard let img = CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary) else { return nil }
        let out = NSMutableData()
        guard let dst = CGImageDestinationCreateWithData(out, "public.jpeg" as CFString, 1, nil) else { return nil }
        CGImageDestinationAddImage(dst, img, [kCGImageDestinationLossyCompressionQuality: 0.8] as CFDictionary)
        guard CGImageDestinationFinalize(dst) else { return nil }
        return SentImage(dataUrl: "data:image/jpeg;base64," + (out as Data).base64EncodedString(), full: false)
    }
}

@MainActor public final class SentAttachments {
    public static let shared = SentAttachments()

    /// At most `maxImages` images taking `maxBytes` (their data URLs) and the attachments of `maxSends` sends;
    /// the least recently used go first.
    public let maxImages: Int, maxBytes: Int, maxSends: Int
    public init(maxImages: Int = 12, maxBytes: Int = 32 * 1024 * 1024, maxSends: Int = 16) {
        self.maxImages = maxImages; self.maxBytes = maxBytes; self.maxSends = maxSends
    }

    private var images: [String: SentImage] = [:]
    private var imageOrder: [String] = []
    private var sends: [String: [SentAttachment]] = [:]
    private var sendOrder: [String] = []
    public private(set) var bytes = 0

    private static func key(_ machineId: String, _ s: String) -> String { machineId + "\n" + s }
    private static func unkey(_ k: String) -> (String, String) {
        let i = k.firstIndex(of: "\n")!
        return (String(k[..<i]), String(k[k.index(after: i)...]))
    }

    /// A send's attachments, in the order sent.
    public func putSend(machineId: String, commandId: String, _ list: [SentAttachment]) {
        guard !list.isEmpty else { return }
        let k = Self.key(machineId, commandId)
        sends[k] = list
        sendOrder.removeAll { $0 == k }
        sendOrder.append(k)
        while sendOrder.count > maxSends { sends.removeValue(forKey: sendOrder.removeFirst()) }
    }

    public func send(machineId: String, commandId: String) -> [SentAttachment]? { sends[Self.key(machineId, commandId)] }

    /// An image by its attachment's path on that machine. A full copy is not replaced by a smaller one.
    public func putImage(machineId: String, path: String, _ image: SentImage) {
        guard image.bytes <= maxBytes else { return }
        let k = Self.key(machineId, path)
        if let old = images[k] {
            if old.full && !image.full { touch(k); return }
            bytes -= old.bytes
        }
        images[k] = image
        bytes += image.bytes
        touch(k)
        while imageOrder.count > maxImages || bytes > maxBytes {
            let gone = imageOrder.removeFirst()
            if let x = images.removeValue(forKey: gone) { bytes -= x.bytes }
        }
    }

    public func image(machineId: String, path: String) -> SentImage? {
        let k = Self.key(machineId, path)
        guard let x = images[k] else { return nil }
        touch(k)
        return x
    }

    private func touch(_ k: String) {
        imageOrder.removeAll { $0 == k }
        imageOrder.append(k)
    }

    /// What a page of that machine is given (`yahuiChat.sentAttachments`): the images by path and the sends'
    /// blocks by command, oldest first.
    public func pagePayload(machineId: String, commandIds: [String]? = nil, paths: [String]? = nil) -> [String: Any] {
        var imgs: [[String: Any]] = [], list: [[String: Any]] = []
        for k in imageOrder {
            let (m, p) = Self.unkey(k)
            guard m == machineId, paths.map({ $0.contains(p) }) ?? true, let x = images[k] else { continue }
            imgs.append(["path": p, "dataUrl": x.dataUrl, "full": x.full])
        }
        for k in sendOrder {
            let (m, c) = Self.unkey(k)
            guard m == machineId, commandIds.map({ $0.contains(c) }) ?? true, let x = sends[k] else { continue }
            list.append(["commandId": c, "blocks": x.map(\.block)])
        }
        return ["images": imgs, "sends": list]
    }
}
