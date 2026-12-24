#if os(iOS)
import AppState
import DesignSystem
import QuartzCore
import SwiftUI
import UIKit
import ZeroKitCore
import ZeroKitIOS

/// The file viewer drawn by ZeroKit on touch: the library's canvas for one `ZeroKitViewerController` under a scroll
/// view that scrolls it. It assumes nothing about what holds it (a sheet, a pane): it fills the space it is given.
public struct ZeroKitTouchViewerView: UIViewRepresentable {
    let controller: ZeroKitViewerController
    let theme: Theme
    let identifier: String
    /// Held by a sheet over the rest of the app: a drag down with the content at its top is the sheet's, and a status
    /// bar tap scrolls this viewer and none of what the sheet covers.
    let inSheet: Bool
    /// How far what lies over the viewer's bottom reaches up from its bottom edge (the find bar, and the keyboard under
    /// it): room past the end of the content, in place of the safe area's bottom where it reaches higher.
    let bottomOverlay: CGFloat
    /// The chat's text size in percent, which the viewer's text follows.
    let textZoom: Int

    public init(controller: ZeroKitViewerController, theme: Theme, inSheet: Bool = false, bottomOverlay: CGFloat = 0,
                textZoom: Int = 100, identifier: String = "fileViewer.zerokit") {
        self.controller = controller
        self.theme = theme
        self.inSheet = inSheet
        self.bottomOverlay = bottomOverlay
        self.textZoom = textZoom
        self.identifier = identifier
    }

    public func makeUIView(context: Context) -> ZeroKitTouchViewerHostView { ZeroKitTouchViewerHostView() }

    public func updateUIView(_ view: ZeroKitTouchViewerHostView, context: Context) {
        view.setIdentifier(identifier)
        view.inSheet = inSheet
        if view.bottomOverlay != bottomOverlay { view.bottomOverlay = bottomOverlay }
        let changed = controller.theme.id != theme.id
        controller.setTheme(theme.id)
        controller.setTextZoom(percent: textZoom)
        view.host(controller, isLight: theme.appearance == .light)
        if changed { controller.canvasController.requestRender(immediateWake: true) }
    }

    public static func dismantleUIView(_ view: ZeroKitTouchViewerHostView, coordinator: ()) { view.host(nil, isLight: false) }
}

/// The viewer on touch: the canvas fills this view and never moves or changes size while what holds it moves (a
/// sheet being dragged); over it a transparent scroll view owns the scrolling. The scroll view draws nothing: its
/// content is the view's extents as the controller lays them out (as tall as the content, as wide as the widest
/// line of an unwrapped text), and while the finger, its deceleration or a status bar tap moves it, its offsets are
/// the controller's (`ZeroKitViewerCanvasController.setExternalOffset`), drawn past the ends while it rubber-bands.
/// The system gives the drag, the direction lock of a drag, the deceleration, the rubber band, the indicators and the
/// status bar tap to the top. Held by a sheet, a drag that starts downward with the content at its top is the sheet's
/// from its first point (the sheet follows the finger), and while it is shown the chats it covers leave the status bar
/// tap to it. At rest the controller moves the scroll view (a jump to a line, a change of the content's height).
/// The canvas is suspended while the app is in the background, where no GPU work is allowed.
public final class ZeroKitTouchViewerHostView: UIView {
    private let canvas: ZeroKitIOSCanvasView?
    private let scrollView = ZeroKitTouchViewerScrollView()
    private let adapter = ZeroKitTouchViewerAdapter()
    /// The view's text for the system's selection, in the scroll view and as large as its content.
    private let textView = ZeroKitTouchTextView(frame: .zero)
    private let fingerWatch = ZeroKitTouchFingerWatch()
    private var observers: [NSObjectProtocol] = []
    #if DEBUG
    private let probe = ZeroKitTouchViewerProbe()
    #endif

    init() {
        canvas = try? ZeroKitIOSCanvasView(frame: .zero)
        super.init(frame: .zero)
        backgroundColor = .clear
        fingerWatch.onLift = { [weak textView] in textView?.fingersLifted() }
        addGestureRecognizer(fingerWatch)
        #if DEBUG
        probe.adapter = adapter
        addSubview(probe)
        #endif
        guard let canvas else { return }
        adapter.canvas = canvas
        adapter.scrollView = scrollView
        adapter.textView = textView
        textView.canvas = canvas
        textView.touches = adapter
        canvas.followSystemAppearance = false
        canvas.controller = adapter
        canvas.isUserInteractionEnabled = false
        makeTransparent(canvas)
        insertSubview(canvas, at: 0)
        scrollView.backgroundColor = .clear
        scrollView.contentInsetAdjustmentBehavior = .never
        scrollView.isDirectionalLockEnabled = true
        scrollView.alwaysBounceVertical = true
        scrollView.delaysContentTouches = false
        scrollView.isAccessibilityElement = false
        scrollView.delegate = adapter
        let tap = UITapGestureRecognizer(target: adapter, action: #selector(ZeroKitTouchViewerAdapter.tapped(_:)))
        tap.delegate = adapter
        scrollView.addGestureRecognizer(tap)
        scrollView.addSubview(textView)
        addSubview(scrollView)
        setSuspended(UIApplication.shared.applicationState == .background)
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.setSuspended(true) }
        })
        observers.append(center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.setSuspended(false) }
        })
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    deinit {
        for o in observers { NotificationCenter.default.removeObserver(o) }
    }

    /// The viewers held by a sheet that are in a window now. While there is one, the chats under it do not scroll to
    /// their start on a status bar tap (`ZeroKitTouchChatHostView.scrollsToTop`): one scroll view on screen does.
    static private(set) var sheetViewersShown = 0 {
        didSet { NotificationCenter.default.post(name: .zeroKitTouchSheetViewersChanged, object: nil) }
    }

    /// Whether this viewer counts in `sheetViewersShown`.
    private var countedShown = false

    var inSheet = false {
        didSet {
            scrollView.yieldsDownwardDragAtTop = inSheet
            updateShown()
        }
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        updateShown()
    }

    private func updateShown() {
        let shown = inSheet && window != nil
        guard shown != countedShown else { return }
        countedShown = shown
        Self.sheetViewersShown += shown ? 1 : -1
    }

    /// How far what lies over the bottom edge reaches up from it (`ZeroKitTouchViewerView.bottomOverlay`).
    var bottomOverlay: CGFloat {
        get { adapter.bottomOverlay }
        set {
            adapter.bottomOverlay = newValue
            adapter.viewer?.canvasController.requestRender(immediateWake: true)
        }
    }

    func setIdentifier(_ id: String) {
        accessibilityIdentifier = id
        #if DEBUG
        probe.accessibilityIdentifier = id + ".state"
        #endif
    }

    func host(_ viewer: ZeroKitViewerController?, isLight: Bool) {
        guard let canvas else { return }
        if adapter.viewer !== viewer {
            if let old = adapter.viewer?.canvasController, old.canvasHost === canvas { old.canvasHost = nil }
            adapter.viewer = viewer
        }
        if let c = viewer?.canvasController {
            if c.inputIdiom != .touch { c.inputIdiom = .touch }
            if c.canvasHost !== canvas { c.canvasHost = canvas }
        }
        if textView.source !== viewer?.canvasController { textView.source = viewer?.canvasController }
        if canvas.isLightMode != isLight { canvas.isLightMode = isLight }
    }

    /// Suspends the canvas (no frame, no GPU work) or resumes it; a motion of the scroll view ends where it is.
    private func setSuspended(_ suspended: Bool) {
        guard let canvas, canvas.isSuspended != suspended else { return }
        if suspended { adapter.stopMotion() }
        canvas.isSuspended = suspended
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if scrollView.frame != bounds { scrollView.frame = bounds }
        guard let canvas else { return }
        if canvas.frame != bounds { canvas.frame = bounds }
        makeTransparent(canvas)
        adapter.apply()
    }

    /// The viewer draws no background of its own: what holds it shows through.
    private func makeTransparent(_ canvas: ZeroKitIOSCanvasView) {
        if canvas.isOpaque { canvas.isOpaque = false }
        if canvas.metalLayer.isOpaque { canvas.metalLayer.isOpaque = false }
        if canvas.metalLayer.backgroundColor != nil { canvas.metalLayer.backgroundColor = nil }
    }
}

extension Notification.Name {
    /// `ZeroKitTouchViewerHostView.sheetViewersShown` changed.
    static let zeroKitTouchSheetViewersChanged = Notification.Name("ZeroKitTouchSheetViewersChanged")
}

/// The viewer's scroll view. Held by a sheet, a drag that starts downward (mostly vertical) with the content at its
/// top is not its own: its pan does not begin, so the sheet's pan takes the drag from its first point. Anywhere else,
/// and upward or sideways at the top, it scrolls.
final class ZeroKitTouchViewerScrollView: UIScrollView {
    var yieldsDownwardDragAtTop = false

    override func gestureRecognizerShouldBegin(_ recognizer: UIGestureRecognizer) -> Bool {
        if yieldsDownwardDragAtTop, recognizer === panGestureRecognizer, contentOffset.y <= 0 {
            let t = panGestureRecognizer.translation(in: self)
            let d = t == .zero ? panGestureRecognizer.velocity(in: self) : t
            if d.y > 0, d.y > abs(d.x) { return false }
        }
        return super.gestureRecognizerShouldBegin(recognizer)
    }
}

/// The library's touch page controller over the viewer's canvas controller: steps and draws it, keeps the scroll view
/// and the text view (the selection's) and the controller in step, and acts on a tap on a control (Retry, a fold, a
/// link). A touch that stops a moving scroll taps nothing.
@MainActor final class ZeroKitTouchViewerAdapter: NSObject, ZeroKitIOSPageController, UIScrollViewDelegate, UIGestureRecognizerDelegate,
                                                  ZeroKitTouchFingers {
    weak var viewer: ZeroKitViewerController?
    weak var canvas: ZeroKitIOSCanvasView?
    weak var scrollView: UIScrollView?
    weak var textView: ZeroKitTouchTextView?
    var bottomOverlay: CGFloat = 0
    /// The finger that came down last on the view.
    private weak var pressing: UITouch?
    /// Whether that finger has lifted: its lift is being recognised (a tap), not a held press.
    var fingerLifted: Bool {
        guard let t = pressing else { return false }
        return t.phase == .ended || t.phase == .cancelled
    }
    /// The scroll view is being set from the controller: its offsets are not the reader's.
    private var applying = false
    #if DEBUG
    var taps = 0
    var lastTap = ""
    var frames = 0
    /// Drags the scroll view took.
    var drags = 0
    /// The furthest the scroll view went past its start and its end.
    var pastStart: CGFloat = 0
    var pastEnd: CGFloat = 0
    #endif

    private var content: ZeroKitViewerCanvasController? { viewer?.canvasController }

    func step(dt: Float, viewportPt: CGSize, safeArea: UIEdgeInsets, now: CFTimeInterval) -> Bool {
        guard let content else { return false }
        content.contentInsetBottom = Float(max(safeArea.bottom, bottomOverlay))
        let moving = content.step(dt: dt, viewportPt: viewportPt, now: now)
        apply()
        return moving
    }

    func buildScene(ctx: RenderContext, viewportPt: CGSize, safeArea: UIEdgeInsets, scale: Float, isLightMode: Bool,
                    activeTouchPt: CGPoint?, pressedID: String?) {
        guard let content else { return }
        let bottom = max(safeArea.bottom, bottomOverlay)
        content.contentInsetBottom = Float(bottom)
        if let sv = scrollView, sv.verticalScrollIndicatorInsets.bottom != bottom {
            sv.verticalScrollIndicatorInsets.bottom = bottom
            sv.horizontalScrollIndicatorInsets.bottom = bottom
        }
        content.buildScene(ctx: ctx, viewportPt: viewportPt, scale: scale, isLightMode: isLightMode,
                           hoveredID: nil, focusedID: nil, pointerPt: nil)
        apply()
        textView?.controllerDidDraw()
        #if DEBUG
        frames += 1
        #endif
    }

    /// Taps come from the scroll view's tap recognizer (`tapped`), not the canvas.
    func handleTap(id: String, pointPt: CGPoint) {}

    /// The controller's extents onto the scroll view, and at rest its offsets, set as the bounds' origin.
    func apply() {
        guard let content, let sv = scrollView, sv.bounds.width > 0 else { return }
        applying = true
        defer { applying = false }
        let size = CGSize(width: sv.bounds.width + CGFloat(content.maxHorizontalOffset),
                          height: sv.bounds.height + CGFloat(content.scroll.maxOffset))
        if sv.contentSize != size { sv.contentSize = size }
        if let tv = textView, tv.frame != CGRect(origin: .zero, size: size) { tv.frame = CGRect(origin: .zero, size: size) }
        guard !content.isExternalScrollMoving else { return }
        let origin = CGPoint(x: CGFloat(content.horizontalOffset), y: CGFloat(content.scroll.offset))
        if sv.bounds.origin != origin { sv.bounds.origin = origin }
    }

    /// The scroll view's motion ends where it is, within the ends.
    func stopMotion() {
        guard let sv = scrollView else { return }
        let maxX = max(0, sv.contentSize.width - sv.bounds.width), maxY = max(0, sv.contentSize.height - sv.bounds.height)
        sv.setContentOffset(CGPoint(x: min(max(sv.contentOffset.x, 0), maxX), y: min(max(sv.contentOffset.y, 0), maxY)), animated: false)
        content?.setExternalScrolling(false)
    }

    // MARK: Scroll view

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        content?.setExternalScrolling(true)
        #if DEBUG
        drags += 1
        #endif
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        guard !applying, let content, content.isExternalScrollMoving else { return }
        content.setExternalOffset(x: Float(scrollView.contentOffset.x), y: Float(scrollView.contentOffset.y))
        #if DEBUG
        pastStart = max(pastStart, -scrollView.contentOffset.y)
        pastEnd = max(pastEnd, scrollView.contentOffset.y - (scrollView.contentSize.height - scrollView.bounds.height))
        #endif
    }

    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        if !decelerate { content?.setExternalScrolling(false) }
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) { content?.setExternalScrolling(false) }

    func scrollViewShouldScrollToTop(_ scrollView: UIScrollView) -> Bool {
        content?.setExternalScrolling(true)
        return true
    }

    func scrollViewDidScrollToTop(_ scrollView: UIScrollView) { content?.setExternalScrolling(false) }

    // MARK: Taps

    /// A touch that stops a moving scroll view taps nothing.
    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer, shouldReceive touch: UITouch) -> Bool {
        pressing = touch
        return !(scrollView?.isDecelerating ?? false)
    }

    /// A tap is the text's too (`ZeroKitTouchTextView`): with text selected, one on no control ends the selection.
    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                           shouldRecognizeSimultaneouslyWith other: UIGestureRecognizer) -> Bool { true }

    @objc func tapped(_ recognizer: UITapGestureRecognizer) {
        guard recognizer.state == .ended, let canvas, let content else { return }
        let p = recognizer.location(in: canvas)
        guard let hit = canvas.lastScene?.hitTest(pointPt: p) else { return }
        #if DEBUG
        taps += 1
        lastTap = hit.id
        #endif
        content.handleAction(id: hit.id, pointPt: p, modifiers: [], clickCount: 1)
        content.requestRender(immediateWake: true)
    }

    #if DEBUG
    /// The UI tests' reading (`key=value`, space-separated).
    var debugState: String {
        guard let viewer, let content, let sv = scrollView else { return "none" }
        func f(_ v: CGFloat) -> String { String(format: "%.1f", v) }
        func f(_ v: Float) -> String { String(format: "%.1f", v) }
        let kind: String
        switch viewer.activeTab?.content {
        case .loading?: kind = "loading"
        case .text?: kind = "text"
        case .markdown(_, _, _, _)?: kind = viewer.activeTab?.showMarkdownSource == true ? "markdownSource" : "markdownPreview"
        case .diff?: kind = "diff"
        case .image?: kind = "image"
        case .imageDiff?: kind = "imageDiff"
        case .media?: kind = "media"
        case .message(_, _, let code, let canRetry, _, _)?: kind = "message:\(code ?? "-"):\(canRetry ? "retry" : "-")"
        case nil: kind = "none"
        }
        let top = viewer.activeTabId.flatMap { content.shownSourceTop(tabId: $0) }.map { "\($0.line)" } ?? "-"
        let regions = canvas?.lastScene?.hitRegions.filter { $0.id.hasPrefix("viewer-msg-") }.map { r -> String in
            let w = canvas!.convert(r.rectPt, to: nil)
            return String(format: "%@@%.0f,%.0f,%.0f,%.0f", r.id, w.minX, w.minY, w.width, w.height)
        } ?? []
        return "kind=\(kind) tabs=\(viewer.tabs.count) title=\(viewer.activeTab?.title.replacingOccurrences(of: " ", with: "_") ?? "-") "
            + "y=\(f(sv.contentOffset.y)) cy=\(f(content.scroll.offset)) max=\(f(content.scroll.maxOffset)) "
            + "x=\(f(sv.contentOffset.x)) cx=\(f(content.horizontalOffset)) maxx=\(f(content.maxHorizontalOffset)) "
            + "w=\(f(sv.contentSize.width)) h=\(f(sv.contentSize.height)) vw=\(f(sv.bounds.width)) vh=\(f(sv.bounds.height)) "
            + "ch=\(f(canvas?.bounds.height ?? 0)) insetBottom=\(f(content.contentInsetBottom)) "
            + "track=\(sv.isTracking ? 1 : 0) dec=\(sv.isDecelerating ? 1 : 0) moving=\(content.isExternalScrollMoving ? 1 : 0) "
            + "pastStart=\(f(pastStart)) pastEnd=\(f(pastEnd)) stt=\(scrollsToTopViews) drags=\(drags) "
            + "top=\(top) frames=\(frames) taps=\(taps) lastTap=\(lastTap.isEmpty ? "none" : lastTap) "
            + "regions=\(regions.isEmpty ? "-" : regions.joined(separator: ";")) "
            + (textView?.debugState ?? "sel=none")
    }

    /// The scroll views in the window a status bar tap may scroll (`scrollsToTop`, shown): their type.
    private var scrollsToTopViews: String {
        guard let window = canvas?.window else { return "none" }
        var found: [String] = []
        func walk(_ v: UIView) {
            if let s = v as? UIScrollView, s.scrollsToTop, !s.isHidden, s.alpha > 0 {
                found.append(String(describing: type(of: s)).filter { !" ,<>;".contains($0) }.prefix(32).description)
            }
            v.subviews.forEach(walk)
        }
        walk(window)
        return found.isEmpty ? "none" : found.joined(separator: ",")
    }
    #endif
}

#if DEBUG
/// The viewer's state for the UI tests (`ZeroKitTouchViewerAdapter.debugState`), read when asked: an accessibility
/// element of two points, not drawn and not touchable.
final class ZeroKitTouchViewerProbe: UIView {
    weak var adapter: ZeroKitTouchViewerAdapter?

    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 2, height: 2))
        backgroundColor = .clear
        isUserInteractionEnabled = false
        isAccessibilityElement = true
        accessibilityLabel = "viewer state"
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override var accessibilityValue: String? {
        get { adapter?.debugState }
        set {}
    }
}
#endif
#endif
