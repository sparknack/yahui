import Foundation
#if canImport(os)
import os
#endif

/// Performance probes: view body counters and signpost
/// intervals. Counters exist in debug builds only and count only while
/// `enabled` (a performance run or a test turns them on); signposts are
/// os_signpost intervals (`xctrace` shows them) in every build, nearly free
/// while no tool records. Main thread only.
public enum PerfProbe {
    #if DEBUG
    /// Counting on (off by default: the counters cost a dictionary write per body).
    nonisolated(unsafe) public static var enabled = false
    nonisolated(unsafe) private static var counts: [String: Int] = [:]

    /// One evaluation of `name` (a view's body, a derived collection rebuilt).
    @inline(__always) public static func count(_ name: String) {
        guard enabled else { return }
        counts[name, default: 0] += 1
    }

    nonisolated(unsafe) private static var times: [String: Double] = [:]

    /// Milliseconds spent in `name` (an `interval`, while counting).
    static func add(_ name: String, ms: Double) {
        guard enabled else { return }
        times[name, default: 0] += ms
    }

    public static func snapshot() -> [String: Int] { counts }
    public static func timesSnapshot() -> [String: Double] { times }
    public static func reset() { counts = [:]; times = [:] }
    #else
    @inline(__always) public static func count(_ name: String) {}
    #endif

    #if canImport(os)
    public static let signposter = OSSignposter(subsystem: "local.yahui.mac", category: .pointsOfInterest)
    #endif

    /// Runs `work` inside a signpost interval named `name`.
    @inline(__always) public static func interval<T>(_ name: StaticString, _ work: () throws -> T) rethrows -> T {
        #if canImport(os)
        let state = signposter.beginInterval(name)
        defer { signposter.endInterval(name, state) }
        #endif
        #if DEBUG
        if enabled {
            let t0 = DispatchTime.now().uptimeNanoseconds
            defer { add("\(name)", ms: Double(DispatchTime.now().uptimeNanoseconds - t0) / 1e6) }
            return try work()
        }
        #endif
        return try work()
    }

    /// A point in time (an action the driver started).
    @inline(__always) public static func event(_ name: StaticString) {
        #if canImport(os)
        signposter.emitEvent(name)
        #endif
    }
}
