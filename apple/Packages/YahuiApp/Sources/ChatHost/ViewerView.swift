#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AVKit
import SwiftUI
import WebKit

/// Where the player goes over the page: the page's media area (`mediaFrame`, in points from the web
/// view's top left) in the host view's coordinates, the web view at `web` in them (`flipped`: the
/// host's origin is its top left, as a UIKit view's always is); nil when none of it would show.
enum MediaOverlayFrame {
    static func rect(_ area: CGRect, web: CGRect, flipped: Bool) -> CGRect? {
        guard area.width > 0, area.height > 0, area.minX.isFinite, area.minY.isFinite, area.width.isFinite, area.height.isFinite
        else { return nil }
        let y = flipped ? web.minY + area.minY : web.maxY - area.maxY
        let r = CGRect(x: web.minX + area.minX, y: y, width: area.width, height: area.height)
        return r.intersection(web).isEmpty ? nil : r
    }
}

extension ViewerController {
    /// The web view left every window (the panel closed, the sheet went): its player ends as leaving
    /// its tab does. The page's next `mediaFrame` (the viewer shown again) makes a new one, paused
    /// where this one got to.
    func endMediaIfGone() {
        Task { @MainActor [weak self] in
            try? await Task.sleep(for: .milliseconds(500))
            guard let self, self.webView.window == nil, self.media.shown != nil else { return }
            #if os(iOS)
            // The system's full-screen player is up: it took the page's place for a while.
            guard !MediaFullScreen.isUp else { return }
            #endif
            self.media.frame([:])
        }
    }
}

/// The viewer's web view in SwiftUI: a container that takes the kept web
/// view in (the panel beside the panes, the maximised overlay, the sheet),
/// with the system player over the page's media area for the tab shown
/// (`ViewerMedia.shown`). Several containers may take the one web view in
/// turn: the player shows in the one that has it.
#if os(macOS)
public struct ViewerView: NSViewRepresentable {
    let controller: ViewerController
    public init(controller: ViewerController) { self.controller = controller }
    public func makeNSView(context: Context) -> ViewerHostView { ViewerHostView() }
    public func updateNSView(_ view: ViewerHostView, context: Context) { view.host(controller) }
    public static func dismantleNSView(_ view: ViewerHostView, coordinator: ()) { view.host(nil) }
}

/// On the Mac the player is AVKit's `AVPlayerView` with its inline controls, its full screen and
/// picture in picture. A click in the player gives it the keyboard, as a click in the page gives the
/// page the keyboard (AVKit's views take the click, not the keyboard). With the keyboard in the
/// player, Space and the arrows are AVKit's; Esc and the viewer's keys (⌘W, ⌃Tab, ⌘F, …) do what
/// they do with the page focused.
public final class ViewerHostView: NSView {
    private weak var controller: ViewerController?
    private(set) var playerView: AVPlayerView?
    private lazy var events = PlayerEvents(self)
    /// Which controller's `shown` is observed (another one taken in: the old observation stops).
    private var generation = 0
    fileprivate var fullScreen = false
    fileprivate var pictureInPicture = false
    /// The clicks and keys while the player shows.
    private var monitor: Any?

    func host(_ c: ViewerController?) {
        if controller === c { show(); return }
        if let old = controller {
            if old.webView.superview === self { old.webView.removeFromSuperview() }
            old.endMediaIfGone()
        }
        controller = c
        generation += 1
        guard let c else { return hide() }
        let v = c.webView
        v.removeFromSuperview()
        v.frame = bounds
        v.autoresizingMask = [.width, .height]
        addSubview(v, positioned: .below, relativeTo: nil)
        observe(c, generation)
        show()
    }

    private func observe(_ c: ViewerController, _ g: Int) {
        withObservationTracking { _ = c.media.shown } onChange: { [weak self, weak c] in
            Task { @MainActor in
                guard let self, let c, self.generation == g else { return }
                self.show()
                self.observe(c, g)
            }
        }
    }

    public override func layout() {
        super.layout()
        if let v = controller?.webView, v.superview === self, v.frame != bounds { v.frame = bounds }
        show()
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        guard window == nil else { return show() }
        hide()
        controller?.endMediaIfGone()
    }

    /// The web view goes to another container (maximise, restore): the player shows there.
    public override func willRemoveSubview(_ subview: NSView) {
        super.willRemoveSubview(subview)
        if subview === controller?.webView { hide() }
    }

    /// Puts the player over the page's media area, or takes it away.
    private func show() {
        guard let c = controller, c.webView.superview === self, window != nil, let s = c.media.shown,
              let r = MediaOverlayFrame.rect(s.frame, web: c.webView.frame, flipped: isFlipped) else { return hide() }
        let p = playerView ?? makePlayer()
        if p.player !== s.player { p.player = s.player }
        // In full screen the player is AVKit's until it comes back (`fullScreenEnded`).
        guard !fullScreen else { return }
        if p.frame != r { p.frame = r }
        p.isHidden = false
        if monitor == nil { listen() }
    }

    private func hide() {
        guard let p = playerView, !fullScreen else { return }
        if let w = window, let r = w.firstResponder as? NSView, r.isDescendant(of: p) {
            if let v = controller?.webView, v.superview === self { w.makeFirstResponder(v) } else { w.makeFirstResponder(nil) }
        }
        if p.player != nil { p.player = nil }
        p.isHidden = true
        if let m = monitor { NSEvent.removeMonitor(m); monitor = nil }
    }

    private func makePlayer() -> AVPlayerView {
        let p = AVPlayerView(frame: .zero)
        p.controlsStyle = .inline
        p.showsFullScreenToggleButton = true
        p.allowsPictureInPicturePlayback = true
        p.delegate = events
        p.pictureInPictureDelegate = events
        p.autoresizingMask = []
        p.isHidden = true
        clipsToBounds = true
        addSubview(p, positioned: .above, relativeTo: nil)
        playerView = p
        return p
    }

    fileprivate func fullScreenEnded() {
        fullScreen = false
        show()
    }

    private func listen() {
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDown, .keyDown]) { [weak self] e in
            let taken = MainActor.assumeIsolated { () -> Bool in
                guard e.type == .keyDown else { self?.click(e); return false }
                return self?.key(e) ?? false
            }
            return taken ? nil : e
        }
    }

    /// A click that lands in the player (no other view of the window over it there) gives it the keyboard; the click
    /// goes on to AVKit.
    private func click(_ e: NSEvent) {
        guard !fullScreen, let p = playerView, !p.isHidden, let w = window, e.window === w, let frame = w.contentView?.superview,
              let hit = frame.hitTest(frame.convert(e.locationInWindow, from: nil)), hit.isDescendant(of: p),
              (w.firstResponder as? NSView)?.isDescendant(of: p) != true else { return }
        w.makeFirstResponder(p)
    }

    /// A key while the player has the keyboard: true when the viewer took it.
    private func key(_ e: NSEvent) -> Bool {
        guard !fullScreen, let p = playerView, !p.isHidden, let w = window, e.window === w, let c = controller,
              let r = w.firstResponder as? NSView, r.isDescendant(of: p) else { return false }
        if e.keyCode == 53, e.modifierFlags.intersection([.command, .option, .control, .shift]).isEmpty {
            c.onCloseRequested?("escape")
            return true
        }
        guard let name = ViewerWKWebView.command(for: e) else { return false }
        c.command(name)
        return true
    }

    #if DEBUG
    var debug: [String: Any] {
        guard let p = playerView else { return ["overlay": [], "hidden": true] }
        let f = p.frame
        return ["overlay": [f.minX, f.minY, f.width, f.height], "hidden": p.isHidden, "full_screen": fullScreen,
                "pip": pictureInPicture, "ready": p.isReadyForDisplay, "has_player": p.player != nil,
                "has_keyboard": (window?.firstResponder as? NSView)?.isDescendant(of: p) ?? false]
    }
    #endif
}

/// AVKit's full screen and picture in picture, for the host. Picture in picture keeps the window
/// where it is (AVKit would miniaturise it).
@MainActor private final class PlayerEvents: NSObject, AVPlayerViewDelegate, AVPlayerViewPictureInPictureDelegate {
    weak var host: ViewerHostView?
    init(_ host: ViewerHostView) { self.host = host }

    nonisolated func playerViewWillEnterFullScreen(_ playerView: AVPlayerView) {
        MainActor.assumeIsolated { host?.fullScreen = true }
    }
    nonisolated func playerViewDidExitFullScreen(_ playerView: AVPlayerView) {
        MainActor.assumeIsolated { host?.fullScreenEnded() }
    }
    nonisolated func playerViewWillStartPicture(inPicture playerView: AVPlayerView) {
        MainActor.assumeIsolated { host?.pictureInPicture = true }
    }
    nonisolated func playerViewDidStopPicture(inPicture playerView: AVPlayerView) {
        MainActor.assumeIsolated { host?.pictureInPicture = false }
    }
    nonisolated func playerViewShouldAutomaticallyDismissAtPicture(inPictureStart playerView: AVPlayerView) -> Bool { false }
    nonisolated func playerView(_ playerView: AVPlayerView,
                                restoreUserInterfaceForPictureInPictureStopWithCompletionHandler completionHandler: @escaping @Sendable (Bool) -> Void) {
        completionHandler(true)
    }
}
#else
public struct ViewerView: UIViewControllerRepresentable {
    let controller: ViewerController
    public init(controller: ViewerController) { self.controller = controller }
    public func makeUIViewController(context: Context) -> ViewerHostController { ViewerHostController() }
    public func updateUIViewController(_ host: ViewerHostController, context: Context) {
        host.host(controller)
        if controller.platform == "phone" { PageZoom.apply(controller.webView) }
    }
    public static func dismantleUIViewController(_ host: ViewerHostController, coordinator: ()) { host.host(nil) }
}

/// The container's view: it tells its controller when the web view leaves it and when it leaves the window.
public final class ViewerHostView: UIView {
    fileprivate weak var owner: ViewerHostController?
    public override func willRemoveSubview(_ subview: UIView) {
        super.willRemoveSubview(subview)
        owner?.removing(subview)
    }
    public override func didMoveToWindow() {
        super.didMoveToWindow()
        owner?.movedToWindow()
    }
}

/// On the iPhone and the iPad the player is AVKit's `AVPlayerViewController`, a child of this
/// container, with its inline controls and the system's full screen; no picture in picture and
/// nothing on the lock screen. The iPhone turns to landscape only while the full-screen player is up
/// (`MediaFullScreen`). On the iPad the plate's pinch comes before the player's own pinches, and rests
/// while the full-screen player is up (no plate shows then).
public final class ViewerHostController: UIViewController {
    private weak var controller: ViewerController?
    private var playerController: AVPlayerViewController?
    private lazy var events = PlayerEvents(self)
    private var generation = 0
    private var fullScreen = false
    /// The player's pinches made to wait for the plate's.
    private let tied = NSHashTable<UIGestureRecognizer>.weakObjects()
    /// The plate's pinches resting while the full-screen player is up.
    private let resting = NSHashTable<UIGestureRecognizer>.weakObjects()

    public override func loadView() {
        let v = ViewerHostView()
        v.owner = self
        v.clipsToBounds = true
        view = v
        #if DEBUG
        Self.all.add(self)
        #endif
    }

    func host(_ c: ViewerController?) {
        loadViewIfNeeded()
        if controller === c { show(); return }
        if let old = controller {
            if old.webView.superview === view { old.webView.removeFromSuperview() }
            old.endMediaIfGone()
        }
        controller = c
        generation += 1
        guard let c else { return hide() }
        let v = c.webView
        v.removeFromSuperview()
        v.frame = view.bounds
        v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        view.insertSubview(v, at: 0)
        observe(c, generation)
        show()
    }

    private func observe(_ c: ViewerController, _ g: Int) {
        withObservationTracking { _ = c.media.shown } onChange: { [weak self, weak c] in
            Task { @MainActor in
                guard let self, let c, self.generation == g else { return }
                self.show()
                self.observe(c, g)
            }
        }
    }

    public override func viewDidLayoutSubviews() {
        super.viewDidLayoutSubviews()
        if let v = controller?.webView, v.superview === view, v.frame != view.bounds { v.frame = view.bounds }
        show()
    }

    fileprivate func removing(_ subview: UIView) {
        if subview === controller?.webView { hide() }
    }

    fileprivate func movedToWindow() {
        guard view.window == nil else { return show() }
        controller?.endMediaIfGone()
    }

    /// Puts the player over the page's media area, or takes it away.
    private func show() {
        guard let c = controller, c.webView.superview === view, let s = c.media.shown,
              let r = MediaOverlayFrame.rect(s.frame, web: c.webView.frame, flipped: true) else { return hide() }
        let p = playerController ?? makePlayer()
        if p.player !== s.player { p.player = s.player }
        // In full screen the player is AVKit's until it comes back (`fullScreenEnds`).
        guard !fullScreen else { return }
        if p.view.frame != r { p.view.frame = r }
        p.view.isHidden = false
        tiePinches()
    }

    private func hide() {
        guard let p = playerController, !fullScreen else { return }
        if p.player != nil { p.player = nil }
        p.view.isHidden = true
    }

    private func makePlayer() -> AVPlayerViewController {
        let p = AVPlayerViewController()
        p.allowsPictureInPicturePlayback = false
        p.canStartPictureInPictureAutomaticallyFromInline = false
        p.updatesNowPlayingInfoCenter = false
        p.delegate = events
        addChild(p)
        // The UI tests find the player by it (a pinch on the picture).
        p.view.accessibilityIdentifier = "viewer.player"
        p.view.autoresizingMask = []
        p.view.isHidden = true
        view.addSubview(p.view)
        p.didMove(toParent: self)
        playerController = p
        return p
    }

    // MARK: Full screen

    fileprivate func fullScreenBegins(_ coordinator: any UIViewControllerTransitionCoordinator) {
        fullScreen = true
        MediaFullScreen.set(self, up: true)
        restPlatePinches(true)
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
        restPlatePinches(false)
        show()
        if view.window == nil { controller?.endMediaIfGone() }
    }

    // MARK: The iPad's plate pinch

    /// The plate's pinch is the window's own pinch recognizer (the iPad's): the player's pinches wait for it to fail.
    private func tiePinches() {
        guard controller?.platform == "pad", let p = playerController, let w = view.window else { return }
        let plate = (w.gestureRecognizers ?? []).filter { $0 is UIPinchGestureRecognizer }
        guard !plate.isEmpty else { return }
        var views: [UIView] = [p.view]
        while let v = views.popLast() {
            for g in v.gestureRecognizers ?? [] where g is UIPinchGestureRecognizer && !tied.contains(g) {
                for q in plate { g.require(toFail: q) }
                tied.add(g)
            }
            views.append(contentsOf: v.subviews)
        }
    }

    private func restPlatePinches(_ rest: Bool) {
        guard controller?.platform == "pad" else { return }
        if rest {
            for g in view.window?.gestureRecognizers ?? [] where g is UIPinchGestureRecognizer && g.isEnabled {
                g.isEnabled = false
                resting.add(g)
            }
        } else {
            for g in resting.allObjects { g.isEnabled = true }
            resting.removeAllObjects()
        }
    }

    #if DEBUG
    static let all = NSHashTable<ViewerHostController>.weakObjects()
    var hosted: ViewerController? { controller.flatMap { $0.webView.superview === view ? $0 : nil } }

    var debug: [String: Any] {
        guard let p = playerController else { return ["overlay": [], "hidden": true] }
        let f = p.view.convert(p.view.bounds, to: nil)
        return ["overlay": [f.minX, f.minY, f.width, f.height], "hidden": p.view.isHidden, "full_screen": fullScreen,
                "ready": p.isReadyForDisplay, "has_player": p.player != nil, "tied_pinches": tied.count,
                "resting_pinches": resting.count, "full_screen_up": MediaFullScreen.isUp]
    }
    #endif
}

/// AVKit's full-screen presentation, for the container.
@MainActor private final class PlayerEvents: NSObject, AVPlayerViewControllerDelegate {
    weak var host: ViewerHostController?
    init(_ host: ViewerHostController) { self.host = host }

    nonisolated func playerViewController(_ playerViewController: AVPlayerViewController,
                                          willBeginFullScreenPresentationWithAnimationCoordinator coordinator: any UIViewControllerTransitionCoordinator) {
        MainActor.assumeIsolated { host?.fullScreenBegins(coordinator) }
    }
    nonisolated func playerViewController(_ playerViewController: AVPlayerViewController,
                                          willEndFullScreenPresentationWithAnimationCoordinator coordinator: any UIViewControllerTransitionCoordinator) {
        MainActor.assumeIsolated { host?.fullScreenEnds(coordinator) }
    }
}

/// The system's full-screen player (AVKit's, from a viewer's inline player). The iPhone stands upright
/// except while it is up; the iPad turns as it is held.
@MainActor public enum MediaFullScreen {
    private static var up: Set<ObjectIdentifier> = []

    public static var isUp: Bool { !up.isEmpty }

    /// The orientations the app's windows may take now (the app delegate answers with them).
    public static func orientations(for idiom: UIUserInterfaceIdiom) -> UIInterfaceOrientationMask {
        orientations(pad: idiom == .pad, up: isUp)
    }

    static func orientations(pad: Bool, up: Bool) -> UIInterfaceOrientationMask {
        pad ? .all : up ? .allButUpsideDown : .portrait
    }

    static func set(_ host: ViewerHostController, up on: Bool) {
        if on { up.insert(ObjectIdentifier(host)) } else { up.remove(ObjectIdentifier(host)) }
    }

    /// The windows ask again which orientations they may take.
    static func changed() {
        for case let scene as UIWindowScene in UIApplication.shared.connectedScenes {
            for w in scene.windows {
                var vc = w.rootViewController
                while let v = vc {
                    v.setNeedsUpdateOfSupportedInterfaceOrientations()
                    vc = v.presentedViewController
                }
            }
        }
    }
}
#endif

#if DEBUG
extension ViewerController {
    /// The checks: the player over the page, as the container that has the web view shows it.
    public var mediaDebug: [String: Any] {
        var d: [String: Any] = ["shown": media.shown?.tabId ?? NSNull()]
        func n(_ t: CMTime?) -> Double { t.map { $0.seconds }.flatMap { $0.isFinite ? $0 : nil } ?? -1 }
        if let s = media.shown {
            let item = s.player.currentItem
            d["page_frame"] = [s.frame.minX, s.frame.minY, s.frame.width, s.frame.height]
            d["rate"] = s.player.rate
            d["time"] = n(s.player.currentTime())
            d["duration"] = n(item?.duration)
            d["status"] = item.map { ["unknown", "ready", "failed"][min(2, max(0, $0.status.rawValue))] } ?? "none"
            d["buffered"] = n(item?.loadedTimeRanges.last.map { $0.timeRangeValue.end })
        }
        #if os(macOS)
        if let h = webView.superview as? ViewerHostView { d["host"] = h.debug }
        #else
        if let h = (webView.superview as? ViewerHostView)?.owner { d["host"] = h.debug }
        #endif
        return d
    }

    #if os(macOS)
    /// The player's view (the checks find it on the screen).
    public var mediaPlayerView: NSView? { (webView.superview as? ViewerHostView)?.playerView }

    /// The player's controls as accessibility has them: role, label, and the frame in screen points from the top left.
    public var mediaControls: [[String: Any]] {
        guard let p = mediaPlayerView else { return [] }
        let top = NSScreen.screens.first?.frame.maxY ?? 0
        var out: [[String: Any]] = []
        func children(_ e: any NSAccessibilityProtocol) -> [NSObject] {
            (e.accessibilityChildren() ?? []).compactMap { $0 as? NSObject }.reversed()
        }
        var stack: [(NSObject, Int)] = children(p).map { ($0, 0) }
        while let next = stack.popLast(), out.count < 120 {
            let (o, depth) = next
            guard o.responds(to: #selector(NSAccessibilityProtocol.accessibilityRole)), let e = o as? NSAccessibilityProtocol else { continue }
            let role = e.accessibilityRole()?.rawValue ?? ""
            if !role.isEmpty, role != "AXGroup" {
                let f = e.accessibilityFrame()
                out.append(["role": role, "label": e.accessibilityLabel() ?? "", "id": e.accessibilityIdentifier() ?? "",
                            "value": "\(e.accessibilityValue() ?? "")", "frame": [f.minX, top - f.maxY, f.width, f.height]])
            }
            if depth < 14 { stack.append(contentsOf: children(e).map { ($0, depth + 1) }) }
        }
        return out
    }
    #else
    /// Every viewer a container has (the UI tests' bridge), whether the full-screen player is up, and the orientations
    /// the app's windows may take.
    public static var mediaDebugAll: [String: Any] {
        var seen = Set<ObjectIdentifier>()
        let viewers = ViewerHostController.all.allObjects.compactMap { $0.hosted }.filter { seen.insert(ObjectIdentifier($0)).inserted }
        let window = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap { $0.windows }.first { $0.isKeyWindow }
        return ["viewers": viewers.map { $0.mediaDebug }, "full_screen_up": MediaFullScreen.isUp,
                "orientations": MediaFullScreen.orientations(for: UIDevice.current.userInterfaceIdiom).rawValue,
                "window": window.map { [$0.bounds.width, $0.bounds.height] } ?? []]
    }
    #endif
}
#endif
