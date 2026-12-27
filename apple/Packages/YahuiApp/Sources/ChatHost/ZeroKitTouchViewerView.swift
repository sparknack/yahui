#if os(iOS)
import AppState
import AVKit
import DesignSystem
import QuartzCore
import SwiftUI
import UIKit
import ZeroKitCore
import ZeroKitIOS

/// The file viewer drawn by ZeroKit on touch: the library's canvas for one `ZeroKitViewerController` under a scroll
/// view that scrolls it, and the system's player over a media tab's stage. It assumes nothing about what holds it (a
/// sheet, a pane): it fills the space it is given.
public struct ZeroKitTouchViewerView: UIViewControllerRepresentable {
    let controller: ZeroKitViewerController
    let theme: Theme
    let identifier: String
    /// Held by a sheet over the rest of the app: a drag down with the content at its top is the sheet's, and a status
    /// bar tap scrolls this viewer and none of what the sheet covers.
    let inSheet: Bool
    /// The height of what lies over the viewer's bottom on the keyboard's edge (`ZeroKitTouchViewerHostView.keyboardLift`):
    /// the find bar. With what is under it, room past the end of the content.
    let bottomOverlay: CGFloat
    /// The chat's text size in percent, which the viewer's text follows.
    let textZoom: Int
    /// Told the viewer's `keyboardLift` as it changes (with the keyboard's motion just starting).
    let onKeyboardLift: (CGFloat) -> Void

    public init(controller: ZeroKitViewerController, theme: Theme, inSheet: Bool = false, bottomOverlay: CGFloat = 0,
                textZoom: Int = 100, identifier: String = "fileViewer.zerokit", onKeyboardLift: @escaping (CGFloat) -> Void = { _ in }) {
        self.controller = controller
        self.theme = theme
        self.inSheet = inSheet
        self.bottomOverlay = bottomOverlay
        self.textZoom = textZoom
        self.identifier = identifier
        self.onKeyboardLift = onKeyboardLift
    }

    public func makeUIViewController(context: Context) -> ZeroKitTouchViewerHostController { ZeroKitTouchViewerHostController() }

    public func updateUIViewController(_ host: ZeroKitTouchViewerHostController, context: Context) {
        host.loadViewIfNeeded()
        let view = host.hostView
        view.setIdentifier(identifier)
        view.inSheet = inSheet
        view.onKeyboardLift = onKeyboardLift
        if view.bottomOverlay != bottomOverlay { view.bottomOverlay = bottomOverlay }
        let changed = controller.theme.id != theme.id
        controller.setTheme(theme.id)
        controller.setTextZoom(percent: textZoom)
        host.host(controller, isLight: theme.appearance == .light)
        if changed { controller.canvasController.requestRender(immediateWake: true) }
    }

    public static func dismantleUIViewController(_ host: ZeroKitTouchViewerHostController, coordinator: ()) {
        host.host(nil, isLight: false)
    }
}

/// The touch viewer's view controller. Its view is the viewer (`ZeroKitTouchViewerHostView`); for a media tab the
/// system's player (AVKit's `AVPlayerViewController`, a child, with its inline controls and the system's full screen;
/// no picture in picture, nothing on the lock screen) lies over the stage the viewer's controller reports
/// (`ViewerMedia.shown`), above the scroll view so its controls take the touches. A viewer that has left every window
/// ends its player as leaving its tab does (shown again, a new one waits paused where this one got to), except while
/// the full-screen player has taken its place; the iPhone turns to landscape only while that is up (`MediaFullScreen`).
public final class ZeroKitTouchViewerHostController: UIViewController {
    let hostView = ZeroKitTouchViewerHostView()
    private weak var viewer: ZeroKitViewerController?
    private var playerController: AVPlayerViewController?
    private lazy var events = ZeroKitTouchPlayerEvents(self)
    private var fullScreen = false

    public override func loadView() {
        hostView.onDrawn = { [weak self] in self?.placePlayer() }
        hostView.onWindowChange = { [weak self] in self?.windowChanged() }
        view = hostView
    }

    func host(_ v: ZeroKitViewerController?, isLight: Bool) {
        loadViewIfNeeded()
        if viewer !== v, let old = viewer { Self.endMediaIfGone(old) }
        viewer = v
        hostView.host(v, isLight: isLight)
        placePlayer()
    }

    /// Half a second on, a viewer whose canvas is in no window (and whose player is not full screen) ends its player.
    private static func endMediaIfGone(_ viewer: ZeroKitViewerController) {
        Task { @MainActor [weak viewer] in
            try? await Task.sleep(for: .milliseconds(500))
            guard let viewer, viewer.media.shown != nil, !MediaFullScreen.isUp,
                  (viewer.canvasController.canvasHost as? UIView)?.window == nil else { return }
            viewer.media.frame([:])
        }
    }

    private func windowChanged() {
        if hostView.window == nil, let v = viewer { Self.endMediaIfGone(v) } else { placePlayer() }
    }

    /// The player over the stage of the media tab shown, while this view draws the viewer; away otherwise.
    private func placePlayer() {
        guard let v = viewer, hostView.window != nil, hostView.draws(v), let s = v.media.shown else { return hidePlayer() }
        let p = playerController ?? makePlayer()
        if p.player !== s.player { p.player = s.player }
        // In full screen the player is AVKit's until it comes back (`fullScreenEnded`).
        guard !fullScreen else { return }
        if p.view.frame != s.frame { p.view.frame = s.frame }
        if p.view.isHidden { p.view.isHidden = false }
    }

    private func hidePlayer() {
        guard let p = playerController, !fullScreen else { return }
        if p.player != nil { p.player = nil }
        if !p.view.isHidden { p.view.isHidden = true }
    }

    private func makePlayer() -> AVPlayerViewController {
        let p = AVPlayerViewController()
        p.allowsPictureInPicturePlayback = false
        p.canStartPictureInPictureAutomaticallyFromInline = false
        p.updatesNowPlayingInfoCenter = false
        p.delegate = events
        addChild(p)
        p.view.accessibilityIdentifier = "viewer.player"
        p.view.autoresizingMask = []
        p.view.isHidden = true
        hostView.addSubview(p.view)
        p.didMove(toParent: self)
        hostView.playerView = p.view
        playerController = p
        return p
    }

    fileprivate func fullScreenBegins(_ coordinator: any UIViewControllerTransitionCoordinator) {
        fullScreen = true
        MediaFullScreen.set(self, up: true)
        coordinator.animate(alongsideTransition: nil) { [weak self] ctx in
            let cancelled = ctx.isCancelled
            MainActor.assumeIsolated {
                guard let self else { return }
                if cancelled { self.fullScreenEnded() } else { MediaFullScreen.changed() }
            }
        }
    }

    fileprivate func fullScreenEnds(_ coordinator: any UIViewControllerTransitionCoordinator) {
        // Upright again as the player comes back (the iPhone).
        MediaFullScreen.set(self, up: false)
        MediaFullScreen.changed()
        coordinator.animate(alongsideTransition: nil) { [weak self] ctx in
            let cancelled = ctx.isCancelled
            MainActor.assumeIsolated {
                guard let self else { return }
                if cancelled {
                    MediaFullScreen.set(self, up: true)
                    MediaFullScreen.changed()
                } else {
                    self.fullScreenEnded()
                }
            }
        }
    }

    private func fullScreenEnded() {
        fullScreen = false
        MediaFullScreen.set(self, up: false)
        placePlayer()
        if hostView.window == nil, let v = viewer { Self.endMediaIfGone(v) }
    }
}

/// AVKit's full-screen presentation, for the touch viewer's controller.
@MainActor private final class ZeroKitTouchPlayerEvents: NSObject, AVPlayerViewControllerDelegate {
    weak var host: ZeroKitTouchViewerHostController?
    init(_ host: ZeroKitTouchViewerHostController) { self.host = host }

    nonisolated func playerViewController(_ playerViewController: AVPlayerViewController,
                                          willBeginFullScreenPresentationWithAnimationCoordinator coordinator: any UIViewControllerTransitionCoordinator) {
        MainActor.assumeIsolated { host?.fullScreenBegins(coordinator) }
    }
    nonisolated func playerViewController(_ playerViewController: AVPlayerViewController,
                                          willEndFullScreenPresentationWithAnimationCoordinator coordinator: any UIViewControllerTransitionCoordinator) {
        MainActor.assumeIsolated { host?.fullScreenEnds(coordinator) }
    }
}

/// The touch viewer as a sheet or a pane holds it: the viewer, and while find is open the find bar over its bottom,
/// above the keyboard while it is up and above the safe area's bottom while it is down. Both reach to the bottom of
/// what holds them, under the keyboard and the safe area alike (the canvas keeps its size as the keyboard comes and
/// goes, and no container's keyboard avoidance moves the bar): the bar stands on the keyboard's edge the viewer
/// measures in its own frame (`ZeroKitTouchViewerHostView.keyboardLift`), with the keyboard's motion. What the bar and
/// what is under it cover, from the top of the bar's glass down, is room past the end of the content. The text
/// follows the chat's text size.
public struct ZeroKitTouchViewerBody: View {
    let controller: ZeroKitViewerController
    let inSheet: Bool
    @State private var findBarHeight: CGFloat = 0
    /// The viewer's `keyboardLift`, as it last reported it.
    @State private var keyboardLift: CGFloat = 0
    @Environment(\.theme) private var theme

    public init(controller: ZeroKitViewerController, inSheet: Bool) {
        self.controller = controller
        self.inSheet = inSheet
    }

    public var body: some View {
        let finding = controller.touchFind.isOpen
        ZStack(alignment: .bottom) {
            ZeroKitTouchViewerView(controller: controller, theme: theme, inSheet: inSheet, bottomOverlay: finding ? max(0, findBarHeight - ZeroKitTouchFindBar.topMargin) : 0,
                                   textZoom: controller.model?.preferences.chatZoomPercent ?? 100,
                                   onKeyboardLift: { keyboardLift = $0 })
            if finding {
                ZeroKitTouchFindBar(viewer: controller)
                    .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { findBarHeight = $0 }
                    // Outside the measured height: the viewer counts what is under the bar itself.
                    .animation(ZeroKitTouchChatPane.keyboardMotion) { $0.padding(.bottom, keyboardLift) }
                    .transition(.move(edge: .bottom).combined(with: .opacity))
            }
        }
        .ignoresSafeArea(.all, edges: .bottom)
    }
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
    /// A view of no size on the keyboard's top edge (the bottom of the safe area while no keyboard is shown), moved
    /// with the keyboard's own animation, as the chat's.
    private let keyboardEdge = UIView()
    /// The keyboard's frame as it last changed to (screen coordinates; nil: none shown, or one that is not docked).
    private var keyboardFrame: CGRect?
    /// Drawn a frame (the media stage may have moved), and moved to or from a window (`ZeroKitTouchViewerHostController`).
    var onDrawn: (() -> Void)?
    var onWindowChange: (() -> Void)?
    /// The system's player, when there is one (the UI tests' reading).
    weak var playerView: UIView?
    #if DEBUG
    private let probe = ZeroKitTouchViewerProbe()
    #endif

    init() {
        canvas = try? ZeroKitIOSCanvasView(frame: .zero)
        super.init(frame: .zero)
        backgroundColor = .clear
        fingerWatch.onDown = { [weak textView] in textView?.fingerCameDown() }
        fingerWatch.onLift = { [weak textView] in textView?.fingersLifted() }
        addGestureRecognizer(fingerWatch)
        #if DEBUG
        probe.adapter = adapter
        probe.host = self
        addSubview(probe)
        #endif
        keyboardEdge.isUserInteractionEnabled = false
        addSubview(keyboardEdge)
        adapter.bottomInset = { [weak self] in self?.bottomInset ?? 0 }
        adapter.drawn = { [weak self] in self?.onDrawn?() }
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
        // The keyboard is about to move: its edge moves with it; the room past the end is drawn again once it is there.
        observers.append(center.addObserver(forName: UIResponder.keyboardWillChangeFrameNotification, object: nil, queue: .main) { [weak self] note in
            let info = note.userInfo ?? [:]
            let frame = info[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
            let duration = info[UIResponder.keyboardAnimationDurationUserInfoKey] as? Double ?? 0
            let curve = info[UIResponder.keyboardAnimationCurveUserInfoKey] as? UInt ?? 0
            MainActor.assumeIsolated {
                guard let self, let frame else { return }
                let screen = self.window?.windowScene?.screen.bounds
                let rect = PaneGeometry.Rect(x: frame.minX, y: frame.minY, width: frame.width, height: frame.height)
                self.keyboardFrame = screen.map { KeyboardForm.covering(rect, screenWidth: $0.width, screenHeight: $0.height) == nil } == true ? nil : frame
                UIView.animate(withDuration: duration, delay: 0, options: UIView.AnimationOptions(rawValue: curve << 16)) {
                    self.placeKeyboardEdge()
                } completion: { [weak self] _ in
                    MainActor.assumeIsolated { self?.keyboardSettled() }
                }
                self.adapter.viewer?.canvasController.requestRender(immediateWake: true)
            }
        })
    }

    /// The keyboard has come or gone: the room past the end is where it now is, and the current find match back above
    /// the bar and the keyboard if it went under them.
    private func keyboardSettled() {
        guard let viewer = adapter.viewer else { return }
        viewer.canvasController.contentInsetBottom = Float(bottomInset)
        viewer.searchBandSettled(animated: true)
        viewer.canvasController.requestRender(immediateWake: true)
    }

    public override func safeAreaInsetsDidChange() {
        super.safeAreaInsetsDidChange()
        placeKeyboardEdge()
        adapter.viewer?.canvasController.requestRender(immediateWake: true)
    }

    /// The keyboard's edge where the keyboard's top is (no higher than the bottom of the safe area), in this view; what
    /// holds the viewer is told how far that is above its bottom (`onKeyboardLift`).
    private func placeKeyboardEdge() {
        var top = bounds.height - safeAreaInsets.bottom
        if let keyboardFrame, let screen = window?.screen {
            top = min(top, convert(keyboardFrame, from: screen.coordinateSpace).minY)
        }
        let frame = CGRect(x: 0, y: top, width: 0, height: 0)
        if keyboardEdge.frame != frame { keyboardEdge.frame = frame }
        let lift = max(0, bounds.height - top)
        if lift != keyboardLift {
            keyboardLift = lift
            onKeyboardLift?(lift)
        }
    }

    /// How far the keyboard's edge lies above this view's bottom where the keyboard's motion ends: the part of this
    /// view a docked keyboard (or the key bar alone) covers, at least the safe area's bottom. What lies over the
    /// viewer's bottom (the find bar) stands on it.
    private(set) var keyboardLift: CGFloat = 0
    /// Told `keyboardLift` as it changes.
    var onKeyboardLift: ((CGFloat) -> Void)?

    /// The keyboard's top edge as it is drawn now (mid-animation too), in this view's points.
    private var keyboardTop: CGFloat { (keyboardEdge.layer.presentation() ?? keyboardEdge.layer).frame.maxY }

    /// What lies over the viewer's bottom: the keyboard (or the safe area's bottom) and the find bar above it.
    private var bottomInset: CGFloat { max(0, bounds.height - keyboardTop) + bottomOverlay }

    #if DEBUG
    /// Whether a docked keyboard is shown (the UI tests' reading).
    var keyboardShown: Bool { keyboardFrame != nil }

    /// Where the keyboard's top and this view are on the screen, and what lies over the bottom (the UI tests' reading).
    var keyboardDebug: String {
        let s = window?.screen.coordinateSpace
        let h = s.map { convert(bounds, to: $0) } ?? .zero
        return String(format: "kbTop=%.1f ov=%.1f hy=%.1f hmax=%.1f kby=%.1f", keyboardTop, bottomOverlay, h.minY, h.maxY,
                      keyboardFrame?.minY ?? -1)
    }

    /// The system's player on the screen (`player=x,y,w,h`; `-`: none shown).
    var playerDebug: String {
        guard let p = playerView, !p.isHidden, let s = window?.screen.coordinateSpace else { return "player=-" }
        let f = p.convert(p.bounds, to: s)
        return String(format: "player=%.0f,%.0f,%.0f,%.0f", f.minX, f.minY, f.width, f.height)
    }
    #endif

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
        onWindowChange?()
    }

    /// Whether this view's canvas is the one `viewer` draws into.
    func draws(_ viewer: ZeroKitViewerController) -> Bool {
        guard let canvas, adapter.viewer === viewer else { return false }
        return viewer.canvasController.canvasHost === canvas
    }

    private func updateShown() {
        let shown = inSheet && window != nil
        guard shown != countedShown else { return }
        countedShown = shown
        Self.sheetViewersShown += shown ? 1 : -1
    }

    /// The height of what lies over the bottom above the keyboard (`ZeroKitTouchViewerView.bottomOverlay`).
    var bottomOverlay: CGFloat = 0 {
        didSet { if bottomOverlay != oldValue { adapter.viewer?.canvasController.requestRender(immediateWake: true) } }
    }

    func setIdentifier(_ id: String) {
        accessibilityIdentifier = id
        #if DEBUG
        probe.accessibilityIdentifier = id + ".state"
        #endif
    }

    /// The viewer this view would draw: it claims the viewer's canvas (`ZeroKitCanvasClaims`) and draws it while it
    /// holds it; of the views of one viewer the newest does, and an update of an older one takes nothing back.
    private weak var claimed: ZeroKitViewerController?
    /// This view holds `claimed`.
    private var holds = false
    private var inBackground = false

    func host(_ viewer: ZeroKitViewerController?, isLight: Bool) {
        guard let canvas else { return }
        if canvas.isLightMode != isLight { canvas.isLightMode = isLight }
        guard claimed !== viewer else { return }
        claimed?.canvasController.canvasClaims.release(self)
        claimed = viewer
        viewer?.canvasController.canvasClaims.claim(self)
    }

    /// Suspends the canvas (no frame, no GPU work) or resumes it (one frame of the content now): in the background, and
    /// while a newer view of the viewer holds it (the older one keeps its last picture); a motion of the scroll view
    /// ends where it is.
    private func setSuspended(_ background: Bool) {
        inBackground = background
        let suspended = background || (claimed != nil && !holds)
        guard let canvas, canvas.isSuspended != suspended else { return }
        if suspended { adapter.stopMotion() }
        canvas.isSuspended = suspended
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if scrollView.frame != bounds { scrollView.frame = bounds }
        placeKeyboardEdge()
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

/// Only the holder's scroll view and text are the viewer's.
extension ZeroKitTouchViewerHostView: ZeroKitCanvasClaimant {
    public var claimedCanvas: (any ZeroKitCanvasHost)? { canvas }

    public func holdChanged(_ on: Bool) {
        holds = on
        let viewer = on ? claimed : nil
        if let c = viewer?.canvasController, c.inputIdiom != .touch { c.inputIdiom = .touch }
        adapter.viewer = viewer
        if textView.source !== viewer?.canvasController { textView.source = viewer?.canvasController }
        setSuspended(inBackground)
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
    /// What lies over the viewer's bottom as drawn now (the host's: the keyboard or the safe area's bottom, and the
    /// find bar): room past the end of the content.
    var bottomInset: () -> CGFloat = { 0 }
    /// A frame was drawn.
    var drawn: () -> Void = {}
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
        content.contentInsetBottom = Float(bottomInset())
        let moving = content.step(dt: dt, viewportPt: viewportPt, now: now)
        apply()
        return moving
    }

    func buildScene(ctx: RenderContext, viewportPt: CGSize, safeArea: UIEdgeInsets, scale: Float, isLightMode: Bool,
                    activeTouchPt: CGPoint?, pressedID: String?) {
        guard let content else { return }
        let bottom = bottomInset()
        content.contentInsetBottom = Float(bottom)
        if let sv = scrollView, sv.verticalScrollIndicatorInsets.bottom != bottom {
            sv.verticalScrollIndicatorInsets.bottom = bottom
            sv.horizontalScrollIndicatorInsets.bottom = bottom
        }
        content.buildScene(ctx: ctx, viewportPt: viewportPt, scale: scale, isLightMode: isLightMode,
                           hoveredID: nil, focusedID: nil, pointerPt: nil)
        apply()
        textView?.controllerDidDraw()
        drawn()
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
        let findY = viewer.findMatches.indices.contains(viewer.findMatchIndex)
            ? f(content.searchMatchViewY(viewer.findMatches[viewer.findMatchIndex])) : "-"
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
            + "findY=\(findY) scale=\(String(format: "%.2f", content.textScale)) "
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
    weak var host: ZeroKitTouchViewerHostView?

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
        get { adapter.map { $0.debugState + " kb=\(host?.keyboardShown == true ? 1 : 0) " + (host?.keyboardDebug ?? "") + " " + (host?.playerDebug ?? "") } }
        set {}
    }
}
#endif
#endif
