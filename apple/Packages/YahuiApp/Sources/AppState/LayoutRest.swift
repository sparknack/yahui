import Foundation

/// Whether the layout is at rest, the one gate a terminal's size passes on its way to the runtime
/// (the tab size a view claims, a gap's ratio).
///
/// Every motion that changes a terminal's laid-out size holds the layout while it runs: an
/// animation for its length, a finger or the pointer until it lets go, the keyboard, a rotation, a
/// window resize, a foldable screen's hinge turning. A size asked for meanwhile waits (`report`; the newest one per owner); once the
/// last hold ends, each waiting report runs once, with the size then. A report compares with what
/// it sent last, so a motion that ends where it started sends nothing. During a motion a terminal
/// is drawn from the grid it has.
///
/// A hold is open (`hold()`: until released or dropped) or timed (`hold(_:for:while:)`: a motion
/// of known length, renewed while its condition holds), so none outlives its motion. A timed hold
/// of a motion is one hold however often it is taken: each new one starts its time again.
///
/// A command that changes the runtime's layout (Herdr's zoom, a split's ratio) waits here too and
/// holds the layout while it is on its way, so it and the size it gives go back to back
/// (`LayoutChange`).
@MainActor public final class LayoutRest {
    /// Runs `body` on the main actor after `delay` (tests run it by hand).
    public typealias Schedule = @MainActor (_ delay: Duration, _ body: @escaping @MainActor () -> Void) -> Void

    /// The app's gate.
    public static let shared = LayoutRest()

    /// How long a measured size stays unchanged before it counts as at rest (the frames of a
    /// motion that sends no end: a window zoomed or tiled, a column dragged).
    public static let settle: Duration = .milliseconds(120)

    /// What a timed hold is for. Taken again while it runs (a size measured on every frame of a
    /// resize, a spring started again), it is one hold whose time starts again.
    public enum Motion: Hashable, Sendable {
        case paneArea, window, keyboard, plates, sidebar, inspector, topInset, pinch, popup, hinge
    }

    private struct Waiting {
        weak var owner: AnyObject?
        var body: @MainActor () -> Void
    }

    private var holds = 0
    /// Timed holds running: the number of the hold that ends each.
    private var timed: [Motion: Int] = [:]
    private var serial = 0
    private var waiting: [Waiting] = []
    private var flushScheduled = false
    private let schedule: Schedule

    public init(schedule: Schedule? = nil) {
        self.schedule = schedule ?? { delay, body in
            Task { @MainActor in
                if delay > .zero { try? await Task.sleep(for: delay) }
                body()
            }
        }
    }

    public var atRest: Bool { holds == 0 }
    /// Holds running (diagnostics).
    public var holdCount: Int { holds }
    /// Reports waiting (diagnostics).
    public var waitingReports: Int { waiting.count }

    /// Holds the layout until the hold is released or dropped.
    public func hold() -> LayoutHold {
        holds += 1
        return LayoutHold(self)
    }

    /// `hold` while `on` (one taken when there is none), released otherwise: the hold of a motion an
    /// object or a view runs, kept in its state.
    public func held(_ hold: LayoutHold?, while on: Bool) -> LayoutHold? {
        if on {
            if let hold, !hold.released { return hold }
            return self.hold()
        }
        hold?.release()
        return nil
    }

    /// Holds the layout for `motion`'s `duration` (an animation's length), and again for as long
    /// while `still` holds when it ends (a pointer button still down). Taken again while it runs, its
    /// time starts again. Nothing for a zero duration (Reduce Motion: nothing animates).
    public func hold(_ motion: Motion, for duration: Duration, while still: (@MainActor () -> Bool)? = nil) {
        guard duration > .zero else { return }
        serial += 1
        if timed[motion] == nil { holds += 1 }
        timed[motion] = serial
        expire(motion, serial, after: duration, still)
    }

    private func expire(_ key: Motion, _ n: Int, after duration: Duration, _ still: (@MainActor () -> Bool)?) {
        schedule(duration) { [weak self] in
            // Taken again since: the newer one ends it.
            guard let self, self.timed[key] == n else { return }
            if let still, still() {
                self.expire(key, n, after: duration, still)
            } else {
                self.timed[key] = nil
                self.end()
            }
        }
    }

    /// Runs `body` on the next turn when the layout is at rest then, else once it comes to rest. A
    /// later report of the same owner replaces one still waiting.
    public func report(_ owner: AnyObject, _ body: @escaping @MainActor () -> Void) {
        waiting.removeAll { $0.owner == nil }
        if let i = waiting.firstIndex(where: { $0.owner === owner }) {
            waiting[i].body = body
        } else {
            waiting.append(Waiting(owner: owner, body: body))
        }
        if atRest { flushSoon() }
    }

    /// Drops `owner`'s waiting report (its view closed).
    public func cancel(_ owner: AnyObject) {
        waiting.removeAll { $0.owner == nil || $0.owner === owner }
    }

    func end() {
        holds = max(0, holds - 1)
        if holds == 0, !waiting.isEmpty { flushSoon() }
    }

    /// On the next turn: a hold taken later in this one (the same layout pass) still counts. The
    /// reports run in the order they were made; one that holds the layout (a command that changes
    /// it, `LayoutChange`) keeps the ones after it waiting until the layout is at rest again.
    private func flushSoon() {
        guard !flushScheduled else { return }
        flushScheduled = true
        schedule(.zero) { [weak self] in
            guard let self else { return }
            self.flushScheduled = false
            // The ones waiting now; a report made by one of them waits for the next turn.
            var due = self.waiting.count
            while due > 0, self.atRest, !self.waiting.isEmpty {
                due -= 1
                let w = self.waiting.removeFirst()
                if w.owner != nil { w.body() }
            }
        }
    }
}

/// An open hold of the layout (`LayoutRest.hold()`): released once, by `release()` or when dropped.
@MainActor public final class LayoutHold {
    private weak var rest: LayoutRest?
    public private(set) var released = false

    init(_ rest: LayoutRest) { self.rest = rest }

    public func release() {
        guard !released else { return }
        released = true
        rest?.end()
    }

    isolated deinit { release() }
}
