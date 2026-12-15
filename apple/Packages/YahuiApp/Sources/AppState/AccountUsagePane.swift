import Foundation

extension AppModel {
    /// A pane's account usage on touch (the context popover, the iPad inspector's Info tab): `AccountUsageRules.pane`
    /// over the pane's agent kind (its terminal's, else the agent being started there) and machine, the session's own
    /// rate limits (`session`; empty: none, as `ComposerBox.sessionWindows` gives them), the account usage the
    /// library projects, the kinds and quota groups this device hides and the machines' names. Read in a view's body,
    /// it is read again when any of these change; the rows' words change with `now` (`PaneAccountUsage.nextTick`).
    public func paneAccountUsage(machineId: String, paneId: String, session: [RateLimitWindowInfo],
                                 now: Date = Date()) -> PaneAccountUsage {
        let kind = catalog.catalog(machineId)?.pane(paneId)?.terminalId.flatMap { catalog.agentKind(machineId, $0) }
            ?? paneLaunch(machineId, paneId)?.agent
        return AccountUsageRules.pane(kind: kind, machineId: machineId, session: session, info: accountUsage.info,
                                      hidden: preferences.hiddenUsageAgents, hiddenGroups: preferences.hiddenUsageGroups,
                                      machineName: { machineName($0) }, now: now,
                                      clock: { UsageMeters.clockText($0, now: now) })
    }
}
