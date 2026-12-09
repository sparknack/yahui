import Foundation

// Test Run (a developer window of the Mac app): a recorded agent conversation
// played into a fake terminal by `yahui-gateway testrun hub`, rendered by a
// second shell of the app. This file holds what the window reads and sends,
// without AppKit: the catalog, the player's state, the menu built from the
// catalog, the `ctl` calls of each action, the hub's first line, and which
// keys the window swallows. core/yahui-testrun/data/README.md describes recordings.

/// One point of a recording's timeline (catalog and state).
public struct TestRunPoint: Decodable, Equatable, Sendable {
    public var id: String
    /// The message type in words.
    public var kind: String
    /// Playback stops here until the user acts.
    public var wait: Bool
    /// The matrix ids this point demonstrates.
    public var covers: [String]
    /// Its rules that play off-path nodes (the forks under the timeline).
    public var branches: [TestRunBranch]

    public init(id: String, kind: String, wait: Bool = false, covers: [String] = [], branches: [TestRunBranch] = []) {
        self.id = id; self.kind = kind; self.wait = wait; self.covers = covers; self.branches = branches
    }

    enum CodingKeys: String, CodingKey { case id, kind, wait, covers, branches }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        id = try c.decode(String.self, forKey: .id)
        kind = try c.decodeIfPresent(String.self, forKey: .kind) ?? ""
        wait = try c.decodeIfPresent(Bool.self, forKey: .wait) ?? false
        covers = try c.decodeIfPresent([String].self, forKey: .covers) ?? []
        branches = try c.decodeIfPresent([TestRunBranch].self, forKey: .branches) ?? []
    }
}

/// A rule of a point that plays off-path nodes: a branch the recording can take there.
public struct TestRunBranch: Decodable, Equatable, Sendable {
    /// Its index in the point's rules (`take {index, rule}`).
    public var rule: Int
    public var note: String?
    /// The input that takes it (`answer 2`, `key esc`, `any prompt`).
    public var match: String
    /// The player takes it on a click; false: it waits for the user's own message.
    public var takes: Bool

    public init(rule: Int, note: String? = nil, match: String, takes: Bool) {
        self.rule = rule; self.note = note; self.match = match; self.takes = takes
    }

    /// What the window calls it: the note, else the input that takes it.
    public var label: String { note.flatMap { $0.isEmpty ? nil : $0 } ?? match }
}

/// A branch of one point: `point` is the point's timeline index, `rule` the branch's rule.
public struct TestRunFork: Decodable, Hashable, Sendable {
    public var point: Int
    public var rule: Int

    public init(point: Int, rule: Int) { self.point = point; self.rule = rule }
}

/// `testrun ctl catalog`: each agent's recordings and message types (fields the window does not use are not read).
public struct TestRunCatalog: Decodable, Equatable, Sendable {
    public var agents: [Agent]

    public init(agents: [Agent]) { self.agents = agents }

    public struct Agent: Decodable, Equatable, Sendable {
        public var agent: String
        public var name: String
        public var recordings: [Recording]
        public var types: [MessageType]

        public init(agent: String, name: String, recordings: [Recording], types: [MessageType]) {
            self.agent = agent; self.name = name; self.recordings = recordings; self.types = types
        }

        enum CodingKeys: String, CodingKey { case agent, name, recordings, types }

        public init(from decoder: any Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            agent = try c.decode(String.self, forKey: .agent)
            name = try c.decodeIfPresent(String.self, forKey: .name) ?? agent
            recordings = try c.decodeIfPresent([Recording].self, forKey: .recordings) ?? []
            types = try c.decodeIfPresent([MessageType].self, forKey: .types) ?? []
        }
    }

    public struct Recording: Decodable, Equatable, Sendable {
        public var id: String
        public var name: String
        public var timeline: [TestRunPoint]

        public init(id: String, name: String, timeline: [TestRunPoint] = []) {
            self.id = id; self.name = name; self.timeline = timeline
        }

        enum CodingKeys: String, CodingKey { case id, name, timeline }

        public init(from decoder: any Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            name = try c.decodeIfPresent(String.self, forKey: .name) ?? id
            timeline = try c.decodeIfPresent([TestRunPoint].self, forKey: .timeline) ?? []
        }
    }

    /// A message type of the agent's matrix. `recording` nil: no scenario shows it (`result`, `note` say why).
    public struct MessageType: Decodable, Equatable, Sendable {
        public var id: String
        public var name: String
        /// `renders`, `unsupported`, `na` or `not_done`.
        public var result: String?
        public var note: String?
        public var recording: String?
        /// The timeline index of the first point that covers it (or leads to the node that does).
        public var index: Int?

        public init(id: String, name: String, result: String? = nil, note: String? = nil, recording: String? = nil, index: Int? = nil) {
            self.id = id; self.name = name; self.result = result; self.note = note; self.recording = recording; self.index = index
        }

        enum CodingKeys: String, CodingKey { case id, name, result, note, recording, index }

        public init(from decoder: any Decoder) throws {
            let c = try decoder.container(keyedBy: CodingKeys.self)
            id = try c.decode(String.self, forKey: .id)
            name = try c.decodeIfPresent(String.self, forKey: .name) ?? id
            result = try c.decodeIfPresent(String.self, forKey: .result)
            note = try c.decodeIfPresent(String.self, forKey: .note)
            recording = try c.decodeIfPresent(String.self, forKey: .recording)
            index = try c.decodeIfPresent(Int.self, forKey: .index)
        }
    }

    public static func decode(_ data: Data) throws -> TestRunCatalog {
        try JSONDecoder().decode(TestRunCatalog.self, from: data)
    }
}

/// The player as `testrun watch` and `ctl state` report it.
public struct TestRunState: Decodable, Equatable, Sendable {
    public var recording: String?
    public var agent: String?
    /// The recording's name.
    public var name: String?
    /// Points applied (0 ... total).
    public var index: Int
    public var total: Int
    /// The last applied node (a point or an off-path node) and its message type.
    public var at: String?
    public var kind: String?
    public var covers: [String]
    /// Off-path nodes played since the last point.
    public var branch: [String]
    public var waiting: Bool
    public var hint: String?
    /// What the current point reacts to.
    public var expects: [String]
    public var dialog: Dialog?
    public var playing: Bool
    public var speed: Double
    public var ended: Bool
    public var log: [LogEntry]
    public var timeline: [TestRunPoint]
    /// The player's last error (a step or a seek that failed).
    public var playbackError: String?
    /// The branch the player took at a point, until the next point or a seek.
    public var fork: TestRunFork?
    /// Where Step Back goes; nil at the start.
    public var backTo: Int?

    /// The dialog on screen: the selected option of `count`.
    public struct Dialog: Equatable, Sendable {
        public var selected: Int
        public var count: Int
        public init(selected: Int, count: Int) { self.selected = selected; self.count = count }
    }

    public struct LogEntry: Decodable, Equatable, Sendable {
        public var at: String
        public var input: String
        public var reaction: String
        public init(at: String, input: String, reaction: String) { self.at = at; self.input = input; self.reaction = reaction }
    }

    public init(recording: String? = nil, agent: String? = nil, name: String? = nil, index: Int = 0, total: Int = 0,
                at: String? = nil, kind: String? = nil, covers: [String] = [], branch: [String] = [], waiting: Bool = false,
                hint: String? = nil, expects: [String] = [], dialog: Dialog? = nil, playing: Bool = false, speed: Double = 1,
                ended: Bool = false, log: [LogEntry] = [], timeline: [TestRunPoint] = [], playbackError: String? = nil,
                fork: TestRunFork? = nil, backTo: Int? = nil) {
        self.recording = recording; self.agent = agent; self.name = name; self.index = index; self.total = total
        self.at = at; self.kind = kind; self.covers = covers; self.branch = branch; self.waiting = waiting
        self.hint = hint; self.expects = expects; self.dialog = dialog; self.playing = playing; self.speed = speed
        self.ended = ended; self.log = log; self.timeline = timeline; self.playbackError = playbackError
        self.fork = fork; self.backTo = backTo
    }

    enum CodingKeys: String, CodingKey {
        case recording, agent, name, index, total, at, kind, covers, branch, waiting, hint, expects, dialog, playing, speed, ended, log, timeline
        case fork
        case playbackError = "playback_error"
        case backTo = "back_to"
    }

    public init(from decoder: any Decoder) throws {
        let c = try decoder.container(keyedBy: CodingKeys.self)
        recording = try c.decodeIfPresent(String.self, forKey: .recording)
        agent = try c.decodeIfPresent(String.self, forKey: .agent)
        name = try c.decodeIfPresent(String.self, forKey: .name)
        index = try c.decodeIfPresent(Int.self, forKey: .index) ?? 0
        total = try c.decodeIfPresent(Int.self, forKey: .total) ?? 0
        at = try c.decodeIfPresent(String.self, forKey: .at)
        kind = try c.decodeIfPresent(String.self, forKey: .kind)
        covers = try c.decodeIfPresent([String].self, forKey: .covers) ?? []
        branch = try c.decodeIfPresent([String].self, forKey: .branch) ?? []
        waiting = try c.decodeIfPresent(Bool.self, forKey: .waiting) ?? false
        hint = try c.decodeIfPresent(String.self, forKey: .hint)
        expects = try c.decodeIfPresent([String].self, forKey: .expects) ?? []
        // `[selected, count]` or null.
        if let pair = try c.decodeIfPresent([Int].self, forKey: .dialog), pair.count == 2 {
            dialog = Dialog(selected: pair[0], count: pair[1])
        } else {
            dialog = nil
        }
        playing = try c.decodeIfPresent(Bool.self, forKey: .playing) ?? false
        speed = try c.decodeIfPresent(Double.self, forKey: .speed) ?? 1
        ended = try c.decodeIfPresent(Bool.self, forKey: .ended) ?? false
        log = try c.decodeIfPresent([LogEntry].self, forKey: .log) ?? []
        timeline = try c.decodeIfPresent([TestRunPoint].self, forKey: .timeline) ?? []
        playbackError = try c.decodeIfPresent(String.self, forKey: .playbackError)
        fork = try c.decodeIfPresent(TestRunFork.self, forKey: .fork)
        backTo = try c.decodeIfPresent(Int.self, forKey: .backTo)
    }

    /// One line of `watch` (or a `ctl state` result; nothing loaded: `{"loaded": false, "version"}`); nil
    /// when it is not a state.
    public static func parse(_ line: String) -> TestRunState? {
        guard let data = line.data(using: .utf8),
              let object = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any], object["error"] == nil else { return nil }
        return try? JSONDecoder().decode(TestRunState.self, from: data)
    }

    /// "n / N · kind": the kind of the point at `position` while the scrubber is dragged; where a
    /// hovered `fork` goes ("n / N · point: branch"); the branch the player is on; else the last node's kind.
    public func position(at position: Int? = nil, fork hovered: TestRunFork? = nil) -> String {
        if let position {
            let kind = position >= 1 && position <= timeline.count ? timeline[position - 1].kind : ""
            return Self.position(position, total, kind)
        }
        if let f = hovered, let name = name(of: f) { return Self.position(f.point + 1, total, name) }
        if let f = fork, let name = name(of: f) { return Self.position(index, total, name) }
        return Self.position(index, total, kind ?? "")
    }

    private static func position(_ p: Int, _ total: Int, _ what: String) -> String {
        what.isEmpty ? "\(p) / \(total)" : "\(p) / \(total) · \(what)"
    }

    /// A fork's branch, if the timeline has it.
    public func branch(_ f: TestRunFork) -> TestRunBranch? {
        guard timeline.indices.contains(f.point) else { return nil }
        return timeline[f.point].branches.first { $0.rule == f.rule }
    }

    /// "point: branch".
    public func name(of f: TestRunFork) -> String? {
        branch(f).map { timeline[f.point].id + ": " + $0.label }
    }

    /// What a control does now; nil: disabled (nothing loaded, at the start, at the end).
    public func action(_ control: TestRunControl) -> TestRunAction? {
        guard recording != nil else { return nil }
        switch control {
        case .stepBack: return backTo == nil ? nil : .back
        case .step: return ended ? nil : .step
        case .playPause: return playing ? .pause : (ended ? nil : .play)
        }
    }

    /// What the window shows of the log: the last `count` entries, newest last.
    public func recentLog(_ count: Int = 3) -> [LogEntry] { Array(log.suffix(count)) }
}

/// The two-level menu (agent ▸ message type) built from the catalog.
public struct TestRunMenu: Equatable, Sendable {
    /// Where a menu item puts the player: `load {recording, index}`, then `play` for a whole conversation.
    public struct Choice: Equatable, Hashable, Sendable {
        public var recording: String
        public var index: Int
        public var play: Bool
        /// The chosen message type (its points are marked on the timeline).
        public var type: String?

        public init(recording: String, index: Int, play: Bool = false, type: String? = nil) {
            self.recording = recording; self.index = index; self.play = play; self.type = type
        }
    }

    public struct Item: Equatable, Identifiable, Sendable {
        public var id: String
        public var title: String
        /// Why a type has no scenario (`result` · `note`), or `unsupported`.
        public var detail: String?
        /// nil: shown disabled.
        public var choice: Choice?
    }

    public struct Agent: Equatable, Identifiable, Sendable {
        public var id: String
        public var name: String
        /// One whole-conversation entry per recording.
        public var conversations: [Item]
        public var types: [Item]
    }

    public var agents: [Agent]

    public init(agents: [Agent] = []) { self.agents = agents }

    public init(_ catalog: TestRunCatalog) {
        agents = catalog.agents.map { a in
            let conversations = a.recordings.map { r in
                Item(id: "conversation:\(r.id)", title: r.name, detail: nil, choice: Choice(recording: r.id, index: 0, play: true))
            }
            let types = a.types.map { t -> Item in
                // The player goes right after the point: everything before it already read.
                if let r = t.recording, let i = t.index {
                    return Item(id: "type:\(t.id)", title: t.name, detail: t.result == "unsupported" ? "unsupported" : nil,
                                choice: Choice(recording: r, index: i + 1, type: t.id))
                }
                let why = [t.result, t.note].compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " · ")
                return Item(id: "type:\(t.id)", title: t.name, detail: why.isEmpty ? nil : why, choice: nil)
            }
            return Agent(id: a.agent, name: a.name, conversations: conversations, types: types)
        }
    }
}

/// One `testrun ctl` call: the method and its JSON parameters.
public struct TestRunCall: Equatable, Sendable {
    public var method: String
    public var params: String?

    public init(_ method: String, _ params: [String: Any]? = nil) {
        self.method = method
        self.params = params.flatMap { try? JSONSerialization.data(withJSONObject: $0, options: [.sortedKeys]) }
            .map { String(decoding: $0, as: UTF8.self) }
    }

    /// The process arguments after `ctl --home DIR`.
    public var arguments: [String] { [method] + (params.map { [$0] } ?? []) }
}

/// What the window's controls ask of the player.
public enum TestRunAction: Equatable, Sendable {
    case choose(TestRunMenu.Choice)
    case play, pause, step, restart
    /// Step Back: the point before, or the point a branch left (a seek there).
    case back
    case seek(Int)
    /// Takes a branch: the player after `point`, its rule `rule` as if the user chose it.
    case take(point: Int, rule: Int)
    case speed(Double)

    /// The `ctl` calls, in order.
    public var calls: [TestRunCall] {
        switch self {
        case .choose(let c):
            let load = TestRunCall("load", ["recording": c.recording, "index": c.index])
            return c.play ? [load, TestRunCall("play")] : [load]
        case .play: return [TestRunCall("play")]
        case .pause: return [TestRunCall("pause")]
        case .step: return [TestRunCall("step")]
        case .restart: return [TestRunCall("restart")]
        case .back: return [TestRunCall("back")]
        case .seek(let i): return [TestRunCall("seek", ["index": i])]
        case .take(let point, let rule): return [TestRunCall("take", ["index": point, "rule": rule])]
        case .speed(let v): return [TestRunCall("speed", ["value": v])]
        }
    }

    /// The speeds offered.
    public static let speeds: [Double] = [0.25, 0.5, 1, 2, 4, 8, 16]

    public static func speedTitle(_ v: Double) -> String {
        let n = v == v.rounded() ? String(Int(v)) : String(v)
        return n + "×"
    }

    /// The `{"error": {…}}` of a failed `ctl`: its message, else its code.
    public static func errorMessage(_ text: String) -> String? {
        guard let data = text.data(using: .utf8), let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let e = o["error"] else { return nil }
        if let e = e as? [String: Any] { return (e["message"] as? String) ?? (e["code"] as? String) ?? "\(e)" }
        return e as? String ?? "\(e)"
    }
}

/// The first line of `testrun hub`.
public enum TestRunHubLine: Equatable, Sendable {
    case ready(gatewayId: String, socket: String)
    case error(code: String, message: String)

    public init?(_ line: String) {
        guard let data = line.data(using: .utf8), let o = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else { return nil }
        switch o["event"] as? String {
        case "ready":
            guard let id = o["gateway_id"] as? String, let socket = o["socket"] as? String else { return nil }
            self = .ready(gatewayId: id, socket: socket)
        case "error":
            self = .error(code: o["code"] as? String ?? "failed", message: o["message"] as? String ?? "")
        default:
            return nil
        }
    }
}

/// The invite of a hub on this Mac's local socket (the app's own hub, the
/// Test Run hub): no pairing and no certificate; the socket's file
/// permissions are the access.
public enum LocalHubInvite {
    public static func text(gatewayId: String, socket: String) -> String {
        let invite: [String: Any] = ["gateway_id": gatewayId, "addresses": ["unix:\(socket)"], "cert_sha256": "",
                                     "device_id": "local-owner", "device_key": "", "permission": "control"]
        return String(decoding: (try? JSONSerialization.data(withJSONObject: invite)) ?? Data(), as: UTF8.self)
    }
}

/// The playback controls the window's bar and its menu share, with their shortcuts.
public enum TestRunControl: CaseIterable, Sendable {
    case stepBack, step, playPause

    /// ⌘[ / ⌘] / ⌘.: ←, → and Space belong to the focused composer or terminal (the chat page types a
    /// key that finds nothing focused into its composer), and ⌘← / ⌘→ are a terminal's and a text
    /// field's line jumps. Menu items take these from any focused view.
    public var chord: KeyChord {
        switch self {
        case .stepBack: KeyChord("[", [.command])
        case .step: KeyChord("]", [.command])
        case .playPause: KeyChord(".", [.command])
        }
    }

    public func title(_ state: TestRunState?) -> String {
        switch self {
        case .stepBack: "Step Back"
        case .step: "Step"
        case .playPause: state?.playing == true ? "Pause" : "Play"
        }
    }
}

/// The forks under the timeline: one dot per branch of a point, hanging from
/// the point's mark. A point's dots run to the right, a `cell` apart, while
/// they stay a cell clear of the next point with branches; the rest wrap into
/// further rows (so neighbours never share a column).
public enum TestRunForks {
    public struct Mark: Equatable, Sendable {
        public var fork: TestRunFork
        /// Along the track (0 ... width), like `TestRunScrub.x`.
        public var x: Double
        public var row: Int
        public var column: Int
    }

    /// The distance between two dots of a point.
    public static let cell: Double = 7

    /// Every branch of the points on the track, in the order `layout` places them (one dot each).
    public static func forks(_ timeline: [TestRunPoint], total: Int) -> [TestRunFork] {
        timeline.indices.filter { $0 < total }.flatMap { i in timeline[i].branches.map { TestRunFork(point: i, rule: $0.rule) } }
    }

    /// The dots for a track `width` wide (none for a width that is not a positive finite number: a
    /// layout's sizing proposals include zero and infinity).
    public static func layout(_ timeline: [TestRunPoint], total: Int, width: Double) -> [Mark] {
        guard total > 0, width > 0, width.isFinite else { return [] }
        let points = timeline.indices.filter { $0 < total && !timeline[$0].branches.isEmpty }
        let x = { (i: Int) in TestRunScrub.x(position: i + 1, width: width, total: total) }
        var marks: [Mark] = []
        for (n, i) in points.enumerated() {
            let branches = timeline[i].branches
            let room = (n + 1 < points.count ? x(points[n + 1]) : width) - x(i)
            let columns = max(1, min(branches.count, Int((room / cell).rounded(.down))))
            for (j, b) in branches.enumerated() {
                marks.append(Mark(fork: TestRunFork(point: i, rule: b.rule), x: x(i) + Double(j % columns) * cell,
                                  row: j / columns, column: j % columns))
            }
        }
        return marks
    }

    /// The rows the marks take.
    public static func rows(_ marks: [Mark]) -> Int { (marks.map(\.row).max() ?? -1) + 1 }

    /// A click on a fork: the branch taken, or (when it waits for the user's own message) its point.
    public static func action(_ f: TestRunFork, in state: TestRunState) -> TestRunAction? {
        guard let b = state.branch(f) else { return nil }
        return b.takes ? .take(point: f.point, rule: f.rule) : .seek(f.point + 1)
    }

    /// A fork's help: its name, and what a click does.
    public static func help(_ f: TestRunFork, in state: TestRunState) -> String {
        guard let b = state.branch(f), let name = state.name(of: f) else { return "" }
        let point = state.timeline[f.point].id
        return name + "\n" + (b.takes ? "Click to take it (\(b.match))" : "Click to go to \(point), then send a message to take it (\(b.match))")
    }
}

/// The timeline scrubber: positions 0 ... total along a track, point i
/// (0-based) at position i + 1 (the player right after it).
public enum TestRunScrub {
    /// The position nearest to `x` on a track `width` wide.
    public static func position(x: Double, width: Double, total: Int) -> Int {
        guard total > 0, width > 0 else { return 0 }
        let p = (x / width * Double(total)).rounded()
        return min(total, max(0, Int(p)))
    }

    /// Where `position` sits on the track.
    public static func x(position: Int, width: Double, total: Int) -> Double {
        guard total > 0 else { return 0 }
        return width * Double(min(total, max(0, position))) / Double(total)
    }
}

/// While the Test Run window is key, the menu bar's shortcuts would act on
/// the main window's shell (its commands are bound to it): those the window
/// does not keep are swallowed.
public enum TestRunKeys {
    /// Editing, closing this window (Close Tab closes a key window that is
    /// not the main one), Settings, the app's and window's own items, and the
    /// Test Run menu's.
    public static let kept: Set<KeyChord> = KeyChord.systemReserved.union([
        KeyChord("c", [.command]), KeyChord("x", [.command]), KeyChord("v", [.command]), KeyChord("a", [.command]),
        KeyChord("z", [.command]), KeyChord("z", [.shift, .command]), KeyChord("w", [.command]), KeyChord(",", [.command])
    ]).union(TestRunControl.allCases.map(\.chord))

    /// `chord` would run a menu bar item (`menu`: the chords of its items) that acts on the main shell.
    public static func swallows(_ chord: KeyChord, menu: Set<KeyChord>) -> Bool {
        menu.contains(chord) && !kept.contains(chord)
    }
}

/// Whether the app offers Test Run.
public enum TestRunGate {
    /// Test Run starts a test hub through the app's gateway and opens a
    /// second shell: a developer tool. Debug builds always offer it; a
    /// release build only when launched with `--test-run` or
    /// `YAHUI_TEST_RUN=1`, so the shipped app's menus stay the user's
    /// while a developer can still check a release build.
    public static func offered(debug: Bool, launch: LaunchConfiguration, environment: [String: String]) -> Bool {
        debug || launch.testRun || environment["YAHUI_TEST_RUN"] == "1"
    }
}
