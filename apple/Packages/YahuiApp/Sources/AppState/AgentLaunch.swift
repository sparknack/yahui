import Foundation
import Observation

// Starting an agent in a new terminal (protocol/agent-launch.md, docs/03-agents
// 03.03 §2.2): the catalog's launch values, Settings › Agents, and the choice
// New Workspace, New Worktree, New Tab, Split and Start Agent… offer. Values
// and pure functions over them, no platform UI: the Mac, the iPad and the
// iPhone draw their own sheets over the same model.

// MARK: - Catalog values

/// An agent a runtime can start (`Runtime.launchers`): installed on its machine.
public struct LauncherInfo: Equatable, Hashable, Sendable {
    /// The agent kind; `agent.launch` names it.
    public var agent: String
    public var name: String
    /// What YOLO adds to the command line, as typed; empty: the agent has no such mode.
    public var yoloArgs: [String]

    public init(agent: String, name: String, yoloArgs: [String] = []) {
        self.agent = agent; self.name = name; self.yoloArgs = yoloArgs
    }
}

/// `Terminal.launch`: an agent being started in the terminal's shell, until its session is bound.
public struct TerminalLaunchInfo: Equatable, Hashable, Sendable {
    public enum State: Equatable, Hashable, Sendable {
        case starting, asking, ready, needsTerminal
        case other(String)

        public init(word: String) {
            switch word {
            case "starting": self = .starting
            case "asking": self = .asking
            case "ready": self = .ready
            case "needs_terminal": self = .needsTerminal
            default: self = .other(word)
            }
        }
    }

    /// Assigned by the source; empty for this window's placeholder (`PendingLaunch`).
    public var id: String
    public var agent: String
    /// The launcher's display name (header, sidebar, the page's agent name).
    public var name: String
    public var state: State
    /// `needs_terminal`: why (`signed_out`, `command_not_found`, …).
    public var reason: String?
    public var detail: String?
    /// No agent runs any more; only a new `agent.launch` replaces it.
    public var isFinal: Bool
    /// The launch as the protocol's JSON: what the chat page's `setLaunch` takes.
    public var json: String

    public init(id: String, agent: String, name: String, state: State, reason: String? = nil, detail: String? = nil,
                isFinal: Bool = false, json: String) {
        self.id = id; self.agent = agent; self.name = name; self.state = state; self.reason = reason
        self.detail = detail; self.isFinal = isFinal; self.json = json
    }

    /// This window's placeholder: starting, no id yet.
    public static func placeholder(agent: String, name: String) -> TerminalLaunchInfo {
        TerminalLaunchInfo(id: "", agent: agent, name: name, state: .starting,
                           json: "{\"id\":\"\",\"agent\":\(LaunchJSON.quoted(agent)),\"state\":\"starting\"}")
    }
}

extension RuntimeInfo {
    /// The runtime starts agents (`agent.launch`; `launch.answer` and `launch.send` come with it).
    public var launchesAgents: Bool { supports("agent.launch") }

    public func launcher(_ agent: String) -> LauncherInfo? { launchers.first { $0.agent == agent } }
}

enum LaunchJSON {
    static func quoted(_ s: String) -> String {
        (try? String(data: JSONEncoder().encode(s), encoding: .utf8)) ?? "\"\""
    }
}

// MARK: - Settings › Agents

/// Settings › Agents, kept on this device (never synced): whether New
/// Workspace, New Worktree, New Tab and Split offer a choice of agent or
/// open a shell as before, which tiles the choice offers in what order, and
/// each agent's YOLO default. Shell is one of the tiles (it can be switched
/// off too).
public struct AgentLaunchSettings: Codable, Equatable, Sendable {
    public struct Entry: Codable, Equatable, Hashable, Sendable {
        /// An agent kind, or `AgentLaunchSettings.shell`.
        public var agent: String
        /// Offered as a tile.
        public var offered: Bool
        /// YOLO is ticked when the tile is chosen (agents with YOLO arguments only).
        public var yolo: Bool

        public init(agent: String, offered: Bool = true, yolo: Bool = false) {
            self.agent = agent; self.offered = offered; self.yolo = yolo
        }
    }

    public static let shell = "shell"
    /// The agents Yahui knows, in the default order (others are added as runtimes list them).
    public static let knownAgents = ["claude", "codex", "pi", "omp", "opencode", "agy"]

    /// New workspace, tab and pane: true offers the choice (Choose Agent), false opens a shell (Shell).
    public var chooseAgent: Bool
    /// The tiles' order and switches.
    public var entries: [Entry]
    /// The tile last created with, per machine: the choice selects it first.
    public var lastUsed: [String: String]

    public init(chooseAgent: Bool = true, entries: [Entry] = AgentLaunchSettings.defaultEntries, lastUsed: [String: String] = [:]) {
        self.chooseAgent = chooseAgent; self.entries = entries; self.lastUsed = lastUsed
    }

    public static var defaultEntries: [Entry] { (knownAgents + [shell]).map { Entry(agent: $0) } }

    private enum CodingKeys: String, CodingKey { case chooseAgent, entries, lastUsed }

    // What an earlier build saved keeps its values; a missing key takes its default.
    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        chooseAgent = try c.decodeIfPresent(Bool.self, forKey: .chooseAgent) ?? true
        entries = try c.decodeIfPresent([Entry].self, forKey: .entries) ?? Self.defaultEntries
        lastUsed = try c.decodeIfPresent([String: String].self, forKey: .lastUsed) ?? [:]
        if !entries.contains(where: { $0.agent == Self.shell }) { entries.append(Entry(agent: Self.shell)) }
    }

    public func entry(_ agent: String) -> Entry? { entries.first { $0.agent == agent } }
    /// An agent not listed yet (a runtime started listing it) is offered.
    public func offers(_ agent: String) -> Bool { entry(agent)?.offered ?? true }
    public func yoloDefault(_ agent: String) -> Bool { entry(agent)?.yolo ?? false }

    /// The rows Settings › Agents lists: every entry, and the agents `seen` in
    /// runtimes' launchers that have none yet, before Shell.
    public func rows(adding seen: [String]) -> [Entry] {
        var out = entries
        let at = out.firstIndex { $0.agent == Self.shell } ?? out.endIndex
        let added = seen.reduce(into: [String]()) { acc, a in
            if a != Self.shell, !out.contains(where: { $0.agent == a }), !acc.contains(a) { acc.append(a) }
        }
        out.insert(contentsOf: added.map { Entry(agent: $0) }, at: at)
        return out
    }

    /// Sets an entry's switch or YOLO default (adding the entry before Shell when it is new).
    public mutating func update(_ agent: String, _ change: (inout Entry) -> Void) {
        if let i = entries.firstIndex(where: { $0.agent == agent }) {
            change(&entries[i])
        } else {
            var e = Entry(agent: agent)
            change(&e)
            entries.insert(e, at: entries.firstIndex { $0.agent == Self.shell } ?? entries.endIndex)
        }
    }

    /// The rows in a new order (a drag in Settings): `order` is the agents as shown.
    public mutating func reorder(_ order: [String]) {
        let all = rows(adding: order)
        entries = order.compactMap { a in all.first { $0.agent == a } } + all.filter { !order.contains($0.agent) }
    }

    /// A row dropped on another in Settings › Agents: `agent` takes `target`'s
    /// place in `order` (the rows as shown) and the rows between shift by one.
    public mutating func move(_ agent: String, onto target: String, in order: [String]) {
        guard let to = order.firstIndex(of: target) else { return }
        reorder(Self.moved(agent, to: to, in: order))
    }

    /// Move Up / Move Down in Settings › Agents: `agent` moves `offset` rows in `order`, stopping at the ends.
    public mutating func move(_ agent: String, by offset: Int, in order: [String]) {
        guard let from = order.firstIndex(of: agent) else { return }
        reorder(Self.moved(agent, to: from + offset, in: order))
    }

    /// `order` with `agent` at `index` (clamped to the list).
    static func moved(_ agent: String, to index: Int, in order: [String]) -> [String] {
        guard let from = order.firstIndex(of: agent) else { return order }
        var out = order
        out.remove(at: from)
        out.insert(agent, at: max(0, min(index, out.count)))
        return out
    }
}

/// A row of Settings › Agents (the Mac's and the iPad's page, the iPhone's
/// New Tabs and Panes): the entry, the name it shows, and the YOLO arguments
/// a runtime lists for the agent (empty: no YOLO default to set).
public struct AgentSettingsRow: Equatable, Sendable, Identifiable {
    public var entry: AgentLaunchSettings.Entry
    public var name: String
    public var yoloArgs: [String]

    public init(entry: AgentLaunchSettings.Entry, name: String, yoloArgs: [String] = []) {
        self.entry = entry; self.name = name; self.yoloArgs = yoloArgs
    }

    public var id: String { entry.agent }
    public var isShell: Bool { entry.agent == AgentLaunchSettings.shell }
}

extension AgentLaunchSettings {
    /// Every row (`rows(adding:)` with the agents `launchers` list), named by the
    /// launchers (else by the agent's kind), with the YOLO arguments of the first
    /// launcher that has them.
    public func settingsRows(launchers: [LauncherInfo]) -> [AgentSettingsRow] {
        rows(adding: launchers.map(\.agent)).map { e in
            if e.agent == Self.shell { return AgentSettingsRow(entry: e, name: L10n.t("agents.shell")) }
            let name = launchers.first { $0.agent == e.agent }?.name ?? L10n.agentName(e.agent)
            let yolo = launchers.first { $0.agent == e.agent && !$0.yoloArgs.isEmpty }?.yoloArgs ?? []
            return AgentSettingsRow(entry: e, name: name, yoloArgs: yolo)
        }
    }
}

// MARK: - The choice

/// A tile of the choice: an agent the runtime can start, or the plain shell.
public struct AgentTile: Equatable, Hashable, Sendable, Identifiable {
    /// The agent kind, or `AgentLaunchSettings.shell`.
    public var id: String
    public var name: String
    /// Empty: no YOLO mode (the YOLO row is greyed), and always for Shell.
    public var yoloArgs: [String]

    public init(id: String, name: String, yoloArgs: [String] = []) {
        self.id = id; self.name = name; self.yoloArgs = yoloArgs
    }

    public var isShell: Bool { id == AgentLaunchSettings.shell }
    public var hasYolo: Bool { !yoloArgs.isEmpty }
}

/// What Create starts in the new terminal.
public struct AgentLaunchRequest: Equatable, Hashable, Sendable {
    public var agent: String
    public var yolo: Bool
    /// The launcher's display name (the placeholder's header and page).
    public var name: String

    public init(agent: String, yolo: Bool, name: String) {
        self.agent = agent; self.yolo = yolo; self.name = name
    }

    /// `agent.launch`'s input for the terminal (`yolo` left out when false).
    public func input(terminalId: String) -> JSONValue {
        var o: [String: JSONValue] = ["terminal_id": .string(terminalId), "agent": .string(agent)]
        if yolo { o["yolo"] = .bool(true) }
        return .object(o)
    }
}

public enum AgentChoice {
    /// The tiles on a runtime: the agents switched on in Settings › Agents that
    /// the runtime can start (its `launchers`, and only with `agent.launch`), in
    /// the settings' order, then Shell where it is switched on.
    public static func tiles(_ s: AgentLaunchSettings, runtime: RuntimeInfo?) -> [AgentTile] {
        let launchers = runtime.map { $0.launchesAgents ? $0.launchers : [] } ?? []
        let order = s.rows(adding: launchers.map(\.agent))
        return order.compactMap { e in
            guard e.offered else { return nil }
            if e.agent == AgentLaunchSettings.shell { return AgentTile(id: e.agent, name: L10n.t("agents.shell")) }
            guard let l = launchers.first(where: { $0.agent == e.agent }) else { return nil }
            return AgentTile(id: l.agent, name: l.name, yoloArgs: l.yoloArgs)
        }
    }

    /// What a create does with the tiles.
    public enum Decision: Equatable, Sendable {
        /// A shell: no agent among the tiles, or Settings › Agents says Shell.
        case shell
        /// The only tile, an agent, at once: there is nothing to choose.
        case only(AgentTile)
        /// The choice: more than one tile (Shell is one).
        case choose
    }

    /// Choose Agent (Shell while ⌥ is held: `inverted`) decides by the tiles; Shell opens a shell.
    public static func decision(_ s: AgentLaunchSettings, tiles: [AgentTile], inverted: Bool = false) -> Decision {
        s.chooseAgent != inverted ? decision(tiles) : .shell
    }

    /// A shell without an agent tile; the agent alone when it is the only tile; else the choice.
    public static func decision(_ tiles: [AgentTile]) -> Decision {
        guard tiles.contains(where: { !$0.isShell }) else { return .shell }
        if tiles.count == 1, let only = tiles.first { return .only(only) }
        return .choose
    }
}

/// The choice made in a sheet: the tile picked and the YOLO boxes changed
/// there. Neither is remembered as a setting (the tile is remembered as the
/// machine's last used once created).
public struct AgentPick: Equatable, Sendable {
    /// The tile picked here; nil: the default.
    public var picked: String?
    /// Per tile: YOLO ticked or cleared here (absent: the setting).
    public var yolo: [String: Bool]

    public init(picked: String? = nil, yolo: [String: Bool] = [:]) { self.picked = picked; self.yolo = yolo }

    /// The tile shown selected: the picked one while offered, else the one last
    /// used on the machine, else the first.
    public func selected(in tiles: [AgentTile], lastUsed: String?) -> AgentTile? {
        for id in [picked, lastUsed].compactMap({ $0 }) { if let t = tiles.first(where: { $0.id == id }) { return t } }
        return tiles.first
    }

    /// YOLO is on for `tile`: as ticked here, else its setting; never without YOLO arguments.
    public func yoloOn(_ tile: AgentTile, settings: AgentLaunchSettings) -> Bool {
        tile.hasYolo && (yolo[tile.id] ?? settings.yoloDefault(tile.id))
    }

    /// ← / →: the neighbouring tile (stays at the ends).
    public mutating func move(_ by: Int, in tiles: [AgentTile], lastUsed: String?) {
        guard let s = selected(in: tiles, lastUsed: lastUsed), let i = tiles.firstIndex(of: s) else { return }
        picked = tiles[max(0, min(tiles.count - 1, i + by))].id
    }

    /// Space or a click on the YOLO row: flips it for the selected tile (nothing without YOLO arguments).
    public mutating func toggleYolo(in tiles: [AgentTile], lastUsed: String?, settings: AgentLaunchSettings) {
        guard let t = selected(in: tiles, lastUsed: lastUsed), t.hasYolo else { return }
        yolo[t.id] = !yoloOn(t, settings: settings)
    }

    /// What Create starts: the selected agent with its YOLO; nil for Shell (or no tile).
    public func request(in tiles: [AgentTile], lastUsed: String?, settings: AgentLaunchSettings) -> AgentLaunchRequest? {
        guard let t = selected(in: tiles, lastUsed: lastUsed), !t.isShell else { return nil }
        return AgentLaunchRequest(agent: t.id, yolo: yoloOn(t, settings: settings), name: t.name)
    }
}

// MARK: - The sheet of New Tab, Split and Start Agent…

/// The choice sheet of New Tab, Split Right / Down and Start Agent… (New
/// Workspace and New Worktree carry the same choice in their own sheets).
public struct AgentPickForm: Equatable, Sendable, Identifiable {
    public enum Action: Equatable, Sendable {
        case newTab(workspaceId: String)
        case split(paneId: String, direction: AppModel.SplitDirection)
        /// An idle shell pane: the agent starts in its terminal (no Shell tile).
        case startAgent(paneId: String, terminalId: String)
    }

    public let id = "agentPick"
    public var machineId: String
    public var runtimeId: String
    public var action: Action
    /// The folder the new terminal opens in, shown read-only (nil: not known).
    public var folder: String?
    public var pick = AgentPick()
    public var submitting = false
    public var formError: String?

    public init(machineId: String, runtimeId: String, action: Action, folder: String?) {
        self.machineId = machineId; self.runtimeId = runtimeId; self.action = action; self.folder = folder
    }

    public var title: String {
        switch action {
        case .newTab: L10n.t("sheet.agentPick.newTab")
        case .split(_, let d): L10n.t(d == .down ? "sheet.agentPick.splitDown" : "sheet.agentPick.splitRight")
        case .startAgent: L10n.t("sheet.agentPick.startAgent")
        }
    }

    public var offersShell: Bool { if case .startAgent = action { return false }; return true }
}

// MARK: - The store

/// A launch this window asked for whose terminal shows none in the catalog
/// yet: the pane shows the starting chat meanwhile (the local placeholder).
public struct PendingLaunch: Equatable, Sendable {
    public var machineId: String
    public var terminalId: String
    public var agent: String
    public var name: String
    /// The catalog showed the terminal (the create's patch can come after its answer).
    public var seen = false
}

/// Settings › Agents, this window's launch placeholders, and the answers of
/// launch commands whose outcome came later.
@MainActor @Observable public final class LaunchStore {
    /// Settings › Agents (saved on every change).
    public var settings: AgentLaunchSettings { didSet { if settings != oldValue { storage.save(settings, forKey: PreferenceKey.agentLaunch) } } }
    /// By machine/terminal.
    public private(set) var pending: [String: PendingLaunch] = [:]
    @ObservationIgnored private let storage: PreferenceStorage
    /// `launch.answer` / `launch.send` the library follows (`tracked`): told once it is final.
    @ObservationIgnored private var waiting: [String: @MainActor (CommandRecordInfo?) -> Void] = [:]

    public init(storage: PreferenceStorage) {
        self.storage = storage
        settings = storage.load(AgentLaunchSettings.self, forKey: PreferenceKey.agentLaunch) ?? AgentLaunchSettings()
    }

    static func key(_ machineId: String, _ terminalId: String) -> String { "\(machineId)/\(terminalId)" }

    public func pending(_ machineId: String, _ terminalId: String) -> PendingLaunch? { pending[Self.key(machineId, terminalId)] }

    func hold(_ p: PendingLaunch) { pending[Self.key(p.machineId, p.terminalId)] = p }
    func drop(_ machineId: String, _ terminalId: String) { pending.removeValue(forKey: Self.key(machineId, terminalId)) }

    /// A placeholder ends once the catalog shows the launch (or the session is
    /// already bound) or the terminal is gone.
    func catalogChanged(_ catalogs: [String: CatalogSnapshot]) {
        for k in Array(pending.keys) {
            guard let p = pending[k], let c = catalogs[p.machineId], !c.stale else { continue }
            if let t = c.terminal(p.terminalId) {
                if t.launch != nil || t.chatBinding?.conversationId != nil || !t.live {
                    pending.removeValue(forKey: k)
                } else if !p.seen {
                    pending[k]?.seen = true
                }
            } else if p.seen {
                pending.removeValue(forKey: k)
            }
        }
    }

    /// Remembers the machine's last used tile.
    func used(_ tile: String, machineId: String) {
        if settings.lastUsed[machineId] != tile { settings.lastUsed[machineId] = tile }
    }

    func wait(_ commandId: String, _ done: @escaping @MainActor (CommandRecordInfo?) -> Void) { waiting[commandId] = done }

    /// The library followed a command to its final record (`commandResolved`).
    func resolved(_ record: CommandRecordInfo) { waiting.removeValue(forKey: record.id)?(record) }

    /// The library stopped following it (`commandUnconfirmed`).
    func unconfirmed(_ commandId: String) { waiting.removeValue(forKey: commandId)?(nil) }

    /// The page let it go: its outcome is no longer answered. Still followed, `then` runs instead once it is final.
    func letGo(_ commandId: String, then: @escaping @MainActor () -> Void) {
        if waiting[commandId] != nil { waiting[commandId] = { _ in then() } }
    }
}
