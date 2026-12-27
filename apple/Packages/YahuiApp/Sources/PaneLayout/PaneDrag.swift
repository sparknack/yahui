#if os(iOS)
import UIKit
#else
import AppKit
#endif
import AppState
import ChatHost
import CoreGraphics
import DesignSystem
import Observation
import SwiftUI
import UniformTypeIdentifiers

/// The header drag of one pane grid (a pointer): what the grid draws while dragging (`dragging`,
/// `preview`), the command on release (no optimistic change: the catalog moves the pane). Where a
/// release puts the pane, the tab a rest opens and the end are `PanePointerDrag`; the header's
/// gesture begins the drag. On the Mac the window tracks it from then on (`PointerTracking`): the
/// pointer, the release, Esc and the window or the app losing the focus come from the application's
/// events, so the drag goes on when a tab opens under it and its header leaves the window with its
/// tab. Only such a drag opens a tab it rests on.
@MainActor final class PaneDragHandler {
    typealias Preview = PanePointerDrag.Preview

    let session = PanePointerDrag()
    /// The pane dragged.
    var dragging: String? { session.paneId }
    /// What a release does there, or why it is refused, in the grid's space.
    var preview: Preview? {
        session.preview.map { p in
            var q = p
            q.rect = p.rect.offsetBy(dx: -gridFrame.minX, dy: -gridFrame.minY)
            return q
        }
    }
    /// The grid in the window (set by the grid).
    var gridFrame: CGRect = .zero {
        didSet { if gridFrame != oldValue { sync() } }
    }
    /// The shown tab's plates in the grid's space, and the tab.
    private var plates: [String: CGRect] = [:]
    private var tabId: String?
    private weak var model: AppModel?
    /// Where the header's gesture of the drag under way started.
    private var start: CGPoint?
    /// The header's gesture of a drag Esc ended, by where it started: the rest of it begins nothing.
    private var spent: CGPoint?
    /// Each header's controls (its buttons) that take clicks now, in the window's space, by pane.
    private var controls: [String: [CGRect]] = [:]

    init() {
        // The tab capsules (`CapsuleTab`) and ＋ (`TabStrip`) record their frames in the window's space.
        session.tabFrames = {
            var out: [String: CGRect] = [:]
            for (key, frame) in DebugFrames.shared.frames where key.hasPrefix("tab:") { out[String(key.dropFirst(4))] = frame }
            return out
        }
        session.newTabFrame = { DebugFrames.shared.frames["new-tab"] }
    }

    /// The grid shows `tab` with `plates` (by pane id, in the grid's space).
    func show(_ tab: TabInfo, plates: [String: CGRect], model: AppModel) {
        self.model = model
        tabId = tab.id
        self.plates = plates
        sync()
    }

    private func sync() {
        session.show(plates.mapValues { $0.offsetBy(dx: gridFrame.minX, dy: gridFrame.minY) }, of: tabId)
    }

    /// The header of `paneId` has controls that take clicks at `frames` (the window's space; empty: none now).
    func controls(_ paneId: String, at frames: [CGRect]) {
        controls[paneId] = frames.isEmpty ? nil : frames
    }

    /// A header's drag that started at `start` moves its pane unless it started on one of the header's
    /// `controls`: a press on a button is that button's, whichever way the pointer goes from there.
    nonisolated static func begins(at start: CGPoint, controls: [CGRect]) -> Bool {
        !controls.contains { $0.contains(start) }
    }

    /// The header's drag of `paneId` moved to `point` (the window's space); it started at `start`. Its
    /// first move begins the drag, unless it started on one of the header's controls.
    func changed(_ paneId: String, _ point: CGPoint, from start: CGPoint) {
        if let dragged = session.paneId {
            // On the Mac the window tracks it.
            if dragged == paneId, !tracked { session.moved(to: point) }
            return
        }
        guard start != spent, Self.begins(at: start, controls: controls[paneId] ?? []), let model else { return }
        spent = nil
        self.start = start
        session.begin(paneId, model: model, at: point, springs: track())
        if session.paneId != nil { DebugFrames.shared.event("pane drag \(paneId)") }
    }

    /// The header's drag of `paneId` was let go at `point`. Where the window tracks the drag, it sees
    /// the release itself: a header gesture ended as its header leaves the window ends nothing.
    func ended(_ paneId: String, _ point: CGPoint, from start: CGPoint) {
        if start == spent { spent = nil }
        guard session.paneId == paneId, !tracked else { return }
        release(at: point)
    }

    /// The grid went away: the drag ends with nothing sent.
    func cancel() {
        spent = nil
        stopTracking(now: true)
        if session.paneId != nil { DebugFrames.shared.event("pane drag cancelled") }
        session.cancel()
    }

    private func release(at point: CGPoint) {
        let sent = session.release(at: point)
        DebugFrames.shared.event(sent ? "pane drag dropped" : "pane drag released")
    }

    #if os(macOS)
    private var tracking: PointerTracking?
    private var tracked: Bool { tracking?.active == true }
    /// The window that tracks a drag beginning now.
    var window: @MainActor () -> NSWindow? = { NSApp?.currentEvent?.window ?? NSApp?.keyWindow }

    /// The window tracks the drag from now on; false without a window to track it in.
    private func track() -> Bool {
        tracking?.stop(now: true)
        tracking = nil
        guard let w = window() else { return false }
        tracking = PointerTracking(window: w) { [weak self] event in self?.handle(event) ?? false }
        return true
    }

    /// What the window's tracking saw; true when the event is taken from the views.
    func handle(_ event: PointerTracking.Event) -> Bool {
        switch event {
        case .moved(let p):
            session.moved(to: p)
            return false
        case .released(let p):
            // The header's gesture, if its header is still there, ends next and finds nothing to end.
            spent = nil
            stopTracking()
            if session.paneId != nil { release(at: p) }
            return false
        case .escape:
            guard session.paneId != nil else { return false }
            spent = start
            DebugFrames.shared.event("pane drag escape")
            session.cancel()
            return true
        case .lost:
            spent = nil
            stopTracking(now: true)
            if session.paneId != nil { DebugFrames.shared.event("pane drag lost") }
            session.cancel()
            return false
        }
    }

    private func stopTracking(now: Bool = false) { tracking?.stop(now: now) }
    #else
    private var tracked: Bool { false }
    private func track() -> Bool { false }
    private func stopTracking(now: Bool = false) {}
    #endif
}

#if os(macOS)
/// A pointer drag under way (a plate header's, a sidebar row's), as the application's events show it,
/// in the window's space: the pointer's moves and its release in `window`, Esc, and the window or the
/// app losing the focus. They reach the drag whatever view is under the pointer, also after the view it
/// began on left the window (a tab opened under a header's drag). An Esc taken is taken with its key-up;
/// the tracking lasts until the button is let go (`stop`).
@MainActor public final class PointerTracking {
    public enum Event: Equatable, Sendable {
        case moved(CGPoint)
        case released(CGPoint)
        case escape
        case lost
    }

    static let escapeKey: UInt16 = 53

    private weak var window: NSWindow?
    private var monitor: Any?
    private var observers: [NSObjectProtocol] = []
    /// An Esc key-down was taken: its key-up is too.
    private var escapeHeld = false
    /// Stopped while Esc is held: the monitor goes at its key-up.
    private var stopping = false

    /// Tracking: not stopped.
    public var active: Bool { monitor != nil && !stopping }

    /// `handle` says whether it took the event (no view sees it then).
    public init(window: NSWindow, handle: @escaping @MainActor @Sendable (Event) -> Bool) {
        self.window = window
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.leftMouseDragged, .leftMouseUp, .keyDown, .keyUp]) { [weak self] event in
            let taken = MainActor.assumeIsolated { self?.take(event, handle) ?? false }
            return taken ? nil : event
        }
        let center = NotificationCenter.default
        let lost: @Sendable (Notification) -> Void = { _ in MainActor.assumeIsolated { _ = handle(.lost) } }
        observers = [
            center.addObserver(forName: NSWindow.didResignKeyNotification, object: window, queue: .main, using: lost),
            center.addObserver(forName: NSWindow.willCloseNotification, object: window, queue: .main, using: lost),
            center.addObserver(forName: NSApplication.didResignActiveNotification, object: nil, queue: .main, using: lost)
        ]
    }

    private func take(_ event: NSEvent, _ handle: @MainActor (Event) -> Bool) -> Bool {
        switch event.type {
        case .keyDown where event.keyCode == Self.escapeKey:
            // Its repeats while held go with it.
            if escapeHeld { return true }
            guard active, handle(.escape) else { return false }
            escapeHeld = true
            return true
        case .keyUp where event.keyCode == Self.escapeKey:
            guard escapeHeld else { return false }
            escapeHeld = false
            if stopping { remove() }
            return true
        case .leftMouseDragged, .leftMouseUp:
            guard active, let window, event.window === window, let p = Self.point(event, in: window) else { return false }
            return handle(event.type == .leftMouseUp ? .released(p) : .moved(p))
        default:
            return false
        }
    }

    /// The tracking ends. An Esc held is still taken at its key-up, unless `now`.
    public func stop(now: Bool = false) {
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        if escapeHeld, !now { stopping = true } else { remove() }
    }

    private func remove() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
        stopping = false
        escapeHeld = false
    }

    /// The event's location in the window's space: SwiftUI's frames are top-left in the content view.
    static func point(_ event: NSEvent, in window: NSWindow) -> CGPoint? {
        guard let cv = window.contentView else { return nil }
        return windowSpace(cv.convert(event.locationInWindow, from: nil), height: cv.bounds.height, flipped: cv.isFlipped)
    }

    /// A point in the content view's own coordinates, in the window's space (top-left origin).
    nonisolated static func windowSpace(_ p: CGPoint, height: CGFloat, flipped: Bool) -> CGPoint {
        flipped ? p : CGPoint(x: p.x, y: height - p.y)
    }
}
#endif

// MARK: - Touch: carrying panes and tabs

#if os(iOS)
extension UTType {
    /// A plate or tile carried by touch (this app only): "machine\npane".
    public static let yahuiPane = UTType(exportedAs: "dev.yahui.pane", conformingTo: .item)
    /// A tab carried by touch through SwiftUI's `onDrag` (this app only): "machine\ntab".
    public static let yahuiTab = UTType(exportedAs: "dev.yahui.tab", conformingTo: .item)
}

/// A pane or tab carried by touch: a system drag that never leaves the app,
/// lifted by a long press on the view it comes from: a plate header
/// (`PlateHandle`, a UIKit drag through `PlateLift`), a capsule tab, an
/// overview card or tile (SwiftUI's `onDrag`). The item only marks the drag
/// as Yahui's own; what it carries is recorded with the item, and lifted as
/// the item is made (`onDrag`) or as the session begins (a plate), with
/// snapshots of a lifted plate (the smaller one follows the finger, another
/// lands where the drop puts it). Targets (`liftDrop`) are UIKit drop targets over the views that take
/// them, which the system's drop hit-testing finds only while something is
/// carried: a carried pane never reaches the chat page or a terminal under
/// the grid, and drags from other apps never see the targets. The drag
/// starts over one of them, so a target sees every session from its start to
/// its end; what is carried, the target under the finger and the haptics are
/// `TouchCarry`, driven by those callbacks. Herdr is written once, on release.
@MainActor @Observable public final class TouchLift {
    public static let shared = TouchLift()
    public typealias Carried = TouchDrop.Carried
    public typealias Hover = TouchCarry.Hover

    public private(set) var carry = TouchCarry()
    /// After an accepted drop: the plates of the shown tab on their way to their new places.
    public private(set) var landing: Landing?

    public var carried: Carried? { carry.carried }
    public var hover: Hover? { carry.hover }
    /// The pane carried, when it is one.
    public var pane: TouchDrop.Pane? { carry.carried?.pane }

    @ObservationIgnored weak var model: AppModel?
    /// The grid shown by touch: its plates are lifted from there.
    @ObservationIgnored weak var grid: PlateGridAnchor?
    /// The plate lifted, while it is carried.
    @ObservationIgnored private(set) var lifted: LiftedPlate?
    /// The header whose drag is under way (`PlateHandle`), held until its session ends: the system tells its
    /// drag interaction the end even after SwiftUI took the header away (a tab sprang open), and the
    /// interaction's delegate is the header.
    @ObservationIgnored private var source: UIView?
    /// Where the carried thing lands, in the window, once dropped on a target that takes it; `into`: a tab or New Tab
    /// takes it (the carried picture shrinks into it), not a place among the plates.
    @ObservationIgnored private var landsAt: (rect: CGRect, into: Bool)?
    /// The drop preview that shrinks into a tab or New Tab: it fades out with the system's drop animation (`dropAnimates`).
    @ObservationIgnored private weak var fadesAsItLands: UIView?
    /// The drop preview that grows into the carried plate's place: the landing's own picture of the plate takes over from
    /// it at the arrival (`givesWay`), long before the system's drop animation ends.
    @ObservationIgnored private weak var growsIntoPlace: UIView?
    /// The item of what is carried.
    @ObservationIgnored private weak var liftItem: NSItemProvider?
    /// The lifted plate's preview became its smaller snapshot (once per lift).
    @ObservationIgnored private var shrunk = false
    @ObservationIgnored private var spring: Task<Void, Never>?
    @ObservationIgnored private var expiry: Task<Void, Never>?
    /// Where the finger of the drag under way is, in `fingerWindow`'s space, as the targets under it last saw it: a
    /// list under it scrolls by it near its edges (`CarryEdgeScroll`).
    @ObservationIgnored public private(set) var finger: CGPoint?
    @ObservationIgnored public private(set) weak var fingerWindow: UIWindow?

    private init() {}

    // MARK: Sources

    /// The item a lifted overview tile carries (SwiftUI's `onDrag`).
    public static func paneItem(machineId: String, paneId: String) -> NSItemProvider {
        shared.item(LiftItem(machineId: machineId, id: paneId, kind: .pane))
    }

    /// The item a plate lifted by its header carries (`PlateLift`, asked by the header's drag for each
    /// session): the plate is lifted and snapshotted as the session begins (`began`).
    public static func plateItem(machineId: String, paneId: String) -> NSItemProvider {
        shared.item(LiftItem(machineId: machineId, id: paneId, kind: .plate))
    }

    /// The item a lifted capsule tab or overview card carries (SwiftUI's `onDrag`).
    public static func tabItem(machineId: String, tabId: String) -> NSItemProvider {
        shared.item(LiftItem(machineId: machineId, id: tabId, kind: .tab))
    }

    /// What an item carries. SwiftUI's `onDrag` may hand the item of an
    /// earlier drag to the next one without asking for a new one, so a session
    /// is known by its item, not by the last item made.
    final class LiftItem: NSObject {
        enum Kind { case pane, plate, tab }
        let machineId: String
        let id: String
        let kind: Kind

        init(machineId: String, id: String, kind: Kind) {
            self.machineId = machineId; self.id = id; self.kind = kind
        }
    }

    /// The items made, while they live.
    private let items = NSMapTable<NSItemProvider, LiftItem>(keyOptions: .weakMemory, valueOptions: .strongMemory)

    /// A new item for `what`. Made by `onDrag` it is lifted at once, so the
    /// targets take drags from the moment the session starts; a plate's waits
    /// for its session (`began`): the header's drag asks for it at the long
    /// press, before it knows whether a drag follows. The type marks the drag
    /// as Yahui's own.
    private func item(_ what: LiftItem) -> NSItemProvider {
        let p = NSItemProvider()
        let type: UTType = what.kind == .tab ? .yahuiTab : .yahuiPane
        let data = Data("\(what.machineId)\n\(what.id)".utf8)
        p.registerDataRepresentation(forTypeIdentifier: type.identifier, visibility: .ownProcess) { done in
            done(data, nil)
            return nil
        }
        items.setObject(what, forKey: p)
        if what.kind != .plate { lift(what, item: p) }
        return p
    }

    /// Carries what `item` holds; a pane needs the model (it comes from the targets, there before anything is lifted).
    private func lift(_ what: LiftItem, item: NSItemProvider, confirmed: Bool = false) {
        liftItem = item
        lifted = nil
        landsAt = nil
        fadesAsItLands = nil
        growsIntoPlace = nil
        shrunk = false
        switch what.kind {
        case .tab:
            change { $0.lift(.tab(machineId: what.machineId, tabId: what.id), confirmed: confirmed) }
        case .pane, .plate:
            guard let model, let c = Self.pane(model, machineId: what.machineId, paneId: what.id) else {
                change { $0 = TouchCarry() }
                return
            }
            if what.kind == .plate { lifted = grid?.lift(what.id) }
            change { $0.lift(c, confirmed: confirmed) }
        }
    }

    /// The drag session of `header` (a plate's) began (the finger moved on from the long press): what its item
    /// holds is carried from now on, and the header is held until the session ends.
    func began(_ session: any UIDragSession, from header: UIView) {
        for d in session.items {
            guard let what = items.object(forKey: d.itemProvider) else { continue }
            lift(what, item: d.itemProvider, confirmed: true)
            source = header
            return
        }
    }

    /// A plate header's drag nothing took is about to end (let go over the status bar or beside the window, the
    /// app sent away): the carry ends now, so the plate shows at its place while the system fades the preview
    /// where it was let go. The session itself ends after the fade (`sourceEnded`).
    func cancelled(_ session: any UIDragSession) {
        if carriedBy(session) { ended() }
    }

    /// A plate header's drag session ended. The targets that saw it end the carry first (`ended`); this ends
    /// one no target saw, and lets the header go.
    func sourceEnded(_ session: any UIDragSession) {
        source = nil
        if carriedBy(session) { ended() }
    }

    /// What is carried now is `session`'s.
    private func carriedBy(_ session: any UIDragSession) -> Bool {
        guard carry.carried != nil, let item = liftItem else { return false }
        return session.items.contains { $0.itemProvider === item }
    }

    /// The pane `paneId` with what its runtime offers for it now.
    static func pane(_ model: AppModel, machineId: String, paneId: String) -> Carried? {
        guard let tab = model.catalog.catalog(machineId)?.pane(paneId)?.tabId else { return nil }
        return .pane(TouchDrop.Pane(machineId: machineId, paneId: paneId, tabId: tab, move: model.canMovePane(machineId, paneId),
                                    workspaceId: model.catalog.catalog(machineId)?.pane(paneId)?.workspaceId))
    }

    /// The drag session ended, however it ended (each target that saw it says so; the first counts).
    /// Without a drop taken, a tab it sprang open closes again: the window shows the tab it began in.
    func ended() {
        spring?.cancel(); spring = nil
        finger = nil
        lifted = nil
        landsAt = nil
        let taken = carry.taken
        play(change { $0.end(now: CACurrentMediaTime()) })
        model?.window.endSpringOpen(taken: taken)
    }

    // MARK: Targets (`LiftDrop`)

    /// A drop target over views with drops of their own takes a drag's hit-test while something is carried.
    func takesHitTest(touch: Bool) -> Bool { change { $0.takesHitTest(touch: touch) } }

    /// Whether `session` carries one of Yahui's items; what it carries is lifted if it is not already.
    func carries(_ session: UIDropSession) -> Bool {
        for d in session.localDragSession?.items ?? [] {
            let p = d.itemProvider
            guard let what = items.object(forKey: p) else { continue }
            if p !== liftItem || carry.carried == nil { lift(what, item: p) }
            return carry.carried != nil
        }
        return false
    }

    func entered(_ d: LiftDrop, _ session: UIDropSession) {
        if !shrunk, let plate = lifted {
            // The session is under way: the plate's smaller snapshot follows the finger.
            shrunk = true
            let view = plate.carried
            let preview = UIDragPreview(view: view, parameters: Self.outline(view.bounds.size))
            for item in session.localDragSession?.items ?? [] { item.previewProvider = { preview } }
        }
        change { $0.confirm() }
        spring?.cancel(); spring = nil
        guard let open = d.springOpen else { return }
        let owner = d.owner
        spring = Task { @MainActor in
            try? await Task.sleep(for: WindowState.springDelay)
            guard !Task.isCancelled, self.carry.carried != nil, self.carry.hover?.owner == owner else { return }
            Platform.tick()
            open()
        }
    }

    /// The finger of `session` over `view` (a target, or the window).
    func moved(_ session: UIDropSession, over view: UIView) {
        guard let w = view as? UIWindow ?? view.window else { return }
        finger = session.location(in: w)
        fingerWindow = w
    }

    func updated(_ d: LiftDrop, at p: CGPoint) -> TouchDrop.Outcome? {
        guard let c = carry.carried else { return nil }
        let outcome = d.outcome(c, p)
        if d.owner == PlateDropLayer.owner, outcome != nil, let grid,
           grid.plate(at: p) != carry.hover.flatMap({ $0.owner == d.owner ? grid.plate(at: $0.at) : nil }) {
            // The plate the finger comes onto, as it is now, before the glass lies over it: let go there, its picture
            // in the landing. Not while the glass is on it: the glass lies over that plate alone (and the carried
            // plate's well), and a picture of it would carry the glass of where the finger was into the landing.
            grid.fingerEntered(at: p)
        }
        play(change { $0.over(d.owner, at: p, outcome: outcome) })
        return outcome
    }

    func exited(_ d: LiftDrop) {
        change { $0.leave(d.owner, now: CACurrentMediaTime()) }
        if carry.hover == nil { spring?.cancel(); spring = nil }
    }

    /// Let go over `d` at `p` (in `view`'s space): the command, once, its haptic and the plates' landing.
    /// A release that changes nothing (its own place, no target or one not for it, a refusal with the error
    /// haptic) has no landing: the carried picture ends where it was let go and the plate shows at its place
    /// at once (`TouchDrop.changes`).
    func perform(_ d: LiftDrop, at p: CGPoint, in view: UIView) {
        guard let c = carry.carried else { return }
        let outcome = d.outcome(c, p) ?? .home
        landsAt = nil
        var landing: UUID?
        if let pane = c.pane, TouchDrop.changes(c, outcome) {
            landing = prepareLanding(pane, outcome: outcome, target: d.owner == PlateDropLayer.owner ? nil : view,
                                     at: view.convert(p, to: nil))
        }
        let (command, feedback) = change { $0.drop(d.owner, outcome: outcome) }
        play(feedback)
        if let command { Self.run(command, model ?? d.model) { [weak self] r in self?.answered(landing, r) } }
    }

    /// The drop preview: the carried plate grows into the place it takes (its picture at one scale, clipped to the
    /// place), or shrinks into the tab that takes it and is gone as it gets there (`dropAnimates`). Without a place
    /// (nothing changed, Reduce Motion) the system's preview ends where it was let go. Each is recorded for the checks.
    func dropPreview(_ preview: UITargetedDragPreview, in window: UIWindow?) -> UITargetedDragPreview? {
        guard let window, let place = landsAt, !UIAccessibility.isReduceMotionEnabled else {
            DebugFrames.shared.event("drop picture ends where let go")
            return nil
        }
        let r = place.rect
        DebugFrames.shared.event(String(format: "drop picture lands %.0f,%.0f,%.0f,%.0f", r.minX, r.minY, r.width, r.height))
        let centre = CGPoint(x: r.midX, y: r.midY)
        if let plate = lifted {
            let picture = PlatePicture(plate.lift)
            picture.cover(CGRect(origin: .zero, size: r.size))
            if place.into { fadesAsItLands = picture } else { growsIntoPlace = picture }
            return UITargetedDragPreview(view: picture, parameters: Self.outline(r.size),
                                         target: UIDragPreviewTarget(container: window, center: centre))
        }
        return preview.retargetedPreview(with: UIDragPreviewTarget(container: window, center: centre,
                                                                   transform: Self.scale(preview.size, to: r.size)))
    }

    /// A plate's outline at `size`: its corner radius (the system adds the shadow).
    static func outline(_ size: CGSize) -> UIDragPreviewParameters {
        let p = UIDragPreviewParameters()
        let path = UIBezierPath(roundedRect: CGRect(origin: .zero, size: size), cornerRadius: DesignTokens.Radius.plate)
        p.visiblePath = path
        p.shadowPath = path
        p.backgroundColor = .clear
        return p
    }

    /// The system's drop animation starts. A plate shrinking into a tab or New Tab fades out with it: the animation
    /// settles long after the plate reached the tab's size, and no picture of it stays in the tab meanwhile.
    func dropAnimates(_ animator: UIDragAnimating) {
        guard let v = fadesAsItLands else { return }
        fadesAsItLands = nil
        // The picture's content: the system draws the preview view's layers itself, without the view's own opacity.
        animator.addAnimations { v.subviews.forEach { $0.alpha = 0 } }
    }

    /// The landing's picture of the carried plate is in its place, over the drop preview: the preview, whose drop
    /// animation the system ends long after it got there, shows nothing more.
    func givesWay() {
        growsIntoPlace?.subviews.forEach { $0.alpha = 0 }
        growsIntoPlace = nil
    }

    /// Where `from` must be scaled to cover `to`.
    static func scale(_ from: CGSize, to: CGSize) -> CGAffineTransform {
        CGAffineTransform(scaleX: from.width > 0 ? to.width / from.width : 1, y: from.height > 0 ? to.height / from.height : 1)
    }

    /// Runs `command`; `answered` gets the runtime's answer (nil: a tab's move, or not sent).
    private static func run(_ command: TouchDrop.Command, _ model: AppModel,
                            answered: @escaping @MainActor (CommandResolution?) -> Void) {
        Task {
            switch command {
            case let .swap(machine, pane, other): answered(await model.swapPane(machine, pane, with: other))
            case let .move(machine, pane, destination): answered(await model.movePane(machine, pane, to: destination, following: true))
            case let .moveTab(machine, tab, before): _ = await model.moveTab(machine, tab, before: before)
            }
        }
    }

    /// The runtime's answer to the command of the landing `id`. Refused or not sent, the grid draws the catalog's layout
    /// again: the plates go back to where the panes are, with the plates' spring.
    private func answered(_ id: UUID?, _ r: CommandResolution?) {
        guard let id, landing?.id == id, landing?.refused == false else { return }
        switch r {
        case .done?, .background?:
            return
        case .failed?, nil:
            let reduceMotion = UIAccessibility.isReduceMotionEnabled
            PlateMotion.holdArrangement(reduceMotion: reduceMotion)
            withAnimation(PlateMotion.arrangement(reduceMotion: reduceMotion)) { landing?.refused = true }
        }
    }

    private func play(_ feedback: TouchCarry.Feedback?) {
        switch feedback {
        case .selection?: UISelectionFeedbackGenerator().selectionChanged()
        case .drop?: UIImpactFeedbackGenerator(style: .medium).impactOccurred()
        case .refused?: UINotificationFeedbackGenerator().notificationOccurred(.error)
        case nil: break
        }
    }

    /// Changes `carry` (observers hear of it only when it changed: hit-tests and moves come every frame). The
    /// window's carried pane follows it, so the sidebar's dimmed rows come and go with the carry itself.
    @discardableResult
    private func change<T>(_ f: (inout TouchCarry) -> T) -> T {
        var c = carry
        let r = f(&c)
        if c != carry {
            carry = c
            if let window = model?.window, window.carriedPane != c.carriedPane { window.carriedPane = c.carriedPane }
        }
        return r
    }

    // MARK: Landing

    /// The shown tab's plates as a drop that changes something lands: the grid draws the drop's layout at once, and
    /// pictures of the plates whose place or size the outcome changes slide from where they were to where it puts them
    /// (Reduce Motion: they fade), the carried plate's drawn by the drop preview on its way. Each is pictured as it is
    /// at the release, but the one under the finger, which the drop glass covers now: as it was when the finger came
    /// onto it. A plate the outcome leaves where it is has no picture and stays live. `target`: a tab or New Tab took the
    /// pane (it shrinks into it). `point`: where it was let go, in the window. The landing's id, if there is one.
    private func prepareLanding(_ p: TouchDrop.Pane, outcome: TouchDrop.Outcome, target: UIView?, at point: CGPoint) -> UUID? {
        landsAt = target.map { ($0.convert($0.bounds, to: nil), true) }
        guard let grid, let layout = grid.tab?.layout, let tab = grid.tab else { return nil }
        let size = grid.bounds.size
        guard let to = TouchDrop.landing(layout, tabId: tab.id, plates: grid.rects, carrying: p.paneId, sourceTab: p.tabId,
                                         outcome: outcome, width: size.width, height: size.height, gap: grid.gap)
        else { return nil }
        let at = grid.convert(point, from: nil)
        let underFinger = target == nil ? grid.plate(at: at) : nil
        var moves: [Landing.Move] = []
        for (id, from) in grid.rects where id != p.paneId {
            guard let dest = to[id], dest != from, let snap = grid.picture(id, underFinger: id == underFinger) else { continue }
            moves.append(Landing.Move(id: id, view: PlatePicture(snap), from: CGRect(from), to: CGRect(dest)))
        }
        let reduceMotion = UIAccessibility.isReduceMotionEnabled
        // Reduce Motion: the preview fades where it was let go (`dropPreview`) and the carried plate shows at its new
        // place with the new layout, under the old places fading out; nothing travels.
        var arrival: Landing.Move?
        if target == nil, !reduceMotion, let dest = to[p.paneId], let lifted {
            landsAt = (grid.convert(CGRect(dest), to: nil), false)
            let s = lifted.carried.bounds.size
            arrival = Landing.Move(id: p.paneId, view: PlatePicture(lifted.arrival),
                                   from: CGRect(x: at.x - s.width / 2, y: at.y - s.height / 2, width: s.width, height: s.height),
                                   to: CGRect(dest))
        }
        let landing = Landing(tabId: tab.id, before: layout,
                              after: TouchDrop.preview(layout, tabId: tab.id, carrying: p.paneId, sourceTab: p.tabId, outcome: outcome),
                              carried: p.paneId, well: grid.rects[p.paneId], moves: moves, arrival: arrival, reduceMotion: reduceMotion,
                              hides: reduceMotion ? [] : Set(moves.map(\.id) + [p.paneId]))
        self.landing = landing
        let id = landing.id
        expiry?.cancel()
        expiry = Task { @MainActor in
            try? await Task.sleep(for: .seconds(3))
            if !Task.isCancelled { self.landed(id) }
        }
        return id
    }

    /// The landing `id` is over: its pictures faded out, and the catalog shows its change or the runtime refused it.
    func landed(_ id: UUID?) {
        guard let id, landing?.id == id else { return }
        landing = nil
    }

    /// The landing `id`'s pictures are in their places and fade into the plates: the plates under them show again.
    func settled(_ id: UUID) {
        guard landing?.id == id, landing?.settled == false else { return }
        landing?.settled = true
    }

    /// Snapshots of the shown tab's plates sliding to their new places after a drop, in the grid's space.
    public struct Landing: Identifiable {
        struct Move {
            let id: String
            let view: PlatePicture
            let from: CGRect
            let to: CGRect
        }

        public let id = UUID()
        let tabId: String
        /// The tab's layout when it was dropped: the landing ends once the catalog shows another (or the runtime refused it).
        let before: LayoutTree
        /// The tab's layout the drop gives (`TouchDrop.preview`), which the grid draws from the drop until the catalog shows
        /// a change or the runtime refuses it; nil when the tab's layout does not change.
        let after: LayoutTree?
        /// The pane carried.
        let carried: String
        /// Where the carried plate was, in the grid's space: an empty well until the snapshots are in place.
        let well: PaneGeometry.Rect?
        let moves: [Move]
        /// The carried plate, from where it was let go to its place: drawn by the drop preview on its way, by the landing
        /// from the arrival.
        let arrival: Move?
        let reduceMotion: Bool
        /// The plates the grid does not draw until the snapshots start to fade (`settled`): neither at
        /// their old places, behind the snapshots, nor at their new ones once the new layout comes while the
        /// snapshots still slide. Reduce Motion: none (the old places fade out over the plates in their new
        /// ones).
        let hides: Set<String>
        /// The pictures are in their places and fading out over the plates.
        var settled = false
        /// The runtime refused the command (or it was not sent): the grid draws the catalog's layout.
        var refused = false
    }
}

/// The plate a long press lifted: its pane, its place in the window, and
/// snapshots of it taken as it lifted (the one the drop preview grows from,
/// the smaller one that follows the finger, the one that stays where it lands).
struct LiftedPlate {
    let machineId: String
    let paneId: String
    let rect: CGRect
    let lift: UIView
    let carried: UIView
    let arrival: UIView
}

/// A plate's snapshot over a place in a landing: at one scale (`TouchDrop.pictureScale`), as large as covers the
/// place from its top leading corner, clipped to it with the plate's corners. A plate that becomes half as tall
/// shows its upper half, never its whole picture squashed; set inside an animation, it moves and resizes with it.
final class PlatePicture: UIView {
    private let snapshot: UIView
    private let size: CGSize

    init(_ snapshot: UIView) {
        self.snapshot = snapshot
        size = snapshot.bounds.size
        super.init(frame: CGRect(origin: .zero, size: snapshot.bounds.size))
        isUserInteractionEnabled = false
        clipsToBounds = true
        layer.cornerRadius = DesignTokens.Radius.plate
        layer.cornerCurve = .continuous
        snapshot.transform = .identity
        snapshot.frame = CGRect(origin: .zero, size: size)
        addSubview(snapshot)
        // Seen by the checks while it shows.
        isAccessibilityElement = true
        accessibilityIdentifier = "plate.picture"
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    /// Over `r` (in its superview's space).
    func cover(_ r: CGRect) {
        let k = TouchDrop.pictureScale(size, covering: r.size)
        transform = .identity
        frame = r
        snapshot.transform = CGAffineTransform(scaleX: k, y: k)
        snapshot.center = CGPoint(x: size.width * k / 2, y: size.height * k / 2)
    }
}

/// The grid shown by touch, as UIKit sees it: a background of the plates
/// that takes no touches and knows where they are in the window (to snapshot
/// them), and the tab and layout they show (for their landing after a drop).
final class PlateGridAnchor: UIView {
    weak var model: AppModel?
    var tab: TabInfo?
    var machineId = ""
    /// By pane id, in the grid's space.
    var rects: [String: PaneGeometry.Rect] = [:]
    var gap: Double = 0
    /// The plate the finger of the drag under way last came onto, as it was then, before the drop glass lay over it.
    private var entered: (id: String, view: UIView)?

    override init(frame: CGRect) {
        super.init(frame: frame)
        isUserInteractionEnabled = false
        backgroundColor = .clear
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        guard window != nil else {
            if TouchLift.shared.grid === self { TouchLift.shared.grid = nil }
            return
        }
        TouchLift.shared.grid = self
        if let window, let model { LiftDropReceiver.install(on: window, model: model) }
    }

    /// The plate `paneId` in the window.
    func plateRect(_ paneId: String) -> CGRect? {
        rects[paneId].map { convert(CGRect($0), to: nil) }
    }

    /// The plate `id` as it looks now and its place in the window: what a long press on its header lifts.
    func plateSnapshot(_ id: String) -> (view: UIView, rect: CGRect)? {
        guard let r = rects[id], let window, let view = snapshot(r) else { return nil }
        return (view, convert(CGRect(r), to: window))
    }

    /// The plate `id`, lifted: snapshots of it.
    func lift(_ id: String) -> LiftedPlate? {
        guard let r = rects[id] else { return nil }
        entered = nil
        guard let window, let lift = snapshot(r), let arrival = snapshot(r), let small = snapshot(r) else { return nil }
        let rect = convert(CGRect(r), to: window)
        return LiftedPlate(machineId: machineId, paneId: id, rect: rect, lift: lift, carried: Self.carried(small, size: rect.size),
                           arrival: arrival)
    }

    /// The plate under `p` (the grid's space).
    func plate(at p: CGPoint) -> String? {
        rects.first(where: { _, r in p.x >= r.x && p.x < r.maxX && p.y >= r.y && p.y < r.maxY })?.key
    }

    /// The finger came onto the plate under `p` (the grid's space): it is pictured as it is now.
    func fingerEntered(at p: CGPoint) {
        guard let id = plate(at: p), id != TouchLift.shared.pane?.paneId, let r = rects[id], let snap = snapshot(r) else { return }
        entered = (id, snap)
    }

    /// The plate `id`'s picture for a landing: as it is now, or (`underFinger`, the drop glass over it now) as it was when
    /// the finger came onto it.
    func picture(_ id: String, underFinger: Bool) -> UIView? {
        if underFinger { return entered?.id == id ? entered?.view : nil }
        return rects[id].flatMap { snapshot($0) }
    }

    /// The plate at `r` as the app draws it: taken from the window's view that holds the grid, so what the
    /// system lays over the window (a lifted plate, a menu) is not in it.
    private func snapshot(_ r: PaneGeometry.Rect) -> UIView? {
        var root: UIView = self
        while let up = root.superview, !(up is UIWindow) { root = up }
        guard root.window != nil else { return nil }
        return root.resizableSnapshotView(from: convert(CGRect(r), to: root), afterScreenUpdates: false, withCapInsets: .zero)
    }

    /// The smaller plate that follows the finger: the snapshot scaled down to at most a third of the
    /// window's width and 260 pt high, its corners rounded.
    private static func carried(_ snap: UIView, size: CGSize) -> UIView {
        let k = min(0.5, 320 / max(size.width, 1), 260 / max(size.height, 1))
        let box = UIView(frame: CGRect(x: 0, y: 0, width: size.width * k, height: size.height * k))
        snap.bounds = CGRect(origin: .zero, size: size)
        snap.center = CGPoint(x: box.bounds.midX, y: box.bounds.midY)
        snap.transform = CGAffineTransform(scaleX: k, y: k)
        box.addSubview(snap)
        box.layer.cornerRadius = DesignTokens.Radius.plate
        box.layer.cornerCurve = .continuous
        box.clipsToBounds = true
        return box
    }
}

private struct PlateGridAnchorView: UIViewRepresentable {
    let model: AppModel
    let tab: TabInfo
    let machineId: String
    let plates: [PaneGeometry.Plate]
    let gap: Double

    func makeUIView(context: Context) -> PlateGridAnchor {
        let v = PlateGridAnchor(frame: .zero)
        update(v)
        return v
    }

    func updateUIView(_ v: PlateGridAnchor, context: Context) { update(v) }

    private func update(_ v: PlateGridAnchor) {
        v.model = model
        v.tab = tab
        v.machineId = machineId
        v.rects = Dictionary(plates.map { ($0.id, $0.rect) }, uniquingKeysWith: { a, _ in a })
        v.gap = gap
    }
}

/// One target of `TouchLift`: `outcome` says what letting go at a point (in
/// this view's space) would do with what is carried (nil: not a target for
/// it); `springOpen` runs when the finger rests here (a tab opening).
public struct LiftDrop {
    let owner: String
    let model: AppModel
    var springOpen: (@MainActor () -> Void)?
    let outcome: @MainActor (TouchLift.Carried, CGPoint) -> TouchDrop.Outcome?

    public init(owner: String, model: AppModel, springOpen: (@MainActor () -> Void)? = nil,
                outcome: @escaping @MainActor (TouchLift.Carried, CGPoint) -> TouchDrop.Outcome?) {
        self.owner = owner; self.model = model; self.springOpen = springOpen; self.outcome = outcome
    }
}

extension View {
    /// A `TouchLift` target (panes and tabs carried by touch) over this view.
    public func liftDrop(_ drop: LiftDrop) -> some View {
        overlay { LiftDropOverlay(drop: drop) }
    }
}

/// A workspace's row in the touch sidebar as a target of a carried pane, on the pointer's rule
/// (`AppModel.paneOverRow`): let go there, the pane goes into a new tab of that workspace and the window
/// follows it; a rest there shows that workspace (`AppModel.paneRestOpens`) and the drag goes on over its
/// tabs, its ＋ and its plates (a sidebar lying over the plates, `sidebarOver`, closes as it opens); a row the
/// pane cannot go to takes nothing and opens nothing. The row under the finger draws the drop target's mark,
/// or the reason it refuses.
public struct WorkspaceRowDrop: ViewModifier {
    let model: AppModel
    let ref: WorkspaceRef
    let sidebarOver: Bool

    public init(model: AppModel, ref: WorkspaceRef, sidebarOver: Bool) {
        self.model = model; self.ref = ref; self.sidebarOver = sidebarOver
    }

    public func body(content: Content) -> some View {
        let (model, ref, over) = (model, ref, sidebarOver)
        let owner = "row:\(ref.machineId)/\(ref.workspaceId)"
        let under = TouchLift.shared.hover.flatMap { $0.owner == owner ? $0.outcome : nil }
        content
            .overlay { if let under, under.accepted, under != .home { DropTargetMark() } }
            .overlay(alignment: .trailing) { if let reason = under?.reason { RefusalCapsule(text: reason).fixedSize() } }
            .liftDrop(LiftDrop(owner: owner, model: model, springOpen: {
                if let p = TouchLift.shared.pane, model.paneRestOpens(p, ref) { model.springOpen(workspace: ref, sidebarOver: over) }
            }) { carried, _ in
                carried.pane.flatMap { model.paneOverRow($0, ref) }
            })
    }
}

/// Hit-testable only while something is carried: touches reach the view under it otherwise.
private struct LiftDropOverlay: View {
    let drop: LiftDrop

    var body: some View {
        LiftDropArea(drop: drop).allowsHitTesting(TouchLift.shared.carried != nil)
    }
}

private struct LiftDropArea: UIViewRepresentable {
    let drop: LiftDrop

    func makeUIView(context: Context) -> LiftDropView {
        let v = LiftDropView(frame: .zero)
        v.drop = drop
        TouchLift.shared.model = drop.model
        return v
    }

    func updateUIView(_ v: LiftDropView, context: Context) { v.drop = drop }
}

/// A `LiftDrop` target in UIKit: the system's drop hit-testing finds it
/// (above the chat page, a terminal) only while something is carried, and
/// never for a touch.
final class LiftDropView: UIView {
    let receiver = LiftDropReceiver()
    var drop: LiftDrop? {
        get { receiver.drop }
        set { receiver.drop = newValue }
    }

    override init(frame: CGRect) {
        super.init(frame: frame)
        backgroundColor = .clear
        isOpaque = false
        receiver.view = self
        addInteraction(UIDropInteraction(delegate: receiver))
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    override func hitTest(_ point: CGPoint, with event: UIEvent?) -> UIView? {
        guard bounds.contains(point) else { return nil }
        return TouchLift.shared.takesHitTest(touch: event?.type == .touches) ? self : nil
    }
}

/// The drop side of a `LiftDrop` (a target view, or the window for the rest).
/// It takes only the session of what is carried, and every release over it is
/// a drop: one a target refuses, or one over no target, goes back to where it
/// was lifted, so a drag never ends in the system's cancel.
@MainActor final class LiftDropReceiver: NSObject, UIDropInteractionDelegate {
    var drop: LiftDrop?
    weak var view: UIView?

    /// Over the rest of `window` (no target there): a release goes home.
    static func install(on window: UIWindow, model: AppModel) {
        let key = ObjectIdentifier(window)
        guard windows[key] == nil else { return }
        let r = LiftDropReceiver()
        r.view = window
        r.drop = LiftDrop(owner: "window", model: model) { _, _ in .home }
        window.addInteraction(UIDropInteraction(delegate: r))
        windows[key] = r
    }

    private static var windows: [ObjectIdentifier: LiftDropReceiver] = [:]

    func dropInteraction(_ interaction: UIDropInteraction, canHandle session: UIDropSession) -> Bool {
        TouchLift.shared.carries(session)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidEnter session: UIDropSession) {
        if let view { TouchLift.shared.moved(session, over: view) }
        if let drop { TouchLift.shared.entered(drop, session) }
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidUpdate session: UIDropSession) -> UIDropProposal {
        if let view { TouchLift.shared.moved(session, over: view) }
        if let drop, let view { _ = TouchLift.shared.updated(drop, at: session.location(in: view)) }
        return UIDropProposal(operation: session.allowsMoveOperation ? .move : .copy)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidExit session: UIDropSession) {
        if let drop { TouchLift.shared.exited(drop) }
    }

    func dropInteraction(_ interaction: UIDropInteraction, performDrop session: UIDropSession) {
        if let drop, let view { TouchLift.shared.perform(drop, at: session.location(in: view), in: view) }
    }

    func dropInteraction(_ interaction: UIDropInteraction, previewForDropping item: UIDragItem,
                         withDefault defaultPreview: UITargetedDragPreview) -> UITargetedDragPreview? {
        TouchLift.shared.dropPreview(defaultPreview, in: view?.window ?? (view as? UIWindow))
    }

    func dropInteraction(_ interaction: UIDropInteraction, item: UIDragItem, willAnimateDropWith animator: UIDragAnimating) {
        TouchLift.shared.dropAnimates(animator)
    }

    func dropInteraction(_ interaction: UIDropInteraction, sessionDidEnd session: UIDropSession) {
        TouchLift.shared.ended()
    }
}

/// The landing in UIKit: the pictures slide (spring) or fade (Reduce Motion) to their new places over the plates, which the
/// grid draws there from the drop on; once they are there they fade into the plates, as a pinch's change does.
private struct LandingLayer: UIViewRepresentable {
    let landing: TouchLift.Landing?
    /// The catalog's layout of the tab.
    let layout: LayoutTree?

    func makeUIView(context: Context) -> LandingView {
        let v = LandingView(frame: .zero)
        v.isUserInteractionEnabled = false
        return v
    }

    func updateUIView(_ v: LandingView, context: Context) { v.show(landing, layout: layout) }
}

final class LandingView: UIView {
    private var current: TouchLift.Landing?
    /// The catalog's layout of the tab, as last shown.
    private var layout: LayoutTree?
    /// The pictures are in their places (or went back): they fade into the plates.
    private var arrived = false
    /// The pictures are gone: the landing ends once the catalog shows its change or the runtime refused it.
    private var faded = false

    func show(_ landing: TouchLift.Landing?, layout: LayoutTree?) {
        self.layout = layout
        guard let landing else {
            if current != nil { clear() }
            return
        }
        if landing.id != current?.id { start(landing) } else { current = landing }
        if landing.refused { giveUp() }
        endIfShown()
    }

    private func start(_ landing: TouchLift.Landing) {
        clear()
        current = landing
        let arrival = landing.arrival.map { [$0] } ?? []
        for m in landing.moves + arrival {
            place(m.view, m.from)
            addSubview(m.view)
        }
        // The drop preview draws the carried plate on its way.
        landing.arrival?.view.alpha = 0
        let id = landing.id
        let done: (Bool) -> Void = { [weak self] _ in self?.arrive(id) }
        if landing.reduceMotion {
            // A cross-fade: the old places fade out over the plates in their new places.
            UIView.animate(withDuration: PlatePinch.reduceMotionFade, delay: 0, options: [.curveEaseInOut], animations: {
                for m in landing.moves { m.view.alpha = 0 }
            }, completion: done)
        } else {
            UIView.animate(springDuration: 0.42, bounce: 0.12, initialSpringVelocity: 0, delay: 0, options: [], animations: {
                for m in landing.moves + arrival { self.place(m.view, m.to) }
            }, completion: done)
        }
    }

    private func place(_ view: PlatePicture, _ r: CGRect) { view.cover(r) }

    /// The pictures are in their places, the carried plate's over the drop preview: they fade into the plates.
    private func arrive(_ id: UUID) {
        guard let c = current, c.id == id, !arrived else { return }
        arrived = true
        c.arrival?.view.alpha = 1
        TouchLift.shared.givesWay()
        fadeOut(c)
    }

    /// Refused before the pictures arrived: they go back to the plates' places, the carried plate's from where the drop
    /// preview has it to its place, or out where it has none in this tab.
    private func giveUp() {
        guard let c = current, !arrived else { return }
        arrived = true
        if let a = c.arrival {
            place(a.view, a.view.layer.presentation()?.frame ?? a.view.frame)
            a.view.alpha = 1
            TouchLift.shared.givesWay()
        }
        UIView.animate(springDuration: 0.35, bounce: 0, initialSpringVelocity: 0, delay: 0, options: [.beginFromCurrentState], animations: {
            for m in c.moves { self.place(m.view, m.from) }
            if let a = c.arrival {
                if let well = c.well { self.place(a.view, CGRect(well)) } else { a.view.alpha = 0 }
            }
        }, completion: { [weak self] _ in self?.fadeOut(c) })
    }

    /// The plates show under the pictures, which fade out (`PlatePinch.changeFade`, the change of a pinch).
    private func fadeOut(_ c: TouchLift.Landing) {
        TouchLift.shared.settled(c.id)
        UIView.animate(withDuration: c.reduceMotion ? 0 : PlatePinch.changeFade, delay: 0, options: [.curveEaseOut], animations: {
            self.alpha = 0
        }, completion: { [weak self] _ in
            guard let self, self.current?.id == c.id else { return }
            self.subviews.forEach { $0.removeFromSuperview() }
            self.faded = true
            self.endIfShown()
        })
    }

    private func endIfShown() {
        guard let c = current, faded, c.refused || layout != c.before else { return }
        let id = c.id
        Task { @MainActor in TouchLift.shared.landed(id) }
    }

    private func clear() {
        subviews.forEach { $0.removeFromSuperview() }
        current = nil
        arrived = false
        faded = false
        alpha = 1
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        if window == nil, let id = current?.id {
            clear()
            TouchLift.shared.landed(id)
        }
    }
}
#endif

// MARK: - Touch: the drop layer over the plates

/// Over the grid, by touch: the empty well where the carried plate was, the
/// glass over the plate under the finger with what letting go does (or why
/// not), the plates sliding to their new places after a drop, and the split
/// preview while Split Right / Down asks for its agent. The plates keep their
/// content under it; nothing here resizes a terminal or writes to Herdr.
struct PlateDropLayer: View {
    let model: AppModel
    let tab: TabInfo
    let layout: LayoutTree
    let plates: [PaneGeometry.Plate]
    let maximized: Bool
    let size: CGSize
    let gap: Double
    let header: Double
    let cell: CGSize
    @Environment(\.theme) private var theme

    /// The grid's name as a `TouchLift` target.
    static let owner = "grid"

    private var machineId: String { model.window.selectedWorkspace?.machineId ?? "" }

    var body: some View {
        #if os(iOS)
        let lift = TouchLift.shared
        ZStack(alignment: .topLeading) {
            if let r = wellRect(lift) {
                Well().frame(width: max(0, r.width), height: max(0, r.height)).offset(x: r.x, y: r.y)
            }
            if let h = lift.hover, h.owner == Self.owner, let r = glassRect(h, carrying: lift.pane) {
                TargetGlass(outcome: h.outcome, labelAbove: h.at.y >= r.y + r.height / 2)
                    .frame(width: max(0, r.width), height: max(0, r.height))
                    .offset(x: r.x, y: r.y)
                    .transition(.opacity)
            }
            LandingLayer(landing: lift.landing?.tabId == tab.id ? lift.landing : nil, layout: tab.layout)
                .frame(width: size.width, height: size.height)
            if lift.carried == nil, let split = splitPreview {
                LayoutPreview(model: model, machineId: machineId, tree: split, size: size, gap: gap, header: header,
                              dashed: [TouchDrop.newPaneId])
            }
        }
        .frame(width: size.width, height: size.height, alignment: .topLeading)
        .animation(.easeOut(duration: 0.12), value: lift.hover?.outcome)
        .allowsHitTesting(false)
        #else
        EmptyView()
        #endif
    }

    #if os(iOS)
    /// The empty well: the place of the plate carried out of this tab, while it is carried and while its
    /// drop lands (until the snapshots are in their places; the place it had when it was dropped, also once
    /// the grid has its new layout while the session is still ending).
    private func wellRect(_ lift: TouchLift) -> PaneGeometry.Rect? {
        let landing = lift.landing.flatMap { $0.tabId == tab.id ? $0 : nil }
        if let p = lift.pane, lift.carry.confirmed, p.tabId == tab.id {
            if lift.carry.dropped, let l = landing, l.carried == p.paneId { return l.settled || l.reduceMotion ? nil : l.well }
            return plates.first { $0.id == p.paneId }?.rect
        }
        if let l = landing, !l.settled, !l.reduceMotion { return l.well }
        return nil
    }

    /// What the glass covers: the plate swapped or refused under the finger; for a docked pane, its
    /// place in the layout after the drop (in its own tab the other plates first take its room).
    private func glassRect(_ h: TouchLift.Hover, carrying carried: TouchDrop.Pane?) -> PaneGeometry.Rect? {
        let under = plates.first { p in
            h.at.x >= p.rect.x && h.at.x < p.rect.maxX && h.at.y >= p.rect.y && h.at.y < p.rect.maxY
        }
        switch h.outcome {
        case .swap(let other):
            return plates.first { $0.id == other }?.rect
        case let .beside(_, other, d):
            if !maximized, let carried,
               let tree = TouchDrop.preview(layout, tabId: tab.id, carrying: carried.paneId, sourceTab: carried.tabId, outcome: h.outcome),
               let r = PaneGeometry.layout(tree, width: size.width, height: size.height, gap: gap).panes.first(where: { $0.id == carried.paneId }) {
                return r.rect
            }
            // A plate shown alone: the half of it the pane takes.
            guard let r = plates.first(where: { $0.id == other })?.rect else { return nil }
            return switch d {
            case .left: PaneGeometry.Rect(x: r.x, y: r.y, width: r.width / 2, height: r.height)
            case .right: PaneGeometry.Rect(x: r.x + r.width / 2, y: r.y, width: r.width / 2, height: r.height)
            case .up: PaneGeometry.Rect(x: r.x, y: r.y, width: r.width, height: r.height / 2)
            case .down: PaneGeometry.Rect(x: r.x, y: r.y + r.height / 2, width: r.width, height: r.height / 2)
            }
        case .refused:
            return under?.rect
        case .home, .tab, .newTab, .newTabIn, .reorder:
            return nil
        }
    }
    #endif

    /// Split Right / Down of a pane of this tab waiting for its agent (by touch).
    private var splitPreview: LayoutTree? {
        guard !maximized, case let .split(paneId, direction)? = model.dialogs.agentPick?.action,
              model.dialogs.agentPick?.machineId == machineId, layout.paneIds.contains(paneId) else { return nil }
        return TouchDrop.splitPreview(layout, paneId: paneId, down: direction == .down)
    }

    #if os(iOS)
    /// The grid as a target: over a plate, what the runtime and the settings offer there
    /// (`AppModel.paneDropTarget`, `TouchDrop.overPlate`).
    static func drop(model: AppModel, tab: TabInfo, plates: [PaneGeometry.Plate], gap: Double, header: Double,
                     cell: CGSize) -> LiftDrop {
        LiftDrop(owner: owner, model: model) { carried, at in
            guard case .pane(let p) = carried, let machine = model.window.selectedWorkspace?.machineId,
                  let hit = plates.first(where: { CGRect($0.rect).contains(at) }) else { return nil }
            let r = hit.rect
            return TouchDrop.overPlate(p, plate: hit.id, tab: tab.id, layout: tab.layout, machineId: machine,
                                       x: (at.x - r.x) / max(1, r.width), y: (at.y - r.y) / max(1, r.height),
                                       target: model.paneDropTarget(p.machineId, p.paneId, overTab: tab.id)) { d in
                TouchDrop.fits(width: r.width, height: r.height, direction: d, gap: gap, header: header,
                               inset: PaneGrid.contentInset, side: PaneGrid.terminalInset, cellWidth: cell.width, cellHeight: cell.height)
            }
        }
    }
    #endif
}

/// The plate under the finger while something is carried: a faint wash of
/// the text colour over it, framed by a band of neutral glass at its edge (a
/// sheet of glass over the whole plate blurred its content and mirrored its
/// header along the top), and what letting go does (or why not) in a glass
/// capsule with its symbol, in the half the finger and the carried plate are
/// not in (`labelAbove`). The same over a white chat page and a dark
/// terminal, in light and dark: no colour of its own.
private struct TargetGlass: View {
    let outcome: TouchDrop.Outcome
    let labelAbove: Bool
    @Environment(\.theme) private var theme
    @Environment(\.colorScheme) private var scheme

    /// The glass band's width.
    static let edge: CGFloat = 10

    var body: some View {
        let radius = DesignTokens.Radius.plate
        let shape = RoundedRectangle(cornerRadius: radius, style: .continuous)
        ZStack {
            // A refused drop washes less: the plate does not take it.
            shape.fill(theme.color(.nativeText).opacity(outcome.accepted ? (scheme == .dark ? 0.12 : 0.08) : 0.03))
            // The label capsule's glass (regular, no fill).
            Color.clear
                .yahuiSurface(.tabCapsule, in: GlassBand(radius: radius, width: Self.edge))
            if let label = outcome.label {
                GeometryReader { g in
                    DropLabel(text: label, symbol: Self.symbol(outcome), refused: !outcome.accepted)
                        .position(x: g.size.width / 2, y: g.size.height * (labelAbove ? 0.25 : 0.75))
                }
            }
        }
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(outcome.label ?? "")
        .accessibilityIdentifier("drop.glass")
        .debugFrame("drop-glass")
    }

    /// What letting go does, as a symbol.
    static func symbol(_ outcome: TouchDrop.Outcome) -> String {
        switch outcome {
        case .swap: "arrow.left.arrow.right"
        case .beside(_, _, let d):
            switch d {
            case .left: "rectangle.lefthalf.inset.filled"
            case .right: "rectangle.righthalf.inset.filled"
            case .up: "rectangle.tophalf.inset.filled"
            case .down: "rectangle.bottomhalf.inset.filled"
            }
        case .tab: "arrow.right.square"
        case .newTab, .newTabIn: "plus.square"
        case .refused: "nosign"
        case .home, .reorder: "arrow.uturn.backward"
        }
    }
}

/// A rounded rectangle's edge, `width` wide: where the drop glass lies.
private struct GlassBand: Shape {
    let radius: CGFloat
    let width: CGFloat

    func path(in rect: CGRect) -> Path {
        let outer = Path(roundedRect: rect, cornerRadius: radius, style: .continuous)
        let inner = Path(roundedRect: rect.insetBy(dx: width, dy: width), cornerRadius: max(0, radius - width), style: .continuous)
        return outer.subtracting(inner)
    }
}

/// What letting go does, or why it is refused: its symbol and words in a glass
/// capsule, in the text colour (readable on any plate under it).
private struct DropLabel: View {
    let text: String
    let symbol: String
    var refused = false
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 8) {
            Image(systemName: symbol)
                .font(.yahui(refused ? .macCaption : .macHeadline))
                .foregroundStyle(theme.color(refused ? .danger : .nativeText))
            Text(text)
                .font(.yahui(refused ? .macCaption : .macHeadline))
                .foregroundStyle(theme.color(.nativeText))
                .multilineTextAlignment(.leading)
                .lineLimit(2)
                .fixedSize(horizontal: false, vertical: true)
        }
        .frame(maxWidth: 280)
        .padding(.horizontal, 16)
        .frame(minHeight: refused ? 34 : DesignTokens.Layout.touchTarget)
        .background(Capsule().fill(theme.color(.nativeCanvas).opacity(0.55)))
        .yahuiSurface(.tabCapsule, in: Capsule())
        .fixedSize()
        .allowsHitTesting(false)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(text)
    }
}

/// Where the carried plate was: an empty well in the grid, sunk below the
/// backdrop (a shade of the text colour over the canvas, an inner shadow) and
/// outlined dashed, as the split preview draws a place not yet filled. Seen in
/// light and dark.
private struct Well: View {
    @Environment(\.theme) private var theme
    @Environment(\.colorScheme) private var scheme

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .continuous)
        let dark = scheme == .dark
        ZStack {
            shape.fill(theme.color(.nativeCanvas))
            shape.fill(theme.color(.nativeText).opacity(dark ? 0.10 : 0.06)
                .shadow(.inner(color: .black.opacity(dark ? 0.6 : 0.18), radius: 12, y: 4)))
            shape.strokeBorder(theme.color(.nativeSecondary).opacity(dark ? 0.6 : 0.45),
                               style: StrokeStyle(lineWidth: 1.5, dash: [6, 5]))
        }
        .accessibilityElement()
        .accessibilityIdentifier("drop.well")
        .debugFrame("drop-well")
    }
}

/// A layout drawn as it would be after a split: one quiet plate per pane
/// with its mark and title, the panes in `dashed` (the split's new pane) as
/// dashed outlines. Covers the grid's plates while it shows.
struct LayoutPreview: View {
    let model: AppModel
    let machineId: String
    let tree: LayoutTree
    let size: CGSize
    let gap: Double
    let header: Double
    let dashed: Set<String>
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let plates = PaneGeometry.layout(tree, width: size.width, height: size.height, gap: gap).panes
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .circular)
        ZStack(alignment: .topLeading) {
            ForEach(plates) { plate in
                let r = plate.rect
                Group {
                    if dashed.contains(plate.id) {
                        Text(L10n.t("plate.newPane"))
                            .font(.yahui(.macPaneTitle))
                            .foregroundStyle(theme.color(.nativeSecondary))
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            .background(shape.fill(theme.color(.nativeCanvas).opacity(0.6)))
                            .overlay(shape.strokeBorder(theme.color(.nativeSecondary), style: StrokeStyle(lineWidth: 1.5, dash: [6, 4])))
                    } else {
                        tile(plate.id)
                            .background(shape.fill(theme.color(.nativeCanvas)))
                            .overlay(shape.strokeBorder(theme.color(.nativeSeparator), lineWidth: DesignTokens.Layout.macSeparator))
                    }
                }
                .frame(width: max(0, r.width), height: max(0, r.height))
                .offset(x: r.x, y: r.y)
            }
        }
        .frame(width: size.width, height: size.height, alignment: .topLeading)
        .animation(reduceMotion ? nil : .spring(duration: 0.25), value: tree)
        .debugFrame("drop-result")
    }

    private func tile(_ paneId: String) -> some View {
        let c = model.catalog.catalog(machineId)
        let terminal = c?.pane(paneId)?.terminalId.flatMap { c?.terminal($0) }
        return HStack(spacing: DesignTokens.Layout.macPlateHeaderSpacing) {
            AgentMark(kind: terminal?.agentKind, size: DesignTokens.Layout.macProviderMark, tint: .nativeSecondary)
            Text(model.paneName(paneId, machineId: machineId)).font(.yahui(.macPaneTitle))
                .foregroundStyle(theme.color(.nativeText)).lineLimit(1)
            Spacer(minLength: 0)
        }
        .padding(.horizontal, DesignTokens.Layout.macPlateHeaderLeading)
        .frame(height: header)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}

/// Where a carried pane or tab lands (a tab overview card): a frosted band
/// along the target's edge, `width` wide, in the accent with its outline,
/// visible on a light card and a dark one.
public struct DropFrame: View {
    let width: Double
    @Environment(\.theme) private var theme

    public init(width: Double) { self.width = width }

    public var body: some View {
        let ring = Ring(width: width, radius: DesignTokens.Radius.plate)
        let accent = theme.color(.nativeAccent)
        ZStack {
            ring.fill(.regularMaterial)
            ring.fill(accent.opacity(0.35))
            RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .continuous).strokeBorder(accent, lineWidth: 2)
        }
        .allowsHitTesting(false)
        .debugFrame("drop-frame")
    }

    /// A rounded rectangle's border band.
    private struct Ring: Shape {
        let width: Double
        let radius: Double

        func path(in rect: CGRect) -> Path {
            let outer = Path(roundedRect: rect, cornerRadius: radius, style: .continuous)
            let w = min(width, rect.width / 2, rect.height / 2)
            let inner = Path(roundedRect: rect.insetBy(dx: w, dy: w), cornerRadius: max(0, radius - w), style: .continuous)
            return outer.subtracting(inner)
        }
    }
}

/// Why a drop here is refused, at the target (a tab, a card): the plates'
/// refusal label (`DropLabel`).
public struct RefusalCapsule: View {
    let text: String

    public init(text: String) { self.text = text }

    public var body: some View {
        DropLabel(text: text, symbol: "nosign", refused: true)
            .debugFrame("drop-refusal")
    }
}

/// By touch, on the grid: plates lift from their headers (`PlateHandle` with
/// `PlateLift`, the grid's `PlateGridAnchor` snapshots them) and the grid takes carried panes
/// (`PlateDropLayer.drop`). Nothing with a pointer or on the Mac.
struct TouchPlateDrops: ViewModifier {
    let model: AppModel
    let tab: TabInfo
    let plates: [PaneGeometry.Plate]
    let gap: Double
    let header: Double
    let cell: CGSize
    let touch: Bool

    func body(content: Content) -> some View {
        #if os(iOS)
        if touch, let machineId = model.window.selectedWorkspace?.machineId {
            content
                .environment(\.plateLift, PlateLift { paneId in TouchLift.plateItem(machineId: machineId, paneId: paneId) })
                .background {
                    PlateGridAnchorView(model: model, tab: tab, machineId: machineId, plates: plates, gap: gap)
                }
                .liftDrop(PlateDropLayer.drop(model: model, tab: tab, plates: plates, gap: gap, header: header, cell: cell))
        } else {
            content
        }
        #else
        content
        #endif
    }
}
