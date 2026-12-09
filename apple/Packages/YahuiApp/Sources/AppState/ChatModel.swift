import Foundation

/// The pane's chat side: its binding, its mode, the toggle (Pane plates,
/// Context menus: "Show Chat / Show Terminal").
extension AppModel {
    /// The chat binding of the terminal a pane shows.
    public func chatBinding(_ machineId: String, _ paneId: String) -> ChatBindingInfo? {
        guard let c = catalog.catalog(machineId), let tid = c.pane(paneId)?.terminalId else { return nil }
        return c.terminal(tid)?.chatBinding
    }

    /// What the plate shows now: chat for a bound conversation or an agent
    /// being started, unless the user chose the terminal.
    public func paneMode(_ machineId: String, _ paneId: String) -> PaneMode {
        chats.mode(machineId: machineId, paneId: paneId, binding: chatBinding(machineId, paneId),
                   launching: paneLaunch(machineId, paneId) != nil)
    }

    /// The toggle is enabled where there is a conversation (or a launch) to
    /// show; on an agent pane without one it is shown disabled with the
    /// reason and the remedy in words; elsewhere it is hidden.
    public func canToggleChat(_ machineId: String, _ paneId: String) -> Availability {
        // A pending pane has no terminal to show yet.
        if pendingPane(machineId, paneId) != nil { return .hidden }
        if paneLaunch(machineId, paneId) != nil { return .enabled }
        switch chatBinding(machineId, paneId) {
        case .bound?: return .enabled
        case let .unavailable(reason, remedies)?:
            guard let c = catalog.catalog(machineId), let tid = c.pane(paneId)?.terminalId, let t = c.terminal(tid), t.agentKind != nil,
                  let text = ChatUnavailableText.text(reason: reason, remedies: remedies, agent: t.agentName ?? t.agentKind.map(ChatSession.displayName))
            else { return .hidden }
            return .disabled(text)
        case nil: return .hidden
        }
    }

    /// The command a remedy names for an agent pane without chat (the pane
    /// menu offers to copy it; the user runs it).
    public func chatRemedyCommand(_ machineId: String, _ paneId: String) -> String? {
        guard case let .unavailable(_, remedies)? = chatBinding(machineId, paneId) else { return nil }
        return remedies.compactMap(\.command).first
    }

    public func togglePaneMode(_ machineId: String, _ paneId: String) {
        guard canToggleChat(machineId, paneId).isEnabled else { return }
        chats.setMode(paneMode(machineId, paneId) == .chat ? .terminal : .chat, machineId: machineId, paneId: paneId)
        if paneMode(machineId, paneId) == .terminal { paneShowsTerminal(machineId, paneId) }
    }

    /// "Open terminal" from the chat: the pane switches to its terminal.
    public func showTerminal(_ machineId: String, _ paneId: String) {
        chats.setMode(.terminal, machineId: machineId, paneId: paneId)
        paneShowsTerminal(machineId, paneId)
    }

    /// The session of the conversation a pane shows, watched on first use.
    public func chatSession(_ machineId: String, _ paneId: String) -> ChatSession? {
        guard let conv = chatBinding(machineId, paneId)?.conversationId else { return nil }
        // A watch made for a pane being opened or created carries its trace.
        let s = TraceScope.$id.withValue(chats.existing(machineId, conv) == nil ? traces.paneTrace(machineId, paneId) : nil) {
            chats.session(machineId: machineId, conversationId: conv)
        }
        s?.viewOnly = connection.machine(machineId)?.readOnly ?? false
        return s
    }

    /// What a terminal's agent asks of the user now: a pending request in its
    /// watched conversation's live state (derived, never stored). Herdr's
    /// status words cover the conversations nobody here watches.
    public func requestNeed(_ machineId: String, terminalId: String) -> RequestNeed? {
        guard let conv = catalog.conversationId(machineId, terminalId) else { return nil }
        return chats.need(machineId: machineId, conversationId: conv)
    }

    /// The terminal as status marks draw it: with its pending request, if any.
    public func withRequests(_ t: TerminalInfo, machineId: String) -> TerminalInfo {
        var t = t
        if let conv = t.chatBinding?.conversationId {
            t.request = chats.need(machineId: machineId, conversationId: conv)
            // A watched conversation that still works (a background command after a final-looking
            // message) is not idle, whatever the backend says.
            if t.request == nil, chats.isWorking(machineId: machineId, conversationId: conv), t.status != "blocked" { t.status = "working" }
        }
        return t
    }

    /// An Agents row as the sidebar shows it: its status "working" while its watched conversation says so.
    public func withLiveStatus(_ row: SidebarRow) -> SidebarRow {
        guard row.kind == .agent, let m = row.machineId, let tid = row.terminalId,
              let conv = catalog.conversationId(m, tid),
              chats.isWorking(machineId: m, conversationId: conv), var s = row.status, s.state == "idle", !s.attention else { return row }
        var r = row
        s.state = "working"
        s.reason = "background_work"
        r.status = s
        return r
    }

    /// Terminals (machine/terminal) whose watched conversation has a pending request (the Dock badge).
    public var askingTerminals: Set<String> {
        var out = Set<String>()
        for (m, c) in catalog.catalogs {
            for t in c.terminals { if let conv = t.chatBinding?.conversationId, chats.need(machineId: m, conversationId: conv) != nil { out.insert("\(m)/\(t.id)") } }
        }
        return out
    }

    /// Sessions whose conversation no terminal is bound to any more end.
    func pruneChats() {
        var keep = Set<String>()
        for (m, c) in catalog.catalogs where !c.stale {
            for t in c.terminals { if let conv = t.chatBinding?.conversationId { keep.insert(ChatStore.key(m, conv)) } }
        }
        // A stale catalog keeps what it had.
        for (m, c) in catalog.catalogs where c.stale {
            for k in chats.sessionKeys where k.hasPrefix(m + "/") { keep.insert(k) }
        }
        chats.prune(keep: keep)
    }
}
