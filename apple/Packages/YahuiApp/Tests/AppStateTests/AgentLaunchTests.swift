import Foundation
import Testing
@testable import AppState

// Starting an agent in a new terminal (protocol/agent-launch.md): the choice
// (Settings › Agents ∩ the runtime's launchers), the sheet of New Tab, Split
// and Start Agent…, the launch after the create, the placeholder and the pane
// mode while launching, and the chat page's launch commands.

private let claude = LauncherInfo(agent: "claude", name: "Claude Code", yoloArgs: ["--dangerously-skip-permissions"])
private let pi = LauncherInfo(agent: "pi", name: "pi")
private let launchCapabilities = ["agent.launch", "launch.answer", "launch.send"]

private func runtime(_ launchers: [LauncherInfo], capabilities: [String] = launchCapabilities) -> RuntimeInfo {
    var r = Fixture.runtime
    r.capabilities = capabilities
    r.launchers = launchers
    return r
}

/// The managed fixture on a runtime that starts Claude Code and pi; x3 (p3) is an idle shell.
@MainActor
private func launchClient(_ configure: (inout CatalogSnapshot) -> Void = { _ in }) -> FakeClient {
    managedClient(extra: launchCapabilities) {
        $0.runtimes[0].launchers = [claude, pi]
        configure(&$0)
    }
}

@MainActor
private func choosingModel(_ c: FakeClient) async -> AppModel {
    let m = await startedModel(c)
    m.offersAgentPick = true
    return m
}

/// What a callback was given.
@MainActor private final class Seen<T> { var values: [T] = [] }

private func launch(_ state: TerminalLaunchInfo.State, id: String = "l1", final: Bool = false) -> TerminalLaunchInfo {
    TerminalLaunchInfo(id: id, agent: "claude", name: "Claude Code", state: state, isFinal: final, json: #"{"id":"\#(id)"}"#)
}

/// tab.create and pane.split return their new terminal; everything else is accepted.
private func created(_ kind: String) -> SubmitOutcome {
    switch kind {
    case "tab.create": SubmitOutcome(commandId: "c-tab", status: .accepted, resultJSON: #"{"tab_id":"t9","pane_id":"p9","terminal_id":"x9"}"#)
    case "pane.split": SubmitOutcome(commandId: "c-split", status: .accepted, resultJSON: #"{"pane_id":"p8","terminal_id":"x8"}"#)
    case "workspace.create": SubmitOutcome(commandId: "c-ws", status: .accepted,
                                           resultJSON: #"{"workspace_id":"w9","tab_id":"t9","pane_id":"p9","terminal_id":"x9"}"#)
    default: SubmitOutcome(commandId: "c-\(kind)", status: .accepted)
    }
}

/// The new tab t9 (p9, terminal x9) in w1, as the catalog shows it after tab.create.
private func addNewTab(_ cat: inout CatalogSnapshot, launch: TerminalLaunchInfo? = nil) {
    cat.workspaces[0].tabIds.append("t9")
    cat.tabs.append(TabInfo(id: "t9", workspaceId: "w1", runtimeId: "r1", label: "new", order: 2, paneIds: ["p9"], layout: .pane("p9")))
    cat.panes.append(PaneInfo(id: "p9", runtimeId: "r1", workspaceId: "w1", tabId: "t9", content: .terminal("x9")))
    var t = TerminalInfo(id: "x9", runtimeId: "r1", label: "shell", paneIds: ["p9"])
    t.launch = launch
    cat.terminals.append(t)
}

@Suite("The agent choice")
struct AgentChoiceTests {
    @Test func tilesAreTheSettingsOrderCrossedWithTheLaunchers() {
        let tiles = AgentChoice.tiles(AgentLaunchSettings(), runtime: runtime([pi, claude]))
        #expect(tiles.map(\.id) == ["claude", "pi", "shell"], "the settings' order, not the runtime's; Shell last")
        #expect(tiles.map(\.name) == ["Claude Code", "pi", "Shell"])
        #expect(tiles[0].yoloArgs == ["--dangerously-skip-permissions"] && !tiles[1].hasYolo && !tiles[2].hasYolo)
    }

    @Test func switchedOffTilesAreLeftOut() {
        var s = AgentLaunchSettings()
        s.update("claude") { $0.offered = false }
        s.update(AgentLaunchSettings.shell) { $0.offered = false }
        #expect(AgentChoice.tiles(s, runtime: runtime([claude, pi])).map(\.id) == ["pi"])
    }

    @Test func withoutAgentLaunchOnlyShellRemains() {
        #expect(AgentChoice.tiles(AgentLaunchSettings(), runtime: runtime([claude, pi], capabilities: [])).map(\.id) == ["shell"])
        #expect(AgentChoice.tiles(AgentLaunchSettings(), runtime: nil).map(\.id) == ["shell"])
    }

    @Test func anAgentTheSettingsDoNotListIsOfferedBeforeShell() {
        let tiles = AgentChoice.tiles(AgentLaunchSettings(), runtime: runtime([LauncherInfo(agent: "newcomer", name: "Newcomer"), claude]))
        #expect(tiles.map(\.id) == ["claude", "newcomer", "shell"])
    }

    @Test func shellOnlyMeansNoChoice() {
        let shellOnly = AgentChoice.tiles(AgentLaunchSettings(), runtime: runtime([]))
        let both = AgentChoice.tiles(AgentLaunchSettings(), runtime: runtime([claude]))
        var shell = AgentLaunchSettings()
        shell.chooseAgent = false
        #expect(AgentChoice.decision(AgentLaunchSettings(), tiles: shellOnly) == .shell)
        #expect(AgentChoice.decision(AgentLaunchSettings(), tiles: shellOnly, inverted: true) == .shell)
        #expect(AgentChoice.decision(AgentLaunchSettings(), tiles: both) == .choose)
        #expect(AgentChoice.decision(AgentLaunchSettings(), tiles: both, inverted: true) == .shell, "⌥: a shell this once")
        #expect(AgentChoice.decision(shell, tiles: both) == .shell)
        #expect(AgentChoice.decision(shell, tiles: both, inverted: true) == .choose, "⌥: the choice this once")
        #expect(AgentChoice.decision(AgentLaunchSettings(), tiles: []) == .shell, "every tile switched off")
    }

    /// One tile, an agent: nothing to choose, it starts. Shell is a tile: one agent with Shell is a choice.
    @Test func oneAgentAloneIsNoChoice() {
        var s = AgentLaunchSettings()
        s.update(AgentLaunchSettings.shell) { $0.offered = false }
        s.update("pi") { $0.offered = false }
        let alone = AgentChoice.tiles(s, runtime: runtime([claude, pi]))
        #expect(alone.map(\.id) == ["claude"])
        #expect(AgentChoice.decision(s, tiles: alone) == .only(alone[0]))
        #expect(AgentChoice.decision(s, tiles: alone, inverted: true) == .shell, "⌥: a shell this once")
        var shell = s
        shell.chooseAgent = false
        #expect(AgentChoice.decision(shell, tiles: alone) == .shell)
        #expect(AgentChoice.decision(shell, tiles: alone, inverted: true) == .only(alone[0]), "⌥: the choice this once, the one agent")
        s.update(AgentLaunchSettings.shell) { $0.offered = true }
        #expect(AgentChoice.decision(s, tiles: AgentChoice.tiles(s, runtime: runtime([claude, pi]))) == .choose, "Claude Code and Shell")
    }

    @Test func theSelectionIsPickedElseLastUsedElseFirst() {
        let tiles = AgentChoice.tiles(AgentLaunchSettings(), runtime: runtime([claude, pi]))
        #expect(AgentPick().selected(in: tiles, lastUsed: nil)?.id == "claude")
        #expect(AgentPick().selected(in: tiles, lastUsed: "pi")?.id == "pi")
        #expect(AgentPick().selected(in: tiles, lastUsed: "codex")?.id == "claude", "last used but not offered here")
        #expect(AgentPick(picked: "shell").selected(in: tiles, lastUsed: "pi")?.id == "shell")
        #expect(AgentPick().selected(in: [], lastUsed: nil) == nil)
    }

    @Test func arrowsMoveAndStopAtTheEnds() {
        let tiles = AgentChoice.tiles(AgentLaunchSettings(), runtime: runtime([claude, pi]))
        var p = AgentPick()
        p.move(-1, in: tiles, lastUsed: nil)
        #expect(p.picked == "claude")
        p.move(1, in: tiles, lastUsed: nil)
        #expect(p.picked == "pi")
        p.move(1, in: tiles, lastUsed: nil)
        p.move(1, in: tiles, lastUsed: nil)
        #expect(p.picked == "shell")
    }

    @Test func yoloStartsFromTheSettingAndIsNeverOnWithoutArguments() {
        var s = AgentLaunchSettings()
        s.update("claude") { $0.yolo = true }
        s.update("pi") { $0.yolo = true }
        let tiles = AgentChoice.tiles(s, runtime: runtime([claude, pi]))
        var p = AgentPick()
        #expect(p.yoloOn(tiles[0], settings: s))
        p.toggleYolo(in: tiles, lastUsed: nil, settings: s)
        #expect(!p.yoloOn(tiles[0], settings: s))
        #expect(s.yoloDefault("claude"), "the sheet's change is not remembered")
        p.picked = "pi"
        #expect(!p.yoloOn(tiles[1], settings: s), "pi has no YOLO arguments")
        p.toggleYolo(in: tiles, lastUsed: nil, settings: s)
        #expect(p.yolo["pi"] == nil)
    }

    @Test func createStartsTheSelectedAgentAndShellStartsNothing() {
        let s = AgentLaunchSettings()
        let tiles = AgentChoice.tiles(s, runtime: runtime([claude, pi]))
        var p = AgentPick()
        p.toggleYolo(in: tiles, lastUsed: nil, settings: s)
        let r = p.request(in: tiles, lastUsed: nil, settings: s)
        #expect(r == AgentLaunchRequest(agent: "claude", yolo: true, name: "Claude Code"))
        #expect(r?.input(terminalId: "x9").jsonText == #"{"agent":"claude","terminal_id":"x9","yolo":true}"#)
        #expect(AgentLaunchRequest(agent: "pi", yolo: false, name: "pi").input(terminalId: "x9").jsonText == #"{"agent":"pi","terminal_id":"x9"}"#)
        #expect(AgentPick(picked: "shell").request(in: tiles, lastUsed: nil, settings: s) == nil)
    }

    @Test func settingsDecodeWhatAnEarlierBuildSaved() throws {
        let empty = try JSONDecoder().decode(AgentLaunchSettings.self, from: Data("{}".utf8))
        #expect(empty == AgentLaunchSettings())
        let some = try JSONDecoder().decode(AgentLaunchSettings.self, from: Data(#"{"chooseAgent":false,"entries":[{"agent":"pi","offered":false,"yolo":false}]}"#.utf8))
        #expect(!some.chooseAgent && some.lastUsed.isEmpty)
        #expect(some.entries.map(\.agent) == ["pi", "shell"], "Shell is always a row")
    }

    @Test func settingsRowsAddNewAgentsBeforeShellAndKeepADraggedOrder() {
        var s = AgentLaunchSettings()
        #expect(s.rows(adding: ["claude", "newcomer"]).map(\.agent) == ["claude", "codex", "pi", "omp", "opencode", "agy", "newcomer", "shell"])
        s.reorder(["shell", "pi", "newcomer", "claude"])
        #expect(s.entries.map(\.agent) == ["shell", "pi", "newcomer", "claude", "codex", "omp", "opencode", "agy"])
        var t = AgentLaunchSettings()
        t.update("newcomer") { $0.offered = false }
        #expect(t.entries.suffix(2).map(\.agent) == ["newcomer", "shell"] && !t.offers("newcomer"))
    }

    /// Settings › Agents on the Mac and iPad: a row dropped on another takes its place; Move Up / Move Down
    /// go one row and stop at the ends; the choice's tiles follow.
    @Test func settingsRowsMoveByDropAndByMoveUpDown() {
        let shown = ["claude", "codex", "pi", "omp", "opencode", "agy", "shell"]
        var s = AgentLaunchSettings()
        s.move("claude", onto: "pi", in: shown)
        #expect(s.entries.map(\.agent) == ["codex", "pi", "claude", "omp", "opencode", "agy", "shell"], "dragged down: after the target")
        s.move("shell", onto: "codex", in: s.entries.map(\.agent))
        #expect(s.entries.map(\.agent) == ["shell", "codex", "pi", "claude", "omp", "opencode", "agy"], "dragged up: before the target")
        s.move("pi", by: -1, in: s.entries.map(\.agent))
        #expect(s.entries.map(\.agent) == ["shell", "pi", "codex", "claude", "omp", "opencode", "agy"])
        s.move("shell", by: -1, in: s.entries.map(\.agent))
        s.move("agy", by: 1, in: s.entries.map(\.agent))
        #expect(s.entries.map(\.agent) == ["shell", "pi", "codex", "claude", "omp", "opencode", "agy"], "the ends stay put")
        s.move("newcomer", onto: "pi", in: ["shell", "newcomer", "pi"])
        #expect(s.entries.prefix(3).map(\.agent) == ["shell", "pi", "newcomer"], "a row a runtime added moves too")
        #expect(AgentChoice.tiles(s, runtime: runtime([claude, pi])).map(\.id) == ["shell", "pi", "claude"], "the choice follows the order")
    }

    /// Settings › Agents and the iPhone's New Tabs and Panes list the same rows.
    @Test func settingsRowsAreNamedByTheLaunchersAndCarryTheirYoloArguments() {
        var s = AgentLaunchSettings()
        s.update("claude") { $0.yolo = true }
        let codexHere = LauncherInfo(agent: "codex", name: "Codex")
        let codexThere = LauncherInfo(agent: "codex", name: "Codex", yoloArgs: ["--yolo-here"])
        let rows = s.settingsRows(launchers: [claude, codexHere, codexThere, LauncherInfo(agent: "newcomer", name: "Newcomer")])
        #expect(rows.map(\.id) == ["claude", "codex", "pi", "omp", "opencode", "agy", "newcomer", "shell"])
        #expect(rows.map(\.name) == ["Claude Code", "Codex", "Pi", "Omp", "opencode", "Antigravity CLI", "Newcomer", "Shell"],
                "launchers' names, else from the kind")
        #expect(rows.filter { !$0.yoloArgs.isEmpty }.map(\.id) == ["claude", "codex"], "a YOLO default only where a launcher has arguments")
        #expect(rows[1].yoloArgs == ["--yolo-here"], "the first launcher with arguments")
        #expect(rows[0].entry.yolo && rows.last?.isShell == true && rows.last?.yoloArgs.isEmpty == true)
    }

    @Test @MainActor func modelSettingsRowsListEveryMachinesLaunchers() async {
        let c = launchClient()
        let m = await startedModel(c)
        let rows = m.agentSettingsRows()
        #expect(rows.first { $0.id == "claude" }?.yoloArgs == claude.yoloArgs)
        #expect(rows.first { $0.id == "pi" }?.name == "pi", "the launcher's own name")
    }

    @Test func thePlaceholderIsAStartingLaunchWithoutId() {
        let p = TerminalLaunchInfo.placeholder(agent: "claude", name: "Claude Code")
        #expect(p.id.isEmpty && p.state == .starting && !p.isFinal && p.name == "Claude Code")
        #expect(p.json == #"{"id":"","agent":"claude","state":"starting"}"#)
        #expect(TerminalLaunchInfo.State(word: "needs_terminal") == .needsTerminal)
        #expect(TerminalLaunchInfo.State(word: "later") == .other("later"))
    }
}

@Suite("Launch store") @MainActor
struct LaunchStoreTests {
    @Test func settingsAreKeptOnThisDevice() {
        let storage = MemoryStorage()
        let a = LaunchStore(storage: storage)
        a.settings.chooseAgent = false
        a.settings.update("claude") { $0.yolo = true }
        let b = LaunchStore(storage: storage)
        #expect(!b.settings.chooseAgent && b.settings.yoloDefault("claude"))
    }

    @Test func thePlaceholderLastsUntilTheCatalogShowsTheLaunch() {
        let s = LaunchStore(storage: MemoryStorage())
        s.hold(PendingLaunch(machineId: "m1", terminalId: "x9", agent: "claude", name: "Claude Code"))
        var cat = Fixture.catalog()
        s.catalogChanged(["m1": cat])
        #expect(s.pending("m1", "x9") != nil, "the create's patch may come after its answer")
        addNewTab(&cat)
        s.catalogChanged(["m1": cat])
        #expect(s.pending("m1", "x9")?.seen == true)
        cat.terminals[cat.terminals.count - 1].launch = launch(.starting)
        s.catalogChanged(["m1": cat])
        #expect(s.pending("m1", "x9") == nil)
    }

    @Test func thePlaceholderGoesWithItsTerminal() {
        let s = LaunchStore(storage: MemoryStorage())
        s.hold(PendingLaunch(machineId: "m1", terminalId: "x9", agent: "claude", name: "Claude Code"))
        var cat = Fixture.catalog()
        addNewTab(&cat)
        s.catalogChanged(["m1": cat])
        s.catalogChanged(["m1": Fixture.catalog()])
        #expect(s.pending("m1", "x9") == nil)
    }

    @Test func aFollowedCommandIsAnsweredOnceAndOneLetGoIsNot() {
        let s = LaunchStore(storage: MemoryStorage())
        let got = Seen<String?>()
        s.wait("c1") { got.values.append($0?.id) }
        s.wait("c2") { got.values.append($0?.id) }
        s.wait("c3") { got.values.append($0?.id) }
        s.resolved(CommandRecordInfo(id: "c1", kind: "launch.send", state: .submitted))
        s.resolved(CommandRecordInfo(id: "c1", kind: "launch.send", state: .submitted))
        s.unconfirmed("c2")
        s.letGo("c3") { got.values.append("let go") }
        s.resolved(CommandRecordInfo(id: "c3", kind: "launch.send", state: .submitted))
        s.letGo("c4") { got.values.append("not followed") }
        s.resolved(CommandRecordInfo(id: "c4", kind: "launch.send", state: .submitted))
        #expect(got.values == ["c1", nil, "let go"])
    }
}

@Suite("Starting agents") @MainActor
struct AgentLaunchFlowTests {
    @Test func withoutTheChoiceNewTabOpensAShell() async {
        let c = launchClient()
        c.submitResult = created
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        #expect(m.dialogs.agentPick == nil)
        #expect(c.submits.map(\.kind) == ["tab.create"], "a platform that draws no choice")
    }

    @Test func newTabOffersTheChoiceAndOptionInvertsIt() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        #expect(m.dialogs.agentPick?.action == .newTab(workspaceId: "w1"))
        #expect(m.dialogs.agentPick?.title == "New Tab" && m.dialogs.agentPick?.offersShell == true)
        #expect(c.submits.isEmpty)
        m.cancelAgentPick()
        m.optionKeyHeld = { true }
        m.launches.settings.chooseAgent = false
        await m.newTab(in: w1)
        #expect(m.dialogs.agentPick != nil && c.submits.isEmpty, "Shell in Settings, ⌥: the choice")
        m.cancelAgentPick()
        m.launches.settings.chooseAgent = true
        await m.newTab(in: w1)
        #expect(m.dialogs.agentPick == nil && c.submits.map(\.kind) == ["tab.create"], "⌥: a shell")
    }

    /// ⌥ in the shortcut that runs a create is not the ⌥ that inverts Settings › Agents: ⌥/ bound to
    /// Split Down offers the choice as ⌘⇧D does; ⌥ added to a create's own shortcut, or held during
    /// a click, still inverts.
    @Test func optionInTheCreatesOwnShortcutIsNoInversion() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        let optionSlash = KeyChord("/", [.option])
        #expect(m.shortcuts.assign(optionSlash, to: .splitDown) == .assigned)
        m.optionKeyHeld = { true }
        m.keyPressed = { optionSlash }
        #expect(!m.agentChoiceInverted(), "⌥/ is Split Down's shortcut")
        await m.split("m1", "p1", .down)
        #expect(m.dialogs.agentPick?.action == .split(paneId: "p1", direction: .down) && c.submits.isEmpty, "⌥/: the choice")
        m.cancelAgentPick()
        m.keyPressed = { KeyChord("t", [.option, .command]) }
        #expect(m.agentChoiceInverted(), "⌥⌘T: no command has it, ⌥ inverts New Tab")
        m.keyPressed = { nil }
        #expect(m.agentChoiceInverted(), "a click with ⌥ held")
        await m.split("m1", "p1", .down)
        #expect(m.dialogs.agentPick == nil && c.submits.map(\.kind) == ["pane.split"], "⌥ click: a shell")
        m.optionKeyHeld = { false }
        m.keyPressed = { optionSlash }
        #expect(!m.agentChoiceInverted(), "no ⌥ held")
    }

    /// The iPhone's New Tabs and Panes switch: Choose Agent offers the sheet, Shell
    /// without ⌥ (the iPhone has none) makes New Tab and Split open a shell.
    @Test func theShellSettingOpensAShellWithoutOption() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        await m.split("m1", "p1", .down)
        #expect(m.dialogs.agentPick?.action == .split(paneId: "p1", direction: .down) && c.submits.isEmpty)
        m.cancelAgentPick()
        m.launches.settings.chooseAgent = false
        await m.newTab(in: w1)
        await m.split("m1", "p1", .down)
        #expect(m.dialogs.agentPick == nil && c.submits.map(\.kind) == ["tab.create", "pane.split"])
    }

    @Test func shellOnlyRuntimeHasNoSheet() async {
        let c = launchClient { $0.runtimes[0].launchers = [] }
        c.submitResult = created
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        #expect(m.dialogs.agentPick == nil && c.submits.map(\.kind) == ["tab.create"])
    }

    /// Settings › Agents leaves one row (Claude Code; pi and Shell switched off): New Tab and Split
    /// start it at once, with its YOLO default, as if the sheet had been shown and confirmed.
    @Test func oneRowStartsItsAgentWithoutTheSheet() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.launches.settings.update("pi") { $0.offered = false }
        m.launches.settings.update(AgentLaunchSettings.shell) { $0.offered = false }
        m.launches.settings.update("claude") { $0.yolo = true }
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        #expect(m.dialogs.agentPick == nil, "one row: nothing to choose")
        #expect(c.submits.map(\.kind) == ["tab.create", "agent.launch"])
        #expect(c.submits.last?.input == #"{"agent":"claude","terminal_id":"x9","yolo":true}"#)
        await m.split("m1", "p1", .right)
        #expect(m.dialogs.agentPick == nil)
        #expect(c.submits.map(\.kind) == ["tab.create", "agent.launch", "pane.split", "agent.launch"])
        #expect(c.submits.last?.input == #"{"agent":"claude","terminal_id":"x8","yolo":true}"#)
        #expect(m.launches.settings.lastUsed["m1"] == "claude")
    }

    /// More than one row opens the sheet, in the settings' order; Shell is a row.
    @Test func moreThanOneRowOpensTheSheet() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        m.launches.settings.update(AgentLaunchSettings.shell) { $0.offered = false }
        m.launches.settings.move("pi", onto: "claude", in: m.launches.settings.entries.map(\.agent))
        await m.newTab(in: w1)
        #expect(m.dialogs.agentPick.map { m.agentPickTiles($0).map(\.id) } == ["pi", "claude"], "two agents")
        m.cancelAgentPick()
        m.launches.settings.update(AgentLaunchSettings.shell) { $0.offered = true }
        m.launches.settings.update("pi") { $0.offered = false }
        await m.split("m1", "p1", .right)
        #expect(m.dialogs.agentPick.map { m.agentPickTiles($0).map(\.id) } == ["claude", "shell"], "one agent and Shell")
        #expect(c.submits.isEmpty)
    }

    @Test func newWorkspaceWithOneRowStartsItWithoutTheAgentRow() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.launches.settings.update("claude") { $0.offered = false }
        m.launches.settings.update(AgentLaunchSettings.shell) { $0.offered = false }
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        #expect(m.newWorkspaceAgentTiles(m.dialogs.newWorkspace!).isEmpty, "one row: no Agent row")
        await m.submitNewWorkspace()
        #expect(c.submits.map(\.kind) == ["workspace.create", "agent.launch"])
        #expect(c.submits.last?.input == #"{"agent":"pi","terminal_id":"x9"}"#)
        #expect(m.launches.settings.lastUsed["m1"] == "pi")
    }

    @Test func createThenLaunchInTheNewTerminal() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        m.moveAgentPick(1)
        m.moveAgentPick(-1)
        m.toggleAgentPickYolo()
        await m.submitAgentPick()
        #expect(m.dialogs.agentPick == nil)
        #expect(c.submits.map(\.kind) == ["tab.create", "agent.launch"], "the create first, then the launch as a command of its own")
        #expect(c.submits[1].input == #"{"agent":"claude","terminal_id":"x9","yolo":true}"#)
        #expect(c.submits[1].runtime == "r1")
        #expect(m.launches.settings.lastUsed["m1"] == "claude")
        #expect(!m.launches.settings.yoloDefault("claude"), "the sheet's YOLO is not remembered")
        #expect(m.launches.pending("m1", "x9")?.name == "Claude Code")
        // The pane shows the starting chat under the launcher's name until the catalog shows the launch.
        await change(c, m) { addNewTab(&$0) }
        #expect(m.paneLaunch("m1", "p9")?.state == .starting && m.paneLaunch("m1", "p9")?.id == "")
        #expect(m.paneMode("m1", "p9") == .chat)
        #expect(m.paneName("p9", machineId: "m1") == "Claude Code")
        #expect(m.canToggleChat("m1", "p9") == .enabled)
        await change(c, m) { $0.terminals[$0.terminals.count - 1].launch = launch(.asking) }
        #expect(m.launches.pending("m1", "x9") == nil)
        #expect(m.paneLaunch("m1", "p9")?.id == "l1")
    }

    @Test func shellInTheSheetCreatesOnly() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        await m.split("m1", "p1", .down)
        #expect(m.dialogs.agentPick?.action == .split(paneId: "p1", direction: .down))
        #expect(m.dialogs.agentPick?.title == "Split Down")
        m.selectAgentPick(AgentLaunchSettings.shell)
        await m.submitAgentPick()
        #expect(c.submits.map(\.kind) == ["pane.split"])
        #expect(m.launches.settings.lastUsed["m1"] == "shell")
        #expect(m.launches.pending.isEmpty)
    }

    @Test func aRefusedLaunchToastsAndShowsTheTerminal() async {
        let c = launchClient()
        c.submitResult = { kind in
            kind == "agent.launch"
                ? SubmitOutcome(commandId: "c-l", status: .rejected, errorCode: "rejected", errorMessage: "busy", errorReason: "terminal_busy")
                : created(kind)
        }
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        await m.submitAgentPick()
        #expect(m.commands.toasts.toasts.last?.message == "Couldn’t start Claude Code: The terminal is busy or not ready yet.")
        #expect(m.launches.pending.isEmpty)
        await change(c, m) { addNewTab(&$0) }
        #expect(m.paneMode("m1", "p9") == .terminal)
    }

    @Test func anUnknownOutcomeIsNeverResentAndHoldsNothing() async {
        let c = launchClient()
        c.submitResult = { kind in kind == "agent.launch" ? SubmitOutcome(commandId: "c-l", status: .outcomeUnknown, tracked: true) : created(kind) }
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        await m.newTab(in: w1)
        await m.submitAgentPick()
        #expect(c.submits.map(\.kind) == ["tab.create", "agent.launch"])
        #expect(m.launches.pending.isEmpty && m.commands.toasts.toasts.isEmpty, "the catalog decides")
    }

    @Test func refusalWords() {
        #expect(AppModel.launchRefusalText("agent_unknown", code: "rejected", message: nil, agent: "Claude Code", machine: "mac")
                == "Claude Code is not installed on mac.")
        #expect(AppModel.launchRefusalText("yolo_unsupported", code: "rejected", message: nil, agent: "pi", machine: "mac")
                == "pi has no YOLO mode.")
        #expect(AppModel.launchRefusalText("launch_active", code: "rejected", message: nil, agent: "Claude Code", machine: "mac")
                == "Claude Code is already starting there.")
        #expect(AppModel.launchRefusalText("terminal_busy", code: "rejected", message: "pane is busy", agent: "pi", machine: "mac")
                == "The terminal is busy or not ready yet.")
        // An older hub or source that does not offer agent.launch: the code's words, never the code.
        #expect(AppModel.launchRefusalText(nil, code: "command_not_supported", message: "unknown command kind agent.launch",
                                           agent: "pi", machine: "mac") == "Herdr doesn’t support this here.")
    }

    @Test func startAgentIsOfferedOnAnIdleShellOnly() async {
        let c = launchClient()
        c.submitResult = created
        let m = await startedModel(c)
        #expect(m.canStartAgent("m1", "p3") == .hidden, "a platform that draws no choice")
        m.offersAgentPick = true
        #expect(m.canStartAgent("m1", "p3") == .enabled)
        #expect(m.canStartAgent("m1", "p2") == .hidden, "an agent's terminal")
        await change(c, m) { $0.terminals[2].launch = launch(.starting) }
        #expect(m.canStartAgent("m1", "p3") == .hidden, "already starting")
        await change(c, m) { $0.terminals[2].launch = launch(.needsTerminal, final: true) }
        #expect(m.canStartAgent("m1", "p3") == .enabled, "an ended launch: another may start")
        await change(c, m) { $0.terminals[2].launch = nil; $0.runtimes[0].capabilities.removeAll { $0 == "agent.launch" } }
        #expect(m.canStartAgent("m1", "p3") == .hidden, "the runtime starts no agents")
    }

    @Test func startAgentLaunchesInThePanesTerminal() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.showTerminal("m1", "p3")
        m.openStartAgent("m1", "p3")
        let f = m.dialogs.agentPick
        #expect(f?.action == .startAgent(paneId: "p3", terminalId: "x3") && f?.offersShell == false)
        #expect(f.map { m.agentPickTiles($0).map(\.id) } == ["claude", "pi"], "no Shell tile")
        m.selectAgentPick("pi")
        await m.submitAgentPick()
        #expect(c.submits.map(\.kind) == ["agent.launch"])
        #expect(c.submits[0].input == #"{"agent":"pi","terminal_id":"x3"}"#)
        #expect(m.launches.settings.lastUsed["m1"] == nil, "Start Agent… is no create")
        #expect(m.paneMode("m1", "p3") == .chat, "the earlier Open Terminal no longer applies")
    }

    @Test func paneModeWhileLaunching() async {
        let c = launchClient { $0.terminals[2].launch = launch(.asking) }
        let m = await startedModel(c)
        #expect(m.paneMode("m1", "p3") == .chat)
        m.showTerminal("m1", "p3")
        #expect(m.paneMode("m1", "p3") == .terminal, "Open Terminal")
        m.chats.clearMode(machineId: "m1", paneId: "p3")
        await change(c, m) { $0.terminals[2].launch = nil }
        #expect(m.paneMode("m1", "p3") == .terminal, "declined: the launch went without a session")
        #expect(PaneModePolicy.defaultMode(nil, launching: true) == .chat)
    }

    /// The chat page of a pane whose agent is being started holds the messages waiting for it: it is
    /// kept (it was dropped as a pane without a conversation) until the launch goes without a session.
    @Test func aLaunchingPaneHasAChatPageUntilItsLaunchGoesWithoutASession() async {
        let c = launchClient { $0.terminals[2].launch = launch(.starting) }
        let m = await startedModel(c)
        #expect(m.paneHasChatPage("m1", "p3"))
        #expect(m.chatBinding("m1", "p3")?.conversationId == nil)
        await change(c, m) { $0.terminals[2].launch = nil }
        #expect(!m.paneHasChatPage("m1", "p3"), "declined: the page is told the launch is gone")
        await change(c, m) { $0.terminals[2].launch = launch(.ready, id: "l2") }
        await change(c, m) {
            $0.terminals[2].launch = nil
            $0.terminals[2].chatBinding = .bound(conversationId: "conv-9", token: "t", agentKind: "claude", agentName: "Claude Code")
        }
        #expect(m.paneHasChatPage("m1", "p3"), "bound: the conversation's page")
    }

    @Test func newWorkspaceStartsTheChosenAgent() async {
        let c = launchClient()
        c.submitResult = created
        let m = await choosingModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        let f = m.dialogs.newWorkspace!
        #expect(m.newWorkspaceAgentTiles(f).map(\.id) == ["claude", "pi", "shell"])
        m.dialogs.newWorkspace?.agentPick?.picked = "pi"
        await m.submitNewWorkspace()
        #expect(c.submits.map(\.kind) == ["workspace.create", "agent.launch"])
        #expect(c.submits[1].input == #"{"agent":"pi","terminal_id":"x9"}"#)
        #expect(m.launches.settings.lastUsed["m1"] == "pi")
    }

    @Test func newWorkspaceWithoutAgentsHasNoRow() async {
        let c = launchClient { $0.runtimes[0].launchers = [] }
        c.submitResult = created
        let m = await choosingModel(c)
        m.openNewWorkspace(machineId: "m1")
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        #expect(m.newWorkspaceAgentTiles(m.dialogs.newWorkspace!).isEmpty)
        await m.submitNewWorkspace()
        #expect(c.submits.map(\.kind) == ["workspace.create"])
    }

    @Test func thePagesLaunchCommandsAddTheTerminal() async {
        let c = launchClient { $0.terminals[2].launch = launch(.asking) }
        c.submitResult = { kind in
            kind == "launch.send"
                ? SubmitOutcome(commandId: "c-s", status: .rejected, errorCode: "rejected", errorMessage: "ended", errorReason: "launch_ended")
                : SubmitOutcome(commandId: "c-a", status: .accepted)
        }
        let m = await startedModel(c)
        let a = await m.submitLaunchCommand("launch.answer", machineId: "m1", paneId: "p3",
                                            input: ["launch_id": .string("l1"), "request_id": .string("q1"), "option_id": .string("trust")],
                                            done: { _ in })
        #expect(a == AppModel.LaunchReceipt(commandId: "c-a", receipt: "delivered"))
        #expect(c.submits[0].input == #"{"launch_id":"l1","option_id":"trust","request_id":"q1","terminal_id":"x3"}"#)
        #expect(c.submits[0].runtime == "r1")
        let s = await m.submitLaunchCommand("launch.send", machineId: "m1", paneId: "p3",
                                            input: ["launch_id": .string("l1"), "text": .string("hello")], done: { _ in })
        #expect(s.receipt == "refused" && s.reason == "launch_ended" && s.commandId == "c-s")
    }

    /// Send anyway on a launch (03.03 §9): `force` goes in the input as the page gives it, and a refusal that may
    /// be overridden comes back with its mark and diagnosis, at once and once followed to its final record.
    @Test func aLaunchMessageSentAnywayAndARefusalThatMayBeOverridden() async {
        let c = launchClient { $0.terminals[2].launch = launch(.ready) }
        let diag = ScreenDiagnosisValue(screenShape: "rule(─,full) / prompt(›,bold)", agentVersion: "0.174.0")
        c.submitResult = { _ in
            var o = SubmitOutcome(commandId: "c-s", status: .rejected, errorCode: "capability_unavailable", errorMessage: "not recognised",
                                  errorReason: "screen_unknown")
            o.errorOverridable = true
            o.errorDiagnosis = diag
            return o
        }
        let m = await startedModel(c)
        let r = await m.submitLaunchCommand("launch.send", machineId: "m1", paneId: "p3",
                                            input: ["launch_id": .string("l1"), "text": .string("hello"), "force": .bool(true)], done: { _ in })
        #expect(c.submits[0].input == #"{"force":true,"launch_id":"l1","terminal_id":"x3","text":"hello"}"#)
        #expect(r.receipt == "refused" && r.reason == "screen_unknown" && r.overridable && r.diagnosis == diag)
        // Followed: the final record's refusal carries the same.
        var rec = CommandRecordInfo(id: "c-f", kind: "launch.send", state: .failed, errorCode: "capability_unavailable")
        rec.errorReason = "screen_unknown"
        rec.errorOverridable = true
        rec.errorDiagnosis = diag
        let f = AppModel.receipt(of: rec, commandId: "c-f")
        #expect(f.overridable && f.diagnosis == diag && f.reason == "screen_unknown")
        // Not overridable: neither.
        let busy = AppModel.receipt(of: CommandRecordInfo(id: "c-b", kind: "launch.send", state: .failed, errorCode: "rejected"), commandId: "c-b")
        #expect(!busy.overridable && busy.diagnosis == nil)
    }

    @Test func aFollowedLaunchCommandIsAnsweredOnceFinal() async {
        let c = launchClient { $0.terminals[2].launch = launch(.ready) }
        c.submitResult = { _ in SubmitOutcome(commandId: "c-s", status: .outcomeUnknown, tracked: true) }
        let m = await startedModel(c)
        let final = Seen<AppModel.LaunchReceipt>()
        let r = await m.submitLaunchCommand("launch.send", machineId: "m1", paneId: "p3",
                                            input: ["launch_id": .string("l1"), "text": .string("hello")], done: { final.values.append($0) })
        #expect(r.receipt == "pending" && final.values.isEmpty)
        m.launches.resolved(CommandRecordInfo(id: "c-s", kind: "launch.send", state: .submitted))
        #expect(final.values == [AppModel.LaunchReceipt(commandId: "c-s", receipt: "delivered")])
        c.submitResult = { _ in SubmitOutcome(commandId: "c-u", status: .outcomeUnknown) }
        let u = await m.submitLaunchCommand("launch.send", machineId: "m1", paneId: "p3",
                                            input: ["launch_id": .string("l1"), "text": .string("again")], done: { _ in })
        #expect(u.receipt == "unknown", "not followed: nothing waits")
    }

    @Test func unblockResolvesTheCommandAndNeverResends() async {
        let c = launchClient { $0.terminals[2].launch = launch(.ready) }
        c.submitResult = { _ in SubmitOutcome(commandId: "c-s", status: .outcomeUnknown, tracked: true) }
        let m = await startedModel(c)
        let final = Seen<AppModel.LaunchReceipt>()
        _ = await m.submitLaunchCommand("launch.send", machineId: "m1", paneId: "p3",
                                        input: ["launch_id": .string("l1"), "text": .string("hello")], done: { final.values.append($0) })
        await m.resolveLaunchCommand(machineId: "m1", commandId: "c-s")
        #expect(c.resolves == ["m1/c-s"])
        #expect(c.submits.map(\.kind) == ["launch.send"], "nothing resent")
        // Still followed: once its record is final (unknown), resolved again; its answer is not passed on.
        m.launches.resolved(CommandRecordInfo(id: "c-s", kind: "launch.send", state: .outcomeUnknown))
        await settle { c.resolves.count == 2 }
        #expect(c.resolves == ["m1/c-s", "m1/c-s"])
        #expect(final.values.isEmpty, "let go: its late answer is not passed on")
    }
}

/// p8 (terminal x8) below p1 in t1, as the catalog shows it after Split Down of p1.
private func addSplitPane(_ cat: inout CatalogSnapshot) {
    let i = cat.tabs.firstIndex { $0.id == "t1" }!
    cat.tabs[i].paneIds = ["p1", "p8", "p2"]
    cat.tabs[i].layout = .split(.horizontal, ratio: 0.5, first: .split(.vertical, ratio: 0.5, first: .pane("p1"), second: .pane("p8")),
                                second: .pane("p2"))
    cat.panes.append(PaneInfo(id: "p8", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x8")))
    cat.terminals.append(TerminalInfo(id: "x8", runtimeId: "r1", label: "shell", paneIds: ["p8"]))
}

/// A create shows its pane the moment it is confirmed (PendingPanes.swift): before the source
/// answers, under this window's id; then under the id the create returned; gone once the catalog
/// lists it. A refused create takes it away again.
@Suite("Pending panes") @MainActor
struct PendingPaneTests {
    @Test func aSplitShowsItsAgentsPaneFocusedBeforeTheCreateAnswers() async {
        let c = launchClient()
        c.submitResult = created
        c.holds = ["pane.split"]
        let m = await choosingModel(c)
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        await m.split("m1", "p1", .down)
        let submit = Task { await m.submitAgentPick() }
        await settle { c.submits.count == 1 }
        #expect(m.dialogs.agentPick == nil, "the sheet closed")
        let pending = m.focusedPaneId ?? ""
        #expect(m.pendingPane("m1", pending)?.agent == "claude", "the new pane is focused before the split answers")
        #expect(m.displayedTab?.paneIds == ["p1", pending, "p2"])
        #expect(m.displayedTab?.layout == .split(.horizontal, ratio: 0.5,
                                                first: .split(.vertical, ratio: 0.5, first: .pane("p1"), second: .pane(pending)),
                                                second: .pane("p2")), "below the pane split")
        #expect(m.paneLaunch("m1", pending)?.state == .starting && m.paneLaunch("m1", pending)?.id == "")
        #expect(m.paneMode("m1", pending) == .chat, "the starting chat")
        #expect(m.paneName(pending, machineId: "m1") == "Claude Code")
        #expect(m.canToggleChat("m1", pending) == .hidden && m.canSplit("m1", pending) == .hidden)
        // A catalog change meanwhile does not take the focus away from it.
        await change(c, m) { $0.tabs[0].label = "renamed" }
        #expect(m.focusedPaneId == pending)

        c.release("pane.split")
        await submit.value
        #expect(c.submits.map(\.kind) == ["pane.split", "agent.launch"])
        #expect(m.focusedPaneId == "p8", "the pane the split returned, before the catalog lists it")
        #expect(m.displayedTab?.paneIds == ["p1", "p8", "p2"])
        #expect(m.pendingPane("m1", "p8")?.id == pending, "the same pending pane: its page goes on under the new id")
        #expect(m.paneLaunch("m1", "p8")?.state == .starting && m.paneMode("m1", "p8") == .chat)

        await change(c, m) { addSplitPane(&$0) }
        #expect(m.pendingPanes.panes.isEmpty, "the catalog lists it")
        #expect(m.focusedPaneId == "p8")
        #expect(m.paneLaunch("m1", "p8")?.state == .starting, "the launch placeholder until the catalog shows the launch")
    }

    @Test func aNewShellTabShowsAtOnceAndTakesTheIdsItsCreateReturned() async {
        let c = launchClient()
        c.submitResult = created
        c.holds = ["tab.create"]
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        let create = Task { await m.newTab(in: w1) }
        await settle { c.submits.count == 1 }
        let tab = m.displayedTab
        #expect(m.tabs.map(\.id) == ["t1", "t2", tab?.id ?? ""], "a new tab after the others, selected")
        #expect(tab?.label == "Shell" && tab?.paneIds.count == 1)
        let pending = m.focusedPaneId ?? ""
        #expect(m.pendingPane("m1", pending) != nil && tab?.paneIds == [pending])
        #expect(m.paneMode("m1", pending) == .terminal && m.paneLaunch("m1", pending) == nil, "a shell: its empty terminal")
        #expect(m.paneName(pending, machineId: "m1") == "Shell")

        c.release("tab.create")
        await create.value
        #expect(m.displayedTab?.id == "t9" && m.focusedPaneId == "p9")
        #expect(m.tabs.map(\.id) == ["t1", "t2", "t9"])

        await change(c, m) { addNewTab(&$0) }
        #expect(m.pendingPanes.panes.isEmpty)
        #expect(m.displayedTab?.id == "t9" && m.focusedPaneId == "p9" && m.tabs.map(\.id) == ["t1", "t2", "t9"])
    }

    @Test func aRefusedCreateTakesItsPaneAwayAndShowsWhereItWasAskedFrom() async {
        let c = launchClient()
        c.submitResult = { _ in SubmitOutcome(commandId: "c", status: .rejected, errorCode: "layout_conflict", errorMessage: "no") }
        c.holds = ["pane.split", "tab.create"]
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        let split = Task { await m.split("m1", "p2", .right) }
        await settle { c.submits.count == 1 }
        #expect(m.focusedPaneId.map { m.pendingPane("m1", $0) != nil } == true)
        c.release("pane.split")
        await split.value
        #expect(m.pendingPanes.panes.isEmpty)
        #expect(m.focusedPaneId == "p2", "the pane split")
        #expect(m.displayedTab?.paneIds == ["p1", "p2"])
        #expect(m.commands.toasts.toasts.count == 1, "the refusal is said")

        let tab = Task { await m.newTab(in: w1) }
        await settle { c.submits.count == 2 }
        #expect(m.displayedTab?.id != "t1")
        c.release("tab.create")
        await tab.value
        #expect(m.pendingPanes.panes.isEmpty)
        #expect(m.displayedTab?.id == "t1" && m.tabs.map(\.id) == ["t1", "t2"], "the tab New Tab was asked from")
    }

    @Test func aNewWorkspaceShowsItsPaneOnceTheSheetAnswers() async {
        let c = launchClient()
        c.submitResult = created
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.openNewWorkspace()
        m.dialogs.newWorkspace?.editFolder("~/tmp-x")
        await m.submitNewWorkspace()
        #expect(m.dialogs.newWorkspace == nil)
        #expect(m.window.selectedWorkspace?.workspaceId == "w9" && m.selectedWorkspace == nil, "not in the catalog yet")
        #expect(m.displayedTab?.id == "t9" && m.focusedPaneId == "p9", "its tab and pane show meanwhile")
        #expect(m.pendingPane("m1", "p9") != nil)
        await change(c, m) { cat in
            cat.workspaces.append(WorkspaceInfo(id: "w9", runtimeId: "r1", label: "tmp-x", order: 3, tabIds: ["t9"]))
            cat.tabs.append(TabInfo(id: "t9", workspaceId: "w9", runtimeId: "r1", label: "tmp-x", paneIds: ["p9"], layout: .pane("p9")))
            cat.panes.append(PaneInfo(id: "p9", runtimeId: "r1", workspaceId: "w9", tabId: "t9", content: .terminal("x9")))
            cat.terminals.append(TerminalInfo(id: "x9", runtimeId: "r1", label: "shell", paneIds: ["p9"]))
        }
        #expect(m.pendingPanes.panes.isEmpty)
        #expect(m.selectedWorkspace?.id == "w9" && m.displayedTab?.id == "t9" && m.focusedPaneId == "p9")
    }

    @Test func aPendingPaneTheCatalogNeverListsGoesAfterTheLimit() async {
        let c = launchClient()
        c.submitResult = created
        let m = await startedModel(c)
        m.select(rowId: "n-w1")
        m.window.selectTab("t1", in: "w1")
        await m.split("m1", "p1", .right)
        #expect(m.focusedPaneId == "p8" && m.pendingPane("m1", "p8") != nil)
        m.pendingPanes.now = { Date().addingTimeInterval(60) }
        m.sweepPending()
        #expect(m.pendingPanes.panes.isEmpty)
        #expect(m.focusedPaneId == "p1", "back on the pane split")
    }
}
