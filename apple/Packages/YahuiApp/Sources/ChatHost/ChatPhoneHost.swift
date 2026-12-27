#if os(iOS)
import AppState
import SwiftUI
import UIKit
import WebKit
import ObjectiveC

// The chat page on touch (the iPhone's pane, the iPad's chat plate, the sub-agent sheet): the same
// page, the same `ChatWebController` and bridge as the Mac, hosted in a UIView. The host says only how
// the page is used: by touch (`data-input="touch"`: 44 pt targets, nothing shown on hover alone, the
// native message box, image viewer and sub-agent sheet) and, for the iPhone's full-screen pane, that
// it draws under the safe areas (`viewport-fit=cover`). The layout for the width (gutters, text size,
// the dock across the pane) is the page's own, from its viewport: a narrow plate and the iPhone get
// the same. The web view never scrolls or zooms itself, so the software keyboard resizes the host
// (SwiftUI's keyboard safe area) and the page keeps its reading position as it does for any resize.

/// What touch changes on the page and the web view.
@MainActor enum TouchChatPage {
    /// At the document's start, before the page's scripts read it.
    static let script = """
    document.documentElement.dataset.input = 'touch';
    document.documentElement.dataset.imageViewer = 'native';
    """

    /// The page's viewport: never zoomed; `cover`: drawn under the safe areas (the page pads by
    /// `env(safe-area-inset-*)`). Sent by the host, after the page is ready (`ChatWebController.coversSafeArea`).
    static func viewport(cover: Bool) -> String {
        let c = "width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no" + (cover ? ", viewport-fit=cover" : "")
        return "(function(){var m=document.querySelector('meta[name=viewport]');var c='\(c)';if(m&&m.getAttribute('content')!==c){m.setAttribute('content',c);}})();"
    }

    static func configure(_ config: WKWebViewConfiguration) {
        config.userContentController.addUserScript(WKUserScript(source: script, injectionTime: .atDocumentStart, forMainFrameOnly: true))
        config.userContentController.addUserScript(WKUserScript(source: PageZoom.script(PageZoom.current()), injectionTime: .atDocumentEnd, forMainFrameOnly: true))
        config.dataDetectorTypes = []
    }

    static func configure(_ webView: WKWebView) {
        webView.isOpaque = false
        webView.backgroundColor = .clear
        webView.scrollView.backgroundColor = .clear
        // The page scrolls its own column; the web view's scroll view must not
        // move (WebKit scrolls it to a focused field when the keyboard shows).
        webView.scrollView.isScrollEnabled = false
        webView.scrollView.bounces = false
        webView.scrollView.contentInsetAdjustmentBehavior = .never
        webView.accessibilityLabel = "Conversation"
        #if DEBUG
        webView.isInspectable = true
        #endif
    }
}

/// Dynamic Type: the page's sizes are in CSS pixels; the page's CSS `zoom`
/// follows the user's text size (clamped so the composer still fits), times
/// the host's text scale (an iPad plate's chat text size, `ChatPaneContent.chatZoom`).
///
/// Not `WKWebView.pageZoom`: on iOS the page zoom scales the
/// drawing but not the page's initial containing block, which stays the web
/// view's size in CSS px; at a smaller text size (zoom 0.86) the page was
/// laid out 440 px wide and drawn 380 pt wide, so it ended about 15% short of
/// the right edge with an empty area under the composer (and overflowed at a
/// larger size). CSS zoom on the root element scales lengths while the root's
/// 100% boxes still fill the view.
@MainActor struct PageZoom {
    static func factor(_ category: UIContentSizeCategory) -> CGFloat {
        let body = UIFontMetrics(forTextStyle: .body).scaledValue(for: 17, compatibleWith: UITraitCollection(preferredContentSizeCategory: category))
        return min(max(body / 17, 0.85), 1.5)
    }

    static func current() -> CGFloat { factor(UIApplication.shared.preferredContentSizeCategory) }

    /// The page's zoom when it loads (a document-start script reads it).
    static func script(_ z: CGFloat) -> String {
        "document.documentElement.style.zoom = '\(String(format: "%.3f", z))';"
    }

    private var applied: CGFloat?

    mutating func apply(_ webView: WKWebView, scale: CGFloat = 1, newDocument: Bool = false) {
        if webView.pageZoom != 1 { webView.pageZoom = 1 }
        let value = Self.current() * scale
        guard newDocument || applied != value else { return }
        applied = value
        webView.evaluateJavaScript(Self.script(value), completionHandler: nil)
    }
}

/// A chat page on touch: hosts the pane's kept web view.
public struct ChatPhoneView: UIViewRepresentable {
    let controller: ChatWebController
    let session: ChatSession?
    /// The pane's launch as JSON while an agent is being started (`Terminal.launch`; the page's `setLaunch`).
    let launchJSON: String?
    let metaJSON: String
    let themeId: String
    /// False for a pane drawn beside the shown one (the iPhone's tab pager):
    /// laid out and current, but hidden from accessibility and not touchable.
    let interactive: Bool
    /// The pane's terminal: when it had the keyboard as the pane switched to this chat, the composer takes it
    /// (KeyboardHandoff; the software keyboard is never raised by the switch itself).
    let terminalId: String?
    /// Why there is no session (the conversation could not be watched): the page says so.
    let failure: String?
    /// The page draws under the safe areas: the iPhone's full-screen pane and its sheets, not an iPad plate.
    let coversSafeArea: Bool
    /// The page's text size on top of Dynamic Type (`PageZoom`): an iPad plate's chat text size, else 1.
    let textScale: CGFloat
    let automaticallyHideComposer: Bool

    public init(controller: ChatWebController, session: ChatSession?, launchJSON: String? = nil, metaJSON: String, themeId: String,
                interactive: Bool = true, terminalId: String? = nil, failure: String? = nil, coversSafeArea: Bool = true,
                textScale: CGFloat = 1, automaticallyHideComposer: Bool = false) {
        self.controller = controller; self.session = session; self.launchJSON = launchJSON; self.metaJSON = metaJSON; self.themeId = themeId
        self.interactive = interactive
        self.terminalId = terminalId
        self.failure = failure
        self.coversSafeArea = coversSafeArea
        self.textScale = textScale
        self.automaticallyHideComposer = automaticallyHideComposer
    }

    public func makeUIView(context: Context) -> ChatPhoneHostView { ChatPhoneHostView() }

    public func updateUIView(_ view: ChatPhoneHostView, context: Context) {
        view.exposesContent = interactive
        view.isUserInteractionEnabled = interactive
        let controller = controller, terminalId = terminalId, interactive = interactive
        view.onWindow = {
            guard interactive, KeyboardHandoff.toComposer(terminalId: terminalId, nothingHoldsNow: true) else { return }
            controller.focusComposer()
        }
        view.host(controller.webView) { [self] in apply() }
    }

    /// What this host says of the page. Only the host that has the page says it, at its updates and whenever it takes
    /// the page (back): a kept page moved to another host follows it.
    private func apply() {
        controller.setAutomaticallyHidden(automaticallyHideComposer)
        controller.setCoversSafeArea(coversSafeArea)
        controller.setTheme(themeId)
        controller.setMeta(metaJSON)
        controller.attach(session, launch: launchJSON)
        if session == nil, let failure { controller.showFailure(failure) }
        controller.setTextScale(textScale)
    }

    public static func dismantleUIView(_ view: ChatPhoneHostView, coordinator: ()) { view.host(nil) }
}

/// A container that takes the kept web view in and gives it back (`WebViewport.claim`: of several containers of one
/// page, as in a layout change, the newest has it); it keeps the web view's own scroll view at the origin.
public final class ChatPhoneHostView: UIView {
    private weak var hosted: WKWebView?
    private weak var viewport: WebViewport?
    /// This container has the page.
    private(set) var holdsPage = false
    /// Sets the page as this container shows it (`ChatPhoneView.apply`).
    private var apply: (@MainActor () -> Void)?
    private var offsetWatch: NSKeyValueObservation?
    /// Runs once the view is in a window (the keyboard handoff from the pane's terminal).
    var onWindow: (@MainActor () -> Void)?

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        if window != nil { onWindow?() }
    }

    /// False for a neighbour page of the tab pager: its page is not in the
    /// accessibility tree. On iOS 26.3 neither SwiftUI's accessibilityHidden
    /// nor `accessibilityElementsHidden` keeps WebKit's page elements out
    /// (they stayed listed, off screen, before the shown page's), so this
    /// view lists no elements then.
    var exposesContent = true {
        didSet {
            guard exposesContent != oldValue else { return }
            accessibilityElementsHidden = !exposesContent
            UIAccessibility.post(notification: .layoutChanged, argument: nil)
        }
    }

    public override var accessibilityElements: [Any]? {
        get { exposesContent ? super.accessibilityElements : [] }
        set { super.accessibilityElements = newValue }
    }

    /// Claims the page (nil: gives it up); `apply` runs now if this container has it, and each time it takes it.
    func host(_ v: WKWebView?, apply: (@MainActor () -> Void)? = nil) {
        self.apply = apply
        let next = v?.superview as? WebViewport
        guard next !== viewport else {
            if holdsPage { apply?() }
            return
        }
        viewport?.release(self)
        hosted = v
        viewport = next
        next?.claim(self)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        guard holdsPage else { return }
        viewport?.fit(in: self)
        if let h = hosted { NoFormAccessoryBar.apply(h) }
    }
}

extension ChatPhoneHostView: WebViewportHost {
    var viewportParent: WebViewportBase { self }

    func holdChanged(_ holds: Bool) {
        holdsPage = holds
        offsetWatch = nil
        guard holds, let v = hosted else { return }
        offsetWatch = v.scrollView.observe(\.contentOffset, options: [.new]) { sv, _ in
            MainActor.assumeIsolated { if sv.contentOffset != .zero { sv.contentOffset = .zero } }
        }
        NoFormAccessoryBar.apply(v)
        apply?()
    }
}

/// WebKit puts its form bar (previous / next / Done) above the keyboard for
/// a focused field on iPhone; the composer has its own Send and the design
/// has no bar there. WebKit has no setting for it: the bar is the
/// `inputAccessoryView` of the web view's content view (the first responder
/// while a field is focused), so that one view gets a subclass, made here
/// at run time, whose `inputAccessoryView` is nil. Public UIKit and
/// Objective-C runtime calls only; if the content view is not found (a
/// WebKit change) nothing happens and the bar shows again.
@MainActor enum NoFormAccessoryBar {
    static let prefix = "YahuiNoFormBar_"

    static func apply(_ webView: WKWebView) {
        guard let content = webView.scrollView.subviews.first(where: { NSStringFromClass(type(of: $0)).hasPrefix("WKContent") })
        else { return }
        let base: AnyClass = type(of: content)
        let baseName = NSStringFromClass(base)
        if baseName.hasPrefix(prefix) { return }
        let name = prefix + baseName
        var subclass: AnyClass? = NSClassFromString(name)
        if subclass == nil, let made = objc_allocateClassPair(base, name, 0) {
            let sel = #selector(getter: UIResponder.inputAccessoryView)
            guard let m = class_getInstanceMethod(UIResponder.self, sel) else { return }
            let none: @convention(block) (AnyObject) -> UIView? = { _ in nil }
            class_addMethod(made, sel, imp_implementationWithBlock(none), method_getTypeEncoding(m))
            objc_registerClassPair(made)
            subclass = made
        }
        if let subclass { object_setClass(content, subclass) }
    }
}

/// The pane's chat content in an iPad plate: the same API as the Mac's `ChatPaneContent` (the shared
/// plate view uses it on both), and the iPhone pane's content: the page by touch with the native message
/// box at the plate's bottom, its Tasks and Model sheets on the box and the sub-agent sheet on the window
/// (`SubagentSheetHost`). Of several plates only the focused one's box holds the keyboard (`focused`); a
/// focus request (`ChatWebController.focusComposer`) goes to the box.
public struct ChatPaneContent: View {
    let controller: ChatWebController
    let session: ChatSession?
    let launchJSON: String?
    let metaJSON: String
    let themeId: String
    let focused: Bool
    let automaticallyHideComposer: Bool
    let terminalId: String?
    /// The window's chat text size (View › Increase, Decrease and Reset Text Size: `AppPreferences.chatZoomPercent`),
    /// on top of Dynamic Type.
    private var zoomPercent = 100
    /// The page's zoom follows the text size (`PageZoom`): the box's width with it.
    @Environment(\.dynamicTypeSize) private var typeSize

    /// iPad: the Mac's in-pane context menu has no counterpart (the plate header's menu serves), nor its
    /// keyboard claim (`stillWants`: a tap in the page or the box takes the keyboard).
    public init(controller: ChatWebController, session: ChatSession?, launchJSON: String? = nil, metaJSON: String, themeId: String,
                focused: Bool, automaticallyHideComposer: Bool = false, terminalId: String? = nil, contextMenu: (@MainActor () -> Void)? = nil,
                stillWants: (@MainActor () -> Bool)? = nil) {
        self.controller = controller; self.session = session; self.launchJSON = launchJSON; self.metaJSON = metaJSON
        self.themeId = themeId; self.focused = focused
        self.automaticallyHideComposer = automaticallyHideComposer
        self.terminalId = terminalId
    }

    /// The plate's chat text size in percent (the Mac's `ChatPaneContent.chatZoom`).
    public func chatZoom(_ percent: Int) -> Self {
        var view = self
        view.zoomPercent = percent
        return view
    }

    public var body: some View {
        let scale = CGFloat(zoomPercent) / 100
        VStack(spacing: 0) {
            ChatPhoneView(controller: controller, session: session, launchJSON: launchJSON, metaJSON: Self.native(metaJSON),
                          themeId: themeId, terminalId: terminalId, coversSafeArea: false, textScale: scale,
                          automaticallyHideComposer: automaticallyHideComposer)
            if let app = controller.model {
                // A wide plate: the box under the page's text column, as wide as the tray above it.
                let _ = typeSize
                ComposerBoxView(app: app, link: controller.composerLink, focusedPane: focused,
                                maxWidth: ChatColumn.boxMaxWidth(app.preferences.messageWidth, zoom: PageZoom.current() * scale))
            }
        }
    }

    /// The pane's meta with `nativeComposer`: the page draws no composer of its own.
    static func native(_ meta: String) -> String {
        guard !meta.contains("\"nativeComposer\""), meta.hasPrefix("{") else { return meta }
        let rest = meta.dropFirst().drop { $0.isWhitespace }
        return rest.hasPrefix("}") ? "{\"nativeComposer\":true}" : "{\"nativeComposer\":true," + rest
    }
}

#endif
