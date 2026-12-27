import Foundation

/// What changed in the client (the state itself is read back from the client).
public enum ClientSignal: Equatable, Sendable {
    case hubs
    case machines
    case route(machineId: String)
    case discoverySettled
    /// Catalog changes of these machines (coalesced by the library).
    case catalogs([String])
    /// Events were missed: re-read everything.
    case lagged
    /// The hub credentials changed (a hub's new addresses, a machine's own
    /// hub added from its manager's directory or retired): save `hubCredentials()`.
    case hubCredentials
    /// A command whose submit returned `tracked` reached its final record.
    case commandResolved(machineId: String, record: CommandRecordInfo)
    /// A command whose submit returned `tracked` ended without a final
    /// record: the library could not confirm it, stopped following it and
    /// re-reads the machine's catalog. Each tracked command ends in exactly
    /// one of `commandResolved` or `commandUnconfirmed`.
    case commandUnconfirmed(machineId: String, commandId: String, reason: String)
    /// A provider's rate limits changed, or account usage did: re-read
    /// `usage()` and `accountUsage()`.
    case usage
    /// A store's Workspace Groups changed (a snapshot, offline, gone): re-read the sidebar.
    case groups
}

/// A refused Workspace Group write: the protocol's reason code (`group_not_found`,
/// `group_exists`, `invalid_name`, `resource_limit`, `forbidden`, `runtime_offline`,
/// `protocol_unavailable`), or the library's `no_route`.
public struct GroupsError: Error, Equatable, Sendable {
    public var code: String
    public var message: String
    /// `resource_limit`: `groups` or `members` (`details.limit`), and the maximum (`details.max`).
    public var limit: String?
    public var max: Int?

    public init(code: String, message: String = "", limit: String? = nil, max: Int? = nil) {
        self.code = code; self.message = message; self.limit = limit; self.max = max
    }
}

/// The seam between the stores and the Rust client library. `YahuiBridge`
/// implements it over YahuiKit; tests use a fake. Every method may be called
/// from any thread; the stores call it from the main actor.
public protocol ClientAPI: AnyObject, Sendable {
    /// One stream of change signals for the bridge task (client events and
    /// catalog changes merged). Ends when the client shuts down.
    func signals() -> AsyncStream<ClientSignal>
    func hubs() -> [HubInfo]
    func machines() -> [MachineInfo]
    func machineResources(machineId: String) async throws -> MachineResourceSample?
    /// The links of every connected hub that never reached their source
    /// (not in `machines()` yet); changes come as `.machines`.
    func unresolvedMachines() -> [UnresolvedMachineInfo]
    func discoverySettled() -> Bool
    /// The user removed this machine from its hub (the Mac app's Remove…):
    /// it leaves the list once no hub lists it, instead of staying as
    /// unreachable (yahui-client `forget_machine`).
    func forgetMachine(_ machineId: String)
    /// The kept catalog of a watched machine (nil before its first snapshot).
    func catalog(machineId: String) -> CatalogSnapshot?
    func watchCatalog(machineId: String)
    func unwatchCatalog(machineId: String)
    /// The sidebar projection under `preferences` (the library computes it).
    func sidebar(preferences: SidebarPreferences) -> SidebarTree
    /// Recent (yahui-client `recent`): the workspaces shown in the last 24 hours on any device, from each
    /// kept catalog's `shown_at` (an unreachable machine's last known times too) and `own` (this device's
    /// visits), the later of the two. On a machine whose source keeps no times only `own` counts.
    func recentWorkspaces(own: [WorkspaceRef: Date], now: Date) -> Set<WorkspaceRef>
    /// The search over everything (yahui-client `search`; `SearchHit`): `query`'s hits, ranked, at most `limit` (nil:
    /// all); an empty query finds nothing. `preferences`: the sidebar's; `own`: this device's visits.
    func search(_ query: String, preferences: SidebarPreferences, own: [WorkspaceRef: Date], limit: Int?) -> [SearchHit]
    /// One of the empty search field's lists (yahui-client `places`): Recent without `current`, or Nearby with the
    /// index of `current`'s line. `current`: the workspace the window shows; `own`: this device's visits at `now`.
    func places(_ list: SearchList, preferences: SidebarPreferences, own: [WorkspaceRef: Date], now: Date,
                current: WorkspaceRef?) -> SearchPlaces
    /// This device shows the workspace now (`workspace.shown`): the library sends it in the background,
    /// only to a runtime that lists it and at most once a minute per workspace. Called where a visit is
    /// recorded, never for a preload, a peek or a background refresh.
    func workspaceShown(_ workspace: WorkspaceRef)
    /// A dedicated cursor for one store. Its first read is always a snapshot.
    func makeCatalogReader(machineId: String) -> CatalogReader?
    func makeSidebarReader() -> SidebarReader?
    /// Submits one management command; the library generates the command id
    /// and never resubmits. `runtimeId` nil lets the library pick the runtime
    /// from the entities the input names.
    func submit(machineId: String, kind: String, inputJSON: String, runtimeId: String?,
                timeoutMs: UInt32) async throws -> SubmitOutcome
    /// The checkouts of a workspace's repository (`worktree.list`, a read).
    func worktrees(machineId: String, runtimeId: String, workspaceId: String) async throws -> [WorktreeEntry]
    /// A command's journal record (`command.get`), to resolve a pending or
    /// unknown outcome (Check Again).
    func command(machineId: String, commandId: String) async throws -> CommandRecordInfo
    /// `command.resolve` of a command whose outcome is unknown (Unblock on a
    /// launch's message): the terminal it held takes input again. Nothing is resent.
    func resolveCommand(machineId: String, commandId: String) async throws
    /// Opens a terminal view of a tab (`cols` × `rows`: the whole tab area; `theme`: the view's theme, kept
    /// for every reopen; `terminals`: each terminal's own size, used by a view whose `describe().terminalSizes` is true).
    func openView(machineId: String, tabId: String, cols: UInt16, rows: UInt16, theme: TerminalThemeValue,
                  terminals: [String: TerminalCells]) async throws -> any TerminalViewHandle
    /// Opens a terminal view of one terminal, placed in a pane or not (`cols` × `rows`: the
    /// terminal's own size; `theme`: the view's theme, kept for every reopen). Its one member is that terminal; no layout changes.
    func openTerminalView(machineId: String, terminalId: String, cols: UInt16, rows: UInt16,
                          theme: TerminalThemeValue) async throws -> any TerminalViewHandle
    /// Watches an agent conversation (a terminal's chat binding, or a subagent's child conversation).
    func watchConversation(machineId: String, conversationId: String) throws -> any ConversationHandle
    /// Watches a conversation ahead of need (03.03 §8.2): the surface view, `preload: true`, `limit`
    /// view entries. It ends for good (`closed` with `evicted` or `resource_limit`) instead of watching again.
    func preloadConversation(machineId: String, conversationId: String, limit: UInt32) throws -> any ConversationHandle
    /// What is drawn as chat now (03.03 §8.2; `OnScreen`): after a machine's connection comes back its
    /// watches ask again in this order: `focused`'s, then `visible`'s, then the rest in the order first
    /// watched. The last call holds, also for watches opened later; never called: the order first watched.
    func setVisibleConversations(focused: PreloadTarget?, visible: [PreloadTarget])
    /// Where the user reads a conversation (the renderer's position JSON; `anchor`: the id of the item it is in, nil
    /// at the bottom): given back by `readingPlace` in this run and after a restart (01.01 §6.5).
    func setReadingPlace(_ place: String, machineId: String, conversationId: String, anchor: String?)
    func readingPlace(machineId: String, conversationId: String) -> String?
    func shutdown()
    /// Every hub credential in use as a JSON array (with current address
    /// lists and the machine hubs from directories; it holds device keys:
    /// Keychain only). Nil when unknown.
    func hubCredentials() -> String?
    /// Renames this device on hub `hubIndex` (the phone's settings).
    func renameThisDevice(hubIndex: Int, name: String) async throws
    /// The network changed, or the app is back in the foreground: dial what
    /// is down at once (no backoff wait), ping what is up and dial again
    /// what does not answer.
    func recheckConnections()
    /// The command ids the library follows now (nil: not known). After lost
    /// events, a tracked command missing here will never be reported.
    func followedCommands() -> [String]?
    /// Every provider's newest rate limits, except the agent kinds with an
    /// account usage assignment; changes come as `.usage`.
    func usage() -> [ProviderUsageInfo]

    // Account usage (protocol/account-usage.md; AccountUsage.swift).
    /// Watches account usage on every machine that speaks it (idempotent).
    func watchAccountUsage()
    /// Per agent its assignment and the assigned machine's reading, per
    /// machine its tokscale; changes come as `.usage`.
    func accountUsage() -> AccountUsageInfo
    /// Assigns `agent` to `machineId` (nil: Off) at `intervalS` (nil: its own,
    /// or the default). Throws `AccountUsageError`.
    func accountUsageAssign(agent: String, machineId: String?, intervalS: Int?) throws
    /// Every source runs tokscale `version` (Update). Throws `AccountUsageError`.
    func accountUsageSetToolVersion(_ version: String) throws
    /// Check Now on every assigned machine; returns how many were asked.
    func accountUsageCheck() async throws -> Int

    // Latency traces (protocol/latency-traces.md; TraceBook). The calls of a
    // traced action carry its id from `TraceScope.id`.
    /// Settings › Latency debug. Off: nothing is traced, recorded or sent.
    func setLatencyTracing(_ on: Bool)
    /// How the records describe this device: `mac`/`iphone`/`ipad`, version-build, the network.
    func setTraceDevice(platform: String, build: String, network: String?)
    /// Begins a trace of a user action that started `startedMsAgo` ms ago; nil when tracing is off.
    func traceBegin(_ action: String, startedMsAgo: UInt64) -> String?
    /// A moment of the trace only the app sees (`shown`, `painted`, `launch.ready`, …).
    func traceEvent(_ trace: String, _ what: String)
    /// Ends the trace (`done`, `failed`, `cancelled`) with its end word.
    func traceEnd(_ trace: String, outcome: String, end: String?)
    /// The reconnect's requests carry the trace (`app.foreground`).
    func traceConnect(_ trace: String)
    /// The `app.cold_start` trace the client began at its start.
    func coldStartTrace() -> String?

    // Workspace Groups (protocol/workspace-groups.md). Each write goes to the
    // group's store (`store`: its machine) and throws `GroupsError`; none
    // changes what the sidebar shows: the store's next snapshot does.
    /// Makes a group (the library makes its id) and returns the id.
    func groupsCreate(store: String, name: String, members: [GroupMemberRef]) async throws -> String
    func groupsRename(store: String, groupId: String, name: String) async throws
    func groupsDelete(store: String, groupId: String) async throws
    func groupsAddMember(store: String, groupId: String, member: GroupMemberRef) async throws
    func groupsRemoveMembers(store: String, groupId: String, members: [GroupMemberRef]) async throws
}

extension ClientAPI {
    /// A client without machine times: this device's visits of the last 24 hours.
    public func recentWorkspaces(own: [WorkspaceRef: Date], now: Date) -> Set<WorkspaceRef> {
        Set(own.filter { WorkspaceVisits.fresh($0.value, at: now) }.keys)
    }
    public func workspaceShown(_ workspace: WorkspaceRef) {}
    /// A client without the library's search finds nothing.
    public func search(_ query: String, preferences: SidebarPreferences, own: [WorkspaceRef: Date], limit: Int?) -> [SearchHit] { [] }
    public func places(_ list: SearchList, preferences: SidebarPreferences, own: [WorkspaceRef: Date], now: Date,
                       current: WorkspaceRef?) -> SearchPlaces { SearchPlaces() }
    public func makeCatalogReader(machineId: String) -> CatalogReader? { nil }
    public func makeSidebarReader() -> SidebarReader? { nil }
    public func machineResources(machineId: String) async throws -> MachineResourceSample? { nil }
    public func unresolvedMachines() -> [UnresolvedMachineInfo] { [] }
    public func followedCommands() -> [String]? { nil }
    public func usage() -> [ProviderUsageInfo] { [] }
    public func watchAccountUsage() {}
    public func accountUsage() -> AccountUsageInfo { .empty }
    public func accountUsageAssign(agent: String, machineId: String?, intervalS: Int?) throws {
        throw AccountUsageError(code: "protocol_unavailable")
    }
    public func accountUsageSetToolVersion(_ version: String) throws { throw AccountUsageError(code: "protocol_unavailable") }
    public func accountUsageCheck() async throws -> Int { throw AccountUsageError(code: "protocol_unavailable") }
    public func hubCredentials() -> String? { nil }
    public func renameThisDevice(hubIndex: Int, name: String) async throws {}
    public func resolveCommand(machineId: String, commandId: String) async throws {}
    public func recheckConnections() {}
    public func preloadConversation(machineId: String, conversationId: String, limit: UInt32) throws -> any ConversationHandle {
        throw ChatSendError(code: "not_supported", message: "this client does not preload conversations")
    }
    public func setVisibleConversations(focused: PreloadTarget?, visible: [PreloadTarget]) {}
    public func setLatencyTracing(_ on: Bool) {}
    public func setTraceDevice(platform: String, build: String, network: String?) {}
    public func traceBegin(_ action: String, startedMsAgo: UInt64) -> String? { nil }
    public func traceEvent(_ trace: String, _ what: String) {}
    public func traceEnd(_ trace: String, outcome: String, end: String?) {}
    public func traceConnect(_ trace: String) {}
    public func coldStartTrace() -> String? { nil }
    public func groupsCreate(store: String, name: String, members: [GroupMemberRef]) async throws -> String {
        throw GroupsError(code: "protocol_unavailable")
    }
    public func groupsRename(store: String, groupId: String, name: String) async throws { throw GroupsError(code: "protocol_unavailable") }
    public func groupsDelete(store: String, groupId: String) async throws { throw GroupsError(code: "protocol_unavailable") }
    public func groupsAddMember(store: String, groupId: String, member: GroupMemberRef) async throws {
        throw GroupsError(code: "protocol_unavailable")
    }
    public func groupsRemoveMembers(store: String, groupId: String, members: [GroupMemberRef]) async throws {
        throw GroupsError(code: "protocol_unavailable")
    }
}

// MARK: - Terminal views

public enum ViewMode: String, Equatable, Sendable {
    /// Herdr: replaceable full frames, semantic input.
    case rendered
    /// herdr-core: one full frame, then ordered appended bytes; the emulator encodes input.
    case stream
}

/// A terminal's own size in cells: its content area as the client draws it
/// (protocol/terminal-sizes.md).
public struct TerminalCells: Equatable, Hashable, Sendable {
    public var cols: Int
    public var rows: Int

    public init(cols: Int, rows: Int) {
        self.cols = cols; self.rows = rows
    }
}

public struct ViewMemberSize: Equatable, Hashable, Sendable {
    public var terminalId: String
    public var cols: Int?
    public var rows: Int?

    public init(terminalId: String, cols: Int? = nil, rows: Int? = nil) {
        self.terminalId = terminalId; self.cols = cols; self.rows = rows
    }
}

public struct ViewDescription: Equatable, Sendable {
    public var viewId: String
    public var mode: ViewMode
    public var members: [ViewMemberSize]
    /// How often the library reopened the view by itself.
    public var recoveries: Int
    /// The view can be hidden and stay connected (`enqueueVisibility`).
    /// False (an older hub or source, or herdr-core): close a view you hide.
    public var visibility: Bool
    /// The view reads a selection's text from the terminal itself
    /// (`readSelection`: wrapped lines joined). False: copy the drawn text.
    public var readSelection: Bool
    /// The view sizes each terminal by the size given for it (`terminals` of
    /// `enqueueResize` and `openView`). False: one size for the whole view.
    public var terminalSizes: Bool

    public init(viewId: String, mode: ViewMode, members: [ViewMemberSize] = [], recoveries: Int = 0, visibility: Bool = false,
                readSelection: Bool = false, terminalSizes: Bool = false) {
        self.viewId = viewId; self.mode = mode; self.members = members; self.recoveries = recoveries
        self.visibility = visibility; self.readSelection = readSelection; self.terminalSizes = terminalSizes
    }
}

/// Where a rendered frame stands in its terminal: the screen-buffer row of
/// its first row (`topRow`) and the content revision it shows.
public struct TerminalFrameFacts: Equatable, Sendable {
    public var topRow: UInt64?
    public var contentRevision: UInt64?

    public init(topRow: UInt64?, contentRevision: UInt64?) {
        self.topRow = topRow; self.contentRevision = contentRevision
    }
}

/// One cell of a terminal for `readSelection`: `row` counts the screen
/// buffer from its oldest kept row (`topRow + y` of the frame), `col` from
/// the left edge.
public struct TerminalCellPoint: Equatable, Sendable {
    public var row: UInt64
    public var col: UInt16

    public init(row: UInt64, col: UInt16) { self.row = row; self.col = col }
}

/// The text from `anchor` to `cursor` (both included) as the terminal holds
/// it; `contentRevision`: the frame's, so a read after the content changed
/// is refused.
public struct TerminalSelectionRequest: Equatable, Sendable {
    public var anchor: TerminalCellPoint
    public var cursor: TerminalCellPoint
    public var contentRevision: UInt64?

    public init(anchor: TerminalCellPoint, cursor: TerminalCellPoint, contentRevision: UInt64?) {
        self.anchor = anchor; self.cursor = cursor; self.contentRevision = contentRevision
    }
}

/// Why an enqueued input was not applied.
public enum InputFailureReason: Equatable, Sendable {
    /// Not sent (recovering, reconnecting, no frame yet, backlog, after an earlier failure).
    case notReady(String)
    /// Sent; may or may not have been applied.
    case outcomeUnknown
    case refused(code: String)
    case invalid
    case viewClosed(code: String)
    case other
}

public enum ViewEventValue: Equatable, Sendable {
    /// Output for the emulator; `full` replaces the terminal's screen.
    /// Rendered views: `topRow` / `contentRevision` say where the frame
    /// stands in its terminal (for `readSelection`).
    case output(terminalId: String, full: Bool, cols: Int?, rows: Int?, data: Data,
                topRow: UInt64? = nil, contentRevision: UInt64? = nil)
    /// The complete membership.
    case members(tabId: String?, members: [ViewMemberSize])
    /// Every baseline was cleared (`reopened`: the library reopened the view).
    case reset(reopened: Bool)
    case inputFailed(item: UInt64, reason: InputFailureReason, message: String)
    case connection(connected: Bool)
    /// Mouse reporting modes of a terminal (rendered views; nil fields unchanged).
    case inputMode(terminalId: String?, mouse: Bool?, reportAll: Bool?, sgrPixels: Bool?)
    /// A final end.
    case closed(code: String, message: String)
    /// A program in the terminal set the clipboard (OSC 52, forwarded by the
    /// backend: Herdr passes its panes' writes on, e.g. Codex's copy).
    case clipboard(text: String)
    /// Anything the app does not act on (notices, input modes).
    case other
}

/// Clipboard writes of programs in terminals (OSC 52 through a rendered
/// view): Settings › Terminal › "Allow programs to write to the clipboard"
/// sets `allowed`; the platform shell sets `write` (the system pasteboard).
/// Reads are never served. The app uses `shared`; a session takes its own
/// (tests give each session one, so parallel tests never share the setting).
@MainActor public final class ProgramClipboard {
    public static let shared = ProgramClipboard()

    public var allowed = true
    public var write: ((String) -> Void)?
    /// What the last write did (checks).
    public private(set) var lastWrite: (text: String, applied: Bool)?

    public init() {}

    public func programWrote(_ text: String) {
        lastWrite = (text, allowed && write != nil)
        if allowed { write?(text) }
    }
}

/// An input refused synchronously by `enqueue…`.
public enum ViewInputError: Error, Equatable, Sendable {
    /// Not sent now (`recovering`, `reconnecting`, `no_frame`, `backlog`, `after_failure`).
    case notReady(String)
    case closed(code: String)
    case invalid(String)
    case other(String)
}

/// A semantic key (rendered views): a Herdr key name or one character, with
/// crossterm modifier bits (shift 1, control 2, alt 4, super 8).
public struct SemanticKey: Equatable, Sendable {
    public enum Phase: String, Equatable, Sendable { case press, release }

    public var key: String
    public var modifiers: UInt8
    /// nil: a press (backends without release reporting).
    public var phase: Phase?
    public var isRepeat: Bool
    /// The character with shift applied (Kitty's shifted key), when it differs.
    public var shiftedCodepoint: UInt32?
    /// The text the key produces with the layout's modifiers (option-composed
    /// characters, dead-key results); nil for keys that produce none.
    public var generatedText: String?
    /// This key's release will be sent too (the program asked for releases).
    public var tracksRelease: Bool
    /// The physical key (macOS virtual key code) for layout-independent reporting.
    public var physicalKeyId: UInt32?

    public init(key: String, modifiers: UInt8 = 0, phase: Phase? = nil, isRepeat: Bool = false,
                shiftedCodepoint: UInt32? = nil, generatedText: String? = nil, tracksRelease: Bool = false,
                physicalKeyId: UInt32? = nil) {
        self.key = key; self.modifiers = modifiers; self.phase = phase; self.isRepeat = isRepeat
        self.shiftedCodepoint = shiftedCodepoint; self.generatedText = generatedText
        self.tracksRelease = tracksRelease; self.physicalKeyId = physicalKeyId
    }
}

/// A semantic mouse event (rendered views: the wheel always, buttons, drags
/// and moves when the program enabled mouse reporting): a cell position,
/// crossterm modifier bits.
public struct SemanticMouse: Equatable, Sendable {
    public enum Action: String, Equatable, Sendable {
        case down, up, drag, move, wheelUp, wheelDown, wheelLeft, wheelRight

        public var isWheel: Bool { [.wheelUp, .wheelDown, .wheelLeft, .wheelRight].contains(self) }
    }

    public var action: Action
    /// 0 left, 1 middle, 2 right (down, up, drag).
    public var button: UInt8?
    public var column: UInt16
    public var row: UInt16
    public var modifiers: UInt8
    /// Wheel lines (nil: one).
    public var lines: UInt16?

    public init(action: Action, button: UInt8? = nil, column: UInt16, row: UInt16, modifiers: UInt8 = 0, lines: UInt16? = nil) {
        self.action = action; self.button = button; self.column = column; self.row = row
        self.modifiers = modifiers; self.lines = lines
    }
}

/// A terminal view's theme (`#rrggbb` colours, 16 palette entries): given with its open, a change as its theme input.
public struct TerminalThemeValue: Equatable, Sendable {
    public var appearance: String
    public var foreground: String
    public var background: String
    public var palette: [String]

    public init(appearance: String, foreground: String, background: String, palette: [String]) {
        self.appearance = appearance; self.foreground = foreground; self.background = background; self.palette = palette
    }
}

/// One open terminal view (the seam over YahuiKit's `TerminalView`). Input
/// goes through one ordered queue: `enqueue…` returns an item id at once or
/// throws; a later failure arrives as `.inputFailed` naming that id.
public protocol TerminalViewHandle: AnyObject, Sendable {
    func describe() -> ViewDescription
    /// All pending events, in order (`closed` last); nil once ended and taken.
    func nextEvents() async -> [ViewEventValue]?
    func close() async
    func enqueueKey(terminalId: String, key: SemanticKey) throws(ViewInputError) -> UInt64
    func enqueueText(terminalId: String, text: String) throws(ViewInputError) -> UInt64
    func enqueuePaste(terminalId: String, text: String) throws(ViewInputError) -> UInt64
    func enqueueBytes(terminalId: String, data: Data) throws(ViewInputError) -> UInt64
    func enqueueAutomatic(terminalId: String, data: Data) throws(ViewInputError) -> UInt64
    func enqueueMouse(terminalId: String, mouse: SemanticMouse) throws(ViewInputError) -> UInt64
    /// The window's focus; `terminalId`: the member terminal with this
    /// window's focus (Herdr focuses its pane).
    func enqueueFocus(_ focused: Bool, terminalId: String?) throws(ViewInputError) -> UInt64
    /// The whole tab area and, only when `describe().terminalSizes`, each shown terminal's own size
    /// (a terminal not named keeps its last one).
    func enqueueResize(cols: UInt16, rows: UInt16, terminals: [String: TerminalCells]) throws(ViewInputError) -> UInt64
    /// Hides (`false`: stays connected, keeps its output, acts on nothing)
    /// or shows the view (`true`: the active client of its tab again, as
    /// opening). Only when `describe().visibility`.
    func enqueueVisibility(_ visible: Bool) throws(ViewInputError) -> UInt64
    /// A later theme (the open gave the first): kept for every reopen; throws when the view refused it.
    func setTheme(_ theme: TerminalThemeValue) async throws(ViewInputError)
    /// Rendered views with `describe().readSelection`: the selection's text
    /// as the terminal holds it. nil on any refusal (the content changed,
    /// the view is reconnecting, …): copy the drawn text instead.
    func readSelection(terminalId: String, _ request: TerminalSelectionRequest) async -> String?
}

extension TerminalViewHandle {
    public func readSelection(terminalId: String, _ request: TerminalSelectionRequest) async -> String? { nil }

    public func enqueueVisibility(_ visible: Bool) throws(ViewInputError) -> UInt64 {
        throw .invalid("this view cannot be hidden")
    }
}

// MARK: - JSON input

/// A small JSON value for command inputs.
public enum JSONValue: Equatable, Sendable, ExpressibleByStringLiteral, ExpressibleByFloatLiteral,
    ExpressibleByIntegerLiteral, ExpressibleByBooleanLiteral, ExpressibleByArrayLiteral, ExpressibleByDictionaryLiteral {
    case string(String), number(Double), bool(Bool), array([JSONValue]), object([String: JSONValue]), null

    public init(stringLiteral value: String) { self = .string(value) }
    public init(floatLiteral value: Double) { self = .number(value) }
    public init(integerLiteral value: Int) { self = .number(Double(value)) }
    public init(booleanLiteral value: Bool) { self = .bool(value) }
    public init(arrayLiteral elements: JSONValue...) { self = .array(elements) }
    public init(dictionaryLiteral elements: (String, JSONValue)...) {
        self = .object(Dictionary(elements, uniquingKeysWith: { _, b in b }))
    }

    var foundation: Any {
        switch self {
        case .string(let s): s
        case .number(let n): n == n.rounded() && abs(n) < 1e15 ? Int(n) as Any : n as Any
        case .bool(let b): b
        case .array(let a): a.map(\.foundation)
        case .object(let o): o.mapValues(\.foundation)
        case .null: NSNull()
        }
    }

    /// Compact JSON with sorted keys.
    public var jsonText: String {
        let any = foundation
        guard JSONSerialization.isValidJSONObject(any),
              let data = try? JSONSerialization.data(withJSONObject: any, options: [.sortedKeys, .withoutEscapingSlashes]) else {
            if case .string(let s) = self { return "\"\(s)\"" }
            return "null"
        }
        return String(decoding: data, as: UTF8.self)
    }
}

extension ClientAPI {
    public func forgetMachine(_ machineId: String) {}
}
