#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import DesignSystem
import Observation
import SwiftUI
import WebKit

#if os(macOS)
typealias WebViewportBase = NSView
#else
typealias WebViewportBase = UIView
#endif

/// A view that shows a kept page (a chat's or a file viewer's): one of the claimants of the page's viewport
/// (`WebViewport.claim`).
@MainActor protocol WebViewportHost: AnyObject {
    /// The view the viewport goes into, under its other subviews.
    var viewportParent: WebViewportBase { get }
    /// The host has the viewport from now on (true), or no longer (false). It can have it back without an update of its
    /// own (the newer host went), so what it sets on the page is set here.
    func holdChanged(_ holds: Bool)
}

/// The page stays in this view for its lifetime. Only the viewport changes
/// hosts. Wait for real bounds before reflowing a long document.
///
/// Its hosts claim it by `NewestClaim`: the newest live one has it, and when that one goes the newest remaining one
/// has it back at once.
final class WebViewport: WebViewportBase {
    private lazy var claims = NewestClaim<any WebViewportHost> { [weak self] old, new in
        guard let self else { return }
        if let new { self.move(into: new.viewportParent) } else { self.removeFromSuperview() }
        old?.holdChanged(false)
        new?.holdChanged(true)
    }

    func claim(_ host: any WebViewportHost) { claims.claim(host) }
    func release(_ host: any WebViewportHost) { claims.release(host) }

    /// From one host straight into the next: the page is in no moment without a superview.
    private func move(into parent: WebViewportBase) {
        #if os(macOS)
        parent.addSubview(self, positioned: .below, relativeTo: nil)
        parent.needsLayout = true
        #else
        parent.insertSubview(self, at: 0)
        parent.setNeedsLayout()
        #endif
        fit(in: parent)
    }

    func install(_ page: WKWebView) {
        #if os(macOS)
        page.autoresizingMask = [.width, .height]
        #else
        page.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        #endif
        addSubview(page)
    }

    func fit(in host: WebViewportBase) {
        guard superview === host, !host.bounds.isEmpty, frame != host.bounds else { return }
        frame = host.bounds
    }
}

/// The chat pane: one transparent web view per pane (Resources/Chat), fed by
/// the pane's `ChatSession`. The page renders and keeps the reading position;
/// this side owns the watch, content reads, sending and the bridge.
/// Kept per pane (machine/pane) so switching between chat and terminal, or
/// tabs, never reloads it; the terminal's view stays connected meanwhile
/// (its surface parks).
/// Per model: the Test Run window's shell has a model of its own beside the
/// main window's, and neither prunes nor reuses the other's pages.
@MainActor public final class ChatViewRegistry {
    public static let shared = ChatViewRegistry()
    private var controllers: [String: ChatWebController] = [:]

    private func key(_ machineId: String, _ paneId: String, _ model: AppModel) -> String {
        "\(UInt(bitPattern: ObjectIdentifier(model).hashValue))/\(machineId)/\(paneId)"
    }

    public func controller(machineId: String, paneId: String, model: AppModel) -> ChatWebController {
        let k = key(machineId, paneId, model)
        if let c = controllers[k], c.model === model { return c }
        // A pane created here, now shown under the id its create returned: the page its pending
        // pane showed goes on (not loaded again).
        if let local = model.pendingPane(machineId, paneId)?.id, local != paneId,
           let c = controllers[key(machineId, local, model)], c.model === model {
            controllers.removeValue(forKey: key(machineId, local, model))
            c.handOver(to: paneId)
            controllers[k] = c
            return c
        }
        prune(model: model)
        let c = ChatWebController(machineId: machineId, paneId: paneId, model: model)
        controllers[k] = c
        return c
    }

    /// The page of a pane; `model` nil: of any model (an app with one).
    public func existing(machineId: String, paneId: String, model: AppModel? = nil) -> ChatWebController? {
        controllers.values.first { $0.machineId == machineId && $0.paneId == paneId && (model == nil || $0.model === model) }
    }
    public var all: [ChatWebController] { Array(controllers.values) }

    /// Drops `model`'s views of panes that no longer exist or show neither a conversation nor an agent
    /// being started, and the views of models that are gone.
    public func prune(model: AppModel) {
        // The iPhone's sub-agent sheets keep their pages ("sub:" pseudo panes): reopened, they are where they were.
        for (k, c) in controllers {
            let gone = c.model == nil
                || (c.model === model && !c.paneId.hasPrefix("sub:") && !model.paneHasChatPage(c.machineId, c.paneId))
            guard gone else { continue }
            c.detach()
            controllers.removeValue(forKey: k)
        }
    }

    /// Drops every view of `model` (its window closed).
    public func remove(model: AppModel) {
        for (k, c) in controllers where c.model === model || c.model == nil {
            c.detach()
            controllers.removeValue(forKey: k)
        }
    }
}

/// Holds the page's script handler weakly (WebKit retains its handlers).
private final class WeakHandler: NSObject, WKScriptMessageHandler {
    weak var target: ChatWebController?
    init(_ t: ChatWebController) { target = t }
    func userContentController(_ c: WKUserContentController, didReceive m: WKScriptMessage) {
        MainActor.assumeIsolated { target?.receive(m.body) }
    }
}

@MainActor public final class ChatWebController: NSObject, WKNavigationDelegate {
    public let machineId: String
    /// The pane's id; a pending pane's page moves to the id its create returned (`handOver`).
    public private(set) var paneId: String
    public let webView: WKWebView
    // Keep the page in its own viewport even while its tab has no SwiftUI host.
    private let viewport = WebViewport()
    weak var model: AppModel?
    public private(set) var session: ChatSession?
    private(set) var child: ChatSession?
    private var ready = false
    private var queued: [String] = []
    private var theme: String?
    private var metaJSON: String?
    /// The pane's launch (`Terminal.launch` as JSON) while an agent is being started; the page's `setLaunch`.
    private(set) var launchJSON: String?
    /// Time to first content on the page (ms from the reset), the last page error, messages handled.
    public private(set) var firstContentMs: Double?
    public private(set) var messages = 0
    /// The last message the page said a menu is opening on.
    public private(set) var contextMessage: ContextMessage?
    /// The native message box on touch: the page draws no composer of its own
    /// (`meta.nativeComposer`) and the box follows the page's `composerState`.
    public let composerLink = ChatComposerLink()
    /// The pane shows the native box (its meta says `nativeComposer`): the keyboard handoff and the
    /// attachment chips go to the box.
    public private(set) var nativeComposer = false
    /// The pane's terminal when the shown session was attached: the next session on the same terminal is its
    /// chat binding moved to another conversation, and the draft goes with it (`carriesDraft`).
    private var attachedTerminal: String?
    /// A carried draft's chips, attached again to the shown conversation once it takes attachments (an upload
    /// belongs to the conversation it was made for: docs/01-overview/01.07).
    var carriedChips: [AttachmentChip] = []
    /// This page in the model's latency traces (`TraceBook`): its taps' traces wait for its paint notices.
    let traceKey = UUID().uuidString
    private var tracingObserver: NSObjectProtocol?

    /// The model's traces (Latency debug).
    var traces: TraceBook? { model?.traces }

    /// A tap of this page begins its trace (nil while Latency debug is off).
    func traceBegin(_ action: String, subject: String? = nil) -> String? {
        traces?.pageBegin(action, page: traceKey, machineId: machineId, paneId: paneId, subject: subject,
                          conversationId: session?.conversationId)
    }

    /// Where this page's links are (`AppModel.openLink`): its machine, its pane's workspace and
    /// terminal, its conversation.
    var linkSource: LinkSource {
        let pane = model?.catalog.catalog(machineId)?.pane(paneId)
        return LinkSource(machineId: machineId, workspaceId: pane?.workspaceId, terminalId: pane?.terminalId,
                          conversationId: session?.conversationId)
    }

    /// A link of this page (a web link, or a file link as its message wrote it), opened by the rules
    /// of `AppModel.openLink`; `line`: where a file shows when the link names none.
    func open(link raw: String, line: Int? = nil) {
        guard let model else { return }
        let source = linkSource
        Task { await model.openLink(raw, from: source, line: line) }
    }

    func copyText(_ s: String) {
        #if os(macOS)
        NSPasteboard.yahui.clearContents()
        NSPasteboard.yahui.setString(s, forType: .string)
        #else
        UIPasteboard.general.string = s
        #endif
    }

    init(machineId: String, paneId: String, model: AppModel) {
        self.machineId = machineId; self.paneId = paneId; self.model = model
        let config = WKWebViewConfiguration()
        config.websiteDataStore = .nonPersistent()
        #if os(macOS)
        // Developer extras stay on (Safari's Web Inspector); the context menu drops Inspect Element (ChatWKWebView).
        config.preferences.setValue(true, forKey: "developerExtrasEnabled")
        webView = ChatWKWebView(frame: .zero, configuration: config)
        #if os(macOS)
        (webView as? ChatWKWebView)?.paneKey = "\(machineId)/\(paneId)"
        #endif
        #else
        TouchChatPage.configure(config)
        webView = ChatPhoneWebView(frame: .zero, configuration: config)
        #endif
        super.init()
        composerLink.backend = ChatWebComposerBackend(controller: self)
        // Latency debug switched: the page posts its paint notices, or stops.
        tracingObserver = NotificationCenter.default.addObserver(forName: DebugSwitches.latencyChanged, object: nil, queue: .main) { [weak self] n in
            let on = n.object as? Bool == true
            MainActor.assumeIsolated { self?.call("yahuiChat.setLatencyTracing(\(on))") }
        }
        followLaunch()
        viewport.install(webView)
        #if os(macOS)
        ChatPopupDismissal.install()
        ChatEditMenu.install()
        #endif
        config.userContentController.add(WeakHandler(self), name: "yahui")
        #if os(macOS)
        webView.setValue(false, forKey: "drawsBackground")
        webView.navigationDelegate = self
        webView.allowsMagnification = false
        webView.setAccessibilityLabel("Conversation")
        #else
        webView.navigationDelegate = self
        webView.uiDelegate = self
        TouchChatPage.configure(webView)
        // A sub-agent sheet's page is told apart from the pane's page behind it (VoiceOver, UI tests).
        if paneId.hasPrefix(SubagentSheets.panePrefix) { webView.accessibilityLabel = "Sub-agent conversation" }
        #endif
        if let url = Self.page { webView.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent().deletingLastPathComponent()) }
    }

    /// The page in the packaged app's resource bundle, else SwiftPM's module bundle.
    static let page: URL? = {
        if let r = Bundle.main.resourceURL {
            let packaged = r.appendingPathComponent("YahuiApp_ChatHost.bundle/Chat/index.html")
            if FileManager.default.fileExists(atPath: packaged.path) { return packaged }
        }
        return Bundle.module.url(forResource: "Chat", withExtension: nil)?.appendingPathComponent("index.html")
    }()

    // MARK: - Session

    /// The pending pane this page showed has the id its create returned: the page is that pane's now.
    /// (The launch follow reads `paneId` when it next runs.)
    func handOver(to paneId: String) {
        model?.chats.handOverPane(machineId: machineId, from: self.paneId, to: paneId)
        self.paneId = paneId
        #if os(macOS)
        (webView as? ChatWKWebView)?.paneKey = "\(machineId)/\(paneId)"
        #endif
    }

    /// Shows this session (a new conversation resets the page). The same terminal bound to another
    /// conversation (a session resumed or started in it, a session check that followed it): the draft, text
    /// and chips, goes with it, after that conversation's own.
    func attach(_ s: ChatSession?) {
        guard s !== session else { return }
        let terminal = model?.catalog.catalog(machineId)?.pane(paneId)?.terminalId
        let carry = Self.carriesDraft(from: (attachedTerminal, session?.conversationId), to: (terminal, s?.conversationId))
        let chips = carry ? takeDraftChips() : []
        attachedTerminal = s == nil ? nil : terminal
        session?.sink = nil
        session = s
        failure = nil
        firstContentMs = nil
        call(resetJS(carry: carry))
        // The launch as it is now, after the reset (an agent's session bound: none).
        call(ChatLaunchContract.setLaunch(launchJSON))
        // The new conversation's attachment chips (the text comes with the reset), a carried draft's attached again.
        carriedChips = chips
        reattachCarried()
        pushAttachments()
        s?.sink = { [weak self] p in self?.push(p) }
    }

    /// The shown conversation changes because the terminal's chat binding moved: a session was shown for a
    /// terminal, and the same terminal is bound to another conversation now. A pane that shows no session
    /// before or after (an agent ended, a launch) carries nothing.
    static func carriesDraft(from old: (terminal: String?, conversation: String?), to new: (terminal: String?, conversation: String?)) -> Bool {
        guard let t = old.terminal, let a = old.conversation, let b = new.conversation else { return false }
        return t == new.terminal && a != b
    }

    /// Shows this session and the pane's launch (`launch`: the terminal's launch as JSON, nil: none).
    /// The binding replaces the launch in one catalog change: the page is reset for the
    /// conversation (the hand-over), then told the launch is gone. A launch told gone without that
    /// reset ended without a conversation (chat.js: its waiting messages become a draft).
    func attach(_ s: ChatSession?, launch: String?) {
        let changed = launch != launchJSON
        launchJSON = launch
        if s !== session {
            attach(s)
        } else if changed {
            call(ChatLaunchContract.setLaunch(launch))
        }
    }

    /// A launch that ends without a session (declined, the agent or the terminal gone, the start refused)
    /// leaves the pane on its terminal, where no view updates the page: the page is told here
    /// (`setLaunch(null)`), so its waiting messages become a draft and no later launch sends them. A
    /// binding is the view's (`attach(_:launch:)`: the conversation first, then the launch gone).
    private func followLaunch() {
        guard let model else { return }
        let mid = machineId, pid = paneId
        withObservationTracking {
            _ = model.paneHasChatPage(mid, pid)
        } onChange: { [weak self] in
            // Called before the change is made: read after it.
            Task { @MainActor [weak self] in self?.launchChanged() }
        }
    }

    private func launchChanged() {
        guard let model else { return }
        if launchJSON != nil, !model.paneHasChatPage(machineId, paneId) {
            launchJSON = nil
            call(ChatLaunchContract.setLaunch(nil))
        }
        followLaunch()
    }

    /// No session because the conversation could not be watched: the page says why instead of
    /// loading forever (chat.js `closed`). Kept until the next attach: every `ready` tells it again
    /// after the page's reset (a failure that came before the page listened was dropped).
    private var failure: String?
    func showFailure(_ reason: String) {
        guard session == nil, failure != reason else { return }
        failure = reason
        call("yahuiChat.closed(\(Self.js(reason)))")
    }

    func detach() {
        traces?.pageClosed(page: traceKey)
        if let o = tracingObserver { NotificationCenter.default.removeObserver(o); tracingObserver = nil }
        session?.sink = nil
        session = nil
        failure = nil
        if let c = child {
            c.close()
            child = nil
            model?.showSubagent(nil, machineId: machineId, paneId: paneId)
        }
    }

    /// The page's reset for the shown session: with the last reading
    /// position in this conversation (the page reports it), so a page made
    /// again (this view recreated, the web content reloaded) opens where the
    /// user was, or at the bottom when they were following it; and with the
    /// conversation's draft and its key (the page saves the draft under the
    /// key it was typed for, so it never becomes another conversation's). `carry`: the terminal's chat
    /// binding moved here, and the page's draft comes along (chat.js `reset`).
    private func resetJS(carry: Bool = false) -> String {
        let key = draftKey, draft = model?.chats.draft(key: key) ?? ""
        var fields = "\"draftKey\":\(Self.js(key)),\"draft\":\(Self.js(draft))"
        if carry { fields += ",\"carry\":true" }
        if let s = session, let p = model?.chats.position(machineId: machineId, conversationId: s.conversationId) {
            fields += ",\"position\":\(p)"
        }
        return "yahuiChat.reset({\(fields)})"
    }

    func setMeta(_ json: String) {
        guard json != metaJSON else { return }
        metaJSON = json
        call("yahuiChat.setMeta(\(json))")
        let native = (try? JSONSerialization.jsonObject(with: Data(json.utf8)) as? [String: Any])?["nativeComposer"] as? Bool == true
        if native != nativeComposer { nativeComposer = native; if native { pushAttachments() } }
    }

    func setTheme(_ id: String) {
        guard id != theme else { return }
        theme = id
        call("yahuiChat.setTheme(\(Self.js(id)))")
    }

    private func push(_ p: ChatPush) {
        switch p {
        case .reset: call("yahuiChat.reset({})")
        case let .apply(header, upserts, removed):
            call("yahuiChat.apply({\"header\":\(header),\"upserts\":[\(upserts.joined(separator: ","))],\"removed\":\(Self.json(removed))})")
        case let .loading(on, error): call("yahuiChat.setLoading(\(on), \(error.map(Self.js) ?? "null"))")
        case .outbox(let o): call("yahuiChat.setOutbox(\(Self.json(o)))")
        case .composer(let c): call("yahuiChat.setComposer(\(Self.json(c)))")
        // The watch ended: a page still loading says why instead of loading forever (chat.js `closed`).
        case .closed(let reason): call("yahuiChat.closed(\(Self.js(reason)))")
        }
    }

    /// The composer is to take the keyboard once the page is ready (a handoff to a page still loading).
    var composerFocusPending = false
    /// The user hid this pane's composer (Show or Hide Composer): kept per pane in the chat store, so the pane's
    /// other renderer reads the same choice.
    public var composerHidden: Bool { model?.chats.composerHidden(machineId: machineId, paneId: paneId) ?? false }

    private var composerIsHidden: Bool { composerLink.isHidden }

    /// Appearance rules are independent of a pane's manual Show/Hide toggle.
    func setAutomaticallyHidden(_ hidden: Bool) {
        guard composerLink.automaticallyHidden != hidden else { return }
        let wasHidden = composerIsHidden
        composerLink.automaticallyHidden = hidden
        if composerIsHidden {
            composerFocusPending = false
            composerLink.focusPending = false
        }
        if wasHidden != composerIsHidden {
            call("yahuiChat.setComposerHidden(\(composerIsHidden), false)")
        }
    }
    #if os(iOS)
    /// The page draws under the safe areas (`TouchChatPage.viewport`): set by each host as it takes the web
    /// view (the iPhone's full-screen pane, not an iPad plate), so a kept page moved to another host follows it.
    private(set) var coversSafeArea = false

    func setCoversSafeArea(_ on: Bool) {
        guard on != coversSafeArea else { return }
        coversSafeArea = on
        call(TouchChatPage.viewport(cover: on))
    }

    /// The page's text size on top of Dynamic Type (`PageZoom`): set by each host on every update (an iPad
    /// plate's chat text size, 1 elsewhere), so a kept page moved to another host follows it. `ready` sets it again
    /// over the zoom the page loaded with.
    private var zoom = PageZoom()
    private(set) var textScale: CGFloat = 1

    func setTextScale(_ scale: CGFloat) {
        textScale = scale
        if ready { zoom.apply(webView, scale: scale) }
    }
    #endif

    func call(_ js: String) {
        // Before the page is ready nothing is sent: `ready` replays the whole state.
        guard ready else { return }
        if let evaluated { evaluated(js) } else { webView.evaluateJavaScript(js, completionHandler: nil) }
    }

    /// Tests: receives what `call` sends to the page instead of the web view (nil: the web view).
    var evaluated: ((String) -> Void)?

    // MARK: - From the page

    func receive(_ body: Any) {
        guard let m = body as? [String: Any], let type = m["type"] as? String else { return }
        messages += 1
        if receiveAttachment(type, m) { return }
        if receiveLaunch(type, m) { return }
        switch type {
        case "ready":
            // Everything again, now that the page listens (calls before were dropped).
            ready = true
            queued = []
            composerLink.pageLoaded()
            #if os(iOS)
            call(TouchChatPage.viewport(cover: coversSafeArea))
            zoom.apply(webView, scale: textScale, newDocument: true)
            #endif
            if let theme { call("yahuiChat.setTheme(\(Self.js(theme)))") }
            if let metaJSON { call("yahuiChat.setMeta(\(metaJSON))") }
            // Before the reset: its first frame is the pane's `pane.open` paint.
            if model?.debug.latencyTracing == true { call("yahuiChat.setLatencyTracing(true)") }
            call(resetJS())
            // The state after the reset, a watch that ended included (the session's replay), or why
            // there is no session.
            if let session { session.replay() } else if let failure { call("yahuiChat.closed(\(Self.js(failure)))") }
            // The attachments of this device's recent sends (their images are answered from memory when read).
            call("yahuiChat.sentAttachments(\(Self.jsonAny(SentAttachments.shared.pagePayload(machineId: machineId, paths: []))))")
            if launchJSON != nil { call(ChatLaunchContract.setLaunch(launchJSON)) }
            if composerIsHidden { call("yahuiChat.setComposerHidden(true, false)") }
            if composerFocusPending {
                composerFocusPending = false
                focusComposer()
            }
        #if os(iOS)
        case "quoteDrag":
            // A selection dragged out of the transcript: dropped on a native box, it is that quote.
            if let t = m["text"] as? String { QuoteDrag.started(t) }
        case "pageKeyboard":
            // One of the page's own fields (a card's answer, an edit) took or left the keyboard: the native
            // box's holds it otherwise (KeyboardHandoff).
            KeyboardHandoff.chatFocus("\(machineId)/\(paneId)", m["on"] as? Bool == true)
        #endif
        case "loadEarlier":
            // Traced (`history.older`): its requests carry the trace; the page's paint ends it.
            let trace = traceBegin("history.older")
            TraceScope.$id.withValue(trace) { session?.loadEarlier() }
        case "loadItems":
            // Work loaded on demand (the contract at the top of chat.js): read, merged and pushed as any change, then answered.
            guard let req = m["req"] as? String else { return }
            let s = m["child"] as? Bool == true ? child : session
            let ids = m["ids"] as? [String] ?? [], runs = m["runs"] as? [String] ?? []
            let head = m["head"] as? Bool ?? false, since = m["since"] as? String
            guard let s, ids.isEmpty != runs.isEmpty else {
                call("yahuiChat.itemsResult(\(Self.jsonAny(["req": req, "error": "not_ready"])))")
                return
            }
            Task { @MainActor [weak self] in
                let error = await s.loadItems(ids: ids, runs: runs, head: head, since: since)
                var out: [String: Any] = ["req": req]
                if let error { out["error"] = error }
                self?.call("yahuiChat.itemsResult(\(Self.jsonAny(out)))")
            }
        case "readContent":
            // A row of the sub-agent panel (`child`) reads from the sub-agent's conversation, never the pane's.
            guard let s = m["child"] as? Bool == true ? child : session,
                  let req = m["req"] as? String, let id = m["id"] as? String, let version = m["version"] as? String else { return }
            let size = (m["size"] as? NSNumber)?.uint64Value ?? 0
            let offset = (m["offset"] as? NSNumber)?.uint64Value ?? 0
            let max = (m["max"] as? NSNumber)?.uint64Value ?? 32768
            let asURL = (m["as"] as? String) == "dataurl"
            let mime = m["mime"] as? String
            if id.hasPrefix("att:") {
                // A user message's attachment image: read through the controlled read (files.read, link
                // scope of this conversation, the block's own path; never any other path or URL).
                // `cap`: a Markdown image's thumbnail (size unknown) is not read past it.
                readAttachmentImage(req: req, path: String(id.dropFirst(4)), mime: mime, cap: (m["cap"] as? NSNumber)?.intValue, in: s)
                return
            }
            Task { @MainActor [weak self] in
                var out: [String: Any]
                do {
                    let r = try await s.readContent(id: id, version: version, size: size, offset: offset, maxBytes: max)
                    out = ["nextOffset": r.nextOffset, "eof": r.eof, "size": r.size]
                    // Labelled by the image's real type: its bytes', else its block's.
                    if asURL { out["dataUrl"] = "data:\(MessageImage.mime(r.data, declared: mime));base64," + r.data.base64EncodedString() } else { out["text"] = r.text ?? "" }
                } catch let e as ChatSendError {
                    // `gone`: the bytes are not there any more (a stale version, or none): no retry brings them back.
                    let gone = e.contentGone
                    out = ["error": gone ? "no longer available" : "connection lost", "gone": gone]
                } catch {
                    out = ["error": "connection lost"]
                }
                self?.call("yahuiChat.content(\(Self.js(req)), \(Self.jsonAny(out)))")
            }
        case "openTerminal": model?.showTerminal(machineId, paneId)
        case "openLink":
            // A web link (`url`), or a file link as the message wrote it (`kind: local`, `link`; its
            // `line`): the rules of `AppModel.openLink`. A file opens in the viewer, resolved on this
            // conversation's machine for this terminal/conversation, never with the system's opener.
            if let raw = m["kind"] as? String == "local" ? m["link"] as? String : m["url"] as? String {
                open(link: raw, line: (m["line"] as? NSNumber)?.intValue)
            }
        case "herdrAddress":
            // A Herdr address in a message: the pane it names from this page's pane, after the confirmation.
            if let address = m["address"] as? String { model?.openHerdrAddress(address, machineId: machineId, paneId: paneId) }
        case "copyForwarded":
            // Copy Forwarded Address: the forward made (or reused), its address copied.
            guard let model, let s = m["url"] as? String else { return }
            let mid = machineId
            Task { [weak self] in
                guard let u = await model.forwards.forwardedAddress(s, machineId: mid) else { return }
                self?.copyText(u)
            }
        case "stopForward":
            guard let model, let s = m["url"] as? String, let p = model.forwards.plan(s, machineId: machineId)?.remotePort,
                  let f = model.forwards.forward(machineId: machineId, remotePort: p) else { return }
            model.forwards.stop(f.id)
        case "linkMenu" where m["kind"] as? String == "web":
            // A loopback link of another machine: Copy Forwarded Address, and Stop Forwarding while one exists.
            guard let model, let s = m["url"] as? String, let token = m["token"] as? String,
                  let p = model.forwards.plan(s, machineId: machineId) else { return }
            var items = ["forwardCopy"]
            if let port = p.remotePort, model.forwards.forward(machineId: machineId, remotePort: port) != nil { items.append("forwardStop") }
            call("yahuiChat.linkMenuAdd(\(Self.jsonAny(["token": token, "items": items])))")
        case "showChanges":
            // Open in Diff (a file a turn changed), a local link's Show Changes: the file's diff in the
            // workspace's Changes, else the file itself (AppModel.showChanges).
            guard let model, let link = m["link"] as? String else { return }
            let pane = model.catalog.catalog(machineId)?.pane(paneId)
            let conversation = session?.conversationId
            let mid = machineId, line = (m["line"] as? NSNumber)?.intValue
            Task { await model.showChanges(machineId: mid, link: link, workspaceId: pane?.workspaceId, terminalId: pane?.terminalId,
                                           conversationId: conversation, line: line) }
        case "linkMenu":
            // A local link's menu: "Show Changes" when the file is in its workspace's changes.
            guard let model, let link = m["link"] as? String, let token = m["token"] as? String else { return }
            let pane = model.catalog.catalog(machineId)?.pane(paneId)
            let conversation = session?.conversationId
            let mid = machineId
            Task { [weak self] in
                guard await model.resolvedChange(machineId: mid, link: link, workspaceId: pane?.workspaceId, terminalId: pane?.terminalId,
                                                 conversationId: conversation) != nil else { return }
                self?.call("yahuiChat.linkMenuAdd(\(Self.jsonAny(["token": token, "items": ["changes"]])))")
            }
        case "contextMessage":
            // The message under a context menu or a long press.
            let id = m["id"] as? String
            contextMessage = ContextMessage(id: id, text: m["text"] as? String ?? "", selection: m["selection"] as? Bool ?? false, at: Date())
            #if os(macOS)
            (webView as? ChatWKWebView)?.contextMessage = contextMessage
            #else
            (webView as? ChatPhoneWebView)?.contextMessage = contextMessage
            #endif
        case "copy":
            #if os(macOS)
            NSPasteboard.yahui.clearContents()
            NSPasteboard.yahui.setString(m["text"] as? String ?? "", forType: .string)
            #else
            UIPasteboard.general.string = m["text"] as? String ?? ""
            #endif
        case "draft":
            // Saved under the key the page typed it for (resetJS): a save that arrives after the pane
            // moved to another conversation still lands on the one it belongs to.
            let key = (m["key"] as? String).flatMap { $0.hasPrefix(machineId + "/") ? $0 : nil } ?? draftKey
            model?.chats.setDraft(m["text"] as? String ?? "", key: key)
        case "position":
            // The reading position in this conversation (resetJS).
            if let p = m["position"] as? [String: Any], let s = session, JSONSerialization.isValidJSONObject(p),
               let d = try? JSONSerialization.data(withJSONObject: p) {
                model?.chats.setPosition(String(decoding: d, as: UTF8.self), machineId: machineId, conversationId: s.conversationId)
            }
        case "dismissTasks":
            // Finished sub-agents and background tasks dismissed from the strip: kept per conversation (meta.dismissedTasks).
            if let ids = m["ids"] as? [String], let conv = model?.chatBinding(machineId, paneId)?.conversationId {
                model?.chats.dismissTasks(ids, machineId: machineId, conversationId: conv)
            }
        case "send":
            // `force`: Send anyway (03.03 §9), after the page's confirmation.
            guard let s = session, let text = m["text"] as? String else { return }
            let force = m["force"] as? Bool == true
            // Attachments (01.07): the chips' ids, every one ready (the page waits for uploads).
            let chipIds = m["attachments"] as? [String] ?? []
            guard let ids = readyAttachmentIds(chipIds) else {
                call("yahuiChat.sendResult(\(Self.jsonAny(["receipt": "refused", "reason": "attachment_incomplete", "message": "an attachment is not ready"])))")
                return
            }
            // Traced (`message.send`): until the page drew the record in the place of its outbox entry.
            let trace = traceBegin("message.send")
            let sent = sentAttachments(chipIds)
            Task { @MainActor [weak self] in
                let r = await TraceScope.$id.withValue(trace) { await s.send(text, attachments: ids, force: force) }
                self?.traces?.pageAnswered(trace, refused: r.receipt == "refused" ? r.reason ?? "refused" : nil, subject: r.commandId)
                // Its attachments as this device holds them, for the page before the result (01.07 "Shown at once").
                if r.receipt != "refused", let c = r.commandId { self?.noteSent(commandId: c, sent) }
                if !chipIds.isEmpty { self?.attachmentsSent(chipIds, receipt: r.receipt, reason: r.reason) }
                // With its command: the composer follows that entry until it is delivered or refused.
                self?.call("yahuiChat.sendResult(\(Self.jsonAny(r.page)))")
            }
        case "sendAnyway":
            // Send anyway on a refused message in the transcript (03.03 §9): its text and attachments again as a
            // new command with `force`, in the entry's place; the page confirmed first.
            guard let s = session, let id = m["commandId"] as? String else { return }
            Task { @MainActor [weak self] in
                let r = await s.sendAnyway(id)
                if r.receipt != "refused", let c = r.commandId { self?.noteRetried(id, as: c) }
                var f = r.page
                f["anyway"] = true
                self?.call("yahuiChat.sendResult(\(Self.jsonAny(f)))")
            }
        case "openAttachment":
            // A file of a user message's attachment: the file viewer, link scope of this conversation (01.07).
            guard let model, let path = m["path"] as? String else { return }
            let pane = model.catalog.catalog(machineId)?.pane(paneId)
            model.filePanel.open(FileRef(machineId: machineId, scope: .link(terminalId: pane?.terminalId, conversationId: session?.conversationId),
                                         path: path, absolute: path), preview: false)
        case "stop":
            guard let s = session else { return }
            let trace = traceBegin("agent.stop")
            Task { @MainActor [weak self] in
                let r = await TraceScope.$id.withValue(trace) { await s.stop() }
                self?.traces?.pageAnswered(trace, refused: r.receipt == "refused" ? r.reason ?? "refused" : nil)
                if r.receipt == "refused" { self?.call("yahuiChat.sendResult(\(Self.jsonAny(["receipt": "refused", "reason": r.reason as Any, "message": r.message as Any, "stop": true])))") }
            }
        case "steer":
            // A queued message's "Send now": the agent's own steer gesture (agy: alt+m), at its turn's next opening.
            guard let s = session else { return }
            Task { @MainActor [weak self] in
                let r = await s.steer()
                if r.receipt == "refused" { self?.call("yahuiChat.sendResult(\(Self.jsonAny(["receipt": "refused", "reason": r.reason as Any, "message": r.message as Any, "steer": true])))") }
            }
        case "editQueued":
            // A held message's "Edit": the agent's own take-back gesture (agy, Claude Code: Up), then its box emptied;
            // the texts (and this client's attachments) back into the composer, above any draft. `local`: a prompt
            // never typed into the terminal ("Not delivered"; its chips are still in the composer): taken back here alone.
            guard let s = session, let text = m["text"] as? String else { return }
            if m["local"] as? Bool == true {
                if let id = m["commandId"] as? String { s.dismiss(id) }
                call("yahuiChat.takenBack(\(Self.jsonAny(["texts": [text]])))")
                return
            }
            Task { @MainActor [weak self] in
                let r = await s.editQueued(text)
                guard let self else { return }
                if r.receipt == "refused" {
                    self.call("yahuiChat.takenBack(\(Self.jsonAny(["receipt": "refused", "reason": r.reason as Any, "message": r.message as Any])))")
                    return
                }
                self.restoreAttachments(r.taken.flatMap(\.attachmentIds))
                self.call("yahuiChat.takenBack(\(Self.jsonAny(["texts": r.taken.map(\.text)])))")
            }
        case "answer":
            // A request card's option (03.03 §9): the source checks the dialog on screen and presses the keys.
            // `text`: typed for an option that takes text. Questions answered together: the submit option and
            // `answers`, one entry per question (each with its typed text, if any).
            guard let s = session, let rid = m["requestId"] as? String, let oid = m["optionId"] as? String else { return }
            let text = QuestionAnswerValue.pageText(m["text"])
            let each = QuestionAnswerValue.list(fromPage: m["answers"])
            let trace = traceBegin("request.answer", subject: rid)
            Task { @MainActor [weak self] in
                let r = await TraceScope.$id.withValue(trace) { await s.answer(requestId: rid, optionId: oid, text: text, answers: each) }
                self?.traces?.pageAnswered(trace, refused: r.receipt == "refused" ? r.reason ?? "refused" : nil)
                self?.call("yahuiChat.answerResult(\(Self.jsonAny(["requestId": rid, "optionId": oid, "commandId": r.commandId as Any, "receipt": r.receipt, "reason": r.reason as Any, "message": r.message as Any])))")
            }
        case "commands":
            // The composer's `/` menu and chips (agent.commands), read on demand.
            guard let s = session else { return }
            Task { @MainActor [weak self] in
                let j = await s.commandsJSON()
                self?.call("yahuiChat.commands(\(j ?? "null"))")
            }
        case "retryGap":
            // Retry on a gap (agent.reread): the source reads the record again; recovered, the conversation resets.
            guard let s = session, let id = m["id"] as? String else { return }
            Task { @MainActor [weak self] in
                let j = await s.rereadJSON(itemId: id)
                self?.call("yahuiChat.gapRetryResult(\(Self.js(id)), \(j ?? "null"))")
            }
        case "pickerInTerminal":
            // A chip whose setting is chosen in the agent's own picker: its command is typed (not a message: no bubble), the terminal shown.
            guard let s = session, let text = m["text"] as? String else { return }
            Task { @MainActor [weak self] in
                let r = await s.sendCommand(text)
                guard let self else { return }
                if r.receipt == "refused" {
                    self.call("yahuiChat.settingResult(\(Self.jsonAny(["receipt": "refused", "reason": r.reason as Any, "message": r.message as Any])))")
                } else {
                    self.model?.showTerminal(self.machineId, self.paneId)
                }
            }
        case "setSetting":
            guard let s = session, let cat = m["category"] as? String, let value = m["value"] as? String else { return }
            Task { @MainActor [weak self] in
                let r = await s.setSetting(category: cat, value: value)
                let result: Any = r.resultJSON.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) } ?? NSNull()
                self?.call("yahuiChat.settingResult(\(Self.jsonAny(["category": cat, "value": value, "receipt": r.receipt, "reason": r.reason as Any, "message": r.message as Any, "result": result])))")
            }
        case "verifySession":
            // The session warning's "Check session" (agent.verify_session): the result goes back to the page with
            // this conversation's id, so the page can tell a session that moved the chat from one that stays. The page
            // reset for another session meanwhile (the check moved the chat before its answer came): that reset ended
            // the check, and the answer goes nowhere.
            guard let s = session else { return }
            Task { @MainActor [weak self] in
                let r = await s.verifySession()
                guard let self, self.session === s else { return }
                let result: Any = r.resultJSON.flatMap { try? JSONSerialization.jsonObject(with: Data($0.utf8)) } ?? NSNull()
                self.call("yahuiChat.verifyResult(\(Self.jsonAny(["commandId": r.commandId as Any, "receipt": r.receipt, "reason": r.reason as Any, "message": r.message as Any, "result": result, "conversationId": s.conversationId])))")
            }
        case "check": if let id = m["commandId"] as? String, let s = session { Task { await s.check(id) } }
        case "resolve":
            // Unblock (its own entry's, or another device's command holding the gate): traced as
            // `command.unblock` until the command no longer holds the terminal's write gate.
            guard let id = m["commandId"] as? String, let s = session else { return }
            let trace = traceBegin("command.unblock", subject: id)
            Task { @MainActor [weak self] in
                let error = await TraceScope.$id.withValue(trace) { await s.resolve(id) }
                self?.traces?.unblockAnswered(trace, error: error, capabilitiesJSON: s.header?.capabilitiesJSON)
            }
        case "dismiss": if let id = m["commandId"] as? String { session?.dismiss(id) }
        case "retry":
            // "Couldn't confirm delivery" → Retry: the same text and attachments as a new command (never automatic).
            guard let s = session, let id = m["commandId"] as? String else { return }
            Task { @MainActor [weak self] in
                let r = await s.retry(id)
                if r.receipt != "refused", let c = r.commandId { self?.noteRetried(id, as: c) }
                // Always: a Retry from the composer follows the new command as it did the first.
                self?.call("yahuiChat.sendResult(\(Self.jsonAny(["receipt": r.receipt, "reason": r.reason as Any, "message": r.message as Any, "commandId": r.commandId as Any, "retry": true])))")
            }
        case "openChild" where m["sheet"] as? Bool == true:
            // The iPhone: the app's native sheet shows it (SubagentSheets; PhoneUI/SubagentSheet.swift).
            guard let conv = m["conversationId"] as? String else { return }
            let parent = SubagentSheets.shared.stack.first?.parentPaneId ?? paneId
            SubagentSheets.shared.open(.init(machineId: machineId, parentPaneId: parent, conversationId: conv,
                                             title: m["title"] as? String ?? "Subagent", state: m["state"] as? String), from: self)
        case "childState":
            if let conv = m["conversationId"] as? String { SubagentSheets.shared.setState(conv, m["state"] as? String) }
        case "openChild":
            // `open`: the page's number for this opening of the panel, given back with every push for it.
            guard let conv = m["conversationId"] as? String, let open = (m["open"] as? NSNumber)?.intValue,
                  let model, let client = model.client else { return }
            // On screen with this pane before its watch opens (the order of watches after a reconnect).
            model.showSubagent(conv, machineId: machineId, paneId: paneId)
            let h: any ConversationHandle
            do { h = try client.watchConversation(machineId: machineId, conversationId: conv) } catch {
                model.showSubagent(nil, machineId: machineId, paneId: paneId)
                if let js = Self.childCall(.closed("\(error)"), open: open) { call(js) }
                return
            }
            child?.close()
            let c = ChatSession(machineId: machineId, conversationId: conv, handle: h)
            c.sink = { [weak self] p in
                guard let self, let js = Self.childCall(p, open: open) else { return }
                self.call(js)
            }
            child = c
        case "closeChild":
            child?.close()
            child = nil
            model?.showSubagent(nil, machineId: machineId, paneId: paneId)
        case "firstContent": firstContentMs = (m["ms"] as? NSNumber)?.doubleValue
        case "painted":
            // Latency traces (the contract at the top of chat.js): a frame drew what a traced action waits for.
            guard let what = m["what"] as? String, let traces else { return }
            if what == "pane.open" {
                traces.panePainted(machineId: machineId, paneId: paneId)
            } else {
                traces.pagePainted(page: traceKey, what: what, subject: (m["commandId"] ?? m["requestId"]) as? String,
                                   items: (m["items"] as? NSNumber)?.intValue)
            }
        case "composerState": if let j = m["json"] as? String { composerLink.update(j) }
        default: break
        }
    }

    // MARK: - Navigation: only the page itself loads; links go through openLink.

    public func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
        action.request.url?.isFileURL == true && action.navigationType == .other ? .allow : .cancel
    }

    public func webViewWebContentProcessDidTerminate(_ webView: WKWebView) {
        ready = false
        if let url = Self.page { webView.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent().deletingLastPathComponent()) }
    }

    // MARK: - For the debug control socket


    /// Runs a page expression (`yahuiChat.debug()` and the like) and returns its string value.
    public func evaluate(_ js: String) async -> String {
        // callAsyncJavaScript: an expression that is a promise (a scripted scroll) is awaited.
        do {
            let v = try await webView.callAsyncJavaScript("return await (\(js));", arguments: [:], in: nil, contentWorld: .page)
            if let s = v as? String { return s }
            if let v { return "\(v)" }
            return "null"
        } catch {
            return "{\"error\":\(Self.js("\(error)"))}"
        }
    }

    public var isReady: Bool { ready }

    /// Closes the page's popups (a chip's menu, the `/` menu): a click landed
    /// elsewhere in the app (`ChatPopupDismissal`).
    func dismissPopups() { call("yahuiChat.dismissPopups()") }

    /// What a push of the sub-agent panel's session calls on the page, for the page's opening `open` (the page drops a
    /// push of another opening). A reset (the record read anew) goes too, so none of the earlier record's items stay.
    static func childCall(_ p: ChatPush, open: Int) -> String? {
        switch p {
        case .reset: return "yahuiChat.child.reset(\(open))"
        case let .apply(header, upserts, removed):
            return "yahuiChat.child.apply({\"header\":\(header),\"upserts\":[\(upserts.joined(separator: ","))],\"removed\":\(json(removed))}, \(open))"
        case let .closed(reason): return "yahuiChat.child.failed(\(js(reason)), \(open))"
        case .loading, .outbox, .composer: return nil
        }
    }

    // MARK: - JSON

    static func js(_ s: String) -> String {
        guard let d = try? JSONSerialization.data(withJSONObject: [s]) else { return "\"\"" }
        return String(String(decoding: d, as: UTF8.self).dropFirst().dropLast())
    }

    static func json<T: Encodable>(_ v: T) -> String {
        (try? JSONEncoder().encode(v)).map { String(decoding: $0, as: UTF8.self) } ?? "null"
    }

    static func jsonAny(_ v: [String: Any]) -> String {
        let clean = v.filter { !($0.value is NSNull) && !("\($0.value)" == "nil") }
        guard JSONSerialization.isValidJSONObject(clean), let d = try? JSONSerialization.data(withJSONObject: clean) else { return "{}" }
        return String(decoding: d, as: UTF8.self)
    }
}

extension ChatWebController {
    /// Show or Hide Composer (Pane menu): the page hides its composer, the messages taking its space
    /// (queued rows and the live-work bar stay), or shows it again with the keyboard in it. Per pane:
    /// the state is this page's, replayed when the page loads again.
    public func toggleComposerHidden() {
        model?.chats.toggleComposerHidden(machineId: machineId, paneId: paneId)
        #if os(macOS)
        // Shown from the menu bar with the keyboard elsewhere: the page takes it, then its composer.
        if !composerIsHidden, let w = webView.window, !ChatPaneContent.holds(w, webView) { w.makeFirstResponder(webView) }
        #endif
        call("yahuiChat.setComposerHidden(\(composerIsHidden))")
        // The native box shown again takes the keyboard, as the page's composer does.
        if nativeComposer, !composerIsHidden { composerLink.requestFocus() }
    }

    /// Focuses the composer (caret in it): the keyboard handoff from the pane's terminal, and checks.
    public func focusComposer() {
        guard !composerIsHidden else { return }
        // The native box (touch): its field.
        if nativeComposer { composerLink.requestFocus(); return }
        // A page still loading takes it once ready (the handoff comes as the pane's chat first appears).
        guard isReady else { composerFocusPending = true; return }
        webView.evaluateJavaScript("window.yahuiChat && yahuiChat.focusComposer ? yahuiChat.focusComposer() : (document.querySelector('#composer textarea')||{focus(){}}).focus()",
                                   completionHandler: nil)
    }
}

#if os(macOS)
/// The pane's chat content: hosts the pane's kept web view.
public struct ChatPaneContent: NSViewRepresentable {
    let controller: ChatWebController
    private var zoomPercent = 100
    let session: ChatSession?
    /// The pane's launch as JSON while an agent is being started (no session yet).
    let launchJSON: String?
    let metaJSON: String
    let themeId: String
    let focused: Bool
    let automaticallyHideComposer: Bool
    /// The pane's terminal: when it held the keyboard as the pane switched to this chat, the composer takes it.
    let terminalId: String?
    let contextMenu: (@MainActor () -> [NSMenuItem])?
    /// Asked when a later claim runs: this pane is still the focused one (`focused` is the last update's).
    let stillWants: (@MainActor () -> Bool)?

    public init(controller: ChatWebController, session: ChatSession?, launchJSON: String? = nil, metaJSON: String, themeId: String, focused: Bool, automaticallyHideComposer: Bool = false,
                terminalId: String? = nil, contextMenu: (@MainActor () -> [NSMenuItem])? = nil,
                stillWants: (@MainActor () -> Bool)? = nil) {
        self.controller = controller; self.session = session; self.launchJSON = launchJSON; self.metaJSON = metaJSON
        self.themeId = themeId; self.focused = focused
        self.automaticallyHideComposer = automaticallyHideComposer
        self.terminalId = terminalId
        self.contextMenu = contextMenu
        self.stillWants = stillWants
    }

    public func makeNSView(context: Context) -> ChatHostView { ChatHostView() }

    public func chatZoom(_ percent: Int) -> Self {
        var view = self
        view.zoomPercent = percent
        return view
    }

    public func updateNSView(_ view: ChatHostView, context: Context) {
        view.host(controller.webView)
        let zoom = Double(zoomPercent) / 100
        if controller.webView.pageZoom != zoom { controller.webView.pageZoom = zoom }
        (controller.webView as? ChatWKWebView)?.paneMenu = contextMenu
        controller.setTheme(themeId)
        controller.setMeta(metaJSON)
        controller.setAutomaticallyHidden(automaticallyHideComposer)
        controller.attach(session, launch: launchJSON)
        let focused = focused, terminalId = terminalId, stillWants = stillWants
        view.onWindow = { @MainActor [weak view, controller] in
            if let view { Self.claim(view, controller, focused: focused && (stillWants?() ?? true), terminalId: terminalId, stillWants: stillWants) }
        }
        Self.claim(view, controller, focused: focused, terminalId: terminalId, stillWants: stillWants)
    }

    /// The keyboard for the focused pane's page, from nothing (e.g. this pane's terminal was just removed by
    /// the switch) or from another pane (the focus moved here). Its terminal held it: at once, into the
    /// composer (KeyboardHandoff). Never from a text field, the sidebar or the viewer.
    static func claim(_ view: ChatHostView, _ controller: ChatWebController, focused: Bool, terminalId: String?,
                      stillWants: (@MainActor () -> Bool)? = nil) {
        guard focused, let w = view.window, controller.webView.window === w, !holds(w, controller.webView) else { return }
        let nothing = w.firstResponder === w || w.firstResponder == nil
        if KeyboardHandoff.toComposer(terminalId: terminalId, nothingHoldsNow: nothing) {
            w.makeFirstResponder(controller.webView)
            controller.focusComposer()
            return
        }
        // The keyboard follows the focused pane: from nothing or from another pane (KeyboardHandoff).
        DispatchQueue.main.async {
            guard view.window === w, stillWants?() ?? true, KeyboardHandoff.focusedPaneTakes(from: KeyboardHandoff.holder(of: w, for: controller.webView)) else { return }
            w.makeFirstResponder(controller.webView)
            // Into the composer: typing after ⌥⌘←, Back/Forward or a new chat pane goes there, not to the page's body.
            controller.focusComposer()
        }
    }

    public static func dismantleNSView(_ view: ChatHostView, coordinator: ()) { view.host(nil) }

    /// The window's first responder is `webView` or inside it.
    static func holds(_ w: NSWindow, _ webView: WKWebView) -> Bool {
        guard let r = w.firstResponder as? NSView else { return false }
        return r === webView || r.isDescendant(of: webView)
    }
}

/// The chat page's web view. Its context menu is the pane's
/// (`PaneContextMenu`), below what WebKit offers for text: Copy when text is
/// selected (then Copy as Plain Text when the selection is in a message) and,
/// in the composer, Cut, Copy, Paste. WebKit's other entries
/// (Reload, Inspect Element, Look Up, Translate, Search, Share, Speech, Back,
/// Forward, link and image items) are removed.
public final class ChatWKWebView: WKWebView, PaneKeyboardView {

    var paneMenu: (@MainActor () -> [NSMenuItem])?
    /// `machine/pane`: which chat holds the keyboard (KeyboardHandoff).
    var paneKey = ""

    public override func becomeFirstResponder() -> Bool {
        let ok = super.becomeFirstResponder()
        if ok { KeyboardHandoff.chatFocus(paneKey, true) }
        return ok
    }

    public override func resignFirstResponder() -> Bool {
        let ok = super.resignFirstResponder()
        // Resigned to a view inside the page (WebKit's own) is still the page.
        if ok, !(window.map { ChatPaneContent.holds($0, self) } ?? false) { KeyboardHandoff.chatFocus(paneKey, false) }
        return ok
    }
    /// The message the page said this menu opens on (posted on `contextmenu`,
    /// before WebKit asks for the menu: the same connection, in order).
    var contextMessage: ContextMessage?

    /// WebKit's text items that stay (`WKMenuItemIdentifier*` values; AppKit's actions as a fallback).
    static let keptIdentifiers: Set<String> = ["WKMenuItemIdentifierCopy", "WKMenuItemIdentifierCut", "WKMenuItemIdentifierPaste"]
    static let keptActions: Set<Selector> = [#selector(NSText.copy(_:)), #selector(NSText.cut(_:)), #selector(NSText.paste(_:)),
                                             Selector(("pasteAsPlainText:"))]

    /// No Services submenu in the pane menu (AppKit adds it at display time for a
    /// requestor with selected text): the page is not a Services requestor.
    public override func validRequestor(forSendType sendType: NSPasteboard.PasteboardType?,
                                        returnType: NSPasteboard.PasteboardType?) -> Any? { nil }

    /// The last context menu as shown (titles, `-` for a separator): for the checks.
    public nonisolated(unsafe) static var lastMenu: [String] = []
    /// Whether the last menu had a message's Copy, and whether text was selected then (checks).
    public nonisolated(unsafe) static var lastMenuMessage: [String: Bool] = [:]

    public override func willOpenMenu(_ menu: NSMenu, with event: NSEvent) {
        super.willOpenMenu(menu, with: event)
        Self.rebuild(menu, pane: paneMenu?() ?? [])
        // A message's Copy: first when nothing is selected; after the system's Copy otherwise.
        Self.lastMenuMessage = ["received": contextMessage?.fresh == true, "message": contextMessage?.id != nil,
                                "selection": contextMessage?.selection == true]
        if let c = contextMessage, c.fresh, c.id != nil {
            let item = NSMenuItem(title: c.selection ? "Copy Message" : "Copy", action: #selector(copyContextMessage(_:)), keyEquivalent: "")
            item.target = self
            item.representedObject = c.text
            item.identifier = NSUserInterfaceItemIdentifier("yahui.copyMessage")
            if c.selection, let i = menu.items.firstIndex(where: { $0.identifier?.rawValue == "WKMenuItemIdentifierCopy" || $0.action == #selector(NSText.copy(_:)) }) {
                // Copy (Markdown while Copy selections as Markdown is on), Copy as Plain Text, Copy Message.
                let plain = NSMenuItem(title: L10n.t("chat.copyPlainText"), action: #selector(copyAsPlainText(_:)), keyEquivalent: "")
                plain.target = self
                plain.identifier = ChatEditMenu.identifier
                menu.insertItem(plain, at: i + 1)
                menu.insertItem(item, at: i + 2)
            } else {
                menu.insertItem(item, at: 0)
                if menu.items.count > 1, !menu.items[1].isSeparatorItem { menu.insertItem(.separator(), at: 1) }
            }
        }
        contextMessage = nil
        // AppKit adds Services (and more) after this: removed again once the menu tracks.
        ContextMenuTidy.apply(menu) { item in
            Self.keptIdentifiers.contains(item.identifier?.rawValue ?? "") || item.action.map(Self.keptActions.contains) == true
        }
        Self.lastMenu = menu.items.map { $0.isSeparatorItem ? "-" : $0.title }
    }

    @objc func copyContextMessage(_ sender: NSMenuItem) {
        NSPasteboard.yahui.clearContents()
        NSPasteboard.yahui.setString(sender.representedObject as? String ?? "", forType: .string)
    }

    /// Copy as Plain Text (Edit menu, ⌥⇧⌘C, and the context menu under a message's selection): the
    /// selection's rendered text from the page, whatever Copy selections as Markdown says. Nothing
    /// selected in the conversation (a selection in the composer): the ordinary Copy.
    @objc public func copyAsPlainText(_ sender: Any?) {
        Task { @MainActor [weak self] in
            guard let self else { return }
            let v = try? await self.callAsyncJavaScript("return \(ChatSelectionText.plainJS);", arguments: [:], in: nil, contentWorld: .page)
            let text = v as? String ?? ""
            if text.isEmpty {
                _ = NSApp.sendAction(#selector(NSText.copy(_:)), to: self, from: nil)
                return
            }
            NSPasteboard.yahui.clearContents()
            NSPasteboard.yahui.setString(text, forType: .string)
        }
    }

    /// Copy as Plain Text is enabled as WebKit's own Copy is: while text is selected in the page.
    public override func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
        guard item.action == #selector(copyAsPlainText(_:)) else { return super.validateUserInterfaceItem(item) }
        return super.validateUserInterfaceItem(NSMenuItem(title: "", action: #selector(NSText.copy(_:)), keyEquivalent: ""))
    }

    /// The kept text items, a separator, then the pane's items.
    static func rebuild(_ menu: NSMenu, pane: [NSMenuItem]) {
        let kept = menu.items.filter { item in
            !item.isSeparatorItem && (keptIdentifiers.contains(item.identifier?.rawValue ?? "") || item.action.map(keptActions.contains) == true)
        }
        menu.removeAllItems()
        for i in kept { menu.addItem(i) }
        if !kept.isEmpty && !pane.isEmpty { menu.addItem(.separator()) }
        for i in pane { menu.addItem(i) }
    }
}

/// Edit › Copy as Plain Text (⌥⇧⌘C), right after Copy. The item has no target: AppKit sends it
/// along the responder chain, so it is enabled only while a chat page holds the keyboard and has a
/// selection (`ChatWKWebView.validateUserInterfaceItem`). The menu bar is SwiftUI's and may be built
/// again (a Commands update): the item is put back after each event when it is missing.
@MainActor public enum ChatEditMenu {
    public static let identifier = NSUserInterfaceItemIdentifier("yahui.copyPlainText")
    /// ⌥⇧⌘C: no registry command, alias or macOS menu item has it.
    public static let shortcut = KeyChord("c", [.option, .shift, .command])
    private static var observer: Any?

    static func install() {
        guard observer == nil else { return }
        insert(into: NSApp.mainMenu)
        observer = NotificationCenter.default.addObserver(forName: NSApplication.didUpdateNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { _ = insert(into: NSApp.mainMenu) }
        }
    }

    /// Puts Copy as Plain Text right after the menu bar's Copy (`copy:`) unless it is there.
    /// Whether the menu bar has it afterwards (false: no menu has Copy).
    @discardableResult public static func insert(into main: NSMenu?) -> Bool {
        guard let main else { return false }
        for top in main.items {
            guard let edit = top.submenu,
                  let i = edit.items.firstIndex(where: { $0.action == #selector(NSText.copy(_:)) }) else { continue }
            if edit.items.contains(where: { $0.identifier == identifier }) { return true }
            let item = NSMenuItem(title: L10n.t("chat.copyPlainText"), action: #selector(ChatWKWebView.copyAsPlainText(_:)),
                                  keyEquivalent: shortcut.key)
            item.keyEquivalentModifierMask = [.option, .shift, .command]
            item.identifier = identifier
            edit.insertItem(item, at: i + 1)
            return true
        }
        return false
    }
}

/// A click anywhere in the app outside a chat page closes that page's
/// popups (the pane header, another pane, the sidebar, a terminal, another
/// window); a click inside a page is the page's own business (chat.js closes
/// a popup on a press outside it). One local monitor for all pages.
@MainActor enum ChatPopupDismissal {
    private static var monitor: Any?

    static func install() {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown, .otherMouseDown]) { event in
            MainActor.assumeIsolated { dismiss(for: event) }
            return event
        }
    }

    private static func dismiss(for event: NSEvent) {
        for c in ChatViewRegistry.shared.all {
            let v = c.webView
            guard let w = v.window else { continue }
            if event.window === w, let frame = w.contentView?.superview,
               let hit = frame.hitTest(frame.convert(event.locationInWindow, from: nil)), hit.isDescendant(of: v) {
                continue
            }
            c.dismissPopups()
        }
    }
}

/// A container that takes the kept web view in and gives it back.
extension KeyboardHandoff {
    /// What holds `w`'s keyboard, seen from the focused pane's `view` (its terminal or its chat page).
    public static func holder(of w: NSWindow, for view: NSView) -> Holder {
        holder(of: w) { $0 === view || $0.isDescendant(of: view) }
    }

    /// The same, seen from a pane whose own views `owns` tells (a native chat: `ZeroKitChatController.owns`).
    /// Another pane's is a pane's keyboard view (`PaneKeyboardView`: a terminal, a chat page, a native chat's
    /// message box or conversation) or a view inside one.
    public static func holder(of w: NSWindow, owns: (NSView) -> Bool) -> Holder {
        guard let r = w.firstResponder, r !== w else { return .nothing }
        guard let v = r as? NSView else { return .elsewhere }
        if owns(v) { return .thisPane }
        // A chat page's keyboard may be a view inside its web view.
        var x: NSView? = v
        while let c = x {
            if c is PaneKeyboardView { return .otherPane }
            x = c.superview
        }
        return .elsewhere
    }
}



public final class ChatHostView: NSView {
    /// The page's viewport this view claims (`WebViewport.claim`).
    private weak var viewport: WebViewport?

    /// A replacement host can start at zero size: the last useful viewport is kept until layout (`WebViewport.fit`)
    /// instead of reflowing the transcript twice.
    public override func layout() {
        super.layout()
        viewport?.fit(in: self)
    }

    /// The pane's claim of the keyboard, run again once the view is in a window (the switch's first update
    /// comes before it is).
    var onWindow: (@MainActor () -> Void)?

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        if window != nil { onWindow?() }
    }

    func host(_ v: WKWebView?) {
        let next = v?.superview as? WebViewport
        guard next !== viewport else { return }
        viewport?.release(self)
        viewport = next
        next?.claim(self)
    }
}

extension ChatHostView: WebViewportHost {
    var viewportParent: WebViewportBase { self }
    func holdChanged(_ holds: Bool) {}
}

#endif

/// The page's meta (agent, provider mark, machine, permissions, and the chat
/// setting "Show items Yahui can't display") for a pane. Read in the hosting
/// view's body, so a change of the setting reaches every shown chat at once.
public enum ChatMeta {
    private static func markdownColors(_ theme: MarkdownTheme) -> [String: [Int]] {
        guard let light = theme.palette(dark: false), let dark = theme.palette(dark: true) else { return [:] }
        var values = ["strong": [light.strong, dark.strong], "em": [light.emphasis, dark.emphasis],
                      "code": [light.code, dark.code], "link": [light.link, dark.link],
                      "marker": [light.marker, dark.marker], "quote": [light.quote, dark.quote]]
        for level in 1...6 { values["h\(level)"] = [light.heading(level), dark.heading(level)] }
        return values
    }

    /// The agent's mark for the page (the empty state's tile; Tests/chat/marks.test.mjs
    /// builds the same HTML). Images as `data:` URLs (AgentBrandIcon.dataURL): never a file path.
    @MainActor public static func markHtml(_ kind: String, display: String) -> String {
        let d = AgentBrandIcon.dataURL
        func img(_ name: String, _ cls: String = "") -> String {
            "<img\(cls.isEmpty ? "" : " class=\"\(cls)\"") src=\"\(d(name))\" alt=\"\">"
        }
        // Monochrome marks: a mask in the text colour (follows the theme).
        func mask(_ name: String) -> String {
            "<span class=\"mk\" style=\"display:block;width:18px;height:18px;background:var(--text);-webkit-mask:url('\(d(name))') center/contain no-repeat;mask:url('\(d(name))') center/contain no-repeat\"></span>"
        }
        switch kind {
        case "claude": return img("claude")
        case "pi": return mask("pi")
        // Codex's and OpenCode's own light and dark versions (never recoloured); chat.css shows the one for the theme.
        case "codex": return img("codex-light", "mk-light") + img("codex-dark", "mk-dark")
        case "opencode": return img("opencode-light", "mk-light") + img("opencode-dark", "mk-dark")
        // The vendors' own icons, as published (Brands/SOURCES.md).
        case "omp": return img("omp")
        case "agy": return img("agy")
        default: return "<span class=\"agm\">\(display.prefix(1))</span>"
        }
    }

    @MainActor public static func json(model: AppModel, machineId: String, paneId: String, extra: [String: Any] = [:]) -> String {
        let binding = model.chatBinding(machineId, paneId)
        var kind = "", name: String?
        if case let .bound(_, _, k, n) = binding { kind = k; name = n }
        // An agent being started: its launcher's kind and name (the launch's `agent` is not drawn by the page).
        else if let l = model.paneLaunch(machineId, paneId) { kind = l.agent; name = l.name }
        // The provider colour and mark (Brands/SOURCES.md); omp is its own agent
        // (the generic colour and monogram), not Pi.
        let provider = switch AgentBrandIcon.canonicalKind(kind) {
        case "claude": "claude"
        case "codex": "codex"
        case "pi": "pi"
        case "opencode": "opencode"
        default: ""
        }
        let display = name.map(ChatSession.displayName) ?? ChatSession.displayName(kind)
        // The mark by agent (omp and agy have their own marks but the generic colour).
        let markKind = provider.isEmpty ? AgentBrandIcon.canonicalKind(kind) : provider
        let mark = markHtml(markKind, display: display)
        let machine = model.connection.machine(machineId)
        let readOnly = machine?.readOnly ?? false
        var meta: [String: Any] = [
            "agentName": display, "agentKind": kind, "provider": provider, "machine": model.machineName(machineId),
            "home": model.catalog.catalog(machineId)?.home ?? "", "readOnly": readOnly, "canOpenTerminal": !readOnly, "markHtml": mark,
            "machineLocal": model.isThisMac(machineId),
            "dismissedTasks": binding?.conversationId.map { model.chats.dismissedTasks(machineId: machineId, conversationId: $0) } ?? [],
            "showUnrenderable": model.preferences.showUnrenderable,
            "showHooks": model.preferences.showHooks,
            "markdownColors": markdownColors(model.preferences.markdownTheme),
            "showMessageTimes": model.preferences.showMessageTimes,
            "keepInnerScroll": model.preferences.keepInnerScroll,
            "scrollToBottomOnSend": model.preferences.scrollToBottomOnSend,
            "showCopyFinal": model.preferences.showCopyFinal,
            "copyMarkdown": model.preferences.copyMarkdown,
            "dimCompacted": model.preferences.dimCompacted,
            "messageWidth": model.preferences.messageWidth.rawValue,
            "autoDismissTasks": model.preferences.autoDismissTasks,
            // File links open in the file viewer (files.resolve on this machine).
            "fileViewer": model.filesAPI != nil,
        ]
        meta.merge(extra) { _, new in new }
        return ChatWebController.jsonAny(meta)
    }
}

/// Copy as Plain Text: the page's `yahuiChat.selectionText('plain')`, the selection's rendered text
/// ('' when nothing in the conversation is selected); an older page without it: the DOM selection.
enum ChatSelectionText {
    static let plainJS = "(window.yahuiChat && yahuiChat.selectionText ? yahuiChat.selectionText('plain') : String(getSelection() || ''))"
}

/// The message under a context menu (the page's `contextMessage`).
public struct ContextMessage: Sendable {
    public let id: String?
    public let text: String
    public let selection: Bool
    public let at: Date
    /// Received within the last second (else it belonged to an earlier menu).
    var fresh: Bool { Date().timeIntervalSince(at) < 1 }
}

#if os(iOS)
/// The chat page's web view on iPhone and iPad: "Copy Message" in the edit
/// menu of a long press on a message (the page posts the message after a
/// still press of about 450 ms, before the edit menu shows).
public final class ChatPhoneWebView: WKWebView {
    var contextMessage: ContextMessage?

    public override func buildMenu(with builder: any UIMenuBuilder) {
        super.buildMenu(with: builder)
        let selection = builder.menu(for: .standardEdit) != nil
        let message = contextMessage.flatMap { c in c.id != nil && Date().timeIntervalSince(c.at) < 3 ? c : nil }
        var items: [UIMenuElement] = []
        // A selection: Copy (Markdown while Copy selections as Markdown is on), then Copy as Plain Text.
        if selection {
            items.append(UIAction(title: L10n.t("chat.copyPlainText")) { [weak self] _ in self?.copyAsPlainText() })
        }
        if let message {
            let text = message.text
            items.append(UIAction(title: "Copy Message", image: UIImage(systemName: CopyIcon.symbol)) { _ in UIPasteboard.general.string = text })
        }
        guard !items.isEmpty else { return }
        let group = UIMenu(title: "", options: .displayInline, children: items)
        // After the system's Copy (a selection), else first.
        if selection { builder.insertSibling(group, afterMenu: .standardEdit) }
        else { builder.insertChild(group, atStartOfMenu: .root) }
    }

    /// The selection's rendered text from the page. Nothing selected in the conversation (a selection
    /// in the composer): the ordinary Copy.
    func copyAsPlainText() {
        Task { @MainActor [weak self] in
            guard let self else { return }
            let v = try? await self.callAsyncJavaScript("return \(ChatSelectionText.plainJS);", arguments: [:], in: nil, contentWorld: .page)
            let text = v as? String ?? ""
            if text.isEmpty {
                _ = UIApplication.shared.sendAction(#selector(UIResponderStandardEditActions.copy(_:)), to: nil, from: self, for: nil)
                return
            }
            UIPasteboard.general.string = text
        }
    }
}

/// A link's long press on the iPhone/iPad: the page's own right-click menu does not open on touch,
/// so the web view's menu is Yahui's, titled with the target (`LinkRules.title`), its items
/// `LinkRules.menu`'s: Copy Link Address first, then the open item (`AppModel.openLink`: the
/// browser, the web sheet through a forward, or the file viewer on the conversation's machine).
extension ChatWebController: WKUIDelegate {
    public func webView(_ webView: WKWebView, contextMenuConfigurationFor elementInfo: WKContextMenuElementInfo) async
        -> UIContextMenuConfiguration? {
        guard let url = elementInfo.linkURL, let model else { return nil }
        let raw = ChatPageLink.written(url, page: Self.page)
        let source = linkSource
        let target = LinkRules.classify(raw) { model.forwards.plan($0, machineId: source.machineId) != nil }
        let forwardId = model.forwards.plan(raw, machineId: source.machineId)?.remotePort
            .flatMap { model.forwards.forward(machineId: source.machineId, remotePort: $0)?.id }
        let address = LinkRules.address(raw, target: target, cwd: linkCwd)
        return UIContextMenuConfiguration(identifier: nil, previewProvider: nil) { _ in
            var items: [UIMenuElement] = []
            for item in LinkRules.menu(target, forwardExists: forwardId != nil) {
                switch item {
                case .copyAddress:
                    items.append(UIAction(title: item.title, image: UIImage(systemName: CopyIcon.symbol)) { _ in UIPasteboard.general.string = address })
                case .openLink, .openFile, .openThroughForward:
                    let symbol = item == .openLink ? "safari" : item == .openFile ? "doc" : "arrow.left.arrow.right"
                    items.append(UIAction(title: item.title, image: UIImage(systemName: symbol)) { _ in
                        Task { @MainActor in await model.openLink(raw, from: source) }
                    })
                    // A forward lives in the app: Safari can't reach it.
                    if item == .openThroughForward {
                        items.append(UIAction(title: L10n.t("forward.onlyInYahui"), image: UIImage(systemName: "info.circle"), attributes: .disabled) { _ in })
                    }
                case .copyForwarded:
                    items.append(UIAction(title: item.title, image: UIImage(systemName: CopyIcon.symbol)) { _ in
                        Task { @MainActor in
                            if let u = await model.forwards.forwardedAddress(raw, machineId: source.machineId) { UIPasteboard.general.string = u }
                        }
                    })
                case .stopForwarding:
                    items.append(UIAction(title: item.title, image: UIImage(systemName: "stop.circle")) { _ in
                        Task { @MainActor in if let forwardId { model.forwards.stop(forwardId) } }
                    })
                }
            }
            return UIMenu(title: LinkRules.title(raw), children: items)
        }
    }

    /// The conversation's folder (its header's `info.cwd`), which the page joins a relative link with.
    var linkCwd: String? {
        guard let json = session?.header?.infoJSON.data(using: .utf8),
              let info = (try? JSONSerialization.jsonObject(with: json)) as? [String: Any] else { return nil }
        return info["cwd"] as? String
    }
}
#endif

/// A link of the chat page as its message wrote it, from the URL WebKit gives for it (the touch
/// menu's `linkURL`). WebKit resolves a relative link against the page's own file
/// (`file:///…/Chat/src/a.rs:12`): that folder is taken off again. Another file URL is its path (an
/// absolute path, or a `file:` link), its `#L12` kept; any other URL is as it is.
enum ChatPageLink {
    static func written(_ url: URL, page: URL?) -> String {
        guard url.isFileURL else { return url.absoluteString }
        let s = url.absoluteString
        if let dir = page?.deletingLastPathComponent().absoluteString, s.hasPrefix(dir) {
            let rest = String(s.dropFirst(dir.count))
            return rest.removingPercentEncoding ?? rest
        }
        return url.path(percentEncoded: false) + (url.fragment.map { "#" + $0 } ?? "")
    }
}
