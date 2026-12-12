import Foundation

// The network debug sheet's words (the details were one undifferentiated blob; now
// grouped rows: Route, Traffic, Latency, Links, Recent events). Foundation only, so tested with the
// other stores.

/// How a round trip reads: under 50 ms good (green), 50 to under 200 ms fair (yellow), 200 ms and
/// above poor (red); no value or a timeout neutral (secondary grey, always with a word: "—", "timeout").
public enum NetLatencyTone: Equatable, Sendable {
    case good, fair, poor, none

    /// On the whole milliseconds shown ("%.0f ms"), so the colour always agrees with the number.
    public static func of(ms: Double?) -> NetLatencyTone {
        guard let ms, ms.isFinite, ms >= 0 else { return .none }
        let shown = ms.rounded()
        if shown < 50 { return .good }
        if shown < 200 { return .fair }
        return .poor
    }
}

/// One latency value of the sheet: its text and tone.
public struct NetLatencyCell: Equatable, Sendable {
    public var text: String
    public var tone: NetLatencyTone

    public init(text: String, tone: NetLatencyTone) { self.text = text; self.tone = tone }

    /// The last answer (`ms`) and when it came (`at`). An answer older than `staleAfter` means the
    /// probes since (one every 5 s) did not answer: "timeout". No answer at all: "—".
    public static func make(ms: Double?, at: Date? = nil, now: Date = Date(), staleAfter: TimeInterval = 20) -> NetLatencyCell {
        guard let ms, ms.isFinite else { return NetLatencyCell(text: "—", tone: .none) }
        if let at, now.timeIntervalSince(at) > staleAfter { return NetLatencyCell(text: "timeout", tone: .none) }
        return NetLatencyCell(text: String(format: "%.0f ms", ms), tone: NetLatencyTone.of(ms: ms))
    }
}

public enum NetDebugFormat {
    /// An address as `host:port` only: no scheme, user, path, query or fragment (a relay URL carries a
    /// token in its query). No port: the scheme's default (wss/https 443, ws/http 80), else the host
    /// alone. IPv6 literals in brackets. A Unix socket path is "local socket" (paths name users).
    public static func hostPort(_ address: String?) -> String? {
        guard var s = address?.trimmingCharacters(in: .whitespacesAndNewlines), !s.isEmpty else { return nil }
        if s.lowercased().hasPrefix("unix:") { return "local socket" }
        var scheme: String? = nil
        if let r = s.range(of: "://") {
            scheme = s[..<r.lowerBound].lowercased()
            s = String(s[r.upperBound...])
        }
        if let end = s.firstIndex(where: { $0 == "/" || $0 == "?" || $0 == "#" }) { s = String(s[..<end]) }
        if let at = s.lastIndex(of: "@") { s = String(s[s.index(after: at)...]) }
        let host: String
        var port: String? = nil
        if s.hasPrefix("[") {
            guard let close = s.firstIndex(of: "]") else { return nil }
            host = String(s[s.index(after: s.startIndex)..<close])
            let rest = s[s.index(after: close)...]
            if rest.hasPrefix(":") { port = String(rest.dropFirst()) }
        } else if s.filter({ $0 == ":" }).count == 1, let c = s.firstIndex(of: ":") {
            host = String(s[..<c])
            port = String(s[s.index(after: c)...])
        } else {
            host = s
        }
        if let p = port, UInt16(p) == nil { port = nil }
        if port == nil { port = defaultPort(scheme: scheme) }
        guard !host.isEmpty else { return nil }
        let h = host.contains(":") ? "[" + host + "]" : host
        return port.map { h + ":" + $0 } ?? h
    }

    static func defaultPort(scheme: String?) -> String? {
        switch scheme ?? "" {
        case "wss", "https": "443"
        case "ws", "http": "80"
        default: nil
        }
    }

    /// A hub link's kind: Relay, Local socket, the device's own Tailscale node, else the path its address
    /// is on (LAN, Tailscale through the system, …).
    public static func linkKind(route: String?, address: String?) -> String {
        switch route {
        case "relay": return NetPathKind.relay.title
        case "local_socket": return "Local socket"
        case "tailnet": return NetPathKind.tailnet.title
        default: return NetRouteClass.kind(address: address)?.title ?? route?.uppercased() ?? "—"
        }
    }

    /// A route change as one line: "Studio: Tailscale · direct → Relay · via Mac, unreachable 2.4 s ·
    /// 30 ms before, 80 ms after".
    public static func eventText(_ c: NetRouteChange) -> String {
        var t = c.machine + ": " + (c.from ?? "none") + " → " + (c.to ?? "none")
        if let u = c.unreachableMs { t += String(format: ", unreachable %.1f s", Double(u) / 1000) }
        if let b = c.msBefore { t += String(format: " · %.0f ms before", b) }
        if let a = c.msAfter { t += String(format: ", %.0f ms after", a) }
        return t
    }

    /// The recent events: newest first, at most `limit`.
    public static func recentEvents(_ changes: [NetRouteChange], limit: Int = 10) -> [NetRouteChange] {
        Array(changes.sorted { $0.at > $1.at }.prefix(max(0, limit)))
    }
}
