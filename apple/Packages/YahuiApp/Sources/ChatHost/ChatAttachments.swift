#if os(macOS)
import AppKit
#else
import PhotosUI
import UIKit
import UniformTypeIdentifiers
#endif
import AppState
import Foundation
import WebKit

// The composer's attachments (docs/01-overview/01.07): the
// host side of the chips. The page asks (`attachPick`, `attachData` for a
// drop or a paste, `attachRemove`, `attachRetry`, `attachPolicy`; on iPad
// `attachRefused` for a refused drop, shown as a notice); the host
// uploads through the conversation (a local file of This Mac is referenced,
// not copied) and pushes the chips (`yahuiChat.setAttachments`). Chips are
// kept per conversation, so a tab switch keeps the draft's files.

/// One chip of a draft.
struct AttachmentChip {
    var id: String
    var name: String
    var size: UInt64
    var mime: String?
    var sent: UInt64 = 0
    /// `preparing`, `uploading`, `ready`, `failed`.
    var state = "preparing"
    var error: String?
    var info: AttachmentInfo?
    var thumb: String?
    /// What a retry attaches again.
    var path: String?
    var data: Data?
    var upload: (any AttachmentUpload)?
    var task: Task<Void, Never>?
}

/// The drafts' chips by conversation.
@MainActor final class ChatAttachmentDrafts {
    static let shared = ChatAttachmentDrafts()
    var chips: [String: [AttachmentChip]] = [:]
    /// Chips of delivered prompts by attachment id (`AttachmentInfo.id`), for a held message taken back to edit.
    var sent: [String: AttachmentChip] = [:]
    var seq = 0
}

extension ChatWebController {
    /// Whose draft the composer holds (its text and chips): the shown conversation's
    /// (machine/conversation), the pane's while it shows none.
    var draftKey: String { session.map { machineId + "/" + $0.conversationId } ?? machineId + "/" + paneId }
    private var chips: [AttachmentChip] {
        get { ChatAttachmentDrafts.shared.chips[draftKey] ?? [] }
        set { ChatAttachmentDrafts.shared.chips[draftKey] = newValue }
    }

    /// The page's attachment messages; false when `type` is not one.
    func receiveAttachment(_ type: String, _ m: [String: Any]) -> Bool {
        switch type {
        case "attachPolicy": pushAttachments()
        case "attachPick": pickAttachments(m["source"] as? String ?? "files")
        case "attachData":
            guard let name = m["name"] as? String, let b64 = m["data"] as? String, let data = Data(base64Encoded: b64) else { return true }
            addAttachment(name: name, mime: m["mime"] as? String, data: data)
        case "attachRefused":
            // iPad: a dropped file the agent does not take, and why (the page reads it out too).
            guard let reason = m["reason"] as? String else { return true }
            _ = model?.commands.toasts.show(.error, reason, key: "attach-refused:\(paneId)")
        case "attachRemove":
            guard let id = m["id"] as? String else { return true }
            removeAttachment(id)
        case "attachRetry":
            guard let id = m["id"] as? String, let c = chips.first(where: { $0.id == id }) else { return true }
            removeAttachment(id)
            if let p = c.path { addAttachment(path: p) } else if let d = c.data { addAttachment(name: c.name, mime: c.mime, data: d) }
        case "imageCopy", "imageSave", "imageShare", "imageReveal":
            imageAction(type, name: m["name"] as? String ?? "Image", path: m["path"] as? String, dataUrl: m["dataUrl"] as? String)
        case "openImages":
            // A tapped image on iPhone or iPad: the pane's images, paged natively (the page sends this only
            // where its host draws the viewer: `data-image-viewer="native"`, TouchChatPage).
            #if os(iOS)
            guard let pager = ImagePager(message: m), let top = Self.topController() else { return true }
            ImagePagerController.present(pager, from: top) { [weak self] x in
                guard let self else { return .failed("Unavailable") }
                return await self.readPaneImage(x, child: pager.child)
            }
            #endif
        default: return false
        }
        return true
    }

    /// The image viewer's menu: Copy Image, Save As…, Show in Finder (an attachment on this Mac), Share (phone).
    private func imageAction(_ kind: String, name: String, path: String?, dataUrl: String?) {
        let data = dataUrl.flatMap { u in u.range(of: ";base64,").flatMap { Data(base64Encoded: String(u[$0.upperBound...])) } }
        #if os(macOS)
        switch kind {
        case "imageCopy":
            guard let data, let img = NSImage(data: data) else { return }
            NSPasteboard.yahui.clearContents()
            NSPasteboard.yahui.writeObjects([img])
        case "imageSave":
            guard let data else { return }
            if let p = ChatTestHooks.savePath { try? data.write(to: URL(fileURLWithPath: p)); return }
            let panel = NSSavePanel()
            panel.nameFieldStringValue = name
            let done: (NSApplication.ModalResponse) -> Void = { r in if r == .OK, let u = panel.url { try? data.write(to: u) } }
            if let w = webView.window { panel.beginSheetModal(for: w, completionHandler: done) } else { done(panel.runModal()) }
        case "imageReveal":
            guard let p = path, p.hasPrefix("/"), model?.isThisMac(machineId) == true else { return }
            NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: p)])
        default: break
        }
        #else
        guard let data, let img = UIImage(data: data) else { return }
        switch kind {
        case "imageCopy": UIPasteboard.general.image = img
        default:
            guard let top = Self.topController() else { return }
            let vc = UIActivityViewController(activityItems: [img], applicationActivities: nil)
            vc.popoverPresentationController?.sourceView = webView
            vc.popoverPresentationController?.sourceRect = CGRect(x: webView.bounds.midX, y: webView.bounds.maxY - 40, width: 1, height: 1)
            top.present(vc, animated: true)
        }
        #endif
    }

    /// The attachment ids of these chips, when every one is ready (else nil).
    func readyAttachmentIds(_ ids: [String]) -> [String]? {
        var out: [String] = []
        for id in ids {
            guard let c = chips.first(where: { $0.id == id }), c.state == "ready", let info = c.info else { return nil }
            out.append(info.id)
        }
        return out
    }

    /// After a send: delivered → the chips go; refused for an attachment → that chip says why.
    func attachmentsSent(_ ids: [String], receipt: String, reason: String?) {
        if receipt != "refused" {
            let drafts = ChatAttachmentDrafts.shared
            if drafts.sent.count > 64 { drafts.sent.removeAll() }
            for c in chips where ids.contains(c.id) { if let info = c.info { var k = c; k.task = nil; k.upload = nil; drafts.sent[info.id] = k } }
            chips.removeAll { ids.contains($0.id) }
        } else if let r = reason, ["attachment_expired", "attachment_unknown", "attachment_incomplete", "too_large", "binding_changed", "not_supported"].contains(r) {
            for i in chips.indices where ids.contains(chips[i].id) {
                chips[i].state = "failed"; chips[i].error = AttachmentLimits.text(r)
            }
        }
        pushAttachments()
    }

    /// The attachments of these chips as the send's record will show them, with what this device holds of
    /// each image (its chip's data URL, its bytes, or its file on This Mac), taken before the send clears the chips.
    func sentAttachments(_ ids: [String]) -> [(SentAttachment, AttachmentChip)] {
        ids.compactMap { id in
            guard let c = chips.first(where: { $0.id == id }), let info = c.info else { return nil }
            var k = c; k.task = nil; k.upload = nil
            return (SentAttachment(attachmentId: info.id, name: info.name, size: info.size, mime: info.mime ?? c.mime, path: info.path), k)
        }
    }

    /// A send delivered (or on its way) with attachments: they are kept by its command and its images by their
    /// paths (01.07 "Shown at once"), and the page gets them before the send's result, so its row draws the
    /// images at once and the record's image blocks take them instead of reading them back. An image without a
    /// small copy at hand (larger than a chip's thumbnail) follows once a smaller copy is made.
    func noteSent(commandId: String, _ list: [(SentAttachment, AttachmentChip)]) {
        guard !list.isEmpty else { return }
        let store = SentAttachments.shared, mid = machineId
        store.putSend(machineId: mid, commandId: commandId, list.map { $0.0 })
        var later: [(String, String, Data?, String?)] = []
        for (a, c) in list where a.isImage {
            if let t = c.thumb { store.putImage(machineId: mid, path: a.path, SentImage(dataUrl: t, full: true)) }
            else if c.data != nil || c.path != nil { later.append((a.path, a.mime ?? "image/png", c.data, c.path)) }
        }
        call("yahuiChat.sentAttachments(\(Self.jsonAny(store.pagePayload(machineId: mid, commandIds: [commandId], paths: list.map { $0.0.path }))))")
        for (path, mime, data, file) in later {
            Task { @MainActor [weak self] in
                let img = await Task.detached(priority: .userInitiated) { () -> SentImage? in
                    guard let d = data ?? file.flatMap({ try? Data(contentsOf: URL(fileURLWithPath: $0)) }) else { return nil }
                    return SentImage.make(d, mime: mime)
                }.value
                guard let img else { return }
                store.putImage(machineId: mid, path: path, img)
                self?.call("yahuiChat.sentAttachments(\(Self.jsonAny(store.pagePayload(machineId: mid, commandIds: [], paths: [path]))))")
            }
        }
    }

    /// A Retry's new command carries the same attachments as the one it repeats.
    func noteRetried(_ old: String, as new: String) {
        let store = SentAttachments.shared
        guard let list = store.send(machineId: machineId, commandId: old) else { return }
        store.putSend(machineId: machineId, commandId: new, list)
        call("yahuiChat.sentAttachments(\(Self.jsonAny(store.pagePayload(machineId: machineId, commandIds: [new], paths: []))))")
    }

    /// A held message taken back: its attachments as chips again (ready; the machine may have let them expire,
    /// which the next send says on the chip).
    func restoreAttachments(_ ids: [String]) {
        guard !ids.isEmpty else { return }
        let drafts = ChatAttachmentDrafts.shared
        for id in ids {
            guard let c = drafts.sent.removeValue(forKey: id), !chips.contains(where: { $0.info?.id == id }) else { continue }
            drafts.seq += 1
            var k = c
            k.id = "a\(drafts.seq)"
            chips.append(k)
        }
        pushAttachments()
    }

    func pushAttachments() {
        let policy = session?.attachmentPolicy
        var o: [String: Any] = ["chips": chips.map { c -> [String: Any] in
            var d: [String: Any] = ["id": c.id, "name": c.name, "size": c.size, "sent": c.sent, "state": c.state]
            if let e = c.error { d["error"] = e }
            if let m = c.mime { d["mime"] = m }
            if let t = c.thumb { d["thumb"] = t }
            if c.path != nil || c.data != nil { d["retry"] = true }
            if c.info?.kind == "reference" { d["local"] = true }
            return d
        }]
        if let p = policy { o["policy"] = ["maxBytes": p.maxBytes, "maxCount": p.maxCount] }
        call("yahuiChat.setAttachments(\(Self.jsonAny(o)))")
        // The native box (touch) draws the chips itself.
        if nativeComposer { composerLink.setFiles(chips) }
    }

    private func refuse(_ name: String, size: UInt64, _ why: String) {
        ChatAttachmentDrafts.shared.seq += 1
        chips.append(AttachmentChip(id: "a\(ChatAttachmentDrafts.shared.seq)", name: name, size: size, state: "failed", error: why))
        pushAttachments()
    }

    func addAttachment(path: String) {
        guard let s = session, let policy = s.attachmentPolicy else { return }
        let url = URL(fileURLWithPath: path)
        let size = (try? FileManager.default.attributesOfItem(atPath: path)[.size] as? NSNumber)?.uint64Value ?? 0
        let name = url.lastPathComponent
        if let why = AttachmentLimits.refusal(size: size, count: chips.filter { $0.state != "failed" }.count, policy: policy) {
            refuse(name, size: size, why); return
        }
        var thumb: String?
        let mime = Self.mime(url.pathExtension)
        if mime.hasPrefix("image/"), size <= 3 * 1024 * 1024, let d = try? Data(contentsOf: url) { thumb = "data:\(mime);base64," + d.base64EncodedString() }
        // Traced (`attachment.upload`): from the file picked until it can be sent.
        let trace = traceBegin("attachment.upload")
        do {
            let up = try TraceScope.$id.withValue(trace) { try s.attachFile(path: path) }
            start(up, name: name, size: size, mime: mime, thumb: thumb, path: path, data: nil, trace: trace)
        } catch {
            traces?.fail(trace, (error as? ChatSendError)?.code ?? "failed")
            refuse(name, size: size, AttachmentLimits.text((error as? ChatSendError)?.code ?? "failed"))
        }
    }

    func addAttachment(name: String, mime: String?, data: Data) {
        guard let s = session, let policy = s.attachmentPolicy else { return }
        let size = UInt64(data.count)
        if let why = AttachmentLimits.refusal(size: size, count: chips.filter { $0.state != "failed" }.count, policy: policy) {
            refuse(name, size: size, why); return
        }
        let m = mime ?? Self.mime((name as NSString).pathExtension)
        let thumb = m.hasPrefix("image/") && data.count <= 3 * 1024 * 1024 ? "data:\(m);base64," + data.base64EncodedString() : nil
        let trace = traceBegin("attachment.upload")
        do {
            let up = try TraceScope.$id.withValue(trace) { try s.attachBytes(name: name, data: data) }
            start(up, name: name, size: size, mime: m, thumb: thumb, path: nil, data: data, trace: trace)
        } catch {
            traces?.fail(trace, (error as? ChatSendError)?.code ?? "failed")
            refuse(name, size: size, AttachmentLimits.text((error as? ChatSendError)?.code ?? "failed"))
        }
    }

    private func start(_ up: any AttachmentUpload, name: String, size: UInt64, mime: String, thumb: String?, path: String?, data: Data?,
                       trace: String? = nil) {
        ChatAttachmentDrafts.shared.seq += 1
        let id = "a\(ChatAttachmentDrafts.shared.seq)"
        let key = draftKey
        var c = AttachmentChip(id: id, name: name, size: size, mime: mime, thumb: thumb, path: path, data: data, upload: up)
        apply(&c, up.progress())
        if c.state == "ready" { traces?.end(trace, "done", "ready") }
        c.task = Task { [weak self] in
            while let p = await up.next() {
                guard let self else { return }
                switch p.state {
                case .ready: self.traces?.end(trace, "done", "ready")
                case .failed(let code, _): self.traces?.fail(trace, code)
                case .cancelled: self.traces?.cancel(trace)
                default: break
                }
                guard var list = ChatAttachmentDrafts.shared.chips[key], let i = list.firstIndex(where: { $0.id == id }) else { return }
                self.apply(&list[i], p)
                ChatAttachmentDrafts.shared.chips[key] = list
                if self.draftKey == key { self.pushAttachments() }
            }
        }
        chips.append(c)
        pushAttachments()
    }

    private func apply(_ c: inout AttachmentChip, _ p: AttachmentProgress) {
        c.sent = p.sent
        if p.size > 0 { c.size = p.size }
        switch p.state {
        case .preparing: c.state = "preparing"
        case .uploading: c.state = "uploading"
        case .ready(let info): c.state = "ready"; c.info = info; c.sent = c.size
        case .failed(let code, let message): c.state = "failed"; c.error = AttachmentLimits.text(code, message)
        case .cancelled: c.state = "failed"; c.error = AttachmentLimits.text("cancelled")
        }
    }

    /// × on a chip: an upload is cancelled (the machine drops what it got); a ready one is simply not sent (it expires).
    func removeAttachment(_ id: String) {
        guard let c = chips.first(where: { $0.id == id }) else { return }
        c.task?.cancel()
        if c.state != "ready" { c.upload?.cancel() }
        chips.removeAll { $0.id == id }
        pushAttachments()
    }

    /// An image a message names, as a data URL for the page (`AppModel.readMessageImage`): a file
    /// attached to this conversation's items (link scope, wherever it is), else a path a message names
    /// (a Markdown image), resolved as its link and read where it lands, under the link's permission.
    /// `cap` (a Markdown image's thumbnail): larger answers `tooLarge` instead. An image read in more
    /// than one chunk whose first chunk states its size passes that size first (`contentSize`).
    func readAttachmentImage(req: String, path: String, mime: String?, cap: Int? = nil) {
        guard let model else {
            call("yahuiChat.content(\(Self.js(req)), \(Self.jsonAny(["error": "unavailable"])))")
            return
        }
        // An image this device just sent, whole: no read back from the machine.
        if let x = SentAttachments.shared.image(machineId: machineId, path: path), x.full {
            call("yahuiChat.content(\(Self.js(req)), \(Self.jsonAny(["eof": true, "dataUrl": x.dataUrl])))")
            return
        }
        let pane = model.catalog.catalog(machineId)?.pane(paneId)
        let attachment = session?.isAttached(path) == true
        let conversation = session?.conversationId
        let mid = machineId
        Task { @MainActor [weak self] in
            let r = await model.readMessageImage(machineId: mid, path: path, attachment: attachment, workspaceId: pane?.workspaceId,
                                                 terminalId: pane?.terminalId, conversationId: conversation, cap: cap) { w, h in
                self?.call("yahuiChat.contentSize(\(Self.js(req)), \(Self.jsonAny(["width": w, "height": h])))")
            }
            let out: [String: Any]
            switch r {
            case .image(let data, let m):
                out = ["eof": true, "size": data.count, "dataUrl": "data:\(m ?? MessageImage.mime(data, declared: mime));base64," + data.base64EncodedString()]
            case .tooLarge:
                out = ["error": "too large", "tooLarge": true]
            case .failed(let code):
                let gone = code == "not_found" || code == "deleted"
                let text = gone ? "no longer available" : code == "outside_workspace" ? "not in the workspace" : code == "not_image" ? "not an image" : "unavailable"
                out = ["error": text, "gone": gone]
            }
            self?.call("yahuiChat.content(\(Self.js(req)), \(Self.jsonAny(out)))")
        }
    }

    #if os(iOS)
    /// A pane image whole for the native viewer, through the same controlled reads as the page's
    /// `readContent`: an `att:` file through files.read (link scope of this conversation), a body by
    /// reference through the conversation (the sub-agent panel's for its images).
    func readPaneImage(_ x: PaneImage, child: Bool) async -> PaneImageLoad {
        let data: Data
        // The read's type (an SVG has no byte signature, so only this says it is one).
        var mime = x.mime
        if let path = x.filePath, let c = SentAttachments.shared.image(machineId: machineId, path: path), c.full,
           let r = c.dataUrl.range(of: ";base64,"), let d = Data(base64Encoded: String(c.dataUrl[r.upperBound...])) {
            // An image this device just sent, whole.
            data = d
            mime = SvgImage.mime(dataUrl: c.dataUrl) ?? mime
        } else if let path = x.filePath {
            guard let model else { return .failed("Unavailable") }
            let pane = model.catalog.catalog(machineId)?.pane(paneId)
            let r = await model.readMessageImage(machineId: machineId, path: path, attachment: session?.isAttached(path) == true,
                                                 workspaceId: pane?.workspaceId, terminalId: pane?.terminalId,
                                                 conversationId: session?.conversationId, cap: nil)
            switch r {
            case .image(let d, let m): data = d; mime = m ?? mime
            case .tooLarge: return .failed("Too large to show")
            case .failed(let code):
                return .failed(code == "not_found" || code == "deleted" ? "No longer available" : code == "outside_workspace" ? "Not in the workspace" : "Unavailable")
            }
        } else {
            guard let s = (child ? self.child : session) ?? session else { return .failed("Unavailable") }
            var d = Data(), offset: UInt64 = 0
            do {
                while true {
                    let r = try await s.readContent(id: x.id, version: x.version, size: x.size, offset: offset,
                                                    maxBytes: max(x.size - min(offset, x.size), 32768))
                    d.append(r.data)
                    if r.eof || r.nextOffset <= offset { break }
                    offset = r.nextOffset
                }
            } catch let e as ChatSendError {
                return .failed(e.contentGone ? "No longer available" : "Connection lost")
            } catch {
                return .failed("Connection lost")
            }
            data = d
        }
        // An SVG is drawn through WebKit as an image (SvgRasterizer): UIImage cannot decode it.
        let img: UIImage?
        if SvgImage.isSvg(mime: mime) {
            img = await SvgRasterizer.image(data, screenScale: webView.traitCollection.displayScale)
        } else {
            img = UIImage(data: data)
        }
        guard let img else { return .failed("Can't show this image") }
        return .image(img)
    }
    #endif

    static func mime(_ ext: String) -> String {
        switch ext.lowercased() {
        case "png": return "image/png"
        case "jpg", "jpeg": return "image/jpeg"
        case "gif": return "image/gif"
        case "webp": return "image/webp"
        case "heic": return "image/heic"
        case "pdf": return "application/pdf"
        case "md", "markdown": return "text/markdown"
        case "txt", "log": return "text/plain"
        case "json": return "application/json"
        default: return "application/octet-stream"
        }
    }

    // MARK: Pickers

    func pickAttachments(_ source: String) {
        #if os(macOS)
        if let paths = ChatTestHooks.pickPaths {
            ChatTestHooks.pickPaths = nil
            for p in paths { addAttachment(path: p) }
            return
        }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        panel.prompt = "Attach"
        let done: (NSApplication.ModalResponse) -> Void = { [weak self] r in
            guard r == .OK, let self else { return }
            for u in panel.urls { self.addAttachment(path: u.path) }
        }
        if let w = webView.window { panel.beginSheetModal(for: w, completionHandler: done) } else { done(panel.runModal()) }
        #else
        // UI tests (YAHUI_UITEST_PICK): a picked image without the system's pickers.
        if ProcessInfo.processInfo.environment["YAHUI_UITEST_PICK"] != nil,
           let d = Data(base64Encoded: "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAYAAABytg0kAAAAFElEQVR4nGP8z8Dwn4GBgYGJAQoAHxcCAgfDZGYAAAAASUVORK5CYII=") {
            addAttachment(name: source == "photos" ? "Photo 1.png" : "picked.png", mime: "image/png", data: d)
            return
        }
        guard let top = Self.topController() else { return }
        if source == "photos" {
            var config = PHPickerConfiguration()
            config.selectionLimit = 10
            config.filter = .images
            let picker = PHPickerViewController(configuration: config)
            let delegate = PhotoPickDelegate { [weak self] items in for (n, m, d) in items { self?.addAttachment(name: n, mime: m, data: d) } }
            picker.delegate = delegate
            objc_setAssociatedObject(picker, &PhotoPickDelegate.key, delegate, .OBJC_ASSOCIATION_RETAIN)
            top.present(picker, animated: true)
        } else {
            let picker = UIDocumentPickerViewController(forOpeningContentTypes: [.item], asCopy: true)
            picker.allowsMultipleSelection = true
            let delegate = DocumentPickDelegate { [weak self] urls in
                for u in urls { if let d = try? Data(contentsOf: u) { self?.addAttachment(name: u.lastPathComponent, mime: nil, data: d) } }
            }
            picker.delegate = delegate
            objc_setAssociatedObject(picker, &DocumentPickDelegate.key, delegate, .OBJC_ASSOCIATION_RETAIN)
            top.present(picker, animated: true)
        }
        #endif
    }

    #if os(iOS)
    /// A file dropped on the native box: attached as a drop on the page is (the host's limits); an agent that
    /// takes no files says so, as the page does for a drop on it.
    func dropFile(_ suggested: String?, type: UTType, data: Data) {
        guard session?.attachmentPolicy != nil else {
            _ = model?.commands.toasts.show(.error, L10n.t("composer.noAttachments"), key: "attach-refused:\(paneId)")
            return
        }
        var name = suggested ?? "Dropped"
        if (name as NSString).pathExtension.isEmpty, let ext = type.preferredFilenameExtension { name += "." + ext }
        addAttachment(name: name, mime: type.preferredMIMEType, data: data)
    }

    static func topController() -> UIViewController? {
        let scene = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.first { $0.activationState == .foregroundActive }
        var c = scene?.keyWindow?.rootViewController
        while let p = c?.presentedViewController { c = p }
        return c
    }
    #endif
}

#if os(iOS)
final class PhotoPickDelegate: NSObject, PHPickerViewControllerDelegate {
    nonisolated(unsafe) static var key = 0
    let done: @MainActor ([(String, String?, Data)]) -> Void
    init(_ done: @escaping @MainActor ([(String, String?, Data)]) -> Void) { self.done = done }
    func picker(_ picker: PHPickerViewController, didFinishPicking results: [PHPickerResult]) {
        picker.dismiss(animated: true)
        let done = self.done
        Task { @MainActor in
            var out: [(String, String?, Data)] = []
            for (i, r) in results.enumerated() {
                let p = r.itemProvider
                let type = p.registeredTypeIdentifiers.compactMap { UTType($0) }.first { $0.conforms(to: .image) } ?? .png
                let data: Data? = await withCheckedContinuation { c in
                    p.loadDataRepresentation(forTypeIdentifier: type.identifier) { d, _ in c.resume(returning: d) }
                }
                guard let data else { continue }
                let name = (p.suggestedName ?? "Photo \(i + 1)") + "." + (type.preferredFilenameExtension ?? "png")
                out.append((name, type.preferredMIMEType, data))
            }
            done(out)
        }
    }
}

final class DocumentPickDelegate: NSObject, UIDocumentPickerDelegate {
    nonisolated(unsafe) static var key = 0
    let done: @MainActor ([URL]) -> Void
    init(_ done: @escaping @MainActor ([URL]) -> Void) { self.done = done }
    func documentPicker(_ controller: UIDocumentPickerViewController, didPickDocumentsAt urls: [URL]) {
        let done = self.done
        MainActor.assumeIsolated { done(urls) }
    }
}
#endif
