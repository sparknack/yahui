import Foundation
import ImageIO
import Observation

/// The iPhone's native message box and its pane's page. The page keeps the
/// composer's rules and posts what the box shows (`composerState`); the box's actions go to the page
/// (`yahuiChat.composer.*`), which sends, stops, retries and sets as its own composer would. The
/// attachment chips come from the host directly (their thumbnails never pass through the page's
/// state), and "+" opens the host's pickers through the page (it knows whether "+" is offered).
@MainActor @Observable public final class ChatComposerLink {
    /// The page's last `composerState` (JSON; PhoneState's `ComposerBox` reads it).
    public private(set) var stateJSON: String?
    /// The page's load: a page loaded again counts its text revisions from 0.
    public private(set) var epoch = 0
    /// The draft's attachments.
    public private(set) var files: [ComposerAttachment] = []
    /// The host asks the field to take the keyboard (the handoff from the pane's terminal); the box clears it.
    public var focusPending = false

    @ObservationIgnored weak var controller: ChatWebController?
    @ObservationIgnored private var thumbs: [String: CGImage] = [:]

    init() {}

    func pageLoaded() { epoch += 1; stateJSON = nil }
    func update(_ json: String) { if json != stateJSON { stateJSON = json } }
    func requestFocus() { focusPending = true }

    func setFiles(_ chips: [AttachmentChip]) {
        var keep: [String: CGImage] = [:]
        files = chips.map { c in
            var img: CGImage?
            if c.thumb != nil || (c.mime ?? "").hasPrefix("image/") {
                img = thumbs[c.id] ?? Self.thumbnail(c)
                keep[c.id] = img
            }
            return ComposerAttachment(id: c.id, name: c.name, state: c.state, fraction: c.size > 0 ? min(1, Double(c.sent) / Double(c.size)) : 0,
                                      error: c.error, canRetry: c.path != nil || c.data != nil, thumbnail: img)
        }
        thumbs = keep
    }

    /// A small image of an image chip (its bytes, else its data URL), once per chip.
    private static func thumbnail(_ c: AttachmentChip) -> CGImage? {
        let data = c.data ?? c.thumb.flatMap { u in u.range(of: ";base64,").flatMap { Data(base64Encoded: String(u[$0.upperBound...])) } }
        guard let data, let src = CGImageSourceCreateWithData(data as CFData, nil) else { return nil }
        let opts: [CFString: Any] = [kCGImageSourceCreateThumbnailFromImageAlways: true, kCGImageSourceThumbnailMaxPixelSize: 120,
                                     kCGImageSourceCreateThumbnailWithTransform: true]
        return CGImageSourceCreateThumbnailAtIndex(src, 0, opts as CFDictionary)
    }

    // MARK: - The box's actions (the page applies its rules to each)

    private func page(_ fn: String, _ args: String...) {
        controller?.call("yahuiChat.composer.\(fn)(\(args.joined(separator: ",")))")
    }

    /// The field's text changed.
    public func input(_ text: String) { page("input", ChatWebController.js(text)) }
    /// Send, or Stop while the button is Stop.
    public func send() { page("send") }
    /// A status line's action: check, resolve, retry, dismiss, dismiss-receipt, open-terminal.
    public func act(_ kind: String) { page("act", ChatWebController.js(kind)) }
    /// A model or effort chosen in the sheet.
    public func setting(_ category: String, _ value: String) { page("setting", ChatWebController.js(category), ChatWebController.js(value)) }
    /// A setting chosen in the agent's own picker (its command typed in the terminal).
    public func picker(_ category: String) { page("picker", ChatWebController.js(category)) }
    /// The context ring's popover shown or closed: while it is shown the page reads the agent's breakdown and
    /// puts it in the state (`context.detail`); shown again after a failed read, it reads again.
    public func context(_ open: Bool) { page("context", open ? "true" : "false") }
    /// A sub-agent row of the tasks sheet: the page asks the app to show its conversation, which the tasks
    /// sheet pushes (`SubagentSheets.inTasks`).
    public func task(_ id: String) { page("task", ChatWebController.js(id)) }
    /// "+": `photos` or `files`.
    public func attach(_ source: String) { page("attach", ChatWebController.js(source)) }
    public func removeFile(_ id: String) { page("file", ChatWebController.js("remove"), ChatWebController.js(id)) }
    public func retryFile(_ id: String) { page("file", ChatWebController.js("retry"), ChatWebController.js(id)) }
    /// A send waiting for its uploads, cancelled.
    public func cancelQueued() { page("cancelQueued") }
    /// The field took the keyboard: the page's popovers over it close.
    public func focused() { page("focused") }
    /// A session link (its pull request): as a link of the page.
    public func open(_ url: String) { controller?.openWeb(url) }
}

/// An attachment chip of the native box.
public struct ComposerAttachment: Identifiable, Equatable {
    public let id: String
    public let name: String
    /// `preparing`, `uploading`, `ready`, `failed`.
    public let state: String
    /// How much is uploaded (0…1).
    public let fraction: Double
    public let error: String?
    public let canRetry: Bool
    public let thumbnail: CGImage?

    public static func == (a: Self, b: Self) -> Bool {
        a.id == b.id && a.name == b.name && a.state == b.state && a.fraction == b.fraction && a.error == b.error
            && a.canRetry == b.canRetry && a.thumbnail === b.thumbnail
    }
}
