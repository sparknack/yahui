import Foundation
import Observation

/// When this device last showed each workspace, one input of the Recent list (the Mac sidebar's
/// Recent filter, Recent in the phone's Needs you tab; `AppModel.recentWorkspaces`). Kept in this
/// device's preferences, so a workspace just shown is recent at once, and on a machine whose source
/// keeps no times it is the only input. Each visit is also told to the client (`send`), which tells
/// the workspace's machine; the machine's time reaches every device. Only the last 24 hours are
/// kept: older visits are dropped when read and when the next visit is written.
@MainActor @Observable public final class WorkspaceVisits {
    struct Visit: Codable, Equatable {
        var workspace: WorkspaceRef
        var at: Date
    }

    public static let key = "yahui.workspaceVisits"
    /// How long a visit keeps a workspace in Recent.
    nonisolated public static let window: TimeInterval = 24 * 60 * 60

    /// The last visit of each workspace (older ones may remain until the next write).
    private var visits: [WorkspaceRef: Date]
    @ObservationIgnored private let storage: PreferenceStorage
    @ObservationIgnored let now: () -> Date
    /// Tells the client that a workspace is shown (`ClientAPI.workspaceShown`): set by the model.
    @ObservationIgnored var send: ((WorkspaceRef) -> Void)?

    public init(storage: PreferenceStorage, now: @escaping () -> Date = Date.init) {
        self.storage = storage
        self.now = now
        let saved = storage.load([Visit].self, forKey: Self.key) ?? []
        visits = Dictionary(saved.map { ($0.workspace, $0.at) }, uniquingKeysWith: max)
    }

    /// `workspace` is the one shown on this device now (a window's or the pane screen's; never a
    /// preload or a peek).
    public func visit(_ workspace: WorkspaceRef) {
        let t = now()
        var next = visits.filter { Self.fresh($0.value, at: t) }
        next[workspace] = t
        visits = next
        let saved = next.map { Visit(workspace: $0.key, at: $0.value) }
            .sorted { ($0.at, $0.workspace.machineId, $0.workspace.workspaceId) > ($1.at, $1.workspace.machineId, $1.workspace.workspaceId) }
        storage.save(saved, forKey: Self.key)
        send?(workspace)
    }

    /// The workspaces shown on this device in the last 24 hours.
    public var recent: Set<WorkspaceRef> { Set(times.keys) }

    /// When this device showed each workspace, within the last 24 hours.
    public var times: [WorkspaceRef: Date] {
        let t = now()
        return visits.filter { Self.fresh($0.value, at: t) }
    }

    /// When `workspace` was last shown here, within the last 24 hours.
    public func lastVisit(_ workspace: WorkspaceRef) -> Date? {
        visits[workspace].flatMap { Self.fresh($0, at: now()) ? $0 : nil }
    }

    nonisolated static func fresh(_ visit: Date, at t: Date) -> Bool { t.timeIntervalSince(visit) < window }
}

extension AppModel {
    /// Recent (the Mac sidebar's filter, Recent in the phone's Needs you tab): the workspaces shown in
    /// the last 24 hours on any device, the client's projection of each machine's times and this
    /// device's visits. Reads the visits and each watched machine's times, so another device's visit
    /// recomputes what reads it; a time older than 24 hours goes at the next recompute for any reason
    /// (no timer).
    public var recentWorkspaces: Set<WorkspaceRef> {
        let own = visits.times
        for m in catalog.watched { _ = catalog.shownTimes(m) }
        guard let client else { return Set(own.keys) }
        return client.recentWorkspaces(own: own, now: visits.now())
    }
}
