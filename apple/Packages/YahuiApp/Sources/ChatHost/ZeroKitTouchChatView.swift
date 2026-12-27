#if os(iOS)
import AppState
import DesignSystem
import QuartzCore
import SharedUI
import SwiftUI
import UIKit
import UIKit.UIGestureRecognizerSubclass
import ZeroKitCore
import ZeroKitIOS

/// A chat drawn by ZeroKit on touch: the library's canvas for one `ZeroKitChatController` under a scroll view that
/// scrolls it.
public struct ZeroKitTouchChatView: UIViewRepresentable {
    let controller: ZeroKitChatController
    let session: ChatSession?
    /// The pane's launch as JSON while an agent is being started.
    let launchJSON: String?
    let theme: Theme
    let settings: ZeroKitChatSettings
    let showFrameRate: Bool
    /// False for a pane drawn beside the shown one (the iPhone's tab pager): drawn, not touchable.
    let interactive: Bool
    /// The height of what lies over the chat's bottom edge above the keyboard (the message box).
    let bottomOverlay: CGFloat
    /// Whether a status bar tap scrolls this chat: of the chats on screen only one (the iPhone's shown pane, the
    /// iPad's focused plate), as UIKit scrolls only when one scroll view asks for it. Nil: while touchable.
    let scrollsToTop: Bool?
    /// The chat's accessibility identifier while it is touchable (a neighbour's is it with `.neighbour`).
    let identifier: String
    /// The message box is hidden by an appearance rule (`ZeroKitChatController.setAutomaticallyHidden`).
    let automaticallyHideComposer: Bool

    public init(controller: ZeroKitChatController, session: ChatSession?, launchJSON: String?, theme: Theme,
                settings: ZeroKitChatSettings, showFrameRate: Bool, interactive: Bool = true, bottomOverlay: CGFloat = 0,
                scrollsToTop: Bool? = nil, identifier: String = "pane.chat.zerokit", automaticallyHideComposer: Bool = false) {
        self.controller = controller; self.session = session; self.launchJSON = launchJSON
        self.theme = theme; self.settings = settings; self.showFrameRate = showFrameRate; self.interactive = interactive
        self.bottomOverlay = bottomOverlay; self.scrollsToTop = scrollsToTop; self.identifier = identifier
        self.automaticallyHideComposer = automaticallyHideComposer
    }

    public func makeUIView(context: Context) -> ZeroKitTouchChatHostView { ZeroKitTouchChatHostView() }

    public func updateUIView(_ view: ZeroKitTouchChatHostView, context: Context) {
        view.isUserInteractionEnabled = interactive
        view.scrollsToTop = scrollsToTop ?? interactive
        view.setIdentifier(interactive ? identifier : identifier + ".neighbour")
        var changed = controller.theme.id != theme.id || controller.showFrameRate != showFrameRate
        controller.theme = theme
        controller.showFrameRate = showFrameRate
        controller.attach(session: session, launchJSON: launchJSON)
        if settings.apply(to: controller) { changed = true }
        controller.hostComposer()
        controller.setAutomaticallyHidden(automaticallyHideComposer)
        view.host(controller, isLight: theme.appearance == .light)
        view.bottomOverlay = bottomOverlay
        view.drawn = context.environment.canvasDrawn
        if changed { controller.requestRender(immediateWake: true) }
    }

    public static func dismantleUIView(_ view: ZeroKitTouchChatHostView, coordinator: ()) { view.takeDown() }
}


/// The chat on touch: the library's canvas, which fills this view and never moves (its safe areas are the content's
/// insets), and over it a transparent scroll view that owns the scrolling. The scroll view draws nothing: its content
/// is as tall as the conversation as the controller lays it out, and the canvas draws the conversation at each offset
/// it takes (`ZeroKitChatController.setExternalOffset`), past the ends while it rubber-bands. The system gives it the
/// finger, the deceleration, the rubber band, catching a motion with a touch, its scroll indicator and the status bar
/// tap to the start. Touches hit the scroll view (the canvas takes none); its coordinates are the content's, so the
/// scroll views over wide blocks and boxes are placed where those are drawn and move with it. Over the whole content
/// lies the conversation's text for the system's selection (`ZeroKitTouchTextView`), and the scroll views over wide
/// blocks and boxes are its subviews, so the selection's handles are dragged over them too.
/// The canvas keeps its size when the keyboard comes and goes: the message box and the keyboard lie over its bottom,
/// and the conversation's bottom inset is their height as they are drawn in each frame, so the content at the end
/// rides up and down with the keyboard and no frame is drawn for a size the canvas does not have yet.
/// Only a keyboard docked at the screen's bottom edge lies over the chat, and only over the part of it below the
/// keyboard's top (an iPad plate above the keyboard has none of it under it); a floating or split keyboard covers no
/// layout, as for the iPad's plates (`KeyboardForm`).
/// The canvas is suspended while the app is in the background, where no GPU work is allowed: from did-enter-background
/// to will-enter-foreground. While the app is only inactive (Control Centre, a banner, the app switcher opening) it keeps
/// drawing, so the last frame shown, which the system's snapshot takes, is current. It is suspended too while it is
/// not drawn on screen (`canvasDrawn`: an iPad plate hidden over the keyboard), and draws its content once shown again.
/// The chat lays out live: in every frame of a motion that resizes it (an iPad plate pinched, maximized, restored,
/// folded or set to half, which gives the plate its size anew in every frame) the canvas takes this view's size in the
/// same update and the content laid out for that size is drawn at once (`followSize`), so the plate's size and the
/// picture drawn for it reach the screen together; the reading place holds (the row at the top stays, a chat that
/// follows its end keeps it at the box). A drawable that is still late is drawn at its own size from the top left,
/// never stretched.
public final class ZeroKitTouchChatHostView: UIView {
    private let canvas: ZeroKitIOSCanvasView?
    private let scrollView = ZeroKitChatScrollView()
    private let textView = ZeroKitTouchTextView(frame: .zero)
    private let adapter = ZeroKitTouchChatAdapter()
    private var observers: [NSObjectProtocol] = []
    /// A view of no size on the keyboard's top edge (the bottom of the safe area while no keyboard is shown), moved
    /// with the keyboard's own animation (the duration and curve its frame change comes with). Not the keyboard layout
    /// guide: this view is laid out past the keyboard's safe area, where its guide does not match the keyboard.
    private let keyboardEdge = UIView()
    /// The keyboard's frame as it last changed to (screen coordinates; nil: none shown, or one that is not docked).
    private var keyboardFrame: CGRect?
    private var inBackground = false
    private let fingerWatch = ZeroKitTouchFingerWatch()
    #if DEBUG
    private let probe = ZeroKitTouchStateProbe()
    #endif

    init() {
        canvas = try? ZeroKitIOSCanvasView(frame: .zero)
        super.init(frame: .zero)
        backgroundColor = .clear
        accessibilityIdentifier = "pane.chat.zerokit"
        fingerWatch.onDown = { [weak textView] in textView?.fingerCameDown() }
        fingerWatch.onLift = { [weak textView] in textView?.fingersLifted() }
        fingerWatch.onEnd = { [weak adapter] touches in adapter?.liftSeen(touches) }
        addGestureRecognizer(fingerWatch)
        #if DEBUG
        probe.adapter = adapter
        addSubview(probe)
        fingerWatch.adapter = adapter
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
        canvas.metalLayer.contentsGravity = .topLeft
        makeTransparent(canvas)
        insertSubview(canvas, at: 0)
        scrollView.delegate = adapter
        scrollView.touchTarget = adapter
        scrollView.addSubview(textView)
        addSubview(scrollView)
        // A trackpad's or a mouse's pointer: the region under it drawn hovered (`ZeroKitPointerHover`). It takes no
        // touch and holds back none.
        addGestureRecognizer(UIHoverGestureRecognizer(target: self, action: #selector(pointerMoved(_:))))
        keyboardEdge.isUserInteractionEnabled = false
        addSubview(keyboardEdge)
        adapter.bottomInset = { [weak self] in self?.bottomInset ?? 0 }
        adapter.bottomMoving = { [weak self] in self?.keyboardMoving ?? false }
        inBackground = UIApplication.shared.applicationState == .background
        updateSuspended()
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: UIApplication.didEnterBackgroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.inBackground = true
                self?.updateSuspended()
            }
        })
        observers.append(center.addObserver(forName: UIApplication.willEnterForegroundNotification, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated {
                self?.inBackground = false
                self?.updateSuspended()
            }
        })
        observers.append(center.addObserver(forName: .zeroKitTouchSheetViewersChanged, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.applyScrollsToTop() }
        })
        // The keyboard is about to move: its edge moves with it, and frames are drawn from now while it moves
        // (`keyboardMoving`).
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
                }
                self.adapter.chat?.requestRender(immediateWake: true)
                #if DEBUG
                self.adapter.noteKeyboardWillMove()
                #endif
            }
        })
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    @objc private func pointerMoved(_ g: UIHoverGestureRecognizer) {
        guard let canvas else { return }
        adapter.pointerMoved(to: g.state == .began || g.state == .changed ? g.location(in: canvas) : nil)
    }

    /// The keyboard's edge where the keyboard's top is (no higher than the bottom of the safe area), in this view.
    private func placeKeyboardEdge() {
        var top = bounds.height - safeAreaInsets.bottom
        if let keyboardFrame, let screen = window?.screen {
            top = min(top, convert(keyboardFrame, from: screen.coordinateSpace).minY)
        }
        let frame = CGRect(x: 0, y: top, width: 0, height: 0)
        if keyboardEdge.frame != frame { keyboardEdge.frame = frame }
    }

    deinit {
        for o in observers { NotificationCenter.default.removeObserver(o) }
    }

    /// The height of the message box over the chat's bottom edge, above the keyboard.
    var bottomOverlay: CGFloat = 0 {
        didSet { if bottomOverlay != oldValue { adapter.chat?.requestRender(immediateWake: true) } }
    }

    /// The keyboard's top edge in this view's points: while the keyboard's animation moves it, where it is drawn now;
    /// otherwise where it was placed. A frame built in the update that gave this view a new size (`followSize`) needs
    /// the edge placed for that size: the layer's presentation keeps the old place until the update is committed.
    private var keyboardTop: CGFloat {
        let layer = keyboardEdge.layer
        return (keyboardMoving ? layer.presentation() ?? layer : layer).frame.maxY
    }

    /// What lies over the canvas's bottom as drawn now: the keyboard (or the safe area's bottom) and the message box.
    private var bottomInset: CGFloat { max(0, bounds.height - keyboardTop) + bottomOverlay }

    /// The message box and the keyboard lie over the bottom: touches there are theirs, not the conversation's.
    public override func point(inside point: CGPoint, with event: UIEvent?) -> Bool {
        point.y < bounds.height - bottomInset && super.point(inside: point, with: event)
    }

    /// A finger that comes down on a control that stays over the moving conversation (the Latest pill) is this view's,
    /// not the scroll view's: the scroll view does not see it, so its motion runs on under the finger, and the tap
    /// starts the control's motion from there (`ZeroKitTouchChatAdapter.holdsTouch`).
    public override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        guard hit != nil, let canvas, adapter.holdsTouch(at: convert(point, to: canvas)) else { return hit }
        return self
    }

    public override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        let own = touches.filter { $0.view === self }
        if !own.isEmpty { adapter.touchesBegan(own, stopsMotion: false) }
    }

    public override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        adapter.touchesMoved(touches.filter { $0.view === self })
    }

    public override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        adapter.touchesEnded(touches.filter { $0.view === self }, cancelled: false)
    }

    public override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        adapter.touchesEnded(touches.filter { $0.view === self }, cancelled: true)
    }

    /// The keyboard's edge is being animated.
    private var keyboardMoving: Bool { keyboardEdge.layer.animationKeys()?.isEmpty == false }

    /// Whether a status bar tap scrolls this chat: only the shown pane's (a neighbour in the tab pager does not), and
    /// not while a viewer in a sheet covers it, so one scroll view on screen does.
    var scrollsToTop = true { didSet { applyScrollsToTop() } }

    private func applyScrollsToTop() {
        let on = scrollsToTop && ZeroKitTouchViewerHostView.sheetViewersShown == 0
        if scrollView.scrollsToTop != on { scrollView.scrollsToTop = on }
    }

    func setIdentifier(_ id: String) {
        accessibilityIdentifier = id
        #if DEBUG
        probe.accessibilityIdentifier = id + ".state"
        #endif
    }

    /// The chat this view would draw: it claims the chat's canvas (`ZeroKitCanvasClaims`) and draws the chat while it
    /// holds it. Of the views of one chat (the iPhone's and the iPad's layout for a moment) the newest holds it; an
    /// update of an older one takes nothing back.
    private weak var claimed: ZeroKitChatController?
    /// This view holds `claimed`: its scroll view, its text and the media viewer are the chat's.
    private var holds = false

    func host(_ controller: ZeroKitChatController?, isLight: Bool) {
        guard let canvas else { return }
        if canvas.isLightMode != isLight { canvas.isLightMode = isLight }
        guard claimed !== controller else { return }
        claimed?.canvasClaims.release(self)
        claimed = controller
        controller?.canvasClaims.claim(self)
    }

    /// Whether the chat is drawn on screen (`canvasDrawn`).
    var drawn = true {
        didSet { if drawn != oldValue { updateSuspended() } }
    }

    /// The view was taken down (`TouchCanvasLife`).
    private var takenDown = false

    /// SwiftUI takes the view down (its plate or page goes): the canvas stops drawing first, so what stays on screen
    /// until the view leaves the window is its last picture of the conversation; then the view lets go of the chat,
    /// and the chat's newest remaining view, if any, holds it and draws it at once.
    func takeDown() {
        takenDown = true
        updateSuspended()
        host(nil, isLight: canvas?.isLightMode ?? true)
    }

    /// Suspends the canvas (no frame, no GPU work; requests are dropped) by `TouchCanvasLife`, or resumes it (one frame
    /// of the content now). A motion of the scroll view ends where it is on suspend (within the ends), so it does not
    /// run on unseen and jump on return.
    private func updateSuspended() {
        let suspended = TouchCanvasLife.suspended(inBackground: inBackground, drawn: drawn, takenDown: takenDown,
                                                  superseded: claimed != nil && !holds)
        guard let canvas, canvas.isSuspended != suspended else { return }
        if suspended { adapter.stopMotion() }
        #if DEBUG
        adapter.noteSuspended(suspended)
        #endif
        canvas.isSuspended = suspended
    }

    #if DEBUG
    private var laidOutSize: CGSize = .zero
    #endif

    public override func layoutSubviews() {
        super.layoutSubviews()
        #if DEBUG
        if bounds.size != laidOutSize {
            laidOutSize = bounds.size
            adapter.noteResized()
        }
        #endif
        placeKeyboardEdge()
        if scrollView.frame != bounds { scrollView.frame = bounds }
        adapter.fitTextView()
        guard let canvas else { return }
        followSize(canvas)
        makeTransparent(canvas)
        adapter.apply()
    }

    /// Sets the canvas to this view's bounds (its frame is never animated) and, when its size changed, draws the content
    /// laid out for the new size now, in the update that gave this view its size. At rest the canvas's own layout draws
    /// it (an idle canvas wakes with a frame); while it draws frame after frame it would wait for its next display frame,
    /// so it is drawn here: the end of a suspension draws the current content at the current size at once.
    private func followSize(_ canvas: ZeroKitIOSCanvasView) {
        guard canvas.frame != bounds else { return }
        let resized = canvas.bounds.size != bounds.size
        UIView.performWithoutAnimation { canvas.frame = bounds }
        canvas.layer.removeAllAnimations()
        guard resized, !canvas.isSuspended else { return }
        let drawing = !canvas.isIdleSuspended
        canvas.layoutIfNeeded()
        if drawing {
            canvas.isSuspended = true
            canvas.isSuspended = false
        }
    }

    /// The chat draws no background of its own (as on the Mac's glass plate): the pane's background shows through.
    private func makeTransparent(_ canvas: ZeroKitIOSCanvasView) {
        if canvas.isOpaque { canvas.isOpaque = false }
        if canvas.metalLayer.isOpaque { canvas.metalLayer.isOpaque = false }
        if canvas.metalLayer.backgroundColor != nil { canvas.metalLayer.backgroundColor = nil }
    }
}

/// The view holds its chat, or a newer view of it does: only the holder's parts are the chat's, and a view that does
/// not hold it keeps its last picture (its canvas is suspended) until it holds it again or is taken down.
extension ZeroKitTouchChatHostView: ZeroKitCanvasClaimant {
    public var claimedCanvas: (any ZeroKitCanvasHost)? { canvas }

    public func holdChanged(_ on: Bool) {
        holds = on
        let controller = on ? claimed : nil
        if let controller, controller.inputIdiom != .touch { controller.inputIdiom = .touch }
        adapter.chat = controller
        textView.chat = controller
        controller?.resetExternalScroll(to: Float(scrollView.contentOffset.y))
        // A picture tapped opens the viewer over this chat.
        controller?.onPresentMedia = { [weak self, weak controller] entries, index in
            guard let self, let controller else { return }
            ZeroKitTouchMediaViewer.present(entries, at: index, chat: controller, from: self)
        }
        updateSuspended()
    }
}

/// The conversation's scroll view, and those over a wide block (sideways) or a box that scrolls inside the
/// conversation (`zone`): transparent, set up as the system's own scroll views with nothing added, except that
/// touches reach the conversation's content at once (the pressed look has its own delay) and are also given to its
/// `touchTarget`, which taps with them. The system cancels a touch when a scroll view's pan begins.
///
/// A zone's scroll view lies in the conversation's text (`ZeroKitTouchTextView`) and is never the view a touch hits:
/// its touches are the text's, so the text's own gestures (the long press, the double tap, a handle's drag) begin over
/// it as anywhere else, and the conversation's scroll view taps with them. Its pan is the text's
/// (`ZeroKitTouchChatAdapter.placeZones` adds it there) and begins only for a finger that came down inside it.
final class ZeroKitChatScrollView: UIScrollView {
    weak var touchTarget: ZeroKitTouchChatAdapter?
    /// For a scroll view over a wide block or a box: the zone's id, and whether it scrolls sideways.
    var zone: (id: String, sideways: Bool)?

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        let hit = super.hitTest(point, with: event)
        return zone != nil && hit === self ? superview : hit
    }

    override func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        if zone != nil, gestureRecognizer === panGestureRecognizer, let text = gestureRecognizer.view as? ZeroKitTouchTextView {
            let down = text.touchDown ?? gestureRecognizer.location(in: text)
            guard frame.contains(down) else { return false }
        }
        return super.gestureRecognizerShouldBegin(gestureRecognizer)
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        contentInsetAdjustmentBehavior = .never
        delaysContentTouches = false
        isAccessibilityElement = false
        // As the web chat on the phone: a drag leaves the keyboard; a tap on the conversation puts it away.
        keyboardDismissMode = .none
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { fatalError("init(coder:) is not supported") }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent?) {
        touchTarget?.touchesBegan(touches, stopsMotion: true)
        super.touchesBegan(touches, with: event)
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent?) {
        touchTarget?.touchesMoved(touches)
        super.touchesMoved(touches, with: event)
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesEnded(touches, with: event)
        touchTarget?.touchesEnded(touches, cancelled: false)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent?) {
        super.touchesCancelled(touches, with: event)
        touchTarget?.touchesEnded(touches, cancelled: true)
    }
}

/// The library's touch page controller over the chat controller: steps and draws it with the safe area as content
/// insets, keeps the scroll views and the controller in step, and taps with the first finger: the region under it
/// pressed (`ZeroKitTouchPress`) and, lifted over it, acted on; a tap on nothing that acts on it puts the keyboard
/// away. A touch that stops a moving scroll presses and taps nothing. The canvas calls none of it while suspended.
@MainActor final class ZeroKitTouchChatAdapter: NSObject, ZeroKitIOSPageController, UIScrollViewDelegate {
    weak var chat: ZeroKitChatController?
    weak var canvas: ZeroKitIOSCanvasView?
    weak var scrollView: ZeroKitChatScrollView?
    /// The conversation's text for the system's selection, as large as the content; the zones' scroll views are in it.
    weak var textView: ZeroKitTouchTextView?
    /// The touch selection's change count when the first finger came down: a touch that made a selection taps
    /// nothing and leaves the keyboard alone.
    private var selectionAtDown = 0
    /// The scroll views are being set from the controller: their offsets are not the user's.
    private var applying = false
    /// The conversation's scroll view runs an animation of its own (the Latest pill, a status bar tap).
    private var animating = false
    /// The scroll views over the sideways zones and boxes drawn, by zone id.
    private var zones: [String: ZeroKitChatScrollView] = [:]
    /// The pressed look of the control under the first finger, that finger, and whether its lift as a tap puts the
    /// keyboard away.
    private var press = ZeroKitTouchPress()
    /// The pointer's region drawn hovered.
    private var hover = ZeroKitPointerHover()
    private var pressTouch: ObjectIdentifier?
    /// The first finger, while the chat has it.
    private weak var pressing: UITouch?
    /// Whether that finger has lifted: its lift is being recognised (a tap), not a held press.
    var fingerLifted: Bool {
        guard let t = pressing else { return false }
        return t.phase == .ended || t.phase == .cancelled
    }
    private var putsKeyboardAway = false
    /// The finger watch saw the first finger lift (`liftSeen`).
    private var lifted = false
    #if DEBUG
    /// The UI tests' reading (`ZeroKitTouchStateProbe`): touches down, taps acted on and
    /// the last one's region, frames built and the canvas's suspension, the largest jump of the content on screen
    /// a shift made, and the scroll view's speed (pt/s) just before and after the last shift it took while decelerating.
    var downs = 0
    var taps = 0
    var lastTap = ""
    var lastSafeTop: CGFloat = 0
    var frames = 0
    var suspends = 0
    var framesAtSuspend = -1
    var framesAtResume = -1
    var offsetAtSuspend: CGFloat = -1
    var shiftsWhileDecelerating = 0
    var keptDecelerating = 0
    var speedBeforeShift: CGFloat = 0
    var speedAfterShift: CGFloat = 0
    var maxJump: Float = 0
    /// The furthest the conversation's scroll view went past its start and past its end.
    var pastStart: CGFloat = 0
    var pastEnd: CGFloat = 0
    private var sample: (y: CGFloat, t: CFTimeInterval, speed: CGFloat)?
    private var awaitingSpeedAfterShift = false
    /// Where a shift taken while decelerating put the offset, until the scroll view's next step from it.
    private var shiftedTo: CGFloat?
    /// The largest such next step: a speed's worth when the deceleration went on from the shifted offset.
    var stepAfterShift: CGFloat = 0
    private var lastTopRow: (id: String, top: Float, y: CGFloat)?
    private var appliedSinceFrame: CGFloat = 0

    /// A finger is down (`ZeroKitTouchFingerWatch`): when it came down (its timestamp). While it is down, each move
    /// and each frame built is noted: the frames built, the selection's end, the end of the highlight drawn and the
    /// system's handles (`drag=`), the frames built and the highlight ends drawn that differ from the frame before.
    private(set) var fingerDownAt: CFTimeInterval?
    var dragFrames = 0
    var dragHighlights = 0
    var dragMoves = 0
    private var dragLog: [String] = []
    private var lastDrawnEnd: CGPoint?

    func noteFingerDown(at t: CFTimeInterval) {
        fingerDownAt = t
        dragFrames = 0
        dragHighlights = 0
        dragMoves = 0
        dragLog = []
        lastDrawnEnd = nil
    }

    func noteFingerMoved(to p: CGPoint) {
        guard fingerDownAt != nil else { return }
        dragMoves += 1
        noteDrag("m", finger: p)
    }

    func noteFingerUp() {
        noteDrag("u", finger: nil)
        fingerDownAt = nil
    }

    private func noteDrag(_ kind: String, finger: CGPoint?) {
        // Room for a slow drag of a few seconds whole (a move about every 16 ms, and the frames), so its last frame is noted.
        guard let t0 = fingerDownAt, let tv = textView, dragLog.count < 480 else { return }
        let ms = Int((CACurrentMediaTime() - t0) * 1000)
        let hl = tv.highlightEnd.map { String(format: "%.0f,%.0f", $0.x, $0.y) } ?? "-"
        let hs = tv.handleFrames.map { String(format: "%u/%.0f,%.0f,%.0f,%.0f", $0.dir, $0.frame.minX, $0.frame.minY, $0.frame.width, $0.frame.height) }.joined(separator: "/")
        let f = finger.map { String(format: "%.0f,%.0f", $0.x, $0.y) } ?? "-"
        let end = chat?.touchSelection.map { "\($0.end)" } ?? "-"
        dragLog.append("\(kind)\(ms):\(frames):\(f):\(end):\(hl):\(hs.isEmpty ? "-" : hs)")
    }

    private func noteDragFrame() {
        guard fingerDownAt != nil else { return }
        dragFrames += 1
        let end = textView?.highlightEnd
        if end != lastDrawnEnd {
            dragHighlights += 1
            lastDrawnEnd = end
        }
        noteDrag("f", finger: nil)
    }

    /// Over the frames built: how often the bottom inset changed and in how many frames the keyboard moved, the
    /// furthest the offset was from the end, following, as the inset changed, and the bottom inset the last frame was
    /// built with (`drawnBottom`); from the keyboard's first move on (`noteKeyboardWillMove`), the canvas's least and
    /// greatest height; before it, the largest bottom inset (`insetBeforeKeyboard`).
    var canvasMinHeight: CGFloat = .infinity
    var canvasMaxHeight: CGFloat = 0
    var insetBeforeKeyboard: Float = 0
    private var keyboardMoved = false
    var insetChanges = 0
    var keyboardFrames = 0
    var endGap: Float = 0
    private var lastInsetBottom: Float = -1

    private func noteBottom(_ chat: ZeroKitChatController) {
        let h = canvas?.bounds.height ?? 0
        if keyboardMoved {
            canvasMinHeight = min(canvasMinHeight, h)
            canvasMaxHeight = max(canvasMaxHeight, h)
        } else {
            insetBeforeKeyboard = max(insetBeforeKeyboard, chat.contentInsetBottom)
        }
        if bottomMoving?() == true { keyboardFrames += 1 }
        guard chat.contentInsetBottom != lastInsetBottom else { return }
        if lastInsetBottom >= 0 {
            insetChanges += 1
            if chat.isAutoFollow { endGap = max(endGap, abs(chat.scroll.maxOffset - chat.scroll.offset)) }
        }
        lastInsetBottom = chat.contentInsetBottom
    }

    /// The keyboard is about to move.
    func noteKeyboardWillMove() { keyboardMoved = true }

    /// From a message box's send on (`ZeroKitChatController.sendBegunAt`), each frame built that differs from the one
    /// before: ms since the send, then how far the scroll view's offset is from its end, the Latest pill, an animation
    /// of the scroll view's own, following, the send's row (`b` its bubble or `m` the record's message, its bottom
    /// against the top of what lies over the chat's bottom, its opacity in percent), the content's height, the line
    /// (`w` waiting, no timer; `W` working, timed; `l` leaving with the turn's end; `-` none), the message box's field (`e` empty, `t` text, `-` not
    /// known) and the line's bottom against the same top (`-`: none), as the frame draws them.
    private var sendLog: [String] = []
    private var sendLogSince: CFTimeInterval?
    private var lastSendEntry = ""

    private func noteSendFrame(_ chat: ZeroKitChatController) {
        guard let since = chat.sendBegunAt, let sv = scrollView else { return }
        if sendLogSince != since {
            sendLogSince = since
            sendLog = []
            lastSendEntry = ""
        }
        let gap = sv.contentSize.height - sv.bounds.height - sv.contentOffset.y
        let band = Float(sv.bounds.height) - chat.contentInsetBottom
        let row = chat.sendRow.flatMap { id in chat.rowDrawnForTesting(id).map { (id.hasPrefix("sent:") ? "b" : "m", $0) } }
        let rowPart = row.map { String(format: "%@/%.0f/%.0f", $0.0, $0.1.bottom - band, $0.1.alpha * 100) } ?? "-"
        var line = "-"
        var lineBottom = chat.rowDrawnForTesting("working").map { String(format: "%.0f", $0.bottom - band) } ?? "-"
        if case .workingStatus(_, _, let since)? = chat.cachedRows.last(where: { $0.entry.id == "working" })?.entry.kind {
            line = since == nil ? "w" : "W"
        } else if let leaving = chat.leavingLineForTesting() {
            line = "l"
            lineBottom = String(format: "%.0f", leaving.bottom - band)
        }
        let field = ComposerGeometry.fields["\(chat.machineId)/\(chat.paneId)"].map { $0.isEmpty ? "e" : "t" } ?? "-"
        let entry = String(format: "%.0f,%d,%d,%d,%@,%.0f,%@,%@,%@", gap, chat.showsLatestPill ? 1 : 0, animating ? 1 : 0,
                           chat.isAutoFollow ? 1 : 0, rowPart, sv.contentSize.height, line, field, lineBottom)
        guard entry != lastSendEntry, sendLog.count < 240 else { return }
        lastSendEntry = entry
        sendLog.append("\(Int((CACurrentMediaTime() - since) * 1000)):" + entry)
    }

    /// From a lift that leaves the conversation's scroll view decelerating, for three seconds: each offset it takes (ms
    /// since the lift, the offset, how far it is from its end, `d` decelerating, `a` an animation of its own, `t` a
    /// finger on it, `r` at rest, and the Latest pill), a first finger's down (`D`), its lift that tapped (`T`) or
    /// tapped nothing (`U`), the system taking it (`C`) or a selection made with it (`S`), and a find step applied (`F`).
    private var flickLog: [String] = []
    private var flickSince: CFTimeInterval?

    private func noteFlickStart() {
        flickSince = CACurrentMediaTime()
        flickLog = []
    }

    private func noteFlick(_ mark: String? = nil) {
        guard let since = flickSince, let sv = scrollView, let chat else { return }
        let ms = Int((CACurrentMediaTime() - since) * 1000)
        guard ms < 3000, flickLog.count < 400 else { return }
        if let mark {
            flickLog.append("\(ms):\(mark)")
            return
        }
        let motion = sv.isTracking ? "t" : animating ? "a" : sv.isDecelerating ? "d" : "r"
        let gap = sv.contentSize.height - sv.bounds.height - sv.contentOffset.y
        flickLog.append(String(format: "%d:%.1f,%.0f,%@,%d", ms, sv.contentOffset.y, gap, motion, chat.showsLatestPill ? 1 : 0))
    }

    /// From a change of the chat's size on (a change a second and a half after the last start starts it again), for three
    /// seconds, room for a whole pinch: each display tick (`t`) and each frame built
    /// (`f`): ms since the change, then the chat's width on screen (its layer as presented, in the window, with any
    /// scale it is drawn at), its width as laid out, the canvas's width as laid out and as presented, and the
    /// drawable's width in points (`size=`); a frame built adds how far the view is from the content's end while it
    /// follows the end (-1: it does not) and the row at the top of the readable area. At a tick, a canvas presented at
    /// another width than its drawable shows that drawable stretched or cut.
    private var sizeLog: [String] = []
    private var sizeLogSince: CFTimeInterval?

    func noteResized() {
        let now = CACurrentMediaTime()
        if let since = sizeLogSince, now - since < 1.5 { return }
        sizeLogSince = now
        sizeLog = []
    }

    private func noteSizeFrame(_ kind: String) {
        guard let since = sizeLogSince, let canvas, let host = canvas.superview, let window = host.window else { return }
        let ms = Int((CACurrentMediaTime() - since) * 1000)
        guard ms < 3000, sizeLog.count < 900 else { return }
        let root = window.layer.presentation() ?? window.layer
        func onScreen(_ v: UIView) -> CGFloat {
            guard let p = v.layer.presentation() else { return v.convert(v.bounds, to: nil).width }
            return p.convert(p.bounds, to: root).width
        }
        func presented(_ v: UIView) -> CGFloat { (v.layer.presentation() ?? v.layer).bounds.width }
        let d = canvas.metalLayer.drawableSize.width / max(1, canvas.metalLayer.contentsScale)
        var entry = String(format: "%@%d:%.0f/%.0f/%.0f/%.0f/%.0f", kind, ms, onScreen(host), host.bounds.width,
                           canvas.bounds.width, presented(canvas), d)
        if kind == "f", let chat {
            let end = chat.isAutoFollow ? chat.scroll.maxOffset - chat.scroll.offset : -1
            let top = chat.rowOnScreen(atY: chat.contentInsetTop + 1).map { Self.oneWord($0.id) } ?? "-"
            entry += String(format: "/%.0f/", end) + top
        }
        sizeLog.append(entry)
    }

    func noteSuspended(_ on: Bool) {
        if on {
            suspends += 1
            framesAtSuspend = frames
            offsetAtSuspend = scrollView?.contentOffset.y ?? -1
        } else {
            framesAtResume = frames
        }
    }
    #endif

    /// What lies over the canvas's bottom as drawn now (nil: the safe area's bottom), and whether it is moving.
    var bottomInset: (() -> CGFloat)?
    var bottomMoving: (() -> Bool)?

    /// Sets the chat's insets; true if they changed.
    @discardableResult
    private func setInsets(_ chat: ZeroKitChatController, _ safeArea: UIEdgeInsets) -> Bool {
        #if DEBUG
        lastSafeTop = safeArea.top
        #endif
        let bottom = bottomInset?() ?? safeArea.bottom
        let changed = chat.contentInsetTop != Float(safeArea.top) || chat.contentInsetBottom != Float(bottom)
        chat.contentInsetTop = Float(safeArea.top)
        chat.contentInsetBottom = Float(bottom)
        if let sv = scrollView, sv.verticalScrollIndicatorInsets.bottom != bottom { sv.verticalScrollIndicatorInsets.bottom = bottom }
        return changed
    }

    func step(dt: Float, viewportPt: CGSize, safeArea: UIEdgeInsets, now: CFTimeInterval) -> Bool {
        guard let chat else { return false }
        // The content's layout holds the insets, and they change without a frame of their own (the safe area's
        // bottom shrinking as a tab bar goes): a frame lays the content out with the new ones, or it stays drawn
        // with the old ones until something else draws.
        let insetsChanged = setInsets(chat, safeArea)
        #if DEBUG
        noteSizeFrame("t")
        #endif
        let moving = chat.step(dt: dt, viewportPt: canvas?.bounds.size ?? viewportPt, now: now)
        apply()
        // The content moved under a pointer at rest: the region it is over now is drawn hovered.
        var hoverMoved = false
        if let p = hover.point { hoverMoved = hover.move(to: p, over: canvas?.lastScene?.hitTest(pointPt: p)?.id) }
        // The pressed look appearing or a tap's flash ending need frames of their own, and so does each step of the
        // keyboard's motion.
        return moving || insetsChanged || hoverMoved || press.changes(after: now) || (bottomMoving?() ?? false)
    }

    /// The pointer is over the chat at `point` (the canvas's points; nil: it left): a frame when the region under it
    /// changed.
    func pointerMoved(to point: CGPoint?) {
        let hit = point.flatMap { canvas?.lastScene?.hitTest(pointPt: $0)?.id }
        if hover.move(to: point, over: hit) { chat?.requestRender(immediateWake: true) }
    }

    func buildScene(ctx: RenderContext, viewportPt: CGSize, safeArea: UIEdgeInsets, scale: Float, isLightMode: Bool,
                    activeTouchPt: CGPoint?, pressedID: String?) {
        guard let chat else { return }
        setInsets(chat, safeArea)
        ctx.pressedElementID = press.pressed(at: CACurrentMediaTime())
        chat.buildScene(ctx: ctx, viewportPt: viewportPt, scale: scale, isLightMode: isLightMode,
                        hoveredID: hover.hovered, focusedID: nil, pointerPt: nil)
        apply()
        fitTextView()
        placeZones(chat)
        textView?.controllerDidDraw()
        #if DEBUG
        frames += 1
        noteContentPosition(chat)
        noteDragFrame()
        noteBottom(chat)
        noteSendFrame(chat)
        noteSizeFrame("f")
        #endif
    }

    /// Taps come from the scroll views' touches (`touchesEnded`), not the canvas.
    func handleTap(id: String, pointPt: CGPoint) {}

    // MARK: Scroll views

    /// Applies what the controller changed to the conversation's scroll view, in the turn of the frame that drew it:
    /// the content's height and the offset the content moved it to, set as the bounds' origin, which leaves a
    /// running deceleration running; then an animation it asks for (the Latest pill, the end while following).
    func apply() {
        guard let chat, let sv = scrollView, sv.bounds.width > 0, let change = chat.takeExternalScrollChange() else { return }
        applying = true
        let size = CGSize(width: sv.bounds.width, height: CGFloat(change.contentHeight))
        if sv.contentSize != size { sv.contentSize = size }
        let y = CGFloat(change.offset)
        #if DEBUG
        let decelerating = sv.isDecelerating
        appliedSinceFrame += y - sv.bounds.origin.y
        #endif
        if sv.bounds.origin.y != y {
            #if DEBUG
            switch Self.shiftBy {
            case "contentOffset": sv.contentOffset.y = y
            case "setContentOffset": sv.setContentOffset(CGPoint(x: 0, y: y), animated: false)
            default: sv.bounds.origin.y = y
            }
            #else
            sv.bounds.origin.y = y
            #endif
        }
        applying = false
        // A find step: the scroll view's own motion ends where the match is shown (a finger on the conversation keeps
        // it).
        if change.stopsMotion {
            #if DEBUG
            noteFlick("F")
            #endif
            if conversationMoves && !sv.isTracking { stopMotion() }
        }
        #if DEBUG
        if decelerating && change.shift != 0 {
            shiftsWhileDecelerating += 1
            if sv.isDecelerating { keptDecelerating += 1 }
            speedBeforeShift = sample?.speed ?? 0
            sample = nil
            awaitingSpeedAfterShift = true
            shiftedTo = y
        }
        #endif
        if let target = change.animateTo, abs(sv.contentOffset.y - CGFloat(target)) > 0.5, !sv.isTracking {
            animating = true
            sv.setContentOffset(CGPoint(x: 0, y: CGFloat(target)), animated: true)
            noteMotion()
        }
    }

    /// The text view covers the content (at least the view), in the content's coordinates.
    func fitTextView() {
        guard let sv = scrollView, let tv = textView else { return }
        let frame = CGRect(x: 0, y: 0, width: sv.bounds.width, height: max(sv.contentSize.height, sv.bounds.height))
        if tv.frame != frame { tv.frame = frame }
    }

    #if DEBUG
    /// How a shift is applied, for comparing (`YAHUI_UITEST_SHIFT_BY`: `contentOffset`, `setContentOffset`; else the
    /// bounds' origin).
    static let shiftBy = ProcessInfo.processInfo.environment["YAHUI_UITEST_SHIFT_BY"] ?? "bounds"
    #endif

    /// The scroll view's motion ends where it is, within the ends.
    func stopMotion() {
        guard let sv = scrollView else { return }
        let maxY = max(0, sv.contentSize.height - sv.bounds.height)
        animating = false
        sv.setContentOffset(CGPoint(x: 0, y: min(max(sv.contentOffset.y, 0), maxY)), animated: false)
        for z in zones.values { z.setContentOffset(z.contentOffset, animated: false) }
        noteMotion()
    }

    /// Tells the controller whether the conversation's scroll view moves. `fingerUp`: the finger has just lifted.
    private func noteMotion(fingerUp: Bool = false) {
        guard let chat, let sv = scrollView else { return }
        let moving = animating || sv.isDecelerating || (!fingerUp && (sv.isTracking || sv.isDragging))
        guard chat.isExternalScrollMoving != moving else { return }
        chat.isExternalScrollMoving = moving
        apply()
    }

    /// Scroll views over the sideways zones and boxes the frame drew, where they were drawn, in the text view over
    /// the conversation's content (its coordinates are the content's), each with its content's size and the offset the
    /// controller draws: the system scrolls them (axis lock, nesting, rubber band) and their offsets go to the controller.
    /// Their pans are the text view's: touches there are the text's (`ZeroKitChatScrollView`).
    private func placeZones(_ chat: ZeroKitChatController) {
        guard let sv = scrollView, let container = textView else { return }
        let top = sv.bounds.origin.y
        var seen = Set<String>()
        func place(_ id: String, sideways: Bool, _ rect: CGRect, extra: CGFloat, offset: CGFloat) {
            seen.insert(id)
            let child: ZeroKitChatScrollView
            if let z = zones[id] {
                child = z
            } else {
                child = ZeroKitChatScrollView()
                child.zone = (id, sideways)
                child.scrollsToTop = false
                child.delegate = self
                zones[id] = child
                container.addSubview(child)
                container.addGestureRecognizer(child.panGestureRecognizer)
            }
            let moving = child.isTracking || child.isDecelerating
            applying = true
            let frame = rect.offsetBy(dx: 0, dy: top)
            if child.frame != frame { child.frame = frame }
            let size = sideways ? CGSize(width: rect.width + extra, height: rect.height) : CGSize(width: rect.width, height: rect.height + extra)
            if child.contentSize != size { child.contentSize = size }
            if !moving {
                let at = min(max(offset, 0), extra)
                let point = sideways ? CGPoint(x: at, y: 0) : CGPoint(x: 0, y: at)
                if child.contentOffset != point { child.contentOffset = point }
                if at != offset {
                    if sideways { chat.setExternalZoneOffset(id, x: Float(at)) } else { chat.setExternalBoxOffset(id, y: Float(at)) }
                }
            }
            applying = false
        }
        for z in chat.horizontalZones where z.maxOffset > 1 {
            place(z.id, sideways: true, z.rect, extra: CGFloat(z.maxOffset), offset: CGFloat(chat.horizontalScrollOffset(for: z.id)))
        }
        for z in chat.nestedVerticalZones where z.maxOffsetY > 0.5 {
            place(z.id, sideways: false, z.rectPt, extra: CGFloat(z.maxOffsetY), offset: CGFloat(chat.nestedVerticalOffsets[z.id] ?? 0))
        }
        for (id, child) in zones where !seen.contains(id) && !child.isTracking && !child.isDecelerating {
            container.removeGestureRecognizer(child.panGestureRecognizer)
            child.removeFromSuperview()
            zones[id] = nil
        }
    }

    func scrollViewDidScroll(_ scrollView: UIScrollView) {
        guard !applying, let chat, let sv = scrollView as? ZeroKitChatScrollView else { return }
        if let zone = sv.zone {
            if zone.sideways { chat.setExternalZoneOffset(zone.id, x: Float(sv.contentOffset.x)) } else { chat.setExternalBoxOffset(zone.id, y: Float(sv.contentOffset.y)) }
            return
        }
        #if DEBUG
        noteSpeed(sv)
        pastStart = max(pastStart, -sv.contentOffset.y)
        pastEnd = max(pastEnd, sv.contentOffset.y - (sv.contentSize.height - sv.bounds.height))
        #endif
        // The offset first: a change of motion applies the controller's change, which must already hold it. Only the
        // finger, its deceleration and the scroll view's own animations count as the reader's scroll; UIKit keeping
        // the offset in range as the view or the content changes size does not (it leaves following on).
        chat.setExternalOffset(Float(sv.contentOffset.y), byUser: sv.isTracking || sv.isDecelerating || animating)
        noteMotion()
        #if DEBUG
        noteFlick()
        #endif
    }

    func scrollViewWillBeginDragging(_ scrollView: UIScrollView) {
        if scrollView === self.scrollView {
            chat?.searchReaderScrolled()
            animating = false
            noteMotion()
        }
    }

    func scrollViewDidEndDragging(_ scrollView: UIScrollView, willDecelerate decelerate: Bool) {
        guard scrollView === self.scrollView else { return }
        noteMotion(fingerUp: true)
        #if DEBUG
        if decelerate { noteFlickStart() }
        #endif
    }

    func scrollViewDidEndDecelerating(_ scrollView: UIScrollView) {
        if scrollView === self.scrollView { noteMotion(fingerUp: true) }
    }

    func scrollViewDidEndScrollingAnimation(_ scrollView: UIScrollView) {
        guard scrollView === self.scrollView else { return }
        animating = false
        noteMotion(fingerUp: true)
    }

    func scrollViewShouldScrollToTop(_ scrollView: UIScrollView) -> Bool {
        guard scrollView === self.scrollView else { return false }
        animating = true
        noteMotion()
        return true
    }

    func scrollViewDidScrollToTop(_ scrollView: UIScrollView) {
        guard scrollView === self.scrollView else { return }
        animating = false
        noteMotion(fingerUp: true)
    }

    // MARK: Taps

    /// Whether the conversation's scroll view moves: decelerating, bouncing back, or in an animation of its own.
    private var conversationMoves: Bool {
        chat?.isExternalScrollMoving == true || animating || scrollView?.isDecelerating == true
    }

    /// Whether a finger coming down at `point` (the canvas's points) is the host's and not the scroll view's: while the
    /// conversation moves, on a control that stays over it (`staysOverConversation`). A finger anywhere else stops the
    /// motion, as on any scroll view; at rest the scroll view takes them all, so a drag from the control scrolls.
    func holdsTouch(at point: CGPoint) -> Bool {
        guard let chat, conversationMoves, let id = canvas?.lastScene?.hitTest(pointPt: point)?.id else { return false }
        return chat.staysOverConversation(id)
    }

    /// A finger came down (the first finger only): on the conversation's scroll view (`stopsMotion`), where it stopped
    /// a moving scroll when one moved until now (the conversation, or the zone it came down in), and then presses and
    /// taps nothing; or on the host (`holdsTouch`), where the motion runs on and the control under it is pressed.
    func touchesBegan(_ touches: Set<UITouch>, stopsMotion: Bool) {
        guard pressTouch == nil, let touch = touches.first, let canvas, let chat else { return }
        let zoneStopped = zones.values.contains { $0.isDecelerating && $0.bounds.contains(touch.location(in: $0)) }
        let stopped = stopsMotion && (conversationMoves || zoneStopped)
        let p = touch.location(in: canvas)
        let hit = stopped ? nil : canvas.lastScene?.hitTest(pointPt: p)
        pressTouch = ObjectIdentifier(touch)
        pressing = touch
        lifted = false
        // The reader's touch stops a rise to the end where it is.
        chat.stopEndRise()
        selectionAtDown = chat.touchSelectionGeneration
        press.down(hit?.id, at: CACurrentMediaTime())
        putsKeyboardAway = !stopped && !(hit.map { ZeroKitTouchTargets.acts($0.role) } ?? false)
        if stopped {
            animating = false
            noteMotion()
        }
        #if DEBUG
        downs += 1
        noteFlick("D")
        #endif
        chat.requestRender(immediateWake: true)
    }

    /// The pressing finger moved: off its control the press ends.
    func touchesMoved(_ touches: Set<UITouch>) {
        guard let canvas, let touch = touches.first(where: { ObjectIdentifier($0) == pressTouch }), press.held != nil else { return }
        press.over(canvas.lastScene?.hitTest(pointPt: touch.location(in: canvas))?.id)
    }

    /// The finger watch saw these fingers lift: it sees a lift before any view does, also where a gesture recognised
    /// at that lift takes the touch from the view.
    func liftSeen(_ touches: Set<UITouch>) {
        if touches.contains(where: { ObjectIdentifier($0) == pressTouch }) { lifted = true }
    }

    /// Whether the touch the view was given up on was taken at its lift by a tap recognised around the chat (the iPad's
    /// plate takes the taps on its content to focus it) and by none of the chat's own gestures (a scroll, the system's
    /// selection, a zone's scroll): the lift is still the chat's tap. A touch taken before its lift (a scroll, a pinch)
    /// is not.
    private func takenAtLift(_ touch: UITouch) -> Bool {
        guard lifted, let host = canvas?.superview else { return false }
        let ownTook = touch.gestureRecognizers?.contains { g in
            g.view?.isDescendant(of: host) == true && [.began, .changed, .ended].contains(g.state)
        } ?? false
        return !ownTook
    }

    /// The first finger lifted (or the system took it, as when a scroll begins): lifted over the region it pressed,
    /// it taps that; lifted on a region that acts on no tap (or none), the keyboard goes. A touch that selected text
    /// (the system's long press or double tap) does neither. Taken at its lift by a tap around the chat
    /// (`takenAtLift`), it is a lift.
    func touchesEnded(_ touches: Set<UITouch>, cancelled: Bool) {
        guard let touch = touches.first(where: { ObjectIdentifier($0) == pressTouch }), let canvas, let chat else { return }
        let cancelled = cancelled && !takenAtLift(touch)
        pressTouch = nil
        pressing = nil
        let selected = chat.touchSelectionGeneration != selectionAtDown && chat.touchSelection != nil
        let away = putsKeyboardAway && !cancelled && !selected
        putsKeyboardAway = false
        noteMotion(fingerUp: true)
        if cancelled || selected {
            press.cancel()
            #if DEBUG
            noteFlick(cancelled ? "C" : "S")
            #endif
        } else {
            let p = touch.location(in: canvas)
            if let id = press.lift(over: canvas.lastScene?.hitTest(pointPt: p)?.id, at: CACurrentMediaTime()) {
                #if DEBUG
                taps += 1
                lastTap = id
                noteFlick("T")
                #endif
                chat.handleAction(id: id, pointPt: p, modifiers: [], clickCount: 1)
                apply()
                // A control that acted ends the selection, as a tap elsewhere does.
                if chat.touchSelection != nil, textView?.isFirstResponder == true { _ = textView?.resignFirstResponder() }
            } else {
                #if DEBUG
                noteFlick("U")
                #endif
            }
            // A message's body taps too (its region acts on none): the keyboard still goes.
            if away { canvas.window?.endEditing(true) }
        }
        chat.requestRender(immediateWake: true)
    }

    #if DEBUG
    /// The scroll view's speed from one offset to the next; the first speed after a shift taken while decelerating.
    private func noteSpeed(_ sv: UIScrollView) {
        let now = CACurrentMediaTime(), y = sv.contentOffset.y
        if let from = shiftedTo {
            stepAfterShift = max(stepAfterShift, abs(y - from))
            shiftedTo = nil
        }
        if let s = sample, now - s.t > 0.001 {
            let speed = (y - s.y) / CGFloat(now - s.t)
            sample = (y, now, speed)
            if awaitingSpeedAfterShift {
                speedAfterShift = speed
                awaitingSpeedAfterShift = false
            }
        } else if sample == nil {
            sample = (y, now, 0)
        }
    }

    /// How far the row in the middle of the view moved on screen from the frame before other than as the scroll view
    /// moved it (its own motion, less what shifts applied): a shift that kept the content in place adds nothing.
    private func noteContentPosition(_ chat: ZeroKitChatController) {
        guard let sv = scrollView else { return }
        let y = sv.bounds.origin.y
        // Following, the content moves to show the end on purpose: not measured.
        if chat.isAutoFollow {
            lastTopRow = nil
            appliedSinceFrame = 0
            return
        }
        if let last = lastTopRow, let top = chat.screenTop(ofRow: last.id) {
            let moved = Float(y - last.y - appliedSinceFrame)
            maxJump = max(maxJump, abs(top - last.top + moved))
        }
        appliedSinceFrame = 0
        lastTopRow = chat.rowOnScreen(atY: Float(sv.bounds.height / 2)).map { ($0.id, $0.top, y) }
    }

    /// The UI tests' reading (`key=value`, space-separated).
    var debugState: String {
        guard let chat, let sv = scrollView else { return "none" }
        func f(_ v: CGFloat) -> String { String(format: "%.1f", v) }
        func f(_ v: Float) -> String { String(format: "%.1f", v) }
        let zoneOffsets = zones.values.filter { $0.zone?.sideways == true }.map { "\($0.zone!.id)@\(f($0.contentOffset.x))" }.sorted()
        return "y=\(f(sv.contentOffset.y)) cy=\(f(chat.scroll.offset)) max=\(f(chat.scroll.maxOffset)) "
            + "h=\(f(sv.contentSize.height)) vh=\(f(sv.bounds.height)) track=\(sv.isTracking ? 1 : 0) dec=\(sv.isDecelerating ? 1 : 0) "
            + "anim=\(animating ? 1 : 0) moving=\(chat.isExternalScrollMoving ? 1 : 0) follow=\(chat.isAutoFollow ? 1 : 0) "
            + "downs=\(downs) taps=\(taps) lastTap=\(lastTap.isEmpty ? "none" : lastTap) "
            + "insetTop=\(f(chat.contentInsetTop)) safeTop=\(f(lastSafeTop)) insetBottom=\(f(chat.contentInsetBottom)) drawnBottom=\(f(lastInsetBottom)) "
            + "ch=\(f(canvas?.bounds.height ?? 0)) cTop=\(f(canvas?.convert(CGPoint.zero, to: nil).y ?? 0)) indBottom=\(f(sv.verticalScrollIndicatorInsets.bottom)) "
            + "chMin=\(f(canvasMinHeight)) chMax=\(f(canvasMaxHeight)) insetBefore=\(f(insetBeforeKeyboard)) insetChanges=\(insetChanges) kbFrames=\(keyboardFrames) endGap=\(f(endGap)) "
            + "indicator=\(sv.showsVerticalScrollIndicator ? 1 : 0) stt=\(scrollsToTopViews) "
            + "suspended=\(canvas?.isSuspended == true ? 1 : 0) frames=\(frames) suspends=\(suspends) "
            + "framesAtSuspend=\(framesAtSuspend) framesAtResume=\(framesAtResume) offsetAtSuspend=\(f(offsetAtSuspend)) "
            + "shiftsDec=\(shiftsWhileDecelerating) keptDec=\(keptDecelerating) v0=\(f(speedBeforeShift)) v1=\(f(speedAfterShift)) step=\(f(stepAfterShift)) "
            + "drift=\(f(chat.maxAnchorDriftPt)) pastStart=\(f(pastStart)) pastEnd=\(f(pastEnd)) jump=\(f(maxJump)) items=\(chat.timeline.orderedEntries.count) hx=\(zoneOffsets.joined(separator: ",")) "
            + "lastItem=\(Self.oneWord(chat.timeline.orderedEntries.last?.rawMarkdown ?? "")) "
            + "tail=\(chat.cachedRows.suffix(3).map { $0.id.replacingOccurrences(of: " ", with: "_") }.joined(separator: ",")) "
            + "jumped=\(chat.lastLiveJump.map { j in "\(j)@\(chat.screenTop(ofRow: j).map { f($0) } ?? "none")" } ?? "-") "
            + "fdown=\(fingerDownAt == nil ? 0 : 1) dragFrames=\(dragFrames) dragHl=\(dragHighlights) dragMoves=\(dragMoves) "
            + "drag=\(dragLog.isEmpty ? "-" : dragLog.joined(separator: ";")) "
            + "pill=\(chat.showsLatestPill ? 1 : 0) copyPill=\(chat.copyPill.map { $0.text == ZeroKitCopyCycle.text(markdown: true) ? "md" : "plain" } ?? "-") send=\(sendLog.isEmpty ? "-" : sendLog.joined(separator: ";")) "
            + "flick=\(flickLog.isEmpty ? "-" : flickLog.joined(separator: ";")) "
            + "regions=\(menuRegions) zz=\(zoneReading) "
            + "find=\(chat.searchMatches.isEmpty ? 0 : chat.currentSearchMatchIndex + 1)/\(chat.searchMatches.count) findRect=\(findRect) "
            + "top=\(chat.rowOnScreen(atY: chat.contentInsetTop + 1).map { "\(Self.oneWord($0.id))@\(f($0.top))" } ?? "-") "
            + "size=\(sizeLog.isEmpty ? "-" : sizeLog.joined(separator: ";")) "
            + "zoom=\(chat.zoomPercent) mem=\(Self.footprintMB) drawable=\(canvas.map { "\(Int($0.metalLayer.drawableSize.width))x\(Int($0.metalLayer.drawableSize.height))" } ?? "-") "
            + (textView?.debugState ?? "sel=none")
    }

    /// The scroll views over the zones and boxes: `id@x,y,w,h@offset/max` (window points; the offset along the zone's
    /// axis), `;`-separated.
    var zoneReading: String {
        let all = zones.values.compactMap { z -> String? in
            guard let zone = z.zone else { return nil }
            let w = z.convert(z.bounds, to: nil)
            let off = zone.sideways ? z.contentOffset.x : z.contentOffset.y
            let max = zone.sideways ? z.contentSize.width - z.bounds.width : z.contentSize.height - z.bounds.height
            return String(format: "%@@%.0f,%.0f,%.0f,%.0f@%.1f/%.1f", zone.id, w.minX, w.minY, w.width, w.height, off, max)
        }
        return all.isEmpty ? "-" : all.sorted().joined(separator: ";")
    }

    /// The current match's highlight as the last frame drew it, in the window (`none`: not drawn).
    var findRect: String {
        guard let canvas, let r = chat?.drawnSearchMatchRect else { return "none" }
        let w = canvas.convert(r, to: nil)
        return String(format: "%.0f,%.0f,%.0f,%.0f", w.minX, w.minY, w.width, w.height)
    }

    /// The drawn regions the UI tests tap or press: pictures, messages, sub-agents' Open (by id) and links (`link:` and
    /// the link), each `@` its window rect.
    var menuRegions: String {
        guard let canvas, let regions = canvas.lastScene?.hitRegions else { return "-" }
        let found = regions.compactMap { r -> String? in
            let name: String
            if case .link(let raw)? = chat?.touchMenuTarget(hitId: r.id) {
                name = "link:" + raw
            } else if ["img:", "mmd-zoom:", "subagent:", "msg:"].contains(where: { r.id.hasPrefix($0) }) {
                name = r.id
            } else {
                return nil
            }
            let w = canvas.convert(r.rectPt, to: nil)
            return String(format: "%@@%.0f,%.0f,%.0f,%.0f", name.replacingOccurrences(of: " ", with: "_"), w.minX, w.minY, w.width, w.height)
        }
        return found.isEmpty ? "-" : found.joined(separator: ";")
    }

    /// The scroll views in the window a status bar tap may scroll (`scrollsToTop`, shown): type, top and height.
    var scrollsToTopViews: String {
        guard let window = canvas?.window else { return "none" }
        var found: [String] = []
        func walk(_ v: UIView) {
            if let s = v as? UIScrollView, s.scrollsToTop, !s.isHidden, s.alpha > 0 {
                let f = s.convert(s.bounds, to: nil)
                let name = String(describing: type(of: s)).filter { !" ,<>".contains($0) }.prefix(32)
                found.append("\(name)@\(Int(f.minY))+\(Int(f.height))")
            }
            v.subviews.forEach(walk)
        }
        walk(window)
        return found.isEmpty ? "none" : found.joined(separator: ",")
    }

    /// The app's memory footprint in MB, as the system counts it against the app's limit.
    static var footprintMB: String {
        var info = task_vm_info_data_t()
        var count = mach_msg_type_number_t(MemoryLayout<task_vm_info_data_t>.size / MemoryLayout<integer_t>.size)
        let kr = withUnsafeMutablePointer(to: &info) {
            $0.withMemoryRebound(to: integer_t.self, capacity: Int(count)) { task_info(mach_task_self_, task_flavor_t(TASK_VM_INFO), $0, &count) }
        }
        return kr == KERN_SUCCESS ? String(format: "%.0f", Double(info.phys_footprint) / 1_048_576) : "-"
    }

    /// `s` as one word of the reading: whitespace as `_`.
    static func oneWord(_ s: String) -> String {
        s.split(whereSeparator: { $0.isWhitespace }).joined(separator: "_")
    }
    #endif
}

/// Watches the fingers on the chat and takes part in no gesture: it never begins, prevents nothing and is prevented
/// by nothing, and holds back no touch. It tells when the first finger came down (`onDown`), when the last one lifted
/// or was cancelled (`onLift`), each finger's lift (`onEnd`: a recognizer sees a lift even where another recognizer
/// takes the touch from the view at that moment), and in DEBUG
/// notes the fingers for the UI tests' reading (`ZeroKitTouchChatAdapter.noteFingerDown`).
final class ZeroKitTouchFingerWatch: UIGestureRecognizer {
    /// The first finger came down.
    var onDown: (() -> Void)?
    var onLift: (() -> Void)?
    var onEnd: ((Set<UITouch>) -> Void)?
    #if DEBUG
    weak var adapter: ZeroKitTouchChatAdapter?
    #endif
    private var down = 0

    init() {
        super.init(target: nil, action: nil)
        cancelsTouchesInView = false
        delaysTouchesBegan = false
        delaysTouchesEnded = false
    }

    override func canPrevent(_ preventedGestureRecognizer: UIGestureRecognizer) -> Bool { false }
    override func canBePrevented(by preventingGestureRecognizer: UIGestureRecognizer) -> Bool { false }

    override func touchesBegan(_ touches: Set<UITouch>, with event: UIEvent) {
        #if DEBUG
        if down == 0, let t = touches.first { adapter?.noteFingerDown(at: t.timestamp) }
        #endif
        if down == 0 { onDown?() }
        down += touches.count
    }

    override func touchesMoved(_ touches: Set<UITouch>, with event: UIEvent) {
        #if DEBUG
        if let t = touches.first { adapter?.noteFingerMoved(to: t.location(in: nil)) }
        #endif
    }

    override func touchesEnded(_ touches: Set<UITouch>, with event: UIEvent) {
        onEnd?(touches)
        lifted(touches)
    }

    override func touchesCancelled(_ touches: Set<UITouch>, with event: UIEvent) {
        lifted(touches)
    }

    private func lifted(_ touches: Set<UITouch>) {
        down -= touches.count
        guard down <= 0 else { return }
        down = 0
        #if DEBUG
        adapter?.noteFingerUp()
        #endif
        onLift?()
        state = .failed
    }

    override func reset() {
        super.reset()
        down = 0
    }
}

#if DEBUG

/// The chat's scroll state for the UI tests (`ZeroKitTouchChatAdapter.debugState`), read when asked: an
/// accessibility element of two points, not drawn and not touchable.
final class ZeroKitTouchStateProbe: UIView {
    weak var adapter: ZeroKitTouchChatAdapter?

    init() {
        super.init(frame: CGRect(x: 0, y: 0, width: 2, height: 2))
        backgroundColor = .clear
        isUserInteractionEnabled = false
        isAccessibilityElement = true
        accessibilityLabel = "touch state"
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

/// When a chat's canvas on touch draws: not while the app is in the background (no GPU work there), not while its view
/// is not drawn on screen (an iPad plate hidden over the keyboard), and never again once its view was taken down. A view
/// taken down stays on screen until the window's next update removes it; its canvas keeps the last picture it presented,
/// so the conversation shows until the next content is drawn, never an empty canvas in between. Nor while a newer view
/// of the same chat holds it (`superseded`: the other layout's, `ZeroKitCanvasClaims`): the older one keeps its last
/// picture until it holds the chat again or is taken down.
enum TouchCanvasLife {
    static func suspended(inBackground: Bool, drawn: Bool, takenDown: Bool, superseded: Bool = false) -> Bool {
        inBackground || !drawn || takenDown || superseded
    }
}
