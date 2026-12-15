#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import DesignSystem
import SwiftUI
import WebKit

/// The file viewer page's host: one web view for a window's
/// file panel (Mac, iPad) or the phone's sheet. It answers the page's reads
/// through the files API (`fileMeta`, then the decoded chunks, each with the
/// page's `readId`; a read is cancelled by not asking for the next chunk),
/// watches the files of its tabs (`fileChanged`), serves images through
/// `yahui-file:` and keeps the row of tabs in the window's `FilePanelStore`.
@MainActor public final class ViewerController: NSObject, WKNavigationDelegate {
    public let webView: WKWebView
    public let platform: String
    weak var model: AppModel?
    private var ready = false
    private var theme: String?
    private var reads: [String: Task<Void, Never>] = [:]
    /// A tab's watched file (`fileChanged`) and the revision last seen; with no client no handle: the
    /// next client's watch goes on from that revision (`followClient`).
    private struct Watch { var path: String; var seen: String?; var handle: (any FileWatchHandle)? = nil; var task: Task<Void, Never>? = nil }
    private var watches: [String: Watch] = [:]
    /// The client's APIs the reads and watches run with (`followClient`).
    private var apis: (files: (any FilesAPI)?, git: (any GitAPI)?) = (nil, nil)
    /// A file tab's read until its last answer: where it got to (the next offset, the revision it is
    /// pinned to once answered, an image's bytes so far). It belongs to the client attached: an answer
    /// from a client replaced meanwhile is not the tab's (the read was cut off, not answered), and the new
    /// client goes on with it from there (`followClient`); with no client it waits for one, the page
    /// showing it loading. Its own failure (the file gone, refused) is its last answer.
    private struct FileRead {
        var readId: String
        var offset: UInt64 = 0
        var revision: String?
        var mime = "image/png"
        var image = Data()
    }
    private var fileReads: [String: FileRead] = [:]
    private var lastServed: Int = -1
    /// An open asked for before the page was ready.
    private var queued: FilePanelStore.PendingOpen?
    private let images = ViewerImages()
    /// Audio and video: the system player over the page's media area (MediaPlayback.swift).
    public private(set) lazy var media = ViewerMedia(model: model) { [weak self] fn, v in self?.send(fn, v) }
    /// The panel's owner changed: the row shown next (set by `show(snapshot:)`).
    private var shownKey: String?
    /// Time to first file paint (ms from the open), for the checks.
    public private(set) var firstFileMs: Double?
    /// Time from a diff tab's open to both of its sides sent (ms), for the checks.
    public private(set) var firstDiffMs: Double?
    /// Diff tabs waiting for their sides (tab → readId), and what each one shows.
    private var diffWaiting: [String: String] = [:]
    private var diffSent: [String: DiffSent] = [:]
    /// `reopen`: shown before a new client; its file is opened in that client's Changes once they list it.
    private struct DiffSent { var section: String; var path: String; var old: String?; var new: String?; var workspace: String; var reopen = false }
    /// The Changes models whose events this viewer follows (diff tabs live-update).
    private var followed: [String: (model: ChangesModel, id: UUID)] = [:]
    private var openedAt: Date?
    /// The page asked to maximise or restore (the Mac's panel decides).
    public var onToggleMaximize: (() -> Void)?
    /// The page asked to close (Esc, ⌘W with no tab): the panel or the sheet decides.
    public var onCloseRequested: ((String) -> Void)?
    /// The last `contextTarget` (Mac menus).
    public private(set) var contextTarget: [String: Any]?
    public private(set) var contextTargetAt: Date?
    public private(set) var messages = 0

    public init(model: AppModel, platform: String) {
        self.model = model
        self.platform = platform
        apis = (model.filesAPI, model.gitAPI)
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        config.setURLSchemeHandler(images, forURLScheme: "yahui-file")
        #if os(macOS)
        config.preferences.setValue(true, forKey: "developerExtrasEnabled")
        webView = ViewerWKWebView(frame: .zero, configuration: config)
        #else
        config.dataDetectorTypes = []
        if platform == "phone" {
            config.userContentController.addUserScript(WKUserScript(source: PageZoom.script(PageZoom.current()), injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        }
        if platform == "pad" {
            // The iPad's viewer is a plate: two fingers on it pinch the plate (maximize and restore), never zoom the page.
            config.userContentController.addUserScript(WKUserScript(source: TouchChatPage.viewport(cover: false), injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        }
        webView = WKWebView(frame: .zero, configuration: config)
        #endif
        super.init()
        config.userContentController.add(ViewerHandler(self), name: "yahui")
        webView.navigationDelegate = self
        #if os(macOS)
        webView.setValue(false, forKey: "drawsBackground")
        webView.allowsMagnification = false
        webView.setAccessibilityLabel("File viewer")
        (webView as? ViewerWKWebView)?.controller = self
        #else
        webView.isOpaque = false
        webView.backgroundColor = .clear
        webView.scrollView.backgroundColor = .clear
        webView.scrollView.isScrollEnabled = false
        webView.scrollView.bounces = false
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.accessibilityLabel = "File viewer"
        #if DEBUG
        webView.isInspectable = true
        #endif
        #endif
        if let url = Self.page { webView.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent().deletingLastPathComponent()) }
    }

    /// `Viewer/index.html` beside `Chat/` in the ChatHost bundle.
    static let page: URL? = ChatWebController.page.map {
        $0.deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Viewer/index.html")
    }

    private var panel: FilePanelStore? { model?.filePanel }

    // MARK: - Host → page

    private func call(_ js: String) {
        guard ready else { return }
        if let evaluated { evaluated(js) } else { webView.evaluateJavaScript(js, completionHandler: nil) }
    }

    /// Tests: receives what `call` sends to the page instead of the web view (nil: the web view).
    var evaluated: ((String) -> Void)?

    private func send(_ fn: String, _ v: [String: Any]) {
        call("yahuiViewer.\(fn)(\(ChatWebController.jsonAny(v)))")
    }

    public func setTheme(_ id: String) {
        guard id != theme else { return }
        theme = id
        call("yahuiViewer.setTheme(\(ChatWebController.js(id)))")
    }

    public func command(_ name: String, tabId: String? = nil) {
        call("yahuiViewer.command(\(ChatWebController.js(name))\(tabId.map { ", " + ChatWebController.js($0) } ?? ""))")
    }

    public func setMaximized(_ on: Bool) { call("yahuiViewer.setMaximized(\(on))") }

    /// Shows the panel owner's row of tabs (a Herdr tab or a workspace switched).
    public func show(key: String?) {
        guard key != shownKey else { return }
        shownKey = key
        restore()
    }

    private func restore() {
        // The phone's sheet shows one file at a time: nothing to restore.
        guard ready, let panel, platform != "phone" else { return }
        media.restored()
        for (id, w) in watches where panel.file(id) == nil { w.task?.cancel(); w.handle?.close(); watches[id] = nil }
        let (tabs, active) = panel.current.pageTabs()
        var o: [String: Any] = ["tabs": tabs]
        if let active { o["active"] = active }
        send("setTabs", o)
    }

    /// Opens what the panel asked for (`FilePanelStore.pendingOpen`).
    public func open(_ p: FilePanelStore.PendingOpen) {
        guard p.serial != lastServed else { return }
        guard ready else { queued = p; return }
        lastServed = p.serial
        openedAt = Date()
        firstFileMs = nil
        var o: [String: Any] = ["tabId": p.tabId, "path": p.file.path, "displayName": p.file.displayName,
                                "preview": p.preview, "rootLabel": rootLabel(p.file)]
        if let a = p.file.absolute { o["absolutePath"] = a }
        if let l = p.line { o["line"] = l }
        if let c = p.column { o["column"] = c }
        if let d = p.file.diff {
            firstDiffMs = nil
            o["section"] = d.section; o["status"] = d.status
            if let op = d.oldPath { o["oldPath"] = op }
            send("openDiff", o)
        } else {
            media.opened(p.tabId)
            send("openFile", o)
        }
        panel?.pendingOpen = nil
    }

    private func rootLabel(_ f: FileRef) -> String {
        guard let model else { return "" }
        if case .workspace(let w) = f.scope { return model.catalog.catalog(f.machineId)?.workspace(w)?.label ?? "" }
        return model.machineName(f.machineId)
    }

    // MARK: - Page → host

    func receive(_ body: Any) {
        guard let m = body as? [String: Any], let type = m["type"] as? String else { return }
        messages += 1
        switch type {
        case "ready":
            ready = true
            var intents: [String] = []
            #if os(macOS)
            intents = ["openExternal", "revealInFinder"]
            #endif
            send("init", ["theme": theme ?? "light", "platform": platform, "fontSize": 12, "wrap": false,
                          "maxBytes": 10 * 1024 * 1024, "highlightMaxBytes": 4 * 1024 * 1024, "previewMaxBytes": 2 * 1024 * 1024,
                          "intents": intents, "diffLayout": panel?.diffLayout ?? "unified"])
            // Whether the viewer is over the panes: a `setMaximized` before now was not sent.
            setMaximized(panel?.showsOver ?? false)
            restore()
            if let q = queued { queued = nil; open(q) } else if let p = panel?.pendingOpen { open(p) }
        case "requestRead":
            guard let tab = m["tabId"] as? String, let readId = m["readId"] as? String else { return }
            if m["diff"] as? Bool == true { readDiff(tab: tab, readId: readId) } else { read(tab: tab, readId: readId) }
        case "nextFile":
            guard let tab = m["tabId"] as? String, let d = (m["delta"] as? NSNumber)?.intValue else { return }
            nextFile(tab: tab, delta: d)
        case "openFileAt":
            guard let tab = m["tabId"] as? String, let f = panel?.file(tab) else { return }
            panel?.open(FileRef(machineId: f.machineId, scope: f.scope, path: f.path, absolute: f.absolute),
                        line: (m["line"] as? NSNumber)?.intValue, preview: false)
            if let p = panel?.pendingOpen { open(p) }
        case "copyPatch":
            guard let tab = m["tabId"] as? String else { return }
            copyPatch(tab: tab)
        case "prefs":
            if let l = m["diffLayout"] as? String { panel?.diffLayout = l }
        case "cancelRead":
            if let tab = m["tabId"] as? String {
                reads[tab]?.cancel(); reads[tab] = nil
                if fileReads[tab]?.readId == m["readId"] as? String { fileReads[tab] = nil }
            }
        case "tabsChanged":
            var o: [String: Any] = ["tabs": m["tabs"] ?? []]
            if let a = m["active"] { o["active"] = a }
            if let d = try? JSONSerialization.data(withJSONObject: o) { panel?.pageTabsChanged(String(decoding: d, as: UTF8.self)) }
            // Closed tabs stop being watched.
            let ids = Set(((m["tabs"] as? [[String: Any]]) ?? []).compactMap { $0["tabId"] as? String })
            for (id, w) in watches where !ids.contains(id) { w.task?.cancel(); w.handle?.close(); watches[id] = nil; reads[id]?.cancel() }
            for id in diffSent.keys where !ids.contains(id) { diffSent[id] = nil }
            for id in diffWaiting.keys where !ids.contains(id) { diffWaiting[id] = nil; reads[id]?.cancel() }
            for id in fileReads.keys where !ids.contains(id) { fileReads[id] = nil; reads[id]?.cancel() }
            media.closed(keeping: ids)
        case "closeRequested":
            onCloseRequested?(m["how"] as? String ?? "")
        case "toggleMaximize":
            onToggleMaximize?()
        case "copy":
            copy(m["text"] as? String ?? "")
        case "openLink":
            openLink(m)
        case "intent":
            intent(m)
        case "contextTarget":
            contextTarget = m
            contextTargetAt = Date()
        case "mediaFrame":
            media.frame(m)
        default:
            break
        }
    }

    private func copy(_ s: String) {
        #if os(macOS)
        NSPasteboard.yahui.clearContents()
        NSPasteboard.yahui.setString(s, forType: .string)
        #else
        UIPasteboard.general.string = s
        #endif
    }

    private func openLink(_ m: [String: Any]) {
        if m["kind"] as? String == "web" {
            // A loopback address in a file of another machine: that machine's service, through a forward.
            if let s = m["url"] as? String, let tab = m["tabId"] as? String, let f = panel?.file(tab), let model,
               model.forwards.plan(s, machineId: f.machineId) != nil {
                Task {
                    guard let r = await model.forwards.open(s, machineId: f.machineId), let u = URL(string: r) else { return }
                    #if os(macOS)
                    if !ChatTestHooks.open(u) { NSWorkspace.shared.open(u) }
                    #else
                    _ = u
                    model.forwards.webSheet = ForwardStore.WebSheet(url: r, forwardId: nil)
                    #endif
                }
                return
            }
            guard let s = m["url"] as? String, let u = URL(string: s), ["http", "https", "mailto"].contains(u.scheme?.lowercased() ?? "") else { return }
            #if os(macOS)
            NSWorkspace.shared.open(u)
            #else
            UIApplication.shared.open(u)
            #endif
            return
        }
        // A file the open file links to, on the same machine: a relative path in the same root;
        // an absolute one resolved there (never a same-named file elsewhere).
        guard let tab = m["tabId"] as? String, let from = panel?.file(tab), let path = m["path"] as? String else { return }
        let line = (m["line"] as? NSNumber)?.intValue
        if !path.hasPrefix("/") && !path.hasPrefix("~") {
            panel?.open(FileRef(machineId: from.machineId, scope: from.scope, path: path), line: line, preview: false)
            if let p = panel?.pendingOpen { open(p) }
            return
        }
        guard let api = model?.filesAPI else { return }
        Task { [weak self] in
            guard let r = try? await api.filesResolve(machineId: from.machineId, link: path, workspaceId: from.scope.workspaceId,
                                                      terminalId: nil, conversationId: nil), let self else { return }
            self.panel?.open(FileRef(machineId: from.machineId, scope: r.scope, path: r.path, absolute: r.absolute),
                             line: line ?? r.line, column: r.column, preview: false)
            if let p = self.panel?.pendingOpen { self.open(p) }
        }
    }

    private func intent(_ m: [String: Any]) {
        #if os(macOS)
        guard let tab = m["tabId"] as? String, let f = panel?.file(tab), let model, model.isThisMac(f.machineId),
              let abs = (m["absolutePath"] as? String) ?? f.absolute ?? absolute(f), abs.hasPrefix("/") else { return }
        let url = URL(fileURLWithPath: abs)
        switch m["action"] as? String {
        case "openExternal": NSWorkspace.shared.open(url)
        case "revealInFinder": NSWorkspace.shared.activateFileViewerSelecting([url])
        default: break
        }
        #endif
    }

    /// A workspace file's absolute path (its root's directory, once known).
    private func absolute(_ f: FileRef) -> String? {
        if f.path.hasPrefix("/") { return f.path }
        return nil
    }

    // MARK: - Reads

    /// The page's state name for a refusal.
    static func state(_ code: String) -> String {
        switch code {
        case "not_found": return "notFound"
        case "deleted": return "deleted"
        case "permission_denied": return "permissionDenied"
        case "no_route", "runtime_offline": return "offline"
        case "root_gone": return "rootGone"
        case "too_large": return "tooLarge"
        case "binary": return "binary"
        case "forbidden", "outside_root": return "forbidden"
        default: return "error"
        }
    }

    static func detail(_ e: FilesError) -> String? {
        switch e.code {
        case "forbidden", "outside_root": return "This device can only open files inside the workspace folders."
        case "protocol_unavailable": return "This machine's Yahui is too old to show files. Update Yahui there."
        case "not_regular_file", "not_directory": return "It is not a regular file."
        case "resource_limit": return "The machine is busy reading other files. Try again."
        default: return nil
        }
    }

    /// The page asks for a file tab's content (`readId`): a new read of the tab.
    private func read(tab: String, readId: String) {
        media.reading(tab)
        fileReads[tab] = FileRead(readId: readId)
        runRead(tab)
    }

    /// Runs the tab's read (`fileReads`) from where it got to, with the client attached; with none it waits
    /// (`followClient` runs it once one is). Each chunk is sent as it comes; the read ends with its last
    /// chunk or its own failure.
    private func runRead(_ tab: String) {
        reads[tab]?.cancel()
        reads[tab] = nil
        guard let readId = fileReads[tab]?.readId else { return }
        guard let f = panel?.file(tab) else {
            fileReads[tab] = nil
            send("fileState", ["tabId": tab, "readId": readId, "state": "error",
                               "detail": "This file is no longer known here. Open it again."])
            return
        }
        guard let api = model?.filesAPI else { return }
        watch(tab: tab, f)
        reads[tab] = Task { [weak self] in
            do {
                while let asked = self?.fileReads[tab], asked.readId == readId {
                    let c = try await api.filesRead(machineId: f.machineId, scope: f.scope, path: f.path, offset: asked.offset,
                                                    maxBytes: 256 * 1024, revision: asked.revision)
                    // Not an answer once the client it came from is replaced: the read stays where it got to.
                    guard let self, !Task.isCancelled, self.model?.filesAPI === api,
                          var r = self.fileReads[tab], r.readId == readId else { return }
                    if r.revision == nil, c.kind == "media" {
                        // Audio or video: its facts only; the player streams the bytes (`mediaFrame`).
                        self.fileReads[tab] = nil
                        self.reads[tab] = nil
                        self.media.meta(tab: tab, readId: readId, file: f, chunk: c)
                        return
                    }
                    if r.revision == nil {
                        r.revision = c.revision
                        var meta: [String: Any] = ["tabId": tab, "readId": readId, "size": c.size,
                                                   "kind": c.kind == "image" ? "image" : "text"]
                        if let t = c.mtimeMs { meta["mtime"] = t }
                        if let m = c.mime { meta["mime"] = m; r.mime = m }
                        self.send("fileMeta", meta)
                    }
                    if c.kind == "image" {
                        if let d = c.data { r.image.append(d) }
                    } else {
                        self.send("fileChunk", ["tabId": tab, "readId": readId, "offset": c.offset, "text": c.text ?? "", "done": c.eof])
                        if let at = self.openedAt, self.firstFileMs == nil { self.firstFileMs = Date().timeIntervalSince(at) * 1000 }
                    }
                    let last = c.eof || c.nextOffset <= asked.offset
                    r.offset = c.nextOffset
                    guard last else { self.fileReads[tab] = r; continue }
                    self.fileReads[tab] = nil
                    self.reads[tab] = nil
                    if !r.image.isEmpty {
                        let url: String
                        if r.image.count <= 512 * 1024 {
                            url = "data:\(r.mime);base64," + r.image.base64EncodedString()
                        } else {
                            url = self.images.serve(r.image, key: readId)
                        }
                        self.send("imageSource", ["tabId": tab, "readId": readId, "url": url])
                        if let at = self.openedAt, self.firstFileMs == nil { self.firstFileMs = Date().timeIntervalSince(at) * 1000 }
                    }
                    return
                }
            } catch {
                guard let self, !Task.isCancelled, self.model?.filesAPI === api, self.fileReads[tab]?.readId == readId else { return }
                self.fileReads[tab] = nil
                self.reads[tab] = nil
                let e = error as? FilesError ?? FilesError(code: "failed", message: "\(error)")
                var s: [String: Any] = ["tabId": tab, "readId": readId, "state": Self.state(e.code)]
                if let d = Self.detail(e) { s["detail"] = d }
                self.send("fileState", s)
            }
        }
    }

    private func watch(tab: String, _ f: FileRef) {
        if f.diff != nil { return }
        var seen: String?
        if let w = watches[tab] {
            if w.path == f.path, w.handle != nil { return }
            w.task?.cancel(); w.handle?.close()
            if w.path == f.path { seen = w.seen }
        }
        guard let h = model?.filesAPI?.watchFile(machineId: f.machineId, scope: f.scope, path: f.path) else {
            watches[tab] = Watch(path: f.path, seen: seen)
            return
        }
        let task = Task { [weak self] in
            while let e = await h.next() {
                guard let self, !Task.isCancelled else { return }
                switch e {
                case .changed(let st):
                    let seen = self.watches[tab]?.seen
                    guard let st else {
                        if seen != nil { self.send("fileState", ["tabId": tab, "state": "deleted"]) }
                        continue
                    }
                    if let s = seen, s != st.revision { self.send("fileChanged", ["tabId": tab]) }
                    self.watches[tab]?.seen = st.revision
                case .closed(let reason):
                    if reason == "root_gone" { self.send("fileState", ["tabId": tab, "state": "rootGone"]) }
                    return
                case .lagged:
                    continue
                }
            }
        }
        watches[tab] = Watch(path: f.path, seen: seen, handle: h, task: task)
    }

    // MARK: - Diff tabs (the Changes tab)

    /// The Changes model of a diff tab's workspace (followed for live updates).
    private func changes(_ f: FileRef) -> ChangesModel? {
        guard let model, let w = f.scope.workspaceId, let c = model.changesModel(machineId: f.machineId, workspaceId: w) else { return nil }
        let key = f.machineId + "/" + w
        if followed[key]?.model !== c {
            if let old = followed[key] { old.model.removeListener(old.id) }
            let id = c.addListener { [weak self, weak c] e in
                guard let self, let c else { return }
                self.changesEvent(c, e)
            }
            followed[key] = (c, id)
        }
        return c
    }

    /// Both sides of a diff tab's file: from the workspace's Changes cache when
    /// the list shows that comparison, else read one-shot.
    private func readDiff(tab: String, readId: String) {
        reads[tab]?.cancel()
        reads[tab] = nil
        guard let f = panel?.file(tab), let d = f.diff, let ws = f.scope.workspaceId else {
            diffWaiting[tab] = nil
            send("fileState", ["tabId": tab, "readId": readId, "state": "error", "detail": "This change is no longer known here. Open it again."])
            return
        }
        diffWaiting[tab] = readId
        // No client yet: the tab waits for one (`followClient` runs it).
        guard let c = changes(f) else { return }
        if c.comparison == d.comparison {
            if let s = c.status, s.comparison == d.comparison {
                guard let file = s.file(section: d.section, path: f.path) else {
                    diffWaiting[tab] = nil
                    send("fileState", ["tabId": tab, "readId": readId, "state": "clean"])
                    return
                }
                c.prefetchNeighbours(of: file, order: c.files)
                switch c.open(file) {
                case .loaded(let diff)?: sendDiff(tab: tab, readId: readId, diff: diff, workspace: ws)
                case .failed(let code, _)?: diffWaiting[tab] = nil; send("fileState", ["tabId": tab, "readId": readId, "state": Self.state(code)])
                default: break   // FileLoaded follows
                }
                return
            }
            if let e = c.failure {
                diffWaiting[tab] = nil
                var s: [String: Any] = ["tabId": tab, "readId": readId, "state": Self.state(e.code)]
                if let d = Self.detail(e) { s["detail"] = d }
                send("fileState", s)
                return
            }
            return   // the status first (changesEvent)
        }
        // The other comparison: the two sides one-shot.
        guard let api = model?.gitAPI else { return }
        let file = ChangedFile(path: f.path, oldPath: d.oldPath, section: d.section, status: d.status, old: d.old, new: d.new)
        reads[tab] = Task { [weak self] in
            @Sendable func side(_ s: GitSide?) async -> SideState {
                guard let s else { return .absent }
                do { return .loaded(try await api.readSide(machineId: f.machineId, workspaceId: ws, side: s)) } catch {
                    let e = error as? FilesError ?? FilesError(code: "failed")
                    return .unavailable(code: e.code, message: e.message)
                }
            }
            let o = await side(d.old)
            let n = await side(d.new)
            // Sides from a replaced client are not shown: the tab reads again with the new one.
            guard let self, !Task.isCancelled, self.model?.gitAPI === api else { return }
            self.reads[tab] = nil
            self.sendDiff(tab: tab, readId: readId, diff: FileDiff(file: file, old: o, new: n), workspace: ws)
        }
    }

    private func changesEvent(_ c: ChangesModel, _ e: ChangesEvent) {
        // A model a replaced client's API made: its events are that client's end, not answers (the tabs
        // read again with the new one, `followClient`).
        guard let panel, c.api === model?.gitAPI else { return }
        switch e {
        case .loaded, .lagged, .reset, .failed:
            // Tabs waiting for this workspace's status; open tabs whose file is no longer changed.
            for (tab, readId) in diffWaiting {
                guard let f = panel.file(tab), f.machineId == c.machineId, f.scope.workspaceId == c.workspaceId, reads[tab] == nil else { continue }
                readDiff(tab: tab, readId: readId)
            }
            guard let s = c.status, s.comparison == c.comparison else { return }
            for (tab, sent) in diffSent where sent.workspace == c.workspaceId {
                guard let f = panel.file(tab), f.machineId == c.machineId, f.diff?.comparison == s.comparison else { continue }
                guard let file = s.file(section: sent.section, path: sent.path) else { send("fileState", ["tabId": tab, "state": "clean"]); continue }
                // Shown before a new client: its file opened in that client's Changes, so its sides follow.
                if sent.reopen {
                    diffSent[tab]?.reopen = false
                    if c.fileLoad(file) == nil { _ = c.open(file) }
                }
            }
        case .fileLoaded(let section, let path), .fileFailed(let section, let path, _, _):
            for (tab, readId) in diffWaiting {
                guard let f = panel.file(tab), f.path == path, f.diff?.section == section, f.machineId == c.machineId,
                      f.scope.workspaceId == c.workspaceId, let file = c.file(section: section, path: path) else { continue }
                switch c.fileLoad(file) {
                case .loaded(let diff)?: sendDiff(tab: tab, readId: readId, diff: diff, workspace: c.workspaceId)
                case .failed(let code, _)?: diffWaiting[tab] = nil; send("fileState", ["tabId": tab, "readId": readId, "state": Self.state(code)])
                default: break
                }
            }
            // An open diff whose sides moved on: the page reloads it (quietly unless it is being read).
            for (tab, sent) in diffSent where diffWaiting[tab] == nil && sent.section == section && sent.path == path && sent.workspace == c.workspaceId {
                guard let file = c.file(section: section, path: path), case .loaded(let diff)? = c.fileLoad(file) else { continue }
                if diff.old.revision != sent.old || diff.new.revision != sent.new { send("fileChanged", ["tabId": tab]) }
            }
        }
    }

    private func sendDiff(tab: String, readId: String, diff: FileDiff, workspace: String) {
        guard diffWaiting[tab] == readId else { return }
        diffWaiting[tab] = nil
        let file = diff.file
        func side(_ s: SideState, _ which: String) -> [String: Any] {
            switch s {
            case .absent: return ["state": "absent"]
            case .loaded(let c):
                if c.image, let data = c.data {
                    let url = data.count <= 512 * 1024 ? "data:\(c.mime ?? ViewerImages.mime(data));base64," + data.base64EncodedString()
                        : images.serve(data, key: readId + which)
                    return ["state": "image", "size": c.size, "url": url, "mime": c.mime ?? ""]
                }
                return ["state": "text", "size": c.size]
            case .unavailable(let code, let message):
                var o: [String: Any] = ["state": Self.state(code)]
                if code == "too_large" || code == "binary" { o["size"] = file.size ?? 0 }
                if let d = Self.detail(FilesError(code: code, message: message)) { o["detail"] = d }
                return o
            }
        }
        var meta: [String: Any] = ["tabId": tab, "readId": readId, "section": file.section, "status": file.status, "binary": file.binary,
                                   "submodule": file.submodule, "old": side(diff.old, "o"), "new": side(diff.new, "n")]
        if let a = file.additions { meta["additions"] = a }
        if let d = file.deletions { meta["deletions"] = d }
        if let op = file.oldPath { meta["oldPath"] = op }
        if let o = file.old { meta["oldLabel"] = o.version.label }
        if let n = file.new { meta["newLabel"] = n.version.label }
        send("diffMeta", meta)
        for (k, s) in [("old", diff.old), ("new", diff.new)] {
            guard case .loaded(let c) = s, !c.image else { continue }
            let text = c.text ?? ""
            // In pieces (the page joins them; offsets in UTF-16 units, the page's string length).
            var i = text.startIndex, offset = 0
            repeat {
                let j = text.index(i, offsetBy: 128 * 1024, limitedBy: text.endIndex) ?? text.endIndex
                let part = String(text[i..<j])
                send("diffChunk", ["tabId": tab, "readId": readId, "side": k, "offset": offset, "text": part, "done": j == text.endIndex])
                offset += part.utf16.count
                i = j
            } while i < text.endIndex
        }
        diffSent[tab] = DiffSent(section: file.section, path: file.path, old: diff.old.revision, new: diff.new.revision, workspace: workspace)
        if let at = openedAt, firstDiffMs == nil { firstDiffMs = Date().timeIntervalSince(at) * 1000 }
        // Too large to compare (the patch can still be copied), a submodule (its commits from the patch).
        let tooLarge = [diff.old, diff.new].contains { if case .unavailable(let c, _) = $0 { return c == "too_large" }; return false }
        if tooLarge || file.submodule, let f = panel?.file(tab), let c = changes(f) {
            Task { [weak self] in
                guard let p = try? await c.patch(file), let self else { return }
                var o: [String: Any] = ["tabId": tab, "available": !p.truncated && !p.binary]
                if file.submodule { o["submodule"] = Self.submoduleCommits(p.patch) }
                self.send("diffPatch", o)
            }
        }
    }

    /// `-Subproject commit X` / `+Subproject commit Y` of a submodule's patch.
    static func submoduleCommits(_ patch: String) -> [String: String] {
        var o: [String: String] = [:]
        for l in patch.split(separator: "\n") {
            for (sign, key) in [("-", "old"), ("+", "new")] where l.hasPrefix(sign + "Subproject commit ") {
                o[key] = l.dropFirst(sign.count + 18).split(separator: "-").first.map { String($0).trimmingCharacters(in: .whitespaces) }
            }
        }
        return o
    }

    /// J / K in a diff: the next or previous file of the list, as a preview tab.
    private func nextFile(tab: String, delta: Int) {
        guard let f = panel?.file(tab), let d = f.diff, let c = changes(f), let ws = f.scope.workspaceId else { return }
        let order = c.files
        guard let i = order.firstIndex(where: { $0.section == d.section && $0.path == f.path }), order.indices.contains(i + delta) else { return }
        let next = order[i + delta]
        c.selection = next.id
        model?.openChange(machineId: f.machineId, workspaceId: ws, file: next, pinned: false)
        if let p = panel?.pendingOpen { open(p) }
    }

    private func copyPatch(tab: String) {
        guard let f = panel?.file(tab), let d = f.diff, let c = changes(f) else { return }
        let file = c.file(section: d.section, path: f.path) ?? ChangedFile(path: f.path, oldPath: d.oldPath, section: d.section, status: d.status)
        Task { [weak self] in
            guard let p = try? await c.patch(file), !p.truncated else { return }
            self?.copy(p.patch)
        }
    }

    /// Opens a changed file (the Changes list, Show Changes) in this viewer.
    public func openChange(_ p: FilePanelStore.PendingOpen) { open(p) }

    public func closeAll() {
        for (_, r) in reads { r.cancel() }
        reads = [:]
        fileReads = [:]
        for (_, w) in watches { w.task?.cancel(); w.handle?.close() }
        watches = [:]
        media.end()
    }

    /// Follows the client (`Shell.syncFiles` runs this on its attach and replacement, the phone's file
    /// sheet too). Another one: what ran with the old one ends; the reads it had not finished go on with
    /// the new one, a file from where it got to (with none they wait, the page showing them loading); the
    /// watched files are watched with it from the revision last seen, so a change made meanwhile still
    /// shows; the shown diffs follow its Changes.
    public func followClient() {
        let files = model?.filesAPI, git = model?.gitAPI
        guard files !== apis.files || git !== apis.git else { return }
        apis = (files, git)
        media.follow(files)
        for (_, r) in reads { r.cancel() }
        reads = [:]
        for (tab, w) in watches {
            w.task?.cancel(); w.handle?.close()
            watches[tab] = Watch(path: w.path, seen: w.seen)
            if let f = panel?.file(tab), f.path == w.path { watch(tab: tab, f) } else { watches[tab] = nil }
        }
        for tab in fileReads.keys { runRead(tab) }
        for (tab, readId) in diffWaiting { readDiff(tab: tab, readId: readId) }
        for tab in diffSent.keys {
            diffSent[tab]?.reopen = true
            if let f = panel?.file(tab) { _ = changes(f) }
        }
    }

    // MARK: - Navigation

    public func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        // The page itself only; links go through the host (`openLink`).
        action.navigationType == .other && action.request.url?.isFileURL == true ? .allow : .cancel
    }

    public var isReady: Bool { ready }

    /// A page expression's value (the checks read `yahuiViewer.debug()`).
    public func evaluate(_ js: String) async -> String {
        do {
            let v = try await webView.callAsyncJavaScript("return await (\(js));", arguments: [:], in: nil, contentWorld: .page)
            if let s = v as? String { return s }
            if let v { return "\(v)" }
            return "null"
        } catch {
            return "{\"error\":\(ChatWebController.js("\(error)"))}"
        }
    }
}

/// Holds the viewer's script handler weakly (WebKit retains its handlers).
private final class ViewerHandler: NSObject, WKScriptMessageHandler {
    weak var target: ViewerController?
    init(_ t: ViewerController) { target = t }
    func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage) {
        MainActor.assumeIsolated { target?.receive(m.body) }
    }
}

/// `yahui-file:` URLs for images too large for a data URL: the bytes a read
/// collected, served once by key.
final class ViewerImages: NSObject, WKURLSchemeHandler, @unchecked Sendable {
    private var store: [String: Data] = [:]
    private let lock = NSLock()

    func serve(_ data: Data, key: String) -> String {
        lock.lock(); store[key] = data; lock.unlock()
        return "yahui-file://image/\(key)"
    }

    func webView(_ webView: WKWebView, start task: any WKURLSchemeTask) {
        let key = task.request.url?.lastPathComponent ?? ""
        lock.lock(); let data = store[key]; lock.unlock()
        guard let data, let url = task.request.url else {
            task.didFailWithError(NSError(domain: "yahui-file", code: 404))
            return
        }
        task.didReceive(URLResponse(url: url, mimeType: Self.mime(data), expectedContentLength: data.count, textEncodingName: nil))
        task.didReceive(data)
        task.didFinish()
    }

    func webView(_ webView: WKWebView, stop task: any WKURLSchemeTask) {}

    static func mime(_ d: Data) -> String { MessageImage.sniff(d) ?? "application/octet-stream" }
}

#if os(macOS)
/// The viewer's web view on the Mac: its context menu from the page's
/// `contextTarget`, and the keys the app's menus would take
/// routed to the page while it has the keyboard.
public final class ViewerWKWebView: WKWebView {
    weak var controller: ViewerController?

    public override func validRequestor(forSendType sendType: NSPasteboard.PasteboardType?,
                                        returnType: NSPasteboard.PasteboardType?) -> Any? { nil }

    public override func willOpenMenu(_ menu: NSMenu, with event: NSEvent) {
        super.willOpenMenu(menu, with: event)
        let copy = menu.items.first { $0.identifier?.rawValue == "WKMenuItemIdentifierCopy" }
        menu.removeAllItems()
        guard let c = controller, let t = c.contextTarget, let at = c.contextTargetAt, Date().timeIntervalSince(at) < 1 else {
            if let copy { menu.addItem(copy) }
            return
        }
        let tab = t["tabId"] as? String
        func item(_ title: String, _ name: String) {
            let i = NSMenuItem(title: title, action: #selector(run(_:)), keyEquivalent: "")
            i.target = self
            i.representedObject = [name, tab ?? ""]
            menu.addItem(i)
        }
        switch t["area"] as? String {
        case "tab":
            item("Close", "closeTab"); item("Close Others", "closeOtherTabs")
            if t["preview"] as? Bool == true { item("Keep Open", "pinTab") }
            menu.addItem(.separator())
            item("Copy Path", "copyAbsolutePath"); item("Copy Relative Path", "copyPath")
        case "image":
            item("Copy Path", "copyAbsolutePath")
        case "editor", "preview":
            if let copy, t["selection"] as? Bool == true { menu.addItem(copy); menu.addItem(.separator()) }
            item("Copy Path", "copyAbsolutePath"); item("Copy Relative Path", "copyPath")
            item("Copy Line Reference", "copyLineReference"); item("Copy File", "copyFile")
            menu.addItem(.separator())
            item("Find…", "find"); item("Go to Line…", "gotoLine"); item("Wrap Lines", "toggleWrap")
        default:
            if let copy { menu.addItem(copy) }
        }
        Self.lastMenu = menu.items.map { $0.isSeparatorItem ? "-" : $0.title }
    }

    public nonisolated(unsafe) static var lastMenu: [String] = []

    @objc func run(_ sender: NSMenuItem) {
        guard let a = sender.representedObject as? [String], a.count == 2 else { return }
        controller?.command(a[0], tabId: a[1].isEmpty ? nil : a[1])
    }

    /// Keys the app's menus would take (⌘W, ⌘F, ⌘G, ⇧⌘G, ⌘L, ⇧⌘V, ⌃Tab): the viewer's while it has the keyboard.
    public override func performKeyEquivalent(with event: NSEvent) -> Bool {
        guard let c = controller, window?.firstResponder.map({ ($0 as? NSView)?.isDescendant(of: self) ?? false }) == true,
              let name = Self.command(for: event) else { return super.performKeyEquivalent(with: event) }
        c.command(name)
        return true
    }

    static func command(for e: NSEvent) -> String? {
        let f = e.modifierFlags.intersection(.deviceIndependentFlagsMask)
        let k = e.charactersIgnoringModifiers?.lowercased() ?? ""
        if f == .command {
            switch k { case "w": return "closeTab"; case "f": return "find"; case "g": return "findNext"; case "l": return "gotoLine"; default: return nil }
        }
        if f == [.command, .shift] {
            switch k { case "g": return "findPrevious"; case "v": return "togglePreview"; default: return nil }
        }
        if e.keyCode == 48, f.contains(.control) { return f.contains(.shift) ? "previousTab" : "nextTab" }
        return nil
    }

    /// The viewer has the keyboard.
    public var hasKeyboard: Bool { window?.firstResponder.map { ($0 as? NSView)?.isDescendant(of: self) ?? false } ?? false }
}
#endif
