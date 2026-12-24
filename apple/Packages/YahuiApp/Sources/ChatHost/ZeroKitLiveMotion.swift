import CoreGraphics

/// What the last frame drew that changes with time, so the canvas asks for frames only while something moving can be
/// seen.
///
/// - An element that moves every frame (a spinner, the waiting dots, the streaming cursor) keeps frames coming while
///   it is drawn inside the viewport.
/// - An elapsed-time label asks for one frame a second while it is drawn.
/// - A live step's roll runs while its row is drawn; elsewhere it ends at once.
/// - A row's grow and fade-in run while the row is drawn; elsewhere they end at once.
/// - A live row's card opening or closing (`ZeroKitLiveRowOpening`) runs until it is there: the dock is always in view.
///
/// When nothing that moves is drawn (it is scrolled out of view, it finished, or the canvas is not on screen) the
/// canvas draws nothing until the content or the scroll position changes.
struct ZeroKitLiveMotion: Equatable {
    struct Drawn: Equatable {
        var everyFrame = false
        var everySecond = false
        var liveStepRows: Set<String> = []
        /// The first and last row index the frame drew (rows in the draw margin included).
        var rows: ClosedRange<Int>?
    }

    /// What the frame being built draws.
    private var building = Drawn()
    /// What the last built frame drew.
    private(set) var shown = Drawn()

    mutating func beginFrame() {
        building = Drawn()
    }

    mutating func endFrame() {
        shown = building
    }

    /// An element that changes every frame, drawn at `rect` inside `clip`.
    mutating func drewEveryFrame(_ rect: CGRect, clip: CGRect, opacity: Float) {
        if Self.isSeen(rect, clip: clip, opacity: opacity) { building.everyFrame = true }
    }

    /// A label that changes once a second, drawn at `rect` inside `clip`.
    mutating func drewEverySecond(_ rect: CGRect, clip: CGRect, opacity: Float) {
        if Self.isSeen(rect, clip: clip, opacity: opacity) { building.everySecond = true }
    }

    /// The live step slot of `row`, drawn at `rect` inside `clip`.
    mutating func drewLiveStep(row: String, _ rect: CGRect, clip: CGRect, opacity: Float) {
        if Self.isSeen(rect, clip: clip, opacity: opacity) { building.liveStepRows.insert(row) }
    }

    /// The row at `index` was drawn.
    mutating func drewRow(at index: Int) {
        if let r = building.rows {
            building.rows = min(r.lowerBound, index)...max(r.upperBound, index)
        } else {
            building.rows = index...index
        }
    }

    static func isSeen(_ rect: CGRect, clip: CGRect, opacity: Float) -> Bool {
        opacity > 0.01 && rect.intersects(clip)
    }
}
