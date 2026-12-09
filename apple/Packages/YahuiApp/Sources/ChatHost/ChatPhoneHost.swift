#if os(iOS)
import AppState
import SwiftUI
import UIKit
import WebKit
import ObjectiveC

// The chat page on iPhone (apple/Packages/YahuiPhone): the same page, the
// same `ChatWebController` and bridge as the Mac, hosted in a UIView. The
// page gets the phone layout from the design's `.v-body.phone` rules (already
// in design.css) and `phone.css` (the phone composer, safe areas); the web
// view never scrolls or zooms itself, so the software keyboard resizes the
// host (SwiftUI's keyboard safe area) and the page keeps its reading position
// as it does for any resize.

/// What the iPhone changes on the page and the web view.
@MainActor enum PhoneChatPage {
    /// Marks the page as the phone layout and loads `phone.css` (allowed by
    /// the page's CSP: a stylesheet of the page's own origin). On iPhone and
    /// iPad a tapped image opens the native viewer (`openImages`,
    /// ImagePagerController) instead of the page's own.
    static let script = """
    (function(){
      var p = document.getElementById('pane'); if (p) { p.classList.add('v-body', 'phone'); }
      document.documentElement.dataset.platform = 'phone';
      document.documentElement.dataset.imageViewer = 'native';
      var m = document.querySelector('meta[name=viewport]');
      if (m) { m.setAttribute('content', 'width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no, viewport-fit=cover'); }
      var l = document.createElement('link'); l.rel = 'stylesheet'; l.href = 'phone.css'; document.head.appendChild(l);
    })();
    """

    /// iPad: the page in the Mac's layout (the design's iPad plates draw the
    /// Mac's chat), sized for touch by the system; no phone rules.
    static let padScript = """
    (function(){
      document.documentElement.dataset.platform = 'pad';
      document.documentElement.dataset.imageViewer = 'native';
      var m = document.querySelector('meta[name=viewport]');
      if (m) { m.setAttribute('content', 'width=device-width, initial-scale=1, maximum-scale=1, user-scalable=no'); }
    })();
    """

    static func configure(_ config: WKWebViewConfiguration) {
        let pad = UIDevice.current.userInterfaceIdiom == .pad
        config.userContentController.addUserScript(WKUserScript(source: pad ? padScript : script, injectionTime: .atDocumentEnd, forMainFrameOnly: true))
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
        PageZoom.apply(webView)
    }
}

/// Dynamic Type: the page's sizes are in CSS pixels; the page's CSS `zoom`
/// follows the user's text size (clamped so the composer still fits).
///
/// Not `WKWebView.pageZoom`: on iOS the page zoom scales the
/// drawing but not the page's initial containing block, which stays the web
/// view's size in CSS px; at a smaller text size (zoom 0.86) the page was
/// laid out 440 px wide and drawn 380 pt wide, so it ended about 15% short of
/// the right edge with an empty area under the composer (and overflowed at a
/// larger size). CSS zoom on the root element scales lengths while the root's
/// 100% boxes still fill the view.
@MainActor enum PageZoom {
    static func factor(_ category: UIContentSizeCategory) -> CGFloat {
        let body = UIFontMetrics(forTextStyle: .body).scaledValue(for: 17, compatibleWith: UITraitCollection(preferredContentSizeCategory: category))
        return min(max(body / 17, 0.85), 1.5)
    }

    static func current() -> CGFloat { factor(UIApplication.shared.preferredContentSizeCategory) }

    /// The page's zoom when it loads (a document-start script reads it).
    static func script(_ z: CGFloat) -> String {
        "document.documentElement.style.zoom = '\(String(format: "%.3f", z))';"
    }

    /// On every update of the hosting view (cheap; a text size change applies at once).
    static func apply(_ webView: WKWebView) {
        if webView.pageZoom != 1 { webView.pageZoom = 1 }
        webView.evaluateJavaScript(script(current()), completionHandler: nil)
    }
}

/// The pane's chat page on iPhone: hosts the pane's kept web view.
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

    public init(controller: ChatWebController, session: ChatSession?, launchJSON: String? = nil, metaJSON: String, themeId: String,
                interactive: Bool = true, terminalId: String? = nil, failure: String? = nil) {
        self.controller = controller; self.session = session; self.launchJSON = launchJSON; self.metaJSON = metaJSON; self.themeId = themeId
        self.interactive = interactive
        self.terminalId = terminalId
        self.failure = failure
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
        view.host(controller.webView)
        controller.setTheme(themeId)
        controller.setMeta(metaJSON)
        controller.attach(session, launch: launchJSON)
        if session == nil, let failure { controller.showFailure(failure) }
        PageZoom.apply(controller.webView)
    }

    public static func dismantleUIView(_ view: ChatPhoneHostView, coordinator: ()) { view.host(nil) }
}

/// A container that takes the kept web view in and gives it back; it keeps
/// the web view's own scroll view at the origin.
public final class ChatPhoneHostView: UIView {
    private weak var hosted: WKWebView?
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

    func host(_ v: WKWebView?) {
        if hosted === v { return }
        if let h = hosted, h.superview === self { h.removeFromSuperview() }
        offsetWatch = nil
        hosted = v
        guard let v else { return }
        v.removeFromSuperview()
        v.frame = bounds
        v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(v)
        offsetWatch = v.scrollView.observe(\.contentOffset, options: [.new]) { sv, _ in
            MainActor.assumeIsolated { if sv.contentOffset != .zero { sv.contentOffset = .zero } }
        }
        NoFormAccessoryBar.apply(v)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if let h = hosted, h.frame != bounds { h.frame = bounds }
        if let h = hosted { NoFormAccessoryBar.apply(h) }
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

/// The pane's chat content in an iPad plate: the same API as the Mac's
/// `ChatPaneContent` (the shared plate view uses it on both), the page in
/// the phone host. The keyboard follows a tap in the page (`focused` is the
/// Mac's first-responder claim).
public struct ChatPaneContent: View {
    let controller: ChatWebController
    let session: ChatSession?
    let launchJSON: String?
    let metaJSON: String
    let themeId: String
    let focused: Bool
    let terminalId: String?

    /// iPad: the Mac's in-pane context menu has no counterpart (the plate header's menu serves), nor its
    /// keyboard claim (`stillWants`: a tap in the page takes the keyboard).
    public init(controller: ChatWebController, session: ChatSession?, launchJSON: String? = nil, metaJSON: String, themeId: String,
                focused: Bool, terminalId: String? = nil, contextMenu: (@MainActor () -> Void)? = nil,
                stillWants: (@MainActor () -> Bool)? = nil) {
        self.controller = controller; self.session = session; self.launchJSON = launchJSON; self.metaJSON = metaJSON
        self.themeId = themeId; self.focused = focused
        self.terminalId = terminalId
    }

    public var body: some View {
        ChatPhoneView(controller: controller, session: session, launchJSON: launchJSON, metaJSON: metaJSON, themeId: themeId,
                      terminalId: terminalId)
    }
}


#endif
