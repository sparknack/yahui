import Foundation

/// Starting agents (protocol/agent-launch.md): which choice a create offers,
/// the choice sheet of New Tab, Split and Start Agent…, the launch after the
/// create (its own command, after the create returned), the pane's launch
/// (the catalog's, else this window's placeholder), and the launch commands
/// of the chat page.
extension AppModel {
    // MARK: - A pane's launch

    /// The launch a terminal shows: the catalog's, else this window's placeholder.
    public func launch(_ machineId: String, terminalId: String) -> TerminalLaunchInfo? {
        if let l = catalog.catalog(machineId)?.terminal(terminalId)?.launch { return l }
        return launches.pending(machineId, terminalId).map { TerminalLaunchInfo.placeholder(agent: $0.agent, name: $0.name) }
    }

    /// The launch of the terminal a pane shows; for a pending pane, the starting chat of its agent.
    public func paneLaunch(_ machineId: String, _ paneId: String) -> TerminalLaunchInfo? {
        guard let tid = catalog.catalog(machineId)?.pane(paneId)?.terminalId else { return pendingPane(machineId, paneId)?.launch }
        return launch(machineId, terminalId: tid)
    }

    /// The pane has something for its chat page: a bound conversation, or an agent being started (the
    /// page holds the messages waiting for it). Without either the page is told the launch is gone and
    /// may be dropped.
    public func paneHasChatPage(_ machineId: String, _ paneId: String) -> Bool {
        chatBinding(machineId, paneId)?.conversationId != nil || paneLaunch(machineId, paneId) != nil
    }

    // MARK: - The choice

    /// The tiles a create on this runtime offers (Settings › Agents ∩ the runtime's launchers).
    public func agentTiles(machineId: String, runtimeId: String, shell: Bool = true) -> [AgentTile] {
        let tiles = AgentChoice.tiles(launches.settings, runtime: catalog.catalog(machineId)?.runtime(runtimeId))
        return shell ? tiles : tiles.filter { !$0.isShell }
    }

    public func lastUsedTile(_ machineId: String) -> String? { launches.settings.lastUsed[machineId] }

    /// Settings › Agents' rows, with the launchers of every machine (in machine order).
    public func agentSettingsRows() -> [AgentSettingsRow] {
        let launchers = catalog.catalogs.sorted { $0.key < $1.key }.flatMap { $0.value.runtimes.flatMap(\.launchers) }
        return launches.settings.settingsRows(launchers: launchers)
    }

    /// A create run now inverts Settings › Agents: ⌥ is held, and it is not part of the shortcut
    /// that ran the create (⌥/ bound to Split Down is that shortcut, not a request to invert).
    /// Read when the command runs, before any task it starts: the key is gone by then.
    public func agentChoiceInverted() -> Bool {
        shortcuts.optionInvertsAgentChoice(optionHeld: optionKeyHeld(), pressed: keyPressed())
    }

    /// What a New Tab or Split here does now (`AgentChoice.decision`): the choice only where this
    /// platform draws it, Settings › Agents asks for it (`inverted`, read now when not given) and there
    /// is more than one tile; the one agent at once when it is the only tile; else a shell.
    func agentDecision(machineId: String, runtimeId: String, inverted: Bool? = nil) -> AgentChoice.Decision {
        guard offersAgentPick else { return .shell }
        return AgentChoice.decision(launches.settings, tiles: agentTiles(machineId: machineId, runtimeId: runtimeId),
                                    inverted: inverted ?? agentChoiceInverted())
    }

    /// The launch of the only tile, as the choice would start it confirmed (its YOLO default), remembered
    /// as the machine's last used.
    func onlyAgent(_ tile: AgentTile, machineId: String) -> AgentLaunchRequest? {
        launches.used(tile.id, machineId: machineId)
        return AgentPick().request(in: [tile], lastUsed: nil, settings: launches.settings)
    }

    /// The choice of a New Workspace / New Worktree sheet when Settings › Agents
    /// asks for one (inverted by ⌥ as it opens), else nil. Its row shows while the
    /// form's runtime has more than one tile (`createAgentTiles`; the machine can change).
    func agentPickForCreate() -> AgentPick? {
        offersAgentPick && launches.settings.chooseAgent != agentChoiceInverted() ? AgentPick() : nil
    }

    /// The agent a New Workspace / New Worktree form starts after its create, if any: the one picked in
    /// its Agent row, or the only tile when the row was not shown for it.
    func agentRequest(_ pick: AgentPick?, machineId: String, runtimeId: String) -> AgentLaunchRequest? {
        guard let pick else { return nil }
        let tiles = agentTiles(machineId: machineId, runtimeId: runtimeId)
        if AgentChoice.decision(tiles) == .shell { return nil }
        let last = lastUsedTile(machineId)
        if let t = pick.selected(in: tiles, lastUsed: last) { launches.used(t.id, machineId: machineId) }
        return pick.request(in: tiles, lastUsed: last, settings: launches.settings)
    }

    // MARK: - The sheet of New Tab, Split and Start Agent…

    func presentAgentPick(_ f: AgentPickForm) {
        dialogs.closeSheets(.superseded)
        dialogs.agentPick = f
    }

    /// The sheet's tiles (Start Agent… has no Shell).
    public func agentPickTiles(_ f: AgentPickForm) -> [AgentTile] {
        agentTiles(machineId: f.machineId, runtimeId: f.runtimeId, shell: f.offersShell)
    }

    /// ← / → in the sheet.
    public func moveAgentPick(_ by: Int) {
        guard let f = dialogs.agentPick, !f.submitting else { return }
        dialogs.agentPick?.pick.move(by, in: agentPickTiles(f), lastUsed: lastUsedTile(f.machineId))
    }

    /// A click on a tile.
    public func selectAgentPick(_ tile: String) {
        guard dialogs.agentPick?.submitting == false else { return }
        dialogs.agentPick?.pick.picked = tile
    }

    /// Space or a click on the YOLO row.
    public func toggleAgentPickYolo() {
        guard let f = dialogs.agentPick, !f.submitting else { return }
        dialogs.agentPick?.pick.toggleYolo(in: agentPickTiles(f), lastUsed: lastUsedTile(f.machineId), settings: launches.settings)
    }

    public func cancelAgentPick() {
        guard dialogs.agentPick?.submitting == false else { return }
        dialogs.agentPick = nil
        dialogs.closed(.cancelled)
    }

    /// Create: the sheet closes, the create runs, then the agent starts in its terminal.
    public func submitAgentPick() async {
        guard let f = dialogs.agentPick, !f.submitting else { return }
        let tiles = agentPickTiles(f), last = lastUsedTile(f.machineId)
        guard let tile = f.pick.selected(in: tiles, lastUsed: last) else { return }
        let request = f.pick.request(in: tiles, lastUsed: last, settings: launches.settings)
        if f.offersShell { launches.used(tile.id, machineId: f.machineId) }
        dialogs.agentPick = nil
        dialogs.closed(.succeeded)
        switch f.action {
        case .newTab(let w):
            await createTab(in: WorkspaceRef(machineId: f.machineId, workspaceId: w), folder: f.folder, launch: request)
        case let .split(paneId, direction):
            await createSplit(f.machineId, paneId, direction, folder: f.folder, launch: request)
        case let .startAgent(paneId, terminalId):
            guard let request else { return }
            await startLaunch(request, machineId: f.machineId, runtimeId: f.runtimeId, terminalId: terminalId, paneId: paneId)
        }
    }

    // MARK: - Start Agent… (an idle shell pane)

    /// Start Agent… in the pane menu: offered on a pane whose terminal is a live
    /// shell with nothing starting in it, on a runtime that starts agents.
    public func canStartAgent(_ machineId: String, _ paneId: String) -> Availability {
        guard offersAgentPick, let (p, _, c) = paneContext(machineId, paneId), let tid = p.terminalId, let t = c.terminal(tid),
              t.live, t.agentKind == nil, t.chatBinding?.conversationId == nil, t.busy != true,
              c.runtime(t.runtimeId)?.launchesAgents == true else { return .hidden }
        if let l = launch(machineId, terminalId: tid), !l.isFinal { return .hidden }
        if agentTiles(machineId: machineId, runtimeId: t.runtimeId, shell: false).isEmpty { return .hidden }
        return availability("agent.launch", machineId: machineId, runtimeId: t.runtimeId, target: target(.terminal, tid, machineId))
    }

    public func openStartAgent(_ machineId: String, _ paneId: String) {
        guard canStartAgent(machineId, paneId).isEnabled, let (p, _, c) = paneContext(machineId, paneId),
              let tid = p.terminalId, let t = c.terminal(tid) else { return }
        presentAgentPick(AgentPickForm(machineId: machineId, runtimeId: t.runtimeId, action: .startAgent(paneId: paneId, terminalId: tid),
                                       folder: t.cwd.map { displayPath($0, machineId: machineId) }))
    }

    // MARK: - The launch after a create

    /// After a create that returned its terminal: the agent starts there (a
    /// command of its own, with its own id). The pane shows the starting chat
    /// at once (the placeholder) until the catalog shows the launch.
    func launchAfterCreate(_ request: AgentLaunchRequest?, machineId: String, runtimeId: String, _ r: CommandResolution,
                           trace: String? = nil) async {
        guard let request, case .done = r, let tid = r.resultField("terminal_id") else {
            traces.fail(trace, "no_terminal")
            return
        }
        await startLaunch(request, machineId: machineId, runtimeId: runtimeId, terminalId: tid, paneId: r.resultField("pane_id"),
                          trace: trace)
    }

    /// The traces of a create confirmed now (`tab.create` / `pane.split`) and of the agent chosen with it
    /// (`agent.start`): both wait on the pending pane until the create names it.
    func beginCreateTraces(_ action: String, _ pending: PendingPane, launch: AgentLaunchRequest?) -> (String?, String?) {
        let fill: (inout TraceBook.Open) -> Void = { $0.machineId = pending.machineId; $0.local = pending.id; $0.tabId = pending.tabId }
        return (traces.begin(action, fill), launch == nil ? nil : traces.begin("agent.start", fill))
    }

    /// `agent.launch`. Refused: a toast, the placeholder goes and the pane
    /// shows its terminal. An unknown outcome is never resent and holds nothing:
    /// the catalog (the screen) decides.
    func startLaunch(_ request: AgentLaunchRequest, machineId: String, runtimeId: String, terminalId: String, paneId: String?,
                     trace: String? = nil) async {
        // Traced (Latency debug) from the agent's pick: Start Agent… begins it here; a create began it with the create.
        let trace = trace ?? traces.begin("agent.start") { $0.machineId = machineId; $0.terminalId = terminalId; $0.paneId = paneId }
        launches.hold(PendingLaunch(machineId: machineId, terminalId: terminalId, agent: request.agent, name: request.name))
        // A choice of an earlier agent in this pane no longer applies: the launch shows its chat.
        if let paneId { chats.clearMode(machineId: machineId, paneId: paneId) }
        guard let client else {
            traces.fail(trace, "not_sent")
            launchFailed(request, machineId, terminalId, reason: L10n.t("reason.local"))
            return
        }
        let outcome: SubmitOutcome
        do {
            outcome = try await TraceScope.$id.withValue(trace) {
                try await client.submit(machineId: machineId, kind: "agent.launch", inputJSON: request.input(terminalId: terminalId).jsonText,
                                        runtimeId: runtimeId, timeoutMs: commands.dialogTimeoutMs)
            }
        } catch {
            traces.fail(trace, "not_sent")
            launchFailed(request, machineId, terminalId, reason: L10n.t("reason.local"))
            return
        }
        traces.launchSubmitted(trace, machineId: machineId, terminalId: terminalId, paneId: paneId, outcome)
        switch outcome.status {
        case .accepted:
            // The catalog's launch replaces the placeholder (LaunchStore.catalogChanged).
            launches.catalogChanged(catalog.catalogs)
        case .rejected:
            launchFailed(request, machineId, terminalId,
                         reason: Self.launchRefusalText(outcome.errorReason, code: outcome.errorCode, message: outcome.errorMessage,
                                                        agent: request.name, machine: machineLabel(machineId)))
        case .outcomeUnknown:
            launches.drop(machineId, terminalId)
            pendingPanes.launchEnded(machineId, terminalId: terminalId)
        }
    }

    private func launchFailed(_ request: AgentLaunchRequest, _ machineId: String, _ terminalId: String, reason: String) {
        launches.drop(machineId, terminalId)
        pendingPanes.launchEnded(machineId, terminalId: terminalId)
        _ = commands.toasts.show(.error, L10n.t("toast.launchFailed", request.name, reason))
    }

    /// The words of a refused `agent.launch`.
    public static func launchRefusalText(_ word: String?, code: String?, message: String?, agent: String, machine: String) -> String {
        switch word {
        case "terminal_busy": L10n.t("reason.launch.terminalBusy")
        case "agent_unknown": L10n.t("reason.launch.agentUnknown", agent, machine)
        case "yolo_unsupported": L10n.t("reason.launch.yoloUnsupported", agent)
        case "launch_active": L10n.t("reason.launch.launchActive", agent)
        default: CommandRunner.reason(code: code ?? "rejected", message: message)
        }
    }

    // MARK: - The chat page's launch commands

    /// What a launch command (`launch.answer`, `launch.send`) came to, in the
    /// receipt words the chat page knows: `delivered`, `refused` (with the
    /// word), `unknown`, `pending` (followed; `done` is called once it is final).
    public struct LaunchReceipt: Equatable, Sendable {
        public var commandId: String?
        public var receipt: String
        public var reason: String?
        public var message: String?
        /// Refused, and the message may be sent anyway (`launch.send` with `force`, 03.03 §9).
        public var overridable = false
        /// Refused for a screen not recognised: its shape and the agent's version.
        public var diagnosis: ScreenDiagnosisValue?
    }

    /// `launch.answer` / `launch.send` for the terminal a pane shows: the page
    /// names the launch, the host adds the terminal and submits. Never resent.
    public func submitLaunchCommand(_ kind: String, machineId: String, paneId: String, input: [String: JSONValue],
                                    done: @escaping @MainActor (LaunchReceipt) -> Void) async -> LaunchReceipt {
        guard let c = catalog.catalog(machineId), let tid = c.pane(paneId)?.terminalId, let t = c.terminal(tid), let client else {
            return LaunchReceipt(commandId: nil, receipt: "refused", reason: "launch_ended", message: L10n.t("reason.notFound"))
        }
        var input = input
        input["terminal_id"] = .string(tid)
        do {
            let o = try await client.submit(machineId: machineId, kind: kind, inputJSON: JSONValue.object(input).jsonText,
                                            runtimeId: t.runtimeId, timeoutMs: commands.dialogTimeoutMs)
            switch o.status {
            case .accepted: return LaunchReceipt(commandId: o.commandId, receipt: "delivered")
            case .rejected:
                return LaunchReceipt(commandId: o.commandId.isEmpty ? nil : o.commandId, receipt: "refused",
                                     reason: o.errorReason ?? o.errorCode, message: o.errorMessage,
                                     overridable: o.errorOverridable, diagnosis: o.errorDiagnosis)
            case .outcomeUnknown:
                guard o.tracked else { return LaunchReceipt(commandId: o.commandId, receipt: "unknown") }
                // The library follows it to its final record: the page holds until then.
                launches.wait(o.commandId) { record in done(Self.receipt(of: record, commandId: o.commandId)) }
                return LaunchReceipt(commandId: o.commandId, receipt: "pending")
            }
        } catch {
            return LaunchReceipt(commandId: nil, receipt: "refused", reason: "not_sent", message: "\(error)")
        }
    }

    /// Unblock on a launch's message whose `launch.send` outcome is unknown (the
    /// page let it go): `command.resolve`, so the terminal takes input again; a
    /// late answer of the library is no longer passed on. A command the library
    /// still follows (not final yet: resolving changes only an unknown outcome)
    /// is resolved again once it is final. Nothing is resent.
    /// The error code when it was not resolved.
    @discardableResult
    public func resolveLaunchCommand(machineId: String, commandId: String) async -> String? {
        launches.letGo(commandId) { [weak self] in
            Task { @MainActor in try? await self?.client?.resolveCommand(machineId: machineId, commandId: commandId) }
        }
        guard let client else { return "not_sent" }
        do {
            try await client.resolveCommand(machineId: machineId, commandId: commandId)
            return nil
        } catch let e as ChatSendError {
            return e.code
        } catch {
            return "not_sent"
        }
    }

    nonisolated static func receipt(of record: CommandRecordInfo?, commandId: String) -> LaunchReceipt {
        guard let record else { return LaunchReceipt(commandId: commandId, receipt: "unknown") }
        switch record.state {
        case .submitted: return LaunchReceipt(commandId: commandId, receipt: "delivered")
        case .failed:
            return LaunchReceipt(commandId: commandId, receipt: "refused", reason: record.errorReason ?? record.errorCode,
                                 message: record.errorMessage, overridable: record.errorOverridable, diagnosis: record.errorDiagnosis)
        default: return LaunchReceipt(commandId: commandId, receipt: "unknown")
        }
    }
}
