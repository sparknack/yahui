import Foundation
import Observation

/// One divider drag (the file viewer's width, a gap between plates): the
/// value follows the pointer 1:1 from where the drag started, clamped. The
/// pointer is measured in a space that does not move with the divider (the
/// window's), so the divider moving under the pointer is no feedback; the
/// value committed on release is the last one shown (`value`).
public struct DividerDrag: Equatable, Sendable {
    public let startValue: Double
    public let startPointer: Double
    /// Value per point of pointer travel: 1 grows with x/y, -1 shrinks
    /// (a panel on the right), 1/extent for a ratio.
    public let scale: Double
    public let range: ClosedRange<Double>
    public private(set) var value: Double

    public init(value: Double, pointer: Double, scale: Double = 1, range: ClosedRange<Double>) {
        startValue = value; startPointer = pointer; self.scale = scale; self.range = range
        self.value = min(range.upperBound, max(range.lowerBound, value))
    }

    @discardableResult
    public mutating func move(to pointer: Double) -> Double {
        value = min(range.upperBound, max(range.lowerBound, startValue + (pointer - startPointer) * scale))
        return value
    }
}

/// Dragging a gap between plates: a local preview of the ratio while
/// the drag lasts, `layout.set_ratio` trailing-debounced (one in flight, the
/// newest value next). After the release the preview stays until the
/// catalog reports the released ratio (an older catalog echo is not drawn)
/// or `settle` passes; the displayed ratio is the catalog's otherwise, so a
/// refused ratio goes back to it then.
@MainActor @Observable public final class RatioDrag {
    public struct Preview: Equatable, Sendable {
        public var tabId: String
        public var path: [SplitStep]
        public var ratio: Double
    }

    public private(set) var preview: Preview?
    /// Commands sent (diagnostics, tests).
    public private(set) var sent = 0
    @ObservationIgnored private var debounce: Task<Void, Never>?
    @ObservationIgnored private var inFlight = false
    @ObservationIgnored private var queued: Preview?
    @ObservationIgnored private var ended = false
    @ObservationIgnored private let send: @MainActor (Preview) async -> Void
    @ObservationIgnored private var settling: Task<Void, Never>?
    @ObservationIgnored let delay: Duration
    @ObservationIgnored let settle: Duration

    public init(delay: Duration = .milliseconds(200), settle: Duration = .seconds(2),
                send: @escaping @MainActor (Preview) async -> Void) {
        self.delay = delay
        self.settle = settle
        self.send = send
    }

    /// The ratio to draw for a split: the preview while dragging it and
    /// until the catalog has the released ratio, else the catalog's.
    public func ratio(tabId: String, path: [SplitStep], catalog: Double) -> Double {
        if let p = preview, p.tabId == tabId, p.path == path {
            // The command rounds to 0.001: that echo is the released ratio.
            if ended, abs(catalog - p.ratio) < 0.002 { return catalog }
            return p.ratio
        }
        return catalog
    }

    public func changed(tabId: String, path: [SplitStep], ratio: Double) {
        ended = false
        settling?.cancel()
        let p = Preview(tabId: tabId, path: path, ratio: min(0.95, max(0.05, ratio)))
        preview = p
        debounce?.cancel()
        debounce = Task { [delay] in
            try? await Task.sleep(for: delay)
            if Task.isCancelled { return }
            self.submit(p)
        }
    }

    public func ended(tabId: String, path: [SplitStep], ratio: Double) {
        debounce?.cancel()
        settling?.cancel()
        let p = Preview(tabId: tabId, path: path, ratio: min(0.95, max(0.05, ratio)))
        preview = p
        ended = true
        submit(p)
    }

    /// Esc during a drag: back to the catalog's ratio, nothing sent.
    public func cancel() {
        debounce?.cancel()
        settling?.cancel()
        queued = nil
        preview = nil
    }

    private func submit(_ p: Preview) {
        guard !inFlight else { queued = p; return }
        inFlight = true
        sent += 1
        Task {
            await send(p)
            inFlight = false
            if let next = queued, next != p {
                queued = nil
                submit(next)
            } else {
                queued = nil
                // The catalog may still hold an older ratio (its echo of the
                // new one comes later): keep the released ratio drawn until
                // `ratio(...)` sees it there, and drop the preview after
                // `settle` (a refused command: its toast says so).
                if ended {
                    settling?.cancel()
                    settling = Task { [settle] in
                        try? await Task.sleep(for: settle)
                        if Task.isCancelled { return }
                        self.preview = nil
                    }
                }
            }
        }
    }
}
