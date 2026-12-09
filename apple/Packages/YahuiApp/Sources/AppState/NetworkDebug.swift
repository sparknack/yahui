import Foundation
import Observation

// Network Debug (docs/02-gateway/02.04): the window's state. The Rust core
// measures application bytes on every link and reports them per purpose;
// this file decodes the report (`yahui_client::network::ClientNetwork`,
// protocol/network-debug.md), turns it into dense table rows and owns the
// feed's lifecycle (polling only while the window is open and not paused).
// Foundation only, so it is tested on Linux with the other stores.
//
// "Hide Network Debug's own traffic" (default on) leaves the `debug`
// purpose out of every number (totals, rates, latency, breakdowns) on
// every link: the core counts the window's own requests and updates in
// that purpose where they are written and read, so nothing is estimated.

// MARK: - Feed seam

/// A pull feed of reports (over YahuiKit's `NetworkDebugFeed` in the app).
public protocol NetworkDebugStream: AnyObject, Sendable {
    /// The next report as JSON; nil once closed.
    func next() async -> String?
    /// Zeroes every counter (this app's, each hub's and its sources').
    func reset() async throws
    func close()
}

/// A client that can open Network Debug (the live client; the stores'
/// `ClientAPI` is unchanged).
public protocol NetworkDebugSource: AnyObject, Sendable {
    func openNetworkDebug(intervalMs: UInt32) -> any NetworkDebugStream
}

/// A stream that has ended (a client that cannot report).
public final class ClosedNetworkDebugStream: NetworkDebugStream {
    public init() {}
    public func next() async -> String? { nil }
    public func reset() async throws {}
    public func close() {}
}

// MARK: - Report (decoded with `.convertFromSnakeCase`)

public struct NetFlow: Decodable, Equatable, Sendable {
    public var bytes: UInt64
    public var messages: UInt64
    public init(bytes: UInt64 = 0, messages: UInt64 = 0) { self.bytes = bytes; self.messages = messages }
}

public struct NetWindow: Decodable, Equatable, Sendable {
    public var window: UInt32
    /// Complete seconds covered (less than `window` on a young link).
    public var secs: UInt32
    public var inbound: NetFlow
    public var out: NetFlow
    enum CodingKeys: String, CodingKey { case window, secs, inbound = "in", out }
}

public struct NetLatency: Decodable, Equatable, Sendable {
    public var count, errors, avgUs, p50Us, p95Us, maxUs, lastUs: UInt64
}

public struct NetPurposeTraffic: Decodable, Equatable, Sendable {
    public var purpose: String
    public var inbound: NetFlow
    public var out: NetFlow
    public var recent: [NetWindow]
    public var requests: NetLatency?
    enum CodingKeys: String, CodingKey { case purpose, inbound = "in", out, recent, requests }
}

public struct NetTraffic: Decodable, Equatable, Sendable {
    public var ageMs: UInt64
    /// `round_trip`, `handling`, `call` or `none`.
    public var latency: String
    public var purposes: [NetPurposeTraffic]
}

public struct NetCoverage: Decodable, Equatable, Sendable {
    public var note: String
    public var measured: [String]
    public var excluded: [String]
}

public struct NetProcess: Decodable, Equatable, Sendable {
    public var role: String
    public var processId: String
    public var uptimeMs: UInt64
}

public struct NetHubClient: Decodable, Equatable, Sendable {
    public var id: String
    public var deviceId: String
    public var route: String
    public var requester: Bool
    public var connectedMs: UInt64
    public var traffic: NetTraffic
}

public struct NetSourceConnection: Decodable, Equatable, Sendable {
    public var id: String
    public var thisLink: Bool
    public var connectedMs: UInt64
    public var traffic: NetTraffic
}

public struct NetSource: Decodable, Equatable, Sendable {
    public var process: NetProcess
    public var machineId: String
    public var connections: [NetSourceConnection]
    public var herdr: NetTraffic
}

public struct NetHubSource: Decodable, Equatable, Sendable {
    public var key: String
    public var label: String
    public var machineId: String?
    public var transport: String
    public var connection: String
    public var lastError: String?
    public var traffic: NetTraffic
    public var source: NetSource?
    public var sourceError: String?
}

public struct NetHubReport: Decodable, Equatable, Sendable {
    public var process: NetProcess
    public var clients: [NetHubClient]
    public var sources: [NetHubSource]
}

public struct NetHub: Decodable, Equatable, Sendable {
    public var index: UInt32
    public var gatewayId: String
    public var route: String
    public var connected: Bool
    public var lastError: String?
    public var traffic: NetTraffic
    public var hub: NetHubReport?
    public var hubAgeMs: UInt64?
    public var hubError: String?
}

public struct NetReport: Decodable, Equatable, Sendable {
    public var takenAtUnixMs: UInt64
    public var coverage: NetCoverage
    public var hubs: [NetHub]

    public static func decode(_ json: String) throws -> NetReport {
        let d = JSONDecoder()
        d.keyDecodingStrategy = .convertFromSnakeCase
        return try d.decode(NetReport.self, from: Data(json.utf8))
    }
}

// MARK: - Rows

/// What traffic is for (the core's `Purpose`), in display order.
public enum NetPurpose: String, CaseIterable, Sendable {
    case catalog, agent, terminalOutput = "terminal_output", terminalInput = "terminal_input"
    case screen, management, other, debug

    public var title: String { NetStrings.t("network.purpose.\(rawValue)") }
    /// Display order of an unknown purpose: after the known ones.
    static func order(_ raw: String) -> Int { allCases.firstIndex { $0.rawValue == raw } ?? allCases.count }
}

/// Traffic figures of a row (a link, or one purpose of it).
public struct NetFigures: Equatable, Sendable {
    /// Bytes per second over the last 1 s, 10 s, 60 s (nil: no complete second yet).
    public var rateIn: [Double?] = [nil, nil, nil]
    public var rateOut: [Double?] = [nil, nil, nil]
    public var totalIn = NetFlow()
    public var totalOut = NetFlow()
    public var requests: UInt64 = 0
    public var errors: UInt64 = 0
    /// Mean over all requests; p50/p95 over the purpose's recent ones (for a
    /// link: the worst p95 of its purposes), in milliseconds.
    public var avgMs: Double?
    public var p50Ms: Double?
    public var p95Ms: Double?

    public init() {}

    /// The figures of `purposes` together.
    init(_ purposes: [NetPurposeTraffic]) {
        var weighted: UInt64 = 0
        for p in purposes {
            totalIn.bytes += p.inbound.bytes; totalIn.messages += p.inbound.messages
            totalOut.bytes += p.out.bytes; totalOut.messages += p.out.messages
            for (i, w) in p.recent.prefix(3).enumerated() where w.secs > 0 {
                rateIn[i] = (rateIn[i] ?? 0) + Double(w.inbound.bytes) / Double(w.secs)
                rateOut[i] = (rateOut[i] ?? 0) + Double(w.out.bytes) / Double(w.secs)
            }
            if let r = p.requests, r.count > 0 {
                requests += r.count
                errors += r.errors
                weighted += r.avgUs * r.count
                p95Ms = max(p95Ms ?? 0, Double(r.p95Us) / 1000)
                if purposes.count == 1 { p50Ms = Double(r.p50Us) / 1000 }
            }
        }
        if requests > 0 { avgMs = Double(weighted) / Double(requests) / 1000 }
    }
}

public struct NetPurposeRow: Identifiable, Equatable, Sendable {
    public var id: String { purpose }
    public var purpose: String
    public var title: String
    public var figures: NetFigures
}

public struct NetLinkRow: Identifiable, Equatable, Sendable {
    public var id: String
    public var title: String
    /// Who measured it and what its latency means.
    public var detail: String
    /// False: local, not network (source ↔ Herdr).
    public var network: Bool
    public var figures: NetFigures
    public var purposes: [NetPurposeRow]
}

public struct NetSection: Identifiable, Equatable, Sendable {
    public enum Health: Equatable, Sendable { case ok, warning, down }
    public var id: String
    public var title: String
    /// Route and state, e.g. "ssh · online".
    public var subtitle: String
    public var health: Health
    public var note: String?
    public var links: [NetLinkRow]
}

// MARK: - Model

/// The Network Debug window's state (one per window).
@MainActor @Observable public final class NetworkDebugModel {
    public enum Status: Equatable, Sendable {
        case idle
        case waiting
        case live
        case paused
        case unavailable
        case failed(String)
    }

    /// Leave Network Debug's own traffic out of every number (default on).
    public var hideOwnTraffic = true { didSet { rebuild() } }
    public private(set) var status: Status = .idle
    public private(set) var report: NetReport?
    public private(set) var sections: [NetSection] = []
    /// When the shown report was taken.
    public private(set) var updatedAt: Date?
    public private(set) var resetting = false

    public let intervalMs: UInt32
    @ObservationIgnored private var source: (any NetworkDebugSource)?
    @ObservationIgnored private var feed: (any NetworkDebugStream)?
    @ObservationIgnored private var task: Task<Void, Never>?

    public init(intervalMs: UInt32 = 1000) { self.intervalMs = intervalMs }

    /// The model of the Network Debug window while it is shown (the walkthrough reads it; nil when closed).
    public static weak var shown: NetworkDebugModel?

    public var paused: Bool { status == .paused }
    public var coverage: NetCoverage? { report?.coverage }

    /// The window opened (or the client changed): open a feed and apply its
    /// reports. nil: the client cannot report (the window says so).
    public func start(source: (any NetworkDebugSource)?) {
        stopFeed()
        self.source = source
        guard let source else { status = .unavailable; return }
        status = .waiting
        let feed = source.openNetworkDebug(intervalMs: intervalMs)
        self.feed = feed
        task = Task { [weak self] in
            while let json = await feed.next() {
                guard let self, !Task.isCancelled else { return }
                self.apply(json: json)
            }
        }
    }

    /// The window closed: the feed is closed, nothing is polled.
    public func stop() {
        stopFeed()
        source = nil
        status = .idle
    }

    /// Pause keeps the shown numbers and closes the feed (no polling while
    /// paused); resume opens a new one.
    public func setPaused(_ paused: Bool) {
        if paused {
            guard status != .paused, source != nil else { return }
            stopFeed()
            status = .paused
        } else if status == .paused, let s = source {
            start(source: s)
        }
    }

    public func reset() async {
        guard let feed else { return }
        resetting = true
        defer { resetting = false }
        do { try await feed.reset() } catch { status = .failed("\(error)") }
    }

    private func stopFeed() {
        task?.cancel()
        task = nil
        feed?.close()
        feed = nil
    }

    public func apply(json: String) {
        do {
            apply(try NetReport.decode(json))
        } catch {
            status = .failed(NetStrings.t("network.status.unreadable", "\(error)"))
        }
    }

    public func apply(_ report: NetReport) {
        self.report = report
        updatedAt = Date(timeIntervalSince1970: Double(report.takenAtUnixMs) / 1000)
        if status != .paused { status = .live }
        rebuild()
    }

    private func rebuild() {
        sections = report.map { NetworkDebugRows.sections($0, hideOwn: hideOwnTraffic) } ?? []
    }

    /// Everything shown, as plain text (Copy as Text).
    public func copyText() -> String {
        NetworkDebugRows.text(sections: sections, coverage: report?.coverage, hideOwn: hideOwnTraffic, updatedAt: updatedAt)
    }
}

// MARK: - Building rows

public enum NetworkDebugRows {
    /// The sections of a report: per hub, the app's link to it; then per
    /// machine, the hub's link to its source and the source's link to Herdr.
    public static func sections(_ r: NetReport, hideOwn: Bool) -> [NetSection] {
        var out: [NetSection] = []
        let manyHubs = r.hubs.count > 1
        for h in r.hubs {
            let hubName = manyHubs ? NetStrings.t("network.hub.named", h.gatewayId) : NetStrings.t("network.hub")
            var links = [link(id: "hub\(h.index).app", title: NetStrings.t("network.link.appHub"),
                              detail: NetStrings.t("network.measuredBy.app"), traffic: h.traffic, network: true, hideOwn: hideOwn)]
            if let me = h.hub?.clients.first(where: \.requester) {
                links.append(link(id: "hub\(h.index).hubview", title: NetStrings.t("network.link.appHub"),
                                  detail: NetStrings.t("network.measuredBy.hub"), traffic: me.traffic, network: true, hideOwn: hideOwn))
            }
            for c in h.hub?.clients ?? [] where !c.requester {
                links.append(link(id: "hub\(h.index).client.\(c.id)",
                                  title: NetStrings.t("network.link.device", c.deviceId, routeName(c.route)),
                                  detail: NetStrings.t("network.measuredBy.hub"), traffic: c.traffic, network: true, hideOwn: hideOwn))
            }
            let note = h.hubError ?? (h.connected ? nil : h.lastError ?? NetStrings.t("network.state.disconnected"))
            out.append(NetSection(id: "hub\(h.index)", title: NetStrings.t("network.section.app", hubName),
                                  subtitle: [routeName(h.route), h.connected ? NetStrings.t("network.state.connected") : NetStrings.t("network.state.disconnected")].joined(separator: " · "),
                                  health: h.connected ? (h.hubError == nil ? .ok : .warning) : .down, note: note, links: links))
            for s in h.hub?.sources ?? [] {
                var links = [link(id: "hub\(h.index).src.\(s.key).hub", title: NetStrings.t("network.link.hubSource"),
                                  detail: NetStrings.t("network.measuredBy.hub"), traffic: s.traffic, network: true, hideOwn: hideOwn)]
                if let src = s.source {
                    for c in src.connections {
                        let title = c.thisLink ? NetStrings.t("network.link.hubSource") : NetStrings.t("network.link.otherConnection", c.id)
                        links.append(link(id: "hub\(h.index).src.\(s.key).conn.\(c.id)", title: title,
                                          detail: NetStrings.t("network.measuredBy.source"), traffic: c.traffic, network: true, hideOwn: hideOwn))
                    }
                    links.append(link(id: "hub\(h.index).src.\(s.key).herdr", title: NetStrings.t("network.link.herdr"),
                                      detail: NetStrings.t("network.measuredBy.herdr"), traffic: src.herdr, network: false, hideOwn: hideOwn))
                }
                let online = s.connection == "online"
                out.append(NetSection(id: "hub\(h.index).src.\(s.key)", title: s.label,
                                      subtitle: [transportName(s.transport), s.connection].joined(separator: " · "),
                                      health: online ? (s.sourceError == nil ? .ok : .warning) : .down,
                                      note: s.sourceError ?? (online ? nil : s.lastError), links: links))
            }
        }
        return out
    }

    static func link(id: String, title: String, detail: String, traffic: NetTraffic, network: Bool, hideOwn: Bool) -> NetLinkRow {
        let shown = traffic.purposes
            .filter { !(hideOwn && $0.purpose == NetPurpose.debug.rawValue) }
            .sorted { NetPurpose.order($0.purpose) < NetPurpose.order($1.purpose) }
        let latency = NetStrings.t("network.latency.\(traffic.latency)")
        return NetLinkRow(id: id, title: title, detail: detail.isEmpty ? latency : "\(detail) · \(latency)", network: network,
                          figures: NetFigures(shown),
                          purposes: shown.map {
                              NetPurposeRow(purpose: $0.purpose, title: NetPurpose(rawValue: $0.purpose)?.title ?? $0.purpose,
                                            figures: NetFigures([$0]))
                          })
    }

    static func routeName(_ r: String) -> String {
        switch r {
        case "local_socket": NetStrings.t("network.route.localSocket")
        case "tls": NetStrings.t("network.route.tls")
        default: r
        }
    }

    static func transportName(_ t: String) -> String {
        switch t {
        case "local": NetStrings.t("network.transport.local")
        case "ssh": NetStrings.t("network.transport.ssh")
        default: t
        }
    }

    /// The text of Copy as Text: every section, link and purpose.
    public static func text(sections: [NetSection], coverage: NetCoverage?, hideOwn: Bool, updatedAt: Date?) -> String {
        var lines = [NetStrings.t("network.title")]
        if let updatedAt { lines.append(ISO8601DateFormatter().string(from: updatedAt)) }
        lines.append(coverage?.note ?? NetStrings.t("network.coverage.short"))
        lines.append(NetStrings.t(hideOwn ? "network.ownHidden" : "network.ownShown"))
        let header = [NetStrings.t("network.col.link"), "↓1s", "↑1s", "↓10s", "↑10s", "↓60s", "↑60s",
                      NetStrings.t("network.col.totalIn"), NetStrings.t("network.col.totalOut"), NetStrings.t("network.col.messages"),
                      NetStrings.t("network.col.requests"), "avg", "p50", "p95"].joined(separator: "\t")
        for s in sections {
            lines.append("")
            lines.append("\(s.title) (\(s.subtitle))" + (s.note.map { " — \($0)" } ?? ""))
            lines.append(header)
            for l in s.links {
                lines.append(row("\(l.title) [\(l.detail)]", l.figures))
                for p in l.purposes { lines.append(row("  \(p.title)", p.figures)) }
            }
        }
        if let coverage {
            lines.append("")
            lines.append(NetStrings.t("network.coverage.measured"))
            lines.append(contentsOf: coverage.measured.map { "- \($0)" })
            lines.append(NetStrings.t("network.coverage.excluded"))
            lines.append(contentsOf: coverage.excluded.map { "- \($0)" })
        }
        return lines.joined(separator: "\n") + "\n"
    }

    static func row(_ name: String, _ f: NetFigures) -> String {
        var cols = [name]
        for i in 0..<3 { cols.append(NetFormat.rate(f.rateIn[i])); cols.append(NetFormat.rate(f.rateOut[i])) }
        cols += [NetFormat.bytes(f.totalIn.bytes), NetFormat.bytes(f.totalOut.bytes),
                 "\(f.totalIn.messages)/\(f.totalOut.messages)",
                 f.requests == 0 ? "–" : (f.errors > 0 ? "\(f.requests) (\(f.errors) err)" : "\(f.requests)"),
                 NetFormat.ms(f.avgMs), NetFormat.ms(f.p50Ms), NetFormat.ms(f.p95Ms)]
        return cols.joined(separator: "\t")
    }
}

// MARK: - Formatting

public enum NetFormat {
    /// "0 B", "512 B", "1.5 KB", "2.3 MB", "1.1 GB" (1 KB = 1024 B).
    public static func bytes(_ n: UInt64) -> String {
        let units = ["B", "KB", "MB", "GB", "TB"]
        var v = Double(n), u = 0
        while v >= 1024, u < units.count - 1 { v /= 1024; u += 1 }
        if u == 0 { return "\(n) B" }
        return String(format: v < 10 ? "%.1f" : "%.0f", v) + " " + units[u]
    }

    /// "1.5 KB/s"; "–" when unknown.
    public static func rate(_ bps: Double?) -> String {
        guard let bps else { return "–" }
        return bytes(UInt64(bps.rounded())) + "/s"
    }

    /// "0.42 ms", "12 ms", "1.2 s"; "–" when unknown.
    public static func ms(_ v: Double?) -> String {
        guard let v else { return "–" }
        if v >= 1000 { return String(format: "%.1f s", v / 1000) }
        return String(format: v < 10 ? "%.2f ms" : "%.0f ms", v)
    }
}

// MARK: - Strings

/// The Network Debug window's strings, keyed like `L10n`
/// (`network.object.element`). Kept apart from `L10n.table` so this window
/// merges without touching the shared table; they can move there later.
public enum NetStrings {
    public static let table: [String: String] = [
        "network.title": "Network Debug",
        "network.hub": "Hub",
        "network.hub.named": "Hub %@",
        "network.section.app": "This app ↔ %@",
        "network.link.appHub": "App ↔ Hub",
        "network.link.device": "Device %@ (%@)",
        "network.link.hubSource": "Hub ↔ Source",
        "network.link.otherConnection": "Other connection %@",
        "network.link.herdr": "Source ↔ Herdr (local, not network)",
        "network.measuredBy.app": "measured by this app",
        "network.measuredBy.hub": "measured by the hub",
        "network.measuredBy.source": "measured by the source",
        "network.measuredBy.herdr": "measured by the source at the backend",
        "network.latency.round_trip": "latency: round trip",
        "network.latency.handling": "latency: handling time",
        "network.latency.call": "latency: call time",
        "network.latency.none": "no latency on this side",
        "network.route.localSocket": "local socket",
        "network.route.tls": "TLS",
        "network.transport.local": "local bridge",
        "network.transport.ssh": "ssh",
        "network.state.connected": "connected",
        "network.state.disconnected": "disconnected",
        "network.purpose.catalog": "Catalog",
        "network.purpose.agent": "Chat / agent items",
        "network.purpose.terminal_output": "Terminal output",
        "network.purpose.terminal_input": "Terminal input",
        "network.purpose.screen": "Screen reads / agent state",
        "network.purpose.management": "Management",
        "network.purpose.other": "Heartbeats / other",
        "network.purpose.debug": "Network Debug (own)",
        "network.hideOwn": "Hide Network Debug's own traffic",
        "network.ownHidden": "Network Debug's own traffic is hidden from every number.",
        "network.ownShown": "Network Debug's own traffic is included and shown as its own category.",
        "network.pause": "Pause",
        "network.resume": "Resume",
        "network.reset": "Reset Counters",
        "network.copy": "Copy as Text",
        "network.status.waiting": "Waiting for the first report…",
        "network.status.live": "Live · updated %@",
        "network.status.paused": "Paused",
        "network.status.unavailable": "Not connected",
        "network.status.unreadable": "Unreadable report: %@",
        "network.coverage.short": "Application bytes, not OS network usage.",
        "network.coverage.measured": "Measured:",
        "network.coverage.excluded": "Not measured:",
        "network.coverage.details": "What is measured",
        "network.col.link": "Link",
        "network.col.now": "Now (1 s)",
        "network.col.tenSeconds": "10 s",
        "network.col.minute": "60 s",
        "network.col.totalIn": "Total ↓",
        "network.col.totalOut": "Total ↑",
        "network.col.messages": "Msgs ↓/↑",
        "network.col.requests": "Requests",
        "network.col.latency": "avg / p95",
        "network.empty": "No report yet"
    ]

    public static func t(_ key: String, _ args: Any...) -> String {
        guard let template = table[key] else { return key }
        var out = "", rest = Substring(template), i = 0
        while let r = rest.range(of: "%@") {
            out += rest[rest.startIndex..<r.lowerBound]
            out += i < args.count ? "\(args[i])" : ""
            i += 1
            rest = rest[r.upperBound...]
        }
        return out + rest
    }
}
