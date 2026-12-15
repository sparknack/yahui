import AppState
import Foundation

/// What the pane screen shows of a pane (title, agent, status line): its tab's capsule, the pane switcher's
/// tile, the tab list's row and the recent capsules.
@MainActor public struct PaneFacts {
    public let paneId: String
    public let title: String
    public let agentKind: String?
    /// "Pi · waiting", "Claude · working", "Shell"; a muted pane's too.
    public let status: String
    /// It waits on the user (the attention dot); never while its alerts are muted.
    public let attention: Bool
    /// Its status alerts are muted (`TerminalInfo.alertsMuted`: its own mute or its tab's): the muted glyph
    /// where the attention dot would be, its words kept.
    public let muted: Bool

    public init(model: AppModel, machineId: String, paneId: String) {
        self.paneId = paneId
        let c = model.catalog.catalog(machineId)
        let pane = c?.pane(paneId)
        let t = pane?.terminalId.flatMap { c?.terminal($0) }.map { model.withRequests($0, machineId: machineId) }
        // An agent being started (in a pending pane too): its launcher's mark and name until the agent is known.
        let launch = t?.agentKind == nil ? model.paneLaunch(machineId, paneId) : nil
        agentKind = t?.agentKind ?? launch?.agent
        let name = t?.agentName ?? t?.agentKind.map(ChatSession.displayName) ?? launch?.name
        let pending = pane == nil ? model.pendingPane(machineId, paneId)?.name : nil
        let titles = launch != nil ? [pane?.title, launch?.name] : [pane?.title, t?.title, t?.label, pending]
        title = titles.compactMap { $0 }.first { !$0.isEmpty } ?? name ?? L10n.t("common.untitled")
        attention = t?.needsAttention ?? false
        muted = t?.alertsMuted ?? false
        var words: [String] = []
        words.append(name ?? PL10n.t("home.shell"))
        if let need = t?.request { words.append(need.caption) }
        else if let s = t?.status, t?.agentKind != nil { words.append(HomeModel.statusWord(s)) }
        status = words.joined(separator: " · ")
    }
}
