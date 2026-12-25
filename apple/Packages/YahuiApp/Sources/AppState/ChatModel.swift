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

    /// Whether the pane draws its chat: it is in chat mode and its machine is reachable or not judged yet, or the
    /// client holds its conversation. While no hub reaches the machine what the client holds stays on screen, every
    /// action off (03.03 §8 "Unreachable"); a conversation it never read leaves the pane to its unreachable
    /// placeholder. Until discovery settles no machine is judged: a start draws the chat, which opens with what this
    /// device kept of the conversation (01.01 §6.5).
    public func drawsChat(_ machineId: String, _ paneId: String) -> Bool {
        guard paneMode(machineId, paneId) == .chat else { return false }
        if connection.machine(machineId)?.reachable != false || !connection.discoverySettled { return true }
        guard let conv = chatBinding(machineId, paneId)?.conversationId else { return false }
        return chats.existing(machineId, conv)?.holdsConversation == true || preloads.holds(machineId: machineId, conversationId: conv)
    }

    /// A pane in chat mode whose machine no hub reaches and whose conversation the client never read: it has
    /// nothing to draw until the machine is back, so it says the machine can't be reached (the pane plate's
    /// unreachable placeholder) rather than loading.
    public func chatUnreachable(_ machineId: String, _ paneId: String) -> Bool {
        paneMode(machineId, paneId) == .chat && !drawsChat(machineId, paneId)
    }

    /// The toggle is enabled where there is a conversation (or a launch) to
    /// show; on an agent pane without one it is shown disabled with the
    /// reason and the remedy in words; elsewhere it is hidden.
    public func canToggleChat(_ machineId: String, _ paneId: String) -> Availability {
        if checkingChatSessions.contains(machineId + ":" + paneId) { return .disabled(L10n.t("chat.check.busy")) }
        // A pending pane has no terminal to show yet.
        if pendingPane(machineId, paneId) != nil { return .hidden }
        if paneLaunch(machineId, paneId) != nil || chatToggleCheckHint(machineId, paneId) != nil { return .enabled }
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

    /// Non-nil where the toggle runs the session check instead of switching:
    /// what the click does, in words (the toggle's help). An unbound terminal
    /// that offers the check (`verify_session`), on a machine this app may
    /// type on. Not while an agent is being started in the pane: the toggle
    /// switches between the launch and its terminal then.
    public func chatToggleCheckHint(_ machineId: String, _ paneId: String) -> String? {
        guard paneLaunch(machineId, paneId) == nil, connection.machine(machineId)?.readOnly != true,
              case let .unavailable(_, remedies)? = chatBinding(machineId, paneId),
              let c = catalog.catalog(machineId), let tid = c.pane(paneId)?.terminalId, let t = c.terminal(tid) else { return nil }
        return ChatUnavailableText.checkHint(remedies: remedies, agent: t.agentName ?? t.agentKind.map(ChatSession.displayName))
    }

    /// The command a remedy names for an agent pane without chat (the pane
    /// menu offers to copy it; the user runs it).
    public func chatRemedyCommand(_ machineId: String, _ paneId: String) -> String? {
        guard case let .unavailable(_, remedies)? = chatBinding(machineId, paneId) else { return nil }
        return remedies.compactMap(\.command).first
    }

    /// Whether a pane is drawn as a terminal: it is in its terminal mode. A shell pane always is, and
    /// so is a pane being created, unless it draws its agent's starting chat; a pane of another kind
    /// has no terminal.
    public func drawsTerminal(_ machineId: String, paneId: String) -> Bool {
        if case .other(_)? = catalog.catalog(machineId)?.pane(paneId)?.content { return false }
        return paneMode(machineId, paneId) == .terminal
    }

    /// Whether the window draws a terminal of `tab`: a pane it shows is drawn as a terminal. It
    /// shows the pane shown alone (its maximize, Herdr's zoom), else every pane, folded ones too (a
    /// folded pane's header is in the grid and a tap unfolds it). False: the window holds no view of
    /// the tab and writes no size or focus to it (architecture §11.7).
    public func drawsTerminal(in tab: TabInfo, machineId: String? = nil) -> Bool {
        let m = machineId ?? window.selectedWorkspace?.machineId ?? ""
        let shown = maximize(in: tab, machineId: m).shown.map { [$0] } ?? tab.paneIds
        return shown.contains { drawsTerminal(m, paneId: $0) }
    }

    /// The displayed tab, when a screen that shows one pane of it, its focused pane (the iPhone's
    /// screens), draws no terminal of it: the screen holds no view of the tab (architecture §11.7).
    /// Nil while that pane is drawn as a terminal, or no tab is displayed.
    public var onePaneTabWithoutTerminal: String? {
        guard let m = window.selectedWorkspace?.machineId, let tab = displayedTab, let pane = window.focusedPane(in: tab),
              !drawsTerminal(m, paneId: pane) else { return nil }
        return tab.id
    }

    public func togglePaneMode(_ machineId: String, _ paneId: String) {
        guard canToggleChat(machineId, paneId).isEnabled else { return }
        if chatToggleCheckHint(machineId, paneId) != nil {
            Task { await identifyChatSession(machineId, paneId) }
            return
        }
        chats.setMode(paneMode(machineId, paneId) == .chat ? .terminal : .chat, machineId: machineId, paneId: paneId)
        if paneMode(machineId, paneId) == .terminal { paneShowsTerminal(machineId, paneId) }
    }

    /// A pane's own renderer (the switch to the web page's chat, the side-by-side comparison) is a tool for
    /// looking at the renderer, so it is offered only while the setting is ZeroKit and "Show frame rate" is on:
    /// the header's two controls, the pane menu's and the chat menu's items, the read-only bar's link.
    public var offersChatRendererSwitch: Bool {
        preferences.renderingEngine == .zerokit && preferences.showFrameRate
    }

    /// What draws a chat pane: the setting's renderer; a pane's own choice only while it is offered, so no pane is
    /// left on a choice whose switch is no longer shown.
    public func chatRenderer(_ machineId: String, _ paneId: String) -> ChatRenderer {
        offersChatRendererSwitch ? chats.renderer(machineId: machineId, paneId: paneId) : preferences.renderingEngine.chatRenderer
    }

    public func setChatRenderer(_ renderer: ChatRenderer, _ machineId: String, _ paneId: String) {
        chats.setRenderer(renderer, machineId: machineId, paneId: paneId)
    }

    public func toggleChatRenderer(_ machineId: String, _ paneId: String) {
        guard offersChatRendererSwitch else { return }
        chats.toggleRenderer(machineId: machineId, paneId: paneId)
    }

    public func toggleChatSplitRenderer(_ machineId: String, _ paneId: String) {
        guard offersChatRendererSwitch else { return }
        chats.toggleSplitRenderer(machineId: machineId, paneId: paneId)
    }

    /// Settings › Appearance › Renderer: every chat pane and the file viewer take `engine`, the
    /// panes' and the viewer's own choices for this session dropped.
    func useRenderingEngine(_ engine: RenderingEngine) {
        chats.useRenderer(engine.chatRenderer)
        filePanel.viewerRenderer = engine.viewerRenderer
    }

    /// User-initiated identification; no agent-specific UI branch or automatic typing.
    func identifyChatSession(_ machineId: String, _ paneId: String) async {
        let key = machineId + ":" + paneId
        guard !checkingChatSessions.contains(key), connection.machine(machineId)?.readOnly != true,
              let c = catalog.catalog(machineId), let tid = c.pane(paneId)?.terminalId, let t = c.terminal(tid), let client else { return }
        checkingChatSessions.insert(key)
        var pending = false
        defer { if !pending { checkingChatSessions.remove(key) } }
        func completed(_ result: String?, _ error: String?) {
            guard catalog.catalog(machineId)?.pane(paneId)?.terminalId == tid else { return }
            if let data = result?.data(using: .utf8),
               let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any], json["outcome"] as? String == "verified" {
                chats.setMode(.chat, machineId: machineId, paneId: paneId)
            } else {
                _ = commands.toasts.show(.error, error ?? ChatUnavailableText.verificationFailure(result))
            }
        }
        do {
            let result = try await client.submit(machineId: machineId, kind: "agent.verify_session",
                inputJSON: JSONValue.object(["terminal_id": .string(tid)]).jsonText,
                runtimeId: t.runtimeId, timeoutMs: commands.dialogTimeoutMs)
            if result.status == .outcomeUnknown && result.tracked {
                pending = true
                launches.wait(result.commandId) { record in
                    self.checkingChatSessions.remove(key)
                    completed(record?.resultJSON, record?.errorMessage)
                }
            } else {
                completed(result.resultJSON, result.errorMessage)
            }
        } catch { completed(nil, String(describing: error)) }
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
        let live = withRequests(TerminalInfo.Attention(t), machineId: machineId)
        var t = t
        t.status = live.status
        t.request = live.request
        return t
    }

    func withRequests(_ t: TerminalInfo.Attention, machineId: String) -> TerminalInfo.Attention {
        var t = t
        if let conv = t.conversation {
            t.request = chats.need(machineId: machineId, conversationId: conv)
            // A watched conversation whose live activity says it works is not idle, whatever the backend says.
            if t.request == nil, chats.isWorking(machineId: machineId, conversationId: conv), t.status != "blocked" { t.status = "working" }
        }
        return t
    }

    /// An Agents row as the sidebar shows it: its status "working", with no reason word, while its watched
    /// conversation says so. A row whose machine no hub reaches, or whose catalog is stale, shows what it last
    /// knew but never as working: that is not current (03.03 §8 "Unreachable").
    public func withLiveStatus(_ row: SidebarRow) -> SidebarRow {
        if row.kind == .agent, !row.reachable || row.stale {
            guard row.status?.state == "working" else { return row }
            var r = row
            r.status = nil
            return r
        }
        guard row.kind == .agent, let m = row.machineId, let tid = row.terminalId,
              let conv = catalog.conversationId(m, tid),
              chats.isWorking(machineId: m, conversationId: conv), var s = row.status, s.state == "idle", !s.attention else { return row }
        var r = row
        s.state = "working"
        s.reason = nil
        r.status = s
        return r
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
