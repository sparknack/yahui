import Foundation

// The image viewer of a pane on iPhone and iPad: the chat page sends the
// pane's images in the order it draws them and the tapped one's index
// (`openImages`); the host pages through them natively. This is the viewer's
// state without UIKit: which image is shown, which controls are offered, and
// when a drag closes the viewer.

/// One image of the pane: a content reference of the record (`id`, `version`), or an
/// attachment or Markdown image read as a file (`id` = `att:<absolute path>`).
public struct PaneImage: Equatable, Sendable {
    public var id: String
    public var version: String
    public var size: UInt64
    public var mime: String?
    public var name: String
    public var path: String?

    public init(id: String, version: String, size: UInt64 = 0, mime: String? = nil, name: String, path: String? = nil) {
        self.id = id; self.version = version; self.size = size; self.mime = mime; self.name = name; self.path = path
    }

    /// The file an `att:` image is read from (nil: a content reference).
    public var filePath: String? { id.hasPrefix("att:") ? String(id.dropFirst(4)) : nil }
}

public struct ImagePager: Equatable, Sendable {
    public let images: [PaneImage]
    public private(set) var index: Int
    /// The images belong to the sub-agent panel's conversation (its content is read through it).
    public let child: Bool

    /// Nil without images; the index is kept inside the list.
    public init?(images: [PaneImage], index: Int, child: Bool = false) {
        guard !images.isEmpty else { return nil }
        self.images = images
        self.index = min(max(0, index), images.count - 1)
        self.child = child
    }

    /// The page's `openImages` message: `images` [{id, version, size, mime, name, path}], `index`, `child`.
    /// Entries without an id are dropped (the index follows the entries kept).
    public init?(message m: [String: Any]) {
        let raw = m["images"] as? [[String: Any]] ?? []
        var out: [PaneImage] = []
        var at = (m["index"] as? NSNumber)?.intValue ?? 0
        for (i, x) in raw.enumerated() {
            guard let id = x["id"] as? String, !id.isEmpty else { if i < at { at -= 1 }; continue }
            out.append(PaneImage(id: id, version: x["version"] as? String ?? "", size: (x["size"] as? NSNumber)?.uint64Value ?? 0,
                                 mime: x["mime"] as? String, name: (x["name"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? "Image",
                                 path: x["path"] as? String))
        }
        self.init(images: out, index: at, child: m["child"] as? Bool ?? false)
    }

    public var current: PaneImage { images[index] }
    /// Previous and Next are drawn only when there is another image to go to.
    public var showsControls: Bool { images.count > 1 }
    public var canGoBack: Bool { index > 0 }
    public var canGoForward: Bool { index < images.count - 1 }
    /// "2 of 5"; nil for a single image.
    public var position: String? { showsControls ? "\(index + 1) of \(images.count)" : nil }

    /// One image back (-1) or on (+1); false at the first or the last.
    @discardableResult
    public mutating func step(_ d: Int) -> Bool {
        let j = index + d
        guard j >= 0, j < images.count, j != index else { return false }
        index = j
        return true
    }

    /// The page shown after a swipe.
    public mutating func show(_ i: Int) {
        guard images.indices.contains(i) else { return }
        index = i
    }

    // MARK: Swipe down to close

    /// A drag starts closing the viewer only on an image at its fitted size, going down more than
    /// sideways (a zoomed image pans; a sideways drag pages).
    public static func closeBegins(zoomed: Bool, dx: Double, dy: Double) -> Bool {
        !zoomed && dy > 0 && dy > abs(dx)
    }

    /// Let go: closed when dragged far enough down or flicked down; else the image returns.
    public static func closeEnds(translation dy: Double, velocity vy: Double) -> Bool {
        dy > 120 || (dy > 30 && vy > 800)
    }
}
