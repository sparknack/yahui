#if os(macOS)
import AppKit
#endif
import AppState
import DesignSystem
import PaneLayout
import SwiftUI

/// A press on a workspace row with a pointer: a click, unless the pointer moves `slop` or more before it
/// is let go; from that move on it is the row's drag, never a click again (also when it comes back).
struct SidebarRowPress: Equatable, Sendable {
    /// As far as a plate header's or a tab's drag moves before it begins: a hand's click (a trackpad press
    /// that rolls a few points) stays a click.
    static let slop: CGFloat = 8

    /// Where the button went down (the window's space).
    let start: CGPoint
    /// It moved `slop` or more.
    private(set) var dragging = false

    init(at start: CGPoint) { self.start = start }

    /// The pointer is at `point`, the button held. True when this move begins the drag.
    mutating func moved(to point: CGPoint) -> Bool {
        guard !dragging else { return false }
        let (dx, dy) = (point.x - start.x, point.y - start.y)
        dragging = dx * dx + dy * dy >= Self.slop * Self.slop
        return dragging
    }
}

/// Where a workspace dragged onto a workspace row lands: before that row (its upper part) or before the
/// next one, among the rows shown beside it (its group in the sidebar, its runtime). A drop into another
/// group would move it in the catalog and change nothing on screen: it is refused. The Mac's drag and the
/// iPad's alike.
enum WorkspaceDrop {
    /// A point `y` below a row's top is in its upper part: the drop goes before the row.
    static func upper(_ y: CGFloat) -> Bool { y < SidebarMetrics.rowHeight / 2 }

    /// The row under `point` among `rows` (their frames, the window's space), and whether the point is in
    /// its upper part. Nothing outside `list`, the list's visible part: a row scrolled out of it keeps a frame
    /// there, under the header or the footer.
    static func row(at point: CGPoint, rows: [WorkspaceRef: CGRect], list: CGRect) -> (ref: WorkspaceRef, upper: Bool)? {
        guard list.contains(point), let hit = rows.first(where: { $0.value.contains(point) }) else { return nil }
        return (hit.key, upper(point.y - hit.value.minY))
    }

    /// Whether `dragged` let go over `target` (in its upper part or not) lands, and before which workspace
    /// (nil: at the end).
    @MainActor static func destination(_ model: AppModel, target: WorkspaceRef, dragged: WorkspaceRef?,
                                       upper: Bool) -> (allowed: Bool, before: String?) {
        guard let d = dragged else { return (false, nil) }
        let order = model.siblings(target)
        var before: WorkspaceRef? = target
        if !upper, let i = order.firstIndex(of: target) {
            before = i + 1 < order.count ? order[i + 1] : nil
        }
        let allowed = d != target && before != d && order.contains(d) && model.canDropWorkspace(d, before: before)
        return (allowed, before?.workspaceId)
    }
}

/// The workspace rows' drag in one sidebar list, with a pointer (the Mac). The app follows the press
/// itself (`SidebarRowPress`): a press on a row that can move is a click until it moves `slop`, then it is
/// the row's drag. The row follows the pointer (`SidebarRowGhost`); over a row it can land on, a 2 pt line
/// shows where; over a row that refuses it, the not-allowed cursor. Let go over a row that takes it, the
/// catalog moves it (no optimistic reorder: the row stays, ghosted with a spinner, until the catalog moves
/// it); let go anywhere else, or Esc, and the row slides back. Once the drag has begun the window tracks it
/// (`PointerTracking`): the moves, the release, Esc and the window losing the focus come from the
/// application's events, also after the row's own view went away. The targets are the workspace rows the
/// list shows (`frame`, `shown`) in its visible part (`list`).
///
/// Not the system's drag (`onDrag` / `onDrop`): it began after 3 to 4 pt, the row under the pointer refused
/// its own drop and the drag took the release, so a click whose pointer moved a little selected nothing.
@MainActor @Observable final class SidebarRowDrag {
    /// The drop line: at `target`, above it (`before`) or below it.
    struct Line: Equatable, Sendable {
        var target: WorkspaceRef
        var before: Bool
    }

    /// Where the drop line is drawn (nil: nowhere).
    private(set) var line: Line?
    /// The workspace dragged, while its drag is under way.
    @ObservationIgnored private(set) var dragged: WorkspaceRef?
    /// The pointer is over a row that refuses the drop.
    @ObservationIgnored private(set) var refused = false
    /// The list's visible part, in the window's space.
    @ObservationIgnored var list: CGRect = .null
    /// The press under way.
    @ObservationIgnored private var press: SidebarRowPress?
    /// The workspace rows' frames relative to the list, and those not on screen now.
    @ObservationIgnored private var frames: [WorkspaceRef: CGRect] = [:]
    @ObservationIgnored private var hidden: Set<WorkspaceRef> = []
    /// The row the drag is over.
    @ObservationIgnored private var over: WorkspaceRef?
    @ObservationIgnored private weak var model: AppModel?

    /// The drop line at the row of `ref`: above it (true), below it (false), none (nil).
    func line(at ref: WorkspaceRef) -> Bool? { line?.target == ref ? line?.before : nil }

    /// The row of `ref` (row id `rowId`) is laid out at `rect` in the list. Sliding the column moves only `list`.
    func frame(_ ref: WorkspaceRef, _ rect: CGRect, row rowId: String? = nil) {
        frames[ref] = rect
        if let rowId { rowIds[ref] = rowId }
    }
    @ObservationIgnored private var rowIds: [WorkspaceRef: String] = [:]

    /// The rows on screen for a pane's drag (`PanePointerDrag.rowFrames`): the part of each in the list's visible part.
    var paneRows: [PanePointerDrag.Row] {
        targets.compactMap { ref, rect in
            let r = rect.intersection(list)
            guard !r.isNull, !r.isEmpty, let id = rowIds[ref] else { return nil }
            return PanePointerDrag.Row(workspace: ref, rowId: id, frame: r)
        }
    }

    /// The row of `ref` came on screen, or left it (then it takes no drop). Its frame is kept: shown again
    /// where it was (a lazy stack's row after its parent closed and opened), its geometry is not reported again.
    func shown(_ ref: WorkspaceRef, _ on: Bool) {
        if on { hidden.remove(ref) } else { hidden.insert(ref) }
    }

    /// The rows a drop can land on, with their frames.
    var targets: [WorkspaceRef: CGRect] {
        frames.filter { !hidden.contains($0.key) }.mapValues(windowRect)
    }

    private func windowRect(_ rect: CGRect) -> CGRect {
        rect.offsetBy(dx: list.minX, dy: list.minY)
    }

    /// The press on the row of `ref` is at `point`; it went down at `start` (the window's space). The move that
    /// reaches `SidebarRowPress.slop` begins the row's drag; `ghost` draws the row that follows the pointer.
    func changed(_ ref: WorkspaceRef, at point: CGPoint, from start: CGPoint, model: AppModel, ghost: @MainActor () -> AnyView) {
        if press?.start != start { press = SidebarRowPress(at: start) }
        let begins = press?.moved(to: point) == true
        if let d = dragged {
            // Where the window tracks the drag, it sees the moves itself.
            if d == ref, !tracked { moved(to: point) }
            return
        }
        if begins { begin(ref, at: point, from: start, model: model, ghost: ghost) }
    }

    /// The press on the row of `ref` was let go at `point`. True when it was a click: the row is picked.
    func ended(_ ref: WorkspaceRef, at point: CGPoint, from start: CGPoint) -> Bool {
        var p = press.flatMap { $0.start == start ? $0 : nil } ?? SidebarRowPress(at: start)
        _ = p.moved(to: point)
        press = nil
        // Where the window tracks the drag, it saw the release first.
        if dragged == ref, !tracked { release(at: point) }
        return !p.dragging
    }

    /// The list went away: a drag under way ends with nothing sent.
    func cancel() {
        #if os(macOS)
        tracking?.stop(now: true)
        #endif
        if dragged != nil { finish(home: true) }
    }

    private func begin(_ ref: WorkspaceRef, at point: CGPoint, from start: CGPoint, model: AppModel, ghost: @MainActor () -> AnyView) {
        self.model = model
        dragged = ref
        over = nil
        #if os(macOS)
        if let w = track(), let row = frames[ref] {
            self.ghost = SidebarRowGhost(ghost(), row: windowRect(row), start: start, window: w)
        }
        #endif
        moved(to: point)
    }

    private func moved(to point: CGPoint) {
        guard let dragged, let model else { return }
        #if os(macOS)
        ghost?.follow(point)
        #endif
        let hit = WorkspaceDrop.row(at: point, rows: targets, list: list)
        if hit?.ref != over {
            over = hit?.ref
            if let t = over {
                // As each row the system's drag entered logged it: whether it is a row `dragged` moves among.
                let ok = t != dragged && model.siblings(t).contains(dragged)
                DebugFrames.shared.event("drag-validate \(t.workspaceId) dragging=\(dragged.workspaceId) allowed=\(ok)")
            }
        }
        let d = hit.map { WorkspaceDrop.destination(model, target: $0.ref, dragged: dragged, upper: $0.upper) }
        let now = hit.flatMap { h in d?.allowed == true ? Line(target: h.ref, before: h.upper) : nil }
        if now != line { line = now }
        refused = d?.allowed == false
        #if os(macOS)
        (refused ? NSCursor.operationNotAllowed : NSCursor.arrow).set()
        #endif
    }

    private func release(at point: CGPoint) {
        guard let moving = dragged, let model else { return finish(home: true) }
        var taken = false
        if let hit = WorkspaceDrop.row(at: point, rows: targets, list: list) {
            let d = WorkspaceDrop.destination(model, target: hit.ref, dragged: moving, upper: hit.upper)
            DebugFrames.shared.event("drag-drop \(hit.ref.workspaceId) allowed=\(d.allowed) before=\(d.before ?? "end")")
            if d.allowed {
                taken = true
                Task { await model.moveWorkspace(moving, before: d.before) }
            }
        }
        finish(home: !taken)
    }

    /// The drag ends: the line goes; the row slides back unless a row took it (`home`).
    private func finish(home: Bool) {
        dragged = nil
        over = nil
        refused = false
        if line != nil { line = nil }
        #if os(macOS)
        ghost?.end(home: home)
        ghost = nil
        NSCursor.arrow.set()
        #endif
    }

    #if os(macOS)
    @ObservationIgnored private var tracking: PointerTracking?
    @ObservationIgnored private var ghost: SidebarRowGhost?
    private var tracked: Bool { tracking?.active == true }
    /// The window a drag beginning now is tracked in.
    @ObservationIgnored var window: @MainActor () -> NSWindow? = { NSApp?.currentEvent?.window ?? NSApp?.keyWindow }

    /// The window tracks the drag from now on; nil without a window to track it in.
    private func track() -> NSWindow? {
        tracking?.stop(now: true)
        tracking = nil
        guard let w = window() else { return nil }
        tracking = PointerTracking(window: w) { [weak self] event in self?.handle(event) ?? false }
        return w
    }

    /// What the window's tracking saw; true when the event is taken from the views (an Esc that ends the drag).
    func handle(_ event: PointerTracking.Event) -> Bool {
        switch event {
        case .moved(let p):
            moved(to: p)
            return false
        case .released(let p):
            // The row's press, if its row is still there, ends next and finds no click.
            tracking?.stop()
            if dragged != nil { release(at: p) }
            return false
        case .escape:
            // The tracking goes on until the release: the rest of the press begins nothing.
            guard dragged != nil else { return false }
            finish(home: true)
            return true
        case .lost:
            tracking?.stop(now: true)
            if dragged != nil { finish(home: true) }
            return false
        }
    }
    #else
    private var tracked: Bool { false }
    #endif
}

#if os(macOS)
/// The dragged row above everything, following the pointer as the system's drag image did: the row drawn
/// again, translucent, in a borderless window of its own over the app's, so it leaves the sidebar and the
/// window with the pointer. Let go with nothing taken, it slides back to the row (at once with Reduce
/// Motion); a drop taken, it goes.
@MainActor final class SidebarRowGhost {
    static let opacity: CGFloat = 0.75
    static let slideBack: TimeInterval = 0.25

    private let panel: NSPanel
    private weak var window: NSWindow?
    /// The row and where the press went down, in the window's space.
    private let row: CGRect
    private let start: CGPoint

    init?(_ content: AnyView, row: CGRect, start: CGPoint, window: NSWindow) {
        guard let rect = Self.screen(row, in: window) else { return nil }
        self.row = row
        self.start = start
        self.window = window
        let p = NSPanel(contentRect: rect, styleMask: [.borderless, .nonactivatingPanel], backing: .buffered, defer: false)
        p.isOpaque = false
        p.backgroundColor = .clear
        p.hasShadow = false
        p.ignoresMouseEvents = true
        p.isReleasedWhenClosed = false
        p.collectionBehavior = [.transient, .ignoresCycle, .fullScreenAuxiliary]
        p.alphaValue = Self.opacity
        let host = NSHostingView(rootView: content.frame(width: row.width, height: row.height, alignment: .topLeading).yahuiThemeRoot())
        host.sizingOptions = []
        p.contentView = host
        window.addChildWindow(p, ordered: .above)
        panel = p
    }

    /// The pointer is at `point` (the window's space): the row keeps where the press took it.
    func follow(_ point: CGPoint) {
        guard let window, let r = Self.screen(row.offsetBy(dx: point.x - start.x, dy: point.y - start.y), in: window) else { return }
        panel.setFrameOrigin(r.origin)
    }

    func end(home: Bool) {
        let panel = panel
        let parent = window
        let close: @MainActor @Sendable () -> Void = {
            parent?.removeChildWindow(panel)
            panel.orderOut(nil)
        }
        guard home, let window, let back = Self.screen(row, in: window),
              !NSWorkspace.shared.accessibilityDisplayShouldReduceMotion else { return close() }
        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = Self.slideBack
            ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
            panel.animator().setFrame(back, display: true)
        } completionHandler: {
            MainActor.assumeIsolated { close() }
        }
    }

    /// `r` (the window's space: SwiftUI's global frames, top-left in the content view) on the screen.
    static func screen(_ r: CGRect, in window: NSWindow) -> NSRect? {
        guard let cv = window.contentView else { return nil }
        let local = cv.isFlipped ? r : CGRect(x: r.minX, y: cv.bounds.height - r.maxY, width: r.width, height: r.height)
        return window.convertToScreen(cv.convert(local, to: nil))
    }
}
#endif
