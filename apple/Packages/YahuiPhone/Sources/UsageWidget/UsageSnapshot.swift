import AppState
import Foundation

// The usage widget's data (protocol/account-usage.md › What the client shows): the widget extension cannot hold the
// app's connection, so the app writes the newest account usage reading into the App Group's container each time one
// arrives (`UsageSnapshotFile`) and asks WidgetKit to reload; the widget only reads that file. No credential and no
// network in the extension.

/// The newest account usage reading as the usage widget draws it: per provider (an agent kind read on a machine and
/// shown on this device), its name, the reading's state and time, and its windows per account and quota group.
public struct UsageSnapshot: Codable, Equatable, Sendable {
    /// One window of a reading (`RateLimitWindowInfo`; its quota group is the meter it is in).
    public struct Window: Codable, Equatable, Sendable {
        public var window: String
        public var usedPercent: Double?
        public var resetsAt: Date?
        public var period: TimeInterval?

        public init(window: String, usedPercent: Double?, resetsAt: Date? = nil, period: TimeInterval? = nil) {
            self.window = window; self.usedPercent = usedPercent; self.resetsAt = resetsAt; self.period = period
        }

        var info: RateLimitWindowInfo { RateLimitWindowInfo(window: window, usedPercent: usedPercent, resetsAt: resetsAt, period: period) }
    }

    /// One agent kind's reading.
    public struct Provider: Codable, Equatable, Sendable, Identifiable {
        public var kind: String
        /// As the sources name it.
        public var name: String
        /// The reading's state (`AgentUsageReading.status`: `ok`, `signed_out`, `offline`, …).
        public var status: String
        public var readAt: Date?
        /// One per account and quota group this device shows (`AccountUsageRules.meters`), each its windows in the
        /// reading's order.
        public var meters: [[Window]]

        public init(kind: String, name: String, status: String, readAt: Date?, meters: [[Window]]) {
            self.kind = kind; self.name = name; self.status = status; self.readAt = readAt; self.meters = meters
        }

        public var id: String { kind }
    }

    /// When the app wrote it.
    public var writtenAt: Date
    /// In the settings' order.
    public var providers: [Provider]

    public init(writtenAt: Date, providers: [Provider]) { self.writtenAt = writtenAt; self.providers = providers }

    /// The library's projection as the widget's data: every agent kind with an assignment and a reading that this
    /// device shows (`shown`: `AppPreferences.showsUsage`), its windows without the quota groups this device hides
    /// (`hiddenGroups`: `AppPreferences.hiddenUsageGroups`). An `ok` reading whose every group is hidden is left out.
    public static func make(_ info: AccountUsageInfo, shown: (String) -> Bool, hiddenGroups: Set<String>, now: Date) -> UsageSnapshot {
        var out: [Provider] = []
        for m in AccountUsageRules.meters(info, hidden: hiddenGroups) where shown(m.agentKind) {
            guard let d = m.detail else { continue }
            let windows = m.windows.map { Window(window: $0.window, usedPercent: $0.usedPercent, resetsAt: $0.resetsAt, period: $0.period) }
            if let i = out.firstIndex(where: { $0.kind == m.agentKind }) {
                if !windows.isEmpty { out[i].meters.append(windows) }
            } else {
                out.append(Provider(kind: m.agentKind, name: d.agentName, status: d.status, readAt: d.readAt,
                                    meters: windows.isEmpty ? [] : [windows]))
            }
        }
        return UsageSnapshot(writtenAt: now, providers: out)
    }

    /// The widget gallery's picture before the app has written anything (made up).
    public static func sample(_ now: Date) -> UsageSnapshot {
        UsageSnapshot(writtenAt: now, providers: [
            Provider(kind: "claude", name: "Claude Code", status: "ok", readAt: now, meters: [[
                Window(window: "five_hour", usedPercent: 42, resetsAt: now.addingTimeInterval(2 * 3600 + 600), period: 5 * 3600),
                Window(window: "seven_day", usedPercent: 63, resetsAt: now.addingTimeInterval(3 * 86_400), period: 7 * 86_400)]])])
    }
}

/// The file the app writes and the widget reads, in the App Group's container.
public enum UsageSnapshotFile {
    /// The App Group the app and its widget share: `YahuiAppGroup` of their Info.plist (the `YAHUI_APP_GROUP` build
    /// setting, apple/YahuiPhone/Signing.xcconfig).
    public static var group: String? {
        (Bundle.main.object(forInfoDictionaryKey: "YahuiAppGroup") as? String).flatMap { $0.isEmpty ? nil : $0 }
    }

    /// nil: no App Group (a build without the entitlement).
    public static var url: URL? {
        group.flatMap { FileManager.default.containerURL(forSecurityApplicationGroupIdentifier: $0) }?
            .appendingPathComponent("usage-widget.json")
    }

    public static func write(_ snapshot: UsageSnapshot, to url: URL) throws {
        try JSONEncoder().encode(snapshot).write(to: url, options: .atomic)
    }

    /// nil: no file yet, or one this build cannot read.
    public static func read(_ url: URL) -> UsageSnapshot? {
        (try? Data(contentsOf: url)).flatMap { try? JSONDecoder().decode(UsageSnapshot.self, from: $0) }
    }
}
