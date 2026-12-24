import AppState
import DesignSystem
import Foundation
import Observation
#if os(macOS)
import AppKit
import SwiftUI
#endif

/// Platform-independent slash command catalog, model/effort chip resolution, and the reasons in words, as the
/// chat page words them (requests.js `REASONS`).
public struct ZeroKitCommandCatalog: Equatable, Sendable {
    public struct CommandItem: Equatable, Sendable, Identifiable {
        public var id: String { text }
        public let text: String
        public let description: String?
        public let argumentHint: String?
        public let origin: String?
        public let provenance: String?
        public let verified: Bool
        public let behavior: String?

        public init(
            text: String,
            description: String? = nil,
            argumentHint: String? = nil,
            origin: String? = nil,
            provenance: String? = nil,
            verified: Bool = false,
            behavior: String? = nil
        ) {
            self.text = text
            self.description = description
            self.argumentHint = argumentHint
            self.origin = origin
            self.provenance = provenance
            self.verified = verified
            self.behavior = behavior
        }

        public var nameWithoutSigil: String {
            if text.hasPrefix("/") || text.hasPrefix("$") {
                return String(text.dropFirst())
            }
            return text
        }
    }

    public struct SettingOption: Equatable, Sendable, Identifiable {
        public var id: String { value }
        public let value: String
        public let label: String
        public let description: String?
        public let efforts: [String]?
        /// The model an alias runs now (`resolved_model`): what the session's model setting names it by.
        public let resolvedModel: String?

        public init(value: String, label: String, description: String? = nil, efforts: [String]? = nil, resolvedModel: String? = nil) {
            self.value = value
            self.label = label
            self.description = description
            self.efforts = efforts
            self.resolvedModel = resolvedModel
        }
    }

    public struct SettingDefinition: Equatable, Sendable {
        public let category: String
        public let switchKind: String?
        public let scope: String?
        public let terminalCommand: String?
        public let options: [SettingOption]

        public init(
            category: String,
            switchKind: String? = nil,
            scope: String? = nil,
            terminalCommand: String? = nil,
            options: [SettingOption] = []
        ) {
            self.category = category
            self.switchKind = switchKind
            self.scope = scope
            self.terminalCommand = terminalCommand
            self.options = options
        }
    }

    public struct CommandMatch: Equatable, Sendable, Identifiable {
        public var id: String { item.text }
        public let item: CommandItem
        public let rank: Int
        public let matchOffset: Int
        public let matchLength: Int
    }

    public struct CommandWarning: Equatable, Sendable {
        public let kind: String
        public let text: String
        public let needsTerminal: Bool
    }

    public struct ResolvedSettingChip: Equatable, Sendable {
        public let category: String
        public let value: String?
        public let label: String
        public let fromLive: Bool
        public let definition: SettingDefinition?
        /// Neither shown nor recorded: the chip names the setting (its category) and only offers its choices.
        public var placeholder = false
    }

    public enum ChipMenuAction: Equatable, Sendable {
        case none(fixed: Bool)
        case terminal(command: String)
        case menu(options: [SettingOption], current: String?, note: String?, needsFilter: Bool)
    }

    public static let filterThreshold = 10

    public let commands: [CommandItem]
    public let settings: [SettingDefinition]
    public let notes: [String]

    public init(commands: [CommandItem] = [], settings: [SettingDefinition] = [], notes: [String] = []) {
        self.commands = commands
        self.settings = settings
        self.notes = notes
    }

    /// The conversation's `agent.commands`; no answer (it lists none, or it could not be asked) is an empty list, as
    /// the chat page takes it (chat.js `commands`). Nil only for an answer that is not a list.
    public static func parse(_ rawJSON: String?) -> ZeroKitCommandCatalog? {
        guard let rawJSON else { return ZeroKitCommandCatalog() }
        guard let data = rawJSON.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any] else {
            return nil
        }

        let cmds = ((obj["commands"] as? [[String: Any]]) ?? []).compactMap { c -> CommandItem? in
            guard let text = c["text"] as? String, !text.isEmpty else { return nil }
            return CommandItem(
                text: text,
                description: c["description"] as? String,
                argumentHint: c["argument_hint"] as? String,
                origin: c["origin"] as? String,
                provenance: c["provenance"] as? String,
                verified: (c["verified"] as? Bool) ?? false,
                behavior: c["behavior"] as? String
            )
        }

        let defs = ((obj["settings"] as? [[String: Any]]) ?? []).compactMap { s -> SettingDefinition? in
            guard let cat = s["category"] as? String else { return nil }
            let opts = ((s["options"] as? [[String: Any]]) ?? []).compactMap { o -> SettingOption? in
                guard let val = o["value"] as? String else { return nil }
                let label = (o["label"] as? String) ?? val
                return SettingOption(
                    value: val,
                    label: label,
                    description: o["description"] as? String,
                    efforts: o["efforts"] as? [String],
                    resolvedModel: o["resolved_model"] as? String
                )
            }
            return SettingDefinition(
                category: cat,
                switchKind: s["switch"] as? String,
                scope: s["scope"] as? String,
                terminalCommand: s["terminal_command"] as? String,
                options: opts
            )
        }

        let notes = (obj["notes"] as? [String]) ?? []
        return ZeroKitCommandCatalog(commands: cmds, settings: defs, notes: notes)
    }

    public static func slashQuery(_ draft: String) -> (sigil: Character, word: String)? {
        let trimmedLead = draft.drop { $0 == " " || $0 == "\t" || $0 == "\n" || $0 == "\r" }
        guard let first = trimmedLead.first, first == "/" || first == "$" else { return nil }
        let rest = trimmedLead.dropFirst()
        if rest.contains(where: { $0.isWhitespace || $0 == "/" }) {
            return nil
        }
        return (first, String(rest).lowercased())
    }

    public func slashMatches(for draft: String, closedFor: String?) -> [CommandMatch]? {
        guard let q = Self.slashQuery(draft) else { return nil }
        if let closedFor, closedFor == draft { return nil }
        let word = q.word
        struct Scored {
            let match: CommandMatch
            let fileRank: Int
            let originalIndex: Int
        }
        var out: [Scored] = []
        for (idx, item) in commands.enumerated() {
            let nameLower = item.nameWithoutSigil.lowercased()
            let rank: Int
            let offset: Int
            if word.isEmpty {
                rank = 0
                offset = -1
            } else if nameLower.hasPrefix(word) {
                rank = 0
                offset = 0
            } else if let r = nameLower.range(of: word) {
                rank = 1
                offset = nameLower.distance(from: nameLower.startIndex, to: r.lowerBound)
            } else if word.count >= 3,
                      let desc = item.description?.lowercased(),
                      desc.contains(word) {
                rank = 2
                offset = -1
            } else {
                continue
            }
            let len = (rank <= 1 && !word.isEmpty && offset >= 0) ? word.count : 0
            let fRank = (item.origin == "builtin") ? 0 : 1
            out.append(Scored(
                match: CommandMatch(item: item, rank: rank, matchOffset: offset, matchLength: len),
                fileRank: fRank,
                originalIndex: idx
            ))
        }
        out.sort { lhs, rhs in
            if lhs.match.rank != rhs.match.rank { return lhs.match.rank < rhs.match.rank }
            if !word.isEmpty && lhs.fileRank != rhs.fileRank { return lhs.fileRank < rhs.fileRank }
            return lhs.originalIndex < rhs.originalIndex
        }
        return out.map(\.match)
    }

    public static func insertion(for item: CommandItem) -> String {
        if let hint = item.argumentHint, !hint.isEmpty {
            return item.text + " "
        }
        return item.text
    }

    public func typedCommand(in draft: String) -> CommandItem? {
        let trimmedLead = draft.drop { $0.isWhitespace }
        guard let first = trimmedLead.first, first == "/" || first == "$" else { return nil }
        let word = String(trimmedLead.prefix { !$0.isWhitespace })
        return commands.first { $0.text == word }
    }

    public func warning(for draft: String, agentName: String) -> CommandWarning? {
        guard let item = typedCommand(in: draft) else { return nil }
        let agent = agentName.isEmpty ? "The agent" : agentName
        switch item.behavior {
        case "session_change":
            return CommandWarning(
                kind: "session",
                text: "\(item.text) moves \(agent) to another session. This chat stays on the session \(agent) started with until \(agent) is restarted.",
                needsTerminal: false
            )
        case "terminal_answer":
            return CommandWarning(
                kind: "terminal_answer",
                text: "\(agent) answers \(item.text) in its terminal",
                needsTerminal: true
            )
        case "picker":
            let rest = draft.trimmingCharacters(in: .whitespacesAndNewlines)
                .dropFirst(item.text.count)
                .trimmingCharacters(in: .whitespacesAndNewlines)
            if !rest.isEmpty && item.argumentHint != nil {
                return nil
            }
            return CommandWarning(
                kind: "picker",
                text: "\(item.text) opens a picker in \(agent)'s terminal",
                needsTerminal: true
            )
        default:
            return nil
        }
    }

    public func settingDefinition(for category: String) -> SettingDefinition? {
        settings.first { $0.category == category }
    }

    /// The option a reading names (the current option, 03.03 §9; commands.js `option`): the first of these steps any
    /// option passes decides, and only when exactly one does (several: none, never a guess): its value; the model it
    /// resolves to (`resolved_model`, an alias); its label; its value with or without a provider prefix.
    public func option(in definition: SettingDefinition?, matching value: String?) -> SettingOption? {
        guard let definition, let value, !value.isEmpty else { return nil }
        let steps: [(SettingOption) -> Bool] = [
            { $0.value == value },
            { $0.resolvedModel == value },
            { $0.label == value },
            { $0.value.hasSuffix("/" + value) || value.hasSuffix("/" + $0.value) },
        ]
        for step in steps {
            let found = definition.options.filter(step)
            if !found.isEmpty { return found.count == 1 ? found[0] : nil }
        }
        return nil
    }

    public func resolvedChip(category: String, header: ZeroKitChatTimeline.HeaderState) -> ResolvedSettingChip? {
        let shown = header.liveSettings.first { $0.category == category }
        let rec = header.infoSettings.first { $0.category == category }
        let s = shown ?? rec
        let def = settingDefinition(for: category)
        guard let s else {
            if let def, def.switchKind == "command", !def.options.isEmpty {
                let fallbackLabel = category == "effort" ? "Effort" : category.capitalized
                return ResolvedSettingChip(category: category, value: nil, label: fallbackLabel, fromLive: false, definition: def,
                                           placeholder: true)
            }
            return nil
        }
        let matched = option(in: def, matching: s.value ?? s.label)
        let val = matched?.value ?? s.value
        let label = matched?.label ?? s.label
        return ResolvedSettingChip(category: category, value: val, label: label, fromLive: shown != nil, definition: def)
    }

    public func efforts(forModel modelValue: String?) -> [String]? {
        let modelDef = settingDefinition(for: "model")
        return option(in: modelDef, matching: modelValue)?.efforts
    }

    public func effortAfter(newModel: String, currentEffort: String?) -> String? {
        guard let ef = efforts(forModel: newModel), !ef.isEmpty, let currentEffort else { return nil }
        if ef.contains(currentEffort) { return nil }
        let offered = Set((settingDefinition(for: "effort")?.options ?? []).map(\.value))
        return ef.first { offered.contains($0) }
    }

    public func chipAction(
        category: String,
        header: ZeroKitChatTimeline.HeaderState,
        canSet: Bool,
        canType: Bool,
        activeModelValue: String?
    ) -> ChipMenuAction {
        guard let chip = resolvedChip(category: category, header: header), let def = chip.definition else {
            return .none(fixed: false)
        }
        if def.switchKind == "command", !def.options.isEmpty {
            let modelEfforts = (category == "effort") ? efforts(forModel: activeModelValue) : nil
            let filtered = modelEfforts.map { allowed in
                def.options.filter { allowed.contains($0.value) }
            } ?? def.options
            if filtered.isEmpty { return .none(fixed: true) }
            if !canSet { return .none(fixed: false) }
            let note = (def.scope == "default") ? "Also becomes the default for new sessions" : nil
            return .menu(
                options: filtered,
                current: chip.value,
                note: note,
                needsFilter: filtered.count >= Self.filterThreshold
            )
        }
        if let cmd = def.terminalCommand, !cmd.isEmpty, canType {
            return .terminal(command: cmd)
        }
        return .none(fixed: false)
    }

    public static func filterOptions(_ options: [SettingOption], query: String) -> [SettingOption] {
        let words = query.lowercased().split(whereSeparator: { $0.isWhitespace }).map(String.init)
        guard !words.isEmpty else { return options }
        return options.filter { opt in
            let haystack = "\(opt.label) \(opt.value)".lowercased()
            return words.allSatisfy { haystack.contains($0) }
        }
    }

    private static let terminalHelpCodes: Set<String> = [
        "draft_present", "menu_open", "screen_unknown", "at_terminal_prompt",
        "dialog_unreadable", "answer_in_terminal", "text_unsupported",
        "selection_not_confirmed", "request_pending", "session_moved",
        "session_unclear", "session_unverified", "exits_agent"
    ]

    public static func reasonDescription(_ code: String?, agentName: String, fallback: String? = nil) -> (text: String, helpsInTerminal: Bool) {
        let agent = agentName.isEmpty ? "The agent" : agentName
        guard let code, !code.isEmpty else {
            return (fallback ?? "", false)
        }
        let template: String? = switch code {
        case "view_only": "View only on this device"
        case "not_bound": "No agent is bound to this terminal"
        case "binding_changed": "The agent or its session changed"
        case "at_terminal_prompt": "{agent} is waiting at a terminal prompt"
        case "not_working": "{agent} is not working"
        case "status_unknown": "{agent}'s status is unknown"
        case "input_busy": "Sending the previous message…"
        case "outcome_unknown": "An earlier message's result is unknown"
        case "offline": "{agent} is offline"
        case "signed_out": "{agent} is signed out"
        case "not_supported": "{agent} doesn't support this"
        case "read_only_child": "Subagents are read-only"
        case "agent_busy": "Can't do this while {agent} is working"
        case "dialog_unreadable": "Answer in the terminal: Yahui can't read this dialog."
        case "not_ready": "{agent} is not ready"
        case "empty_text": "Write a message first"
        case "text_too_large": "The message is over 64 KiB"
        case "control_characters": "The message has control characters"
        case "exits_agent": "Yahui doesn't send commands that quit {agent}: use the terminal"
        case "multiline_unsupported": "{agent} can't take line breaks from here"
        case "session_moved": "{agent} moved to another session in its terminal. This chat shows the session it started with; restart {agent} to follow it"
        case "setting_value_unknown": "{agent} doesn't offer that value"
        case "unreachable": "The machine can't be reached"
        case "panel_not_seen": "{agent} didn't show which session it's in. Look at the terminal: the command may be in its input box"
        case "session_unreadable": "Yahui couldn't read the session on {agent}'s panel. A wider pane may help"
        case "no_match": "{agent} named a session this terminal doesn't hold"
        case "session_unclear": "{agent} has another session open in its terminal besides the one this chat shows, and Yahui can't tell which one takes input. Use the terminal"
        case "session_unverified": "Read-only: without Herdr's integration Yahui can't tell in time if {agent} switched sessions in its terminal. Install it (herdr integration install) and restart {agent} to send from here, or use the terminal"
        case "draft_present": "{agent}'s input box in the terminal has text you haven't sent"
        case "request_pending": "Answer the request above first"
        case "menu_open": "A menu is open in {agent}'s terminal"
        case "screen_unknown": "Yahui doesn't recognise {agent}'s screen right now"
        case "answer_in_terminal": "Answer this in the terminal"
        case "nothing_held": "{agent} holds no queued message now"
        case "request_gone": "Not answered: this dialog is no longer open in the terminal"
        case "request_changed": "Not answered: the terminal shows a different request now. Read it before answering"
        case "option_gone": "Not answered: that choice is no longer offered"
        case "text_unsupported": "This answer needs text: answer it in the terminal"
        case "selection_not_confirmed": "Not answered: Yahui couldn't confirm the choice in the terminal"
        case "answer_differs": "{agent} recorded a different answer than the one chosen. Check the terminal"
        case "partly_answered": "{agent} took some of the answers. Answer the rest."
        case "not_delivered": "Not answered: it never reached the machine"
        case "not_sent": "Not answered: the connection failed"
        case "first_run_setup": "{agent} shows its first-run setup: finish it in the terminal"
        case "launch_timeout": "{agent} is taking longer than expected to start"
        case "command_not_found": "{agent} wasn't found on this machine"
        case "agent_exited": "{agent} ended: the terminal is back at its shell"
        case "launch_ended": "{agent} is no longer starting in this terminal"
        default: nil
        }
        let resolved = (template ?? fallback ?? code).replacingOccurrences(of: "{agent}", with: agent)
        return (resolved, terminalHelpCodes.contains(code))
    }
}

/// Manages `@file` workspace path autocompletion cleanly across typing edits.
@MainActor @Observable
public final class ZeroKitMentionCompleter {
    public struct Candidate: Equatable, Identifiable, Sendable {
        public var id: String { insertPath }
        public let displayName: String
        public let insertPath: String
        public let isDirectory: Bool

        public init(displayName: String, insertPath: String, isDirectory: Bool) {
            self.displayName = displayName
            self.insertPath = insertPath
            self.isDirectory = isDirectory
        }
    }

    public private(set) var candidates: [Candidate] = []
    public private(set) var isLoading: Bool = false
    public private(set) var activeRange: NSRange?
    public private(set) var activeToken: String?

    @ObservationIgnored private var cache: [String: [FileEntry]] = [:]
    @ObservationIgnored private var fetchTask: Task<Void, Never>?
    @ObservationIgnored private var lastQueryKey: String = ""

    public init() {}

    public nonisolated static func activeMentionRange(in text: String, cursorUTF16: Int) -> (range: NSRange, token: String)? {
        let ns = text as NSString
        let len = ns.length
        let clamped = max(0, min(len, cursorUTF16))
        guard clamped > 0 else { return nil }

        var scan = clamped
        while scan > 0 {
            let ch = ns.character(at: scan - 1)
            if ch == 64 { // '@'
                if scan - 2 >= 0 {
                    let prev = ns.character(at: scan - 2)
                    if let sc = UnicodeScalar(prev), !CharacterSet.whitespacesAndNewlines.contains(sc) {
                        return nil
                    }
                }
                let start = scan - 1
                let tokenStart = scan
                let token = ns.substring(with: NSRange(location: tokenStart, length: clamped - tokenStart))
                if token.contains(where: { $0.isWhitespace }) { return nil }
                return (NSRange(location: start, length: clamped - start), token)
            }
            if let sc = UnicodeScalar(ch), CharacterSet.whitespacesAndNewlines.contains(sc) {
                return nil
            }
            scan -= 1
        }
        return nil
    }

    public func update(
        text: String,
        cursorUTF16: Int,
        closedForToken: String?,
        machineId: String,
        workspaceId: String?,
        filesAPI: (any FilesAPI)?
    ) {
        guard let found = Self.activeMentionRange(in: text, cursorUTF16: cursorUTF16),
              let workspaceId, !workspaceId.isEmpty, let filesAPI else {
            clear()
            return
        }
        if let closedForToken, closedForToken == found.token {
            clear()
            return
        }

        activeRange = found.range
        activeToken = found.token
        let (dir, prefix) = Self.splitToken(found.token)
        let queryKey = "\(machineId)/\(workspaceId)/\(dir)|\(prefix)"
        if queryKey == lastQueryKey && (!candidates.isEmpty || isLoading) {
            return
        }
        lastQueryKey = queryKey

        let cacheKey = "\(machineId)/\(workspaceId)/\(dir)"
        if let cached = cache[cacheKey] {
            isLoading = false
            candidates = Self.filterEntries(cached, dir: dir, prefix: prefix)
            return
        }

        fetchTask?.cancel()
        isLoading = true
        fetchTask = Task { @MainActor [weak self] in
            guard let self else { return }
            do {
                let page = try await filesAPI.filesList(
                    machineId: machineId,
                    scope: .workspace(workspaceId),
                    path: dir,
                    depth: 1,
                    cursor: nil
                )
                guard !Task.isCancelled else { return }
                let entries = page.dirs.first?.entries ?? []
                self.cache[cacheKey] = entries
                if self.cache.count > 48, let firstKey = self.cache.keys.first {
                    self.cache.removeValue(forKey: firstKey)
                }
                if self.activeToken == found.token {
                    self.isLoading = false
                    self.candidates = Self.filterEntries(entries, dir: dir, prefix: prefix)
                }
            } catch {
                guard !Task.isCancelled else { return }
                if self.activeToken == found.token {
                    self.isLoading = false
                    self.candidates = []
                }
            }
        }
    }

    public func clear() {
        fetchTask?.cancel()
        fetchTask = nil
        lastQueryKey = ""
        if !candidates.isEmpty { candidates = [] }
        if isLoading { isLoading = false }
        activeRange = nil
        activeToken = nil
    }

    private static func splitToken(_ token: String) -> (dir: String, prefix: String) {
        guard let slash = token.lastIndex(of: "/") else {
            return ("", token)
        }
        let dir = String(token[..<slash])
        let prefix = String(token[token.index(after: slash)...])
        return (dir, prefix)
    }

    private static func filterEntries(_ entries: [FileEntry], dir: String, prefix: String) -> [Candidate] {
        let lowerPrefix = prefix.lowercased()
        let showHidden = lowerPrefix.hasPrefix(".")
        var matches: [(rank: Int, cand: Candidate)] = []
        for entry in entries {
            if entry.hidden && !showHidden { continue }
            let nameLower = entry.name.lowercased()
            let rank: Int
            if lowerPrefix.isEmpty {
                rank = entry.isDirectory ? 0 : 1
            } else if nameLower.hasPrefix(lowerPrefix) {
                rank = 0
            } else if nameLower.contains(lowerPrefix) {
                rank = 1
            } else {
                continue
            }
            let full = dir.isEmpty ? entry.name : "\(dir)/\(entry.name)"
            matches.append((rank, Candidate(displayName: entry.name, insertPath: full, isDirectory: entry.isDirectory)))
        }
        matches.sort { lhs, rhs in
            if lhs.rank != rhs.rank { return lhs.rank < rhs.rank }
            if lhs.cand.isDirectory != rhs.cand.isDirectory { return lhs.cand.isDirectory }
            return lhs.cand.displayName.localizedStandardCompare(rhs.cand.displayName) == .orderedAscending
        }
        return Array(matches.prefix(24).map(\.cand))
    }
}

/// The highlighted row of the `/` and `@` popups: one row, for the keys and the pointer alike. Every row is listed
/// (the list scrolls); Up and Down move the highlight one row, from the last row to the first and back; the list
/// scrolls to keep the highlighted row in view. The pointer moving onto a row highlights it (`Pointer`).
public enum ZeroKitPopupSelection {
    /// The pointer over the list. Only a move of the pointer highlights the row under it: the list scrolling under a
    /// resting pointer (the keys moved the highlight) leaves the highlight where the keys put it.
    public struct Pointer: Equatable {
        /// Where the pointer was last seen over the list, in the window; nil: not over it.
        private var at: CGPoint?

        public init() {}

        /// The pointer is over `row` at `point` (in the window): the row to highlight, or nil when the pointer
        /// has not moved.
        public mutating func over(row: Int, at point: CGPoint) -> Int? {
            defer { at = point }
            return at == point ? nil : row
        }

        /// The pointer left the list.
        public mutating func left() {
            at = nil
        }
    }

    /// The row highlighted for `index` among `count` rows (an index past the last row is the last row).
    public static func row(_ index: Int, count: Int) -> Int {
        max(0, min(index, count - 1))
    }

    /// The row highlighted after Up (`delta` -1) or Down (+1) from `index` among `count` rows.
    public static func moved(_ index: Int, by delta: Int, count: Int) -> Int {
        guard count > 0 else { return 0 }
        return ((row(index, count: count) + delta) % count + count) % count
    }
}

/// Up and Down in the message box walk the prompts already sent in the conversation (`ZeroKitChatTimeline.promptHistory`,
/// newest first, taken once when browsing starts). Browsing starts with Up in an empty box with no selection; Up goes
/// older, Down newer, Down past the newest brings back what the box held and ends browsing, Up at the oldest stays
/// there. Esc while browsing brings back what the box held. While browsing, a text of several lines moves through
/// history only from the caret at its very start (Up) or end (Down); elsewhere the arrow keys move the caret. Any
/// edit ends browsing and keeps the text. Keys with a modifier never browse, nor any key while `blocked` (an input
/// method composing, the box disabled or locked by a send, a list or popup open that owns the arrow keys).
public struct ZeroKitPromptHistory: Equatable, Sendable {
    public enum Key: Equatable, Sendable { case up, down, escape }

    public enum Outcome: Equatable, Sendable {
        /// Not history's: the key does what it does in the box.
        case pass
        /// Taken, the box unchanged (Up at the oldest prompt).
        case consumed
        /// Taken: the box shows `text`, the caret at its end.
        case show(String)
    }

    private struct Walk: Equatable, Sendable {
        var texts: [String]
        /// -1: the box's own text; 0: the newest prompt.
        var index: Int
        var original: String
        var shown: String
    }

    private var walk: Walk?

    public init() {}

    public var isBrowsing: Bool { walk != nil }

    /// The box's text changed other than by browsing: browsing ends, the text stays.
    public mutating func edited() {
        walk = nil
    }

    /// `selection`: the box's selection in UTF-16 units; `isMultiline`: the box shows more than one line (a text
    /// with a line break always counts); `modified`: Command, Control, Option or Shift is held; `prompts`: the
    /// conversation's prompts, newest first, read only when browsing starts.
    public mutating func key(_ key: Key, text: String, selection: NSRange, isMultiline: Bool, modified: Bool,
                             blocked: Bool, prompts: () -> [String]) -> Outcome {
        guard !blocked, !modified else { return .pass }
        if let w = walk, w.shown != text { walk = nil }
        if key == .escape {
            guard let w = walk else { return .pass }
            walk = nil
            return .show(w.original)
        }
        guard selection.length == 0 else { return .pass }
        let older = key == .up
        if var w = walk {
            if isMultiline || text.contains("\n") {
                let atEdge = older ? selection.location == 0 : selection.location >= (text as NSString).length
                guard atEdge else { return .pass }
            }
            let next = w.index + (older ? 1 : -1)
            guard next < w.texts.count else { return .consumed }
            let shown = next < 0 ? w.original : w.texts[next]
            w.index = next
            w.shown = shown
            walk = next < 0 ? nil : w
            return .show(shown)
        }
        guard older, text.isEmpty else { return .pass }
        let texts = prompts()
        guard let newest = texts.first else { return .pass }
        walk = Walk(texts: texts, index: 0, original: text, shown: newest)
        return .show(newest)
    }
}

/// What attaching files asks of a conversation (`ChatSession`): its limits (nil: it takes no attachments) and the
/// uploads.
@MainActor public protocol ZeroKitAttachmentSession: AnyObject {
    var attachmentPolicy: AttachmentPolicy? { get }
    func attachFile(path: String) throws -> any AttachmentUpload
    func attachBytes(name: String, data: Data) throws -> any AttachmentUpload
}

extension ChatSession: ZeroKitAttachmentSession {}

/// Shared attachment manager backed by `ChatAttachmentDrafts.shared` so attachment chips
/// seamlessly persist across conversation switches and Web <-> ZeroKit transitions.
@MainActor @Observable
final class ZeroKitAttachmentManager {
    private(set) var chips: [AttachmentChip] = []
    private(set) var draftKey: String = ""
    @ObservationIgnored var onUploadsSettled: (() -> Void)?
    /// The shown draft's chips changed (added, progressed, settled, removed, sent, another draft shown).
    @ObservationIgnored var onChipsChanged: (() -> Void)?

    var hasUploading: Bool {
        chips.contains { $0.state == "preparing" || $0.state == "uploading" }
    }

    var hasFailed: Bool {
        chips.contains { $0.state == "failed" }
    }

    /// How much of the chips that have not failed is uploaded (0…1; chat.js `attsProgress`).
    var progress: Double {
        let up = chips.filter { $0.state != "failed" }
        let total = up.reduce(UInt64(0)) { $0 + $1.size }
        guard total > 0 else { return 0 }
        let sent = up.reduce(UInt64(0)) { $0 + ($1.state == "ready" ? $1.size : min($1.sent, $1.size)) }
        return Double(sent) / Double(total)
    }

    private func show(_ list: [AttachmentChip]) {
        chips = list
        onChipsChanged?()
    }

    func sync(draftKey: String) {
        self.draftKey = draftKey
        show(ChatAttachmentDrafts.shared.chips[draftKey] ?? [])
    }

    func addFile(path: String, session: (any ZeroKitAttachmentSession)?) {
        guard let s = session, let policy = s.attachmentPolicy else { return }
        let key = draftKey
        let url = URL(fileURLWithPath: path)
        let size = (try? FileManager.default.attributesOfItem(atPath: path)[.size] as? NSNumber)?.uint64Value ?? 0
        let name = url.lastPathComponent
        let list = ChatAttachmentDrafts.shared.chips[key] ?? []
        if let why = AttachmentLimits.refusal(size: size, count: list.filter { $0.state != "failed" }.count, policy: policy) {
            appendFailure(name: name, size: size, error: why, draftKey: key)
            return
        }
        var thumb: String?
        let mime = ChatWebController.mime(url.pathExtension)
        if mime.hasPrefix("image/"), size <= 3 * 1024 * 1024, let d = try? Data(contentsOf: url) {
            thumb = "data:\(mime);base64," + d.base64EncodedString()
        }
        do {
            let up = try s.attachFile(path: path)
            startUpload(up, name: name, size: size, mime: mime, thumb: thumb, path: path, data: nil, draftKey: key)
        } catch {
            appendFailure(name: name, size: size, error: AttachmentLimits.text((error as? ChatSendError)?.code ?? "failed"), draftKey: key)
        }
    }

    func addBytes(name: String, mime: String?, data: Data, session: (any ZeroKitAttachmentSession)?) {
        guard let s = session, let policy = s.attachmentPolicy else { return }
        let key = draftKey
        let size = UInt64(data.count)
        let list = ChatAttachmentDrafts.shared.chips[key] ?? []
        if let why = AttachmentLimits.refusal(size: size, count: list.filter { $0.state != "failed" }.count, policy: policy) {
            appendFailure(name: name, size: size, error: why, draftKey: key)
            return
        }
        let m = mime ?? ChatWebController.mime((name as NSString).pathExtension)
        let thumb = m.hasPrefix("image/") && data.count <= 3 * 1024 * 1024 ? "data:\(m);base64," + data.base64EncodedString() : nil
        do {
            let up = try s.attachBytes(name: name, data: data)
            startUpload(up, name: name, size: size, mime: m, thumb: thumb, path: nil, data: data, draftKey: key)
        } catch {
            appendFailure(name: name, size: size, error: AttachmentLimits.text((error as? ChatSendError)?.code ?? "failed"), draftKey: key)
        }
    }

    func remove(_ id: String) {
        let key = draftKey
        var list = ChatAttachmentDrafts.shared.chips[key] ?? []
        if let c = list.first(where: { $0.id == id }) {
            c.task?.cancel()
            if c.state != "ready" { c.upload?.cancel() }
            list.removeAll { $0.id == id }
            ChatAttachmentDrafts.shared.chips[key] = list
            show(list)
        }
    }

    func retry(_ id: String, session: (any ZeroKitAttachmentSession)?) {
        guard let c = chips.first(where: { $0.id == id }) else { return }
        remove(id)
        if let p = c.path {
            addFile(path: p, session: session)
        } else if let d = c.data {
            addBytes(name: c.name, mime: c.mime, data: d, session: session)
        }
    }

    func readyAttachmentIds() -> [String]? {
        var out: [String] = []
        for c in chips {
            guard c.state == "ready", let info = c.info else { return nil }
            out.append(info.id)
        }
        return out
    }

    func prepareSentPayload() -> (chipIds: [String], attachmentIds: [String], sentPairs: [(SentAttachment, AttachmentChip)])? {
        guard let attIds = readyAttachmentIds() else { return nil }
        let chipIds = chips.map(\.id)
        let pairs: [(SentAttachment, AttachmentChip)] = chips.compactMap { c in
            guard let info = c.info else { return nil }
            var copy = c
            copy.task = nil
            copy.upload = nil
            return (SentAttachment(attachmentId: info.id, name: info.name, size: info.size, mime: info.mime ?? c.mime, path: info.path), copy)
        }
        return (chipIds, attIds, pairs)
    }

    /// A message's chips leave the box at its click, kept as sent: a message taken back (Edit) or given back refused
    /// gets them again.
    func takeForSend(_ chipIds: [String]) {
        let drafts = ChatAttachmentDrafts.shared
        if drafts.sent.count > 64 { drafts.sent.removeAll() }
        var list = drafts.chips[draftKey] ?? []
        for c in list where chipIds.contains(c.id) {
            guard let info = c.info else { continue }
            var copy = c
            copy.task = nil
            copy.upload = nil
            drafts.sent[info.id] = copy
        }
        list.removeAll { chipIds.contains($0.id) }
        drafts.chips[draftKey] = list
        show(list)
    }

    /// A send's images at its click, kept for the transcript by the path its record's image blocks carry: its bubble
    /// and then the record's message draw them from here instead of reading them back from the machine.
    func keepSentImages(_ sentPairs: [(SentAttachment, AttachmentChip)], machineId: String) {
        let store = SentAttachments.shared
        for (att, chip) in sentPairs where att.isImage {
            if let t = chip.thumb {
                store.putImage(machineId: machineId, path: att.path, SentImage(dataUrl: t, full: true))
            } else if let d = chip.data ?? chip.path.flatMap({ try? Data(contentsOf: URL(fileURLWithPath: $0)) }),
                      let made = SentImage.make(d, mime: att.mime ?? "image/png") {
                store.putImage(machineId: machineId, path: att.path, made)
            }
        }
    }

    /// A send's receipt. Delivered or on its way, its attachments are kept by its command; refused and given back
    /// (`giveBack`), its chips are in its draft again, those refused for an attachment failed with the reason.
    func completeSend(
        sentPairs: [(SentAttachment, AttachmentChip)],
        machineId: String,
        commandId: String?,
        receipt: String,
        reason: String?,
        giveBack: Bool,
        draftKey sendDraftKey: String
    ) {
        if receipt != "refused", let commandId, !sentPairs.isEmpty {
            SentAttachments.shared.putSend(machineId: machineId, commandId: commandId, sentPairs.map(\.0))
        }
        guard giveBack else { return }
        let attachmentReasons = ["attachment_expired", "attachment_unknown", "attachment_incomplete", "too_large", "binding_changed", "not_supported"]
        restore(sentPairs.map(\.0.attachmentId), draftKey: sendDraftKey,
                failed: reason.flatMap { attachmentReasons.contains($0) ? AttachmentLimits.text($0) : nil })
    }

    func restoreTakenBack(_ attachmentIds: [String]) {
        restore(attachmentIds, draftKey: draftKey, failed: nil)
    }

    /// Sent chips back in a draft (`failed`: each marked failed with these words).
    private func restore(_ attachmentIds: [String], draftKey key: String, failed: String?) {
        guard !attachmentIds.isEmpty else { return }
        let drafts = ChatAttachmentDrafts.shared
        var list = drafts.chips[key] ?? []
        for id in attachmentIds {
            guard let restored = drafts.sent.removeValue(forKey: id),
                  !list.contains(where: { $0.info?.id == id }) else { continue }
            drafts.seq += 1
            var k = restored
            k.id = "a\(drafts.seq)"
            if let failed { k.state = "failed"; k.error = failed }
            list.append(k)
        }
        drafts.chips[key] = list
        if key == draftKey { show(list) }
    }

    private func appendFailure(name: String, size: UInt64, error: String, draftKey key: String) {
        ChatAttachmentDrafts.shared.seq += 1
        var list = ChatAttachmentDrafts.shared.chips[key] ?? []
        list.append(AttachmentChip(id: "a\(ChatAttachmentDrafts.shared.seq)", name: name, size: size, state: "failed", error: error))
        ChatAttachmentDrafts.shared.chips[key] = list
        if key == draftKey { show(list) }
    }

    private func startUpload(
        _ up: any AttachmentUpload,
        name: String,
        size: UInt64,
        mime: String,
        thumb: String?,
        path: String?,
        data: Data?,
        draftKey key: String
    ) {
        ChatAttachmentDrafts.shared.seq += 1
        let id = "a\(ChatAttachmentDrafts.shared.seq)"
        var chip = AttachmentChip(id: id, name: name, size: size, mime: mime, thumb: thumb, path: path, data: data, upload: up)
        applyProgress(&chip, up.progress())
        chip.task = Task { [weak self] in
            while let p = await up.next() {
                guard let self else { return }
                guard var list = ChatAttachmentDrafts.shared.chips[key],
                      let idx = list.firstIndex(where: { $0.id == id }) else { return }
                self.applyProgress(&list[idx], p)
                ChatAttachmentDrafts.shared.chips[key] = list
                if self.draftKey == key {
                    self.show(list)
                    if !self.hasUploading {
                        self.onUploadsSettled?()
                    }
                }
            }
        }
        var list = ChatAttachmentDrafts.shared.chips[key] ?? []
        list.append(chip)
        ChatAttachmentDrafts.shared.chips[key] = list
        if key == draftKey { show(list) }
    }

    private func applyProgress(_ c: inout AttachmentChip, _ p: AttachmentProgress) {
        c.sent = p.sent
        if p.size > 0 { c.size = p.size }
        switch p.state {
        case .preparing: c.state = "preparing"
        case .uploading: c.state = "uploading"
        case .ready(let info): c.state = "ready"; c.info = info; c.sent = c.size
        case .failed(let code, let message): c.state = "failed"; c.error = AttachmentLimits.text(code, message)
        case .cancelled: c.state = "failed"; c.error = AttachmentLimits.text("cancelled")
        }
    }
}

#if os(macOS)
extension ZeroKitAttachmentManager {
    /// "+" on the Mac: the file panel (a sheet of `window`), or the paths the tests set (`ChatTestHooks.pickPaths`).
    func pickFiles(window: NSWindow?, session: (any ZeroKitAttachmentSession)?) -> String? {
        guard session?.attachmentPolicy != nil else { return "This agent takes no attachments" }
        if let paths = ChatTestHooks.pickPaths {
            ChatTestHooks.pickPaths = nil
            for p in paths { addFile(path: p, session: session) }
            return nil
        }
        let panel = NSOpenPanel()
        panel.allowsMultipleSelection = true
        panel.canChooseDirectories = false
        panel.canChooseFiles = true
        panel.prompt = "Attach"
        let done: (NSApplication.ModalResponse) -> Void = { [weak self] resp in
            guard resp == .OK, let self else { return }
            for u in panel.urls {
                self.addFile(path: u.path, session: session)
            }
        }
        if let window {
            panel.beginSheetModal(for: window, completionHandler: done)
        } else {
            done(panel.runModal())
        }
        return nil
    }
}

#endif
