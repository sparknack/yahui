import AppState
import Foundation

/// Platform-independent timeline model and incremental protocol parser for the experimental
/// ZeroKit chat renderer. Consumes `ChatPush` events from `ChatSession` without touching
/// the existing Web Chat DOM or `Resources/Chat/`.
public final class ZeroKitChatTimeline {
    public struct DiffFileEntry: Equatable, Sendable {
        public let path: String
        public let op: String
        public let added: Int?
        public let removed: Int?
        public let diffLines: [String]
        public let moveTo: String?
        /// The whole diff as the opened tool row draws it (`diffRows`); `diffLines` is its text for the turn's changes.
        public let rows: [ToolViewRow]
        /// The diff's text held by reference: `rows` and `diffLines` are its preview's until it is read whole.
        public let content: ContentBody?

        public init(path: String, op: String, added: Int?, removed: Int?, diffLines: [String], moveTo: String? = nil,
                    rows: [ToolViewRow] = [], content: ContentBody? = nil) {
            self.content = content
            self.path = path
            self.op = op
            self.added = added
            self.removed = removed
            self.diffLines = diffLines
            self.moveTo = moveTo
            self.rows = rows
        }
    }

    public struct TurnRecord: Equatable, Sendable {
        public let id: String
        public let position: String
        public let revision: String
        public let state: String
        public let outcome: String?
        public let startedAt: String?
        public let durationMs: Int?
        public let summaryToolCalls: Int?
        public let summaryFilesChanged: Int?
        public let summaryAddedLines: Int?
        public let summaryRemovedLines: Int?
        /// What started the turn (`origin.kind`, its `label`).
        public var originKind: String? = nil
        public var originLabel: String? = nil
        /// Why a failed turn failed (`error`: `category`, the source's `code` and `message`).
        public var errorCategory: String? = nil
        public var errorCode: String? = nil
        public var errorMessage: String? = nil
        public var usage: UsageSummary? = nil
    }

    /// A line of a turn that is not one of its items: what started it without the user (above its first row), or how it
    /// ended when that is not an answer's own ending (under its last row).
    public struct TurnStatusLine: Equatable, Sendable {
        public enum Tone: Equatable, Sendable {
            case quiet
            case warning
            case danger
        }

        public let turnId: String
        public let isOrigin: Bool
        public let symbol: String
        /// The line's words ("Interrupted by you · 12s", "Failed · Rate limited", "Scheduled run").
        public let head: String
        /// Said after the head on its line: the source's label of an origin.
        public let label: String?
        /// A failure's details (its code and message), drawn whole under the head and copied by its button.
        public let details: String?
        /// The turn's start (ISO 8601), drawn at the end of an origin's line.
        public let time: String?
        public let tone: Tone
    }

    /// The sub-agent that wrote a message shown inline in its parent's (`author`).
    public struct MessageAuthor: Equatable, Sendable {
        public let name: String?
        public let agentType: String?

        public init(name: String?, agentType: String?) {
            self.name = name
            self.agentType = agentType
        }

        /// The name drawn above the message, and the type after it when it says something more.
        public var title: String { name.flatMap { $0.isEmpty ? nil : $0 } ?? "Subagent" }
        public var typeShown: String? {
            guard let t = agentType, !t.isEmpty, t != title else { return nil }
            return t
        }
    }

    public struct TurnChangePart: Equatable, Sendable {
        public let itemId: String
        public let fileIndex: Int

        public init(itemId: String, fileIndex: Int) {
            self.itemId = itemId
            self.fileIndex = fileIndex
        }
    }

    public struct TurnChangesFile: Equatable, Sendable {
        public let path: String
        public var status: String
        public var moveTo: String?
        public var added: Int
        public var removed: Int
        public var parts: [TurnChangePart]

        public init(path: String, status: String, moveTo: String? = nil, added: Int = 0, removed: Int = 0, parts: [TurnChangePart] = []) {
            self.path = path
            self.status = status
            self.moveTo = moveTo
            self.added = added
            self.removed = removed
            self.parts = parts
        }
    }

    public struct TurnChangesData: Equatable, Sendable {
        public let turnId: String
        public let turnRevision: String
        public let filesChanged: Int
        public let addedLines: Int
        public let removedLines: Int
        public let files: [TurnChangesFile]
        public let editWorkRunIds: [String]
    }

    public struct WorkFoldLiveStep: Equatable, Sendable {
        public let stepKey: String
        public let icon: String
        public let title: String
        public let detail: String?
        public let isThinking: Bool
        public let askingLabel: String?
    }

    public struct WorkFoldStatus: Equatable, Sendable {
        public let isRunning: Bool
        public let turnEnded: Bool
        public let startedAt: String?
        public let durationMs: Int?
        public let liveCount: Int
        public let moreLiveCount: Int
        public let askingLabel: String?
        /// The lines under a folded header: the first three running calls in their order, or the thinking after the
        /// last call when none runs.
        public let liveSteps: [WorkFoldLiveStep]
    }

    public struct UserAttachment: Equatable, Sendable {
        public let name: String
        public let path: String?

        public init(name: String, path: String? = nil) {
            self.name = name
            self.path = path
        }
    }

    public struct SubagentTarget: Equatable, Sendable {
        public let taskId: String?
        public let launchedBy: String?
        public let childConversationId: String?
        public let title: String?

        public init(
            taskId: String? = nil,
            launchedBy: String? = nil,
            childConversationId: String? = nil,
            title: String? = nil
        ) {
            self.taskId = taskId
            self.launchedBy = launchedBy
            self.childConversationId = childConversationId
            self.title = title
        }
    }

    public struct TodoStepEntry: Equatable, Sendable {
        public let status: String
        public let text: String

        public init(status: String, text: String) {
            self.status = status
            self.text = text
        }
    }

    public struct ToolSection: Equatable, Sendable {
        public enum Style: Equatable, Sendable {
            case generic
            case terminal
        }

        public let key: String
        public let style: Style
        public let title: String
        public let headerCode: String?
        public let statusBadge: String?
        public let isStatusError: Bool
        public let copyText: String?
        public let bodyCopyText: String?
        public let lines: [String]
        public let isJSON: Bool

        public init(
            key: String,
            style: Style = .generic,
            title: String,
            headerCode: String? = nil,
            statusBadge: String? = nil,
            isStatusError: Bool = false,
            copyText: String? = nil,
            bodyCopyText: String? = nil,
            lines: [String],
            isJSON: Bool = false
        ) {
            self.key = key
            self.style = style
            self.title = title
            self.headerCode = headerCode
            self.statusBadge = statusBadge
            self.isStatusError = isStatusError
            self.copyText = copyText
            self.bodyCopyText = bodyCopyText
            self.lines = lines
            self.isJSON = isJSON
        }
    }

    public struct ToolCallData: Equatable, Sendable {
        public let name: String
        public let toolKind: String
        public let displayType: String?
        public let state: String
        public let summary: String
        public let endFact: String?
        public let command: String?
        public let exitCode: Int?
        public let sections: [ToolSection]
        public let diffFiles: [DiffFileEntry]
        public let todoSteps: [TodoStepEntry]
        public let images: [ZeroKitMarkdown.ImageSource]
        public let error: String?
        public let durationMs: Int?
        public let head: Bool
        /// `display.plan`'s `body` (a plan review falls back to it).
        public var planBody: PlanBody? = nil
        /// The opened view of a read, a search, a web search, a question, a skill, a sub-agent or a plan (`ToolView`);
        /// nil: the generic sections.
        public var view: ToolView? = nil
        /// What any call adds after its sections: its locations, "Output no longer available".
        public var extraView: ToolView? = nil
        /// A plan's document, drawn by the chat's Markdown drawing in its view.
        public var planBlocks: [ZeroKitMarkdown.Block] = []
        /// The call's input and output held by reference, each a view of its own (`ToolView.content`).
        public var contentViews: [ToolView] = []
        /// How a question call ended without an answer (timed out, skipped, cancelled): it stands where the success
        /// tick would, since the call got nothing from the user.
        public var noAnswer: String? = nil

        /// What closes the collapsed row on the right: the success tick, or the words of a call that did not succeed
        /// or got no answer (`danger`: in the failure colour, else the row's quiet one). Nil: nothing.
        public enum EndMark: Equatable, Sendable {
            case tick
            case word(String, danger: Bool)
        }

        public var endMark: EndMark? {
            switch state {
            case "succeeded": noAnswer.map { .word($0, danger: false) } ?? .tick
            case "failed": .word(exitCode.map { "Failed · exit \($0)" } ?? "Failed", danger: true)
            case "rejected": .word("Rejected", danger: true)
            default: nil
            }
        }
    }

    public static let userLongLines = 20
    public static let userPreviewLines = 8
    public static let longCodeBlockLines = 32
    public static let collapsedCodePreviewLines = 18

    /// What the chat display settings make of an item.
    public enum DisplayClass: Equatable, Sendable {
        case plain
        /// Nothing Yahui can draw: an `unsupported` or `gap` item, a kind this renderer does not know, or
        /// encrypted thinking. Drawn only with Settings › Appearance › Chat › "Show items Yahui can't display".
        case unrenderable
        /// A `hook` item: drawn only with "Show hook events".
        case hook
        /// A `compaction` item: the newest one greys what came before it ("Grey out compacted messages").
        case compaction
    }

    /// The item kinds this renderer knows; any other kind is unrenderable.
    static let knownKinds: Set<String> = [
        "user_message", "assistant_message", "reasoning", "tool_call", "compaction", "command", "hook", "config_change",
        "notice", "recap", "side_question", "peer_message", "task_notice", "request_record", "boundary", "gap", "unsupported", "work"
    ]

    /// The display class of an item of protocol kind `kind` (`visibility`: a reasoning item's).
    static func displayClass(kind: String, visibility: String?) -> DisplayClass {
        if kind == "unsupported" || kind == "gap" || !knownKinds.contains(kind) { return .unrenderable }
        if kind == "reasoning" && visibility == "encrypted" { return .unrenderable }
        if kind == "hook" { return .hook }
        if kind == "compaction" { return .compaction }
        return .plain
    }

    public enum EntryKind: Equatable, Sendable {
        case userMessage(
            blocks: [ZeroKitMarkdown.Block],
            previewBlocks: [ZeroKitMarkdown.Block]?,
            totalLines: Int,
            attachments: [UserAttachment],
            /// How the agent took it (`delivery`: queued, steer).
            delivery: String?
        )
        /// `ending`: how an answer ended other than whole (stopped, max_tokens, refusal, superseded, or the source's word).
        case assistantMessage(blocks: [ZeroKitMarkdown.Block], phase: String?, streaming: Bool, author: MessageAuthor?, ending: String?)
        case workRun(
            lastPosition: String,
            toolCalls: Int,
            reasoning: Int,
            messages: Int,
            filesChanged: Int,
            addedLines: Int,
            removedLines: Int
        )
        case toolCall(ToolCallData)
        case reasoning(subject: String?, visibility: String, lines: [String], durationMs: Int?, streaming: Bool, head: Bool)
        case statusEvent(StatusEvent)
        case turnChanges(TurnChangesData)
        case workingStatus(label: String, isWaitingDots: Bool, startedAt: String?)
        case turnStatus(TurnStatusLine)
    }

    public struct PositionKey: Comparable, Equatable, Sendable {
        public let numeric: UInt64?
        public let raw: String

        public init(_ raw: String) {
            self.raw = raw
            if !raw.isEmpty, raw.utf8.count <= 19, raw.utf8.allSatisfy({ $0 >= 48 && $0 <= 57 }),
               let val = UInt64(raw) {
                self.numeric = val
            } else {
                self.numeric = nil
            }
        }

        public static func < (lhs: PositionKey, rhs: PositionKey) -> Bool {
            if let ln = lhs.numeric, let rn = rhs.numeric {
                return ln < rn
            }
            return ZeroKitChatTimeline.comparePosition(lhs.raw, rhs.raw) == .orderedAscending
        }
    }

    public struct Entry: Equatable, Sendable, Identifiable {
        public let id: String
        public let position: String
        public let positionKey: PositionKey
        public let revision: String
        public let turnId: String?
        public let createdAt: String?
        public let kind: EntryKind
        public let rawMarkdown: String?
        /// A user message that is a whole prompt: its text and paste blocks, all held in full, joined by a blank
        /// line (`promptText`); nil for any other item.
        public let prompt: String?
        public let subagentTarget: SubagentTarget?
        public let contentSignature: Int
        /// The item's class for the display settings (`visibleRows`), from its protocol kind.
        public let displayClass: DisplayClass

        public init(
            id: String,
            position: String,
            revision: String,
            turnId: String?,
            createdAt: String?,
            kind: EntryKind,
            rawMarkdown: String? = nil,
            prompt: String? = nil,
            subagentTarget: SubagentTarget? = nil,
            contentSignature: Int? = nil,
            displayClass: DisplayClass = .plain
        ) {
            self.id = id
            self.position = position
            self.positionKey = PositionKey(position)
            self.revision = revision
            self.turnId = turnId
            self.createdAt = createdAt
            self.kind = kind
            self.rawMarkdown = rawMarkdown
            self.prompt = prompt
            self.subagentTarget = subagentTarget
            self.contentSignature = contentSignature ?? Self.computeContentSignature(kind)
            self.displayClass = displayClass
        }

        private static func computeContentSignature(_ kind: EntryKind) -> Int {
            var h = Hasher()
            switch kind {
            case .userMessage(let blocks, _, let totalLines, let attachments, let delivery):
                h.combine(0)
                h.combine(blocks.count)
                h.combine(totalLines)
                h.combine(attachments.count)
                h.combine(delivery)
            case .assistantMessage(let blocks, let phase, let streaming, let author, let ending):
                h.combine(1)
                h.combine(blocks.count)
                h.combine(phase)
                h.combine(streaming)
                h.combine(author?.name)
                h.combine(author?.agentType)
                h.combine(ending)
            case .workRun(let lastPos, let tools, let reasoning, let messages, let files, let add, let rem):
                h.combine(2)
                h.combine(lastPos)
                h.combine(tools)
                h.combine(reasoning)
                h.combine(messages)
                h.combine(files)
                h.combine(add)
                h.combine(rem)
            case .toolCall(let tc):
                h.combine(3)
                h.combine(tc.head)
                h.combine(tc.state)
                h.combine(tc.summary)
                h.combine(tc.endFact)
                h.combine(tc.noAnswer)
                h.combine(tc.sections.count)
                for sec in tc.sections {
                    h.combine(sec.key)
                    h.combine(sec.lines.count)
                    h.combine(sec.lines.first)
                }
                h.combine(tc.diffFiles.count)
                for df in tc.diffFiles {
                    h.combine(df.path)
                    h.combine(df.diffLines.count)
                    h.combine(df.rows.count)
                h.combine(df.content)
                }
                h.combine(tc.view?.rows.count)
                h.combine(tc.view?.rows.first?.text)
                h.combine(tc.view?.count)
                h.combine(tc.extraView?.rows.count)
                h.combine(tc.planBlocks.count)
                h.combine(tc.view?.content)
                h.combine(tc.contentViews)
                h.combine(tc.todoSteps.count)
                h.combine(tc.images.count)
                h.combine(tc.error)
            case .reasoning(let subject, let vis, let lines, let durMs, let streaming, let head):
                h.combine(4)
                h.combine(head)
                h.combine(streaming)
                h.combine(vis)
                h.combine(subject)
                h.combine(durMs)
                h.combine(lines.count)
                h.combine(lines.last)
            case .statusEvent(let ev):
                h.combine(5)
                h.combine(ev)
            case .turnChanges(let chg):
                h.combine(6)
                h.combine(chg.turnId)
                h.combine(chg.turnRevision)
                h.combine(chg.filesChanged)
                h.combine(chg.addedLines)
                h.combine(chg.removedLines)
                h.combine(chg.files.count)
                for f in chg.files {
                    h.combine(f.path)
                    h.combine(f.status)
                    h.combine(f.added)
                    h.combine(f.removed)
                }
            case .workingStatus(let label, let dots, let startedAt):
                h.combine(7)
                h.combine(label)
                h.combine(dots)
                h.combine(startedAt)
            case .turnStatus(let line):
                h.combine(8)
                h.combine(line.isOrigin)
                h.combine(line.head)
                h.combine(line.label)
                h.combine(line.details)
                h.combine(line.time)
            }
            return h.finalize()
        }

        public var isWorkRunItem: Bool {
            if case .workRun = kind { return true }
            return false
        }

        public var isWorkMember: Bool {
            switch kind {
            case .toolCall, .reasoning: return true
            case .statusEvent(let ev): return ev.badge == "Peer"
            default: return false
            }
        }

        public var isWorkFoldElement: Bool {
            isWorkRunItem || isWorkMember
        }
    }

    public struct SettingChip: Equatable, Sendable {
        public let category: String
        public let value: String?
        public let label: String
        public let fromLive: Bool

        public init(category: String, value: String? = nil, label: String, fromLive: Bool = false) {
            self.category = category
            self.value = value
            self.label = label
            self.fromLive = fromLive
        }
    }

    public struct CapabilitiesState: Equatable, Sendable {
        public var available: Set<String> = []
        public var unavailable: [String: String] = [:]
        public var overridable: Set<String> = []
        public var gateCommand: String?

        public var canSubmitPrompt: Bool { available.contains("prompt.submit") }
        public var canStop: Bool { available.contains("agent.interrupt") }
        public var canSteer: Bool { available.contains("agent.steer") }
        public var canEditQueued: Bool { available.contains("agent.edit_queued") }
        public var editQueuedDraftBlocked: Bool { unavailable["agent.edit_queued"] == "draft_present" }
        public var canSetSettings: Bool { available.contains("setting.set") }
        public var canAnswerRequest: Bool { available.contains("request.answer") }
        public var canVerifySession: Bool { available.contains("agent.verify_session") }
        public var canReread: Bool { available.contains("agent.reread") }
    }

    public struct ContextBreakdownRef: Equatable, Sendable {
        public let contentId: String
        public let version: String
        public let size: UInt64
        public let observedAt: String?
        public let atUsedTokens: Int?
    }

    public struct SessionLink: Equatable, Sendable, Identifiable {
        public var id: String { url }
        public let url: String
        public let label: String
        public let kind: String?
    }

    public struct UsageCost: Equatable, Sendable {
        public let amount: Double
        public let currency: String
    }

    /// Token usage (`Usage`: the source's own counters, each only when known).
    public struct UsageSummary: Equatable, Sendable {
        public var inputTokens: Int? = nil
        public var outputTokens: Int? = nil
        public var cacheReadTokens: Int? = nil
        public var cacheWriteTokens: Int? = nil
        public var reasoningTokens: Int? = nil
        public var totalTokens: Int? = nil
        public var cost: UsageCost? = nil

        static func parse(_ raw: Any?) -> UsageSummary? {
            guard let u = raw as? [String: Any] else { return nil }
            func int(_ k: String) -> Int? { (u[k] as? NSNumber)?.intValue }
            var cost: UsageCost?
            if let c = u["cost"] as? [String: Any], let a = (c["amount"] as? NSNumber)?.doubleValue ?? Double(c["amount"] as? String ?? "") {
                cost = UsageCost(amount: a, currency: (c["currency"] as? String) ?? "")
            }
            return UsageSummary(inputTokens: int("input_tokens"), outputTokens: int("output_tokens"),
                                cacheReadTokens: int("cache_read_tokens"), cacheWriteTokens: int("cache_write_tokens"),
                                reasoningTokens: int("reasoning_tokens"), totalTokens: int("total_tokens"), cost: cost)
        }

        /// The one line drawn ("10k tokens · $0.21"): the source's total, else its input and output added, then the
        /// cost; nil when neither is known.
        public var words: String? {
            let n = totalTokens ?? inputTokens.flatMap { i in outputTokens.map { i + $0 } }
            let parts = [n.map { Self.formatTokens($0) + " tokens" }, cost.flatMap(Self.formatCost)].compactMap { $0 }
            return parts.isEmpty ? nil : parts.joined(separator: " · ")
        }

        /// "950", "12k", "1.2M".
        public static func formatTokens(_ n: Int) -> String {
            if n >= 999_500 {
                let m = (Double(n) / 1e6 * 10).rounded() / 10
                return (m == m.rounded() ? String(Int(m)) : String(format: "%.1f", m)) + "M"
            }
            if n >= 1000 { return "\(Int((Double(n) / 1000).rounded()))k" }
            return String(n)
        }

        /// A currency code in its currency's form ("$4.86"; under its smallest unit "<$0.01", never "$0.00"); any other
        /// unit after the number as the source names it ("12.5 credits").
        public static func formatCost(_ c: UsageCost) -> String? {
            guard c.amount.isFinite else { return nil }
            let cur = c.currency
            if cur.count == 3, cur.allSatisfy({ $0.isASCII && $0.isLetter }) {
                let f = NumberFormatter()
                f.locale = Locale(identifier: "en_US")
                f.numberStyle = .currency
                f.currencyCode = cur.uppercased()
                let unit = pow(10, -Double(f.maximumFractionDigits))
                if c.amount > 0 && c.amount < unit / 2 {
                    return "<" + (f.string(from: NSNumber(value: unit)) ?? "")
                }
                return f.string(from: NSNumber(value: c.amount))
            }
            let f = NumberFormatter()
            f.locale = Locale(identifier: "en_US")
            f.numberStyle = .decimal
            f.maximumFractionDigits = 2
            let n = f.string(from: NSNumber(value: (c.amount * 100).rounded() / 100)) ?? String(c.amount)
            return cur.isEmpty ? n : n + " " + cur
        }
    }

    public struct LiveTaskItem: Equatable, Sendable, Identifiable {
        public let id: String
        public let kind: String?
        public let title: String?
        public let state: String?
        public let childConversationId: String?
        public let launchedBy: String?
        public let parentTaskId: String?
        public let model: String?
        public let lastEvent: String?
        public let startedAt: String?
        public let durationMs: Int?
        public let toolCalls: Int?
        public let tokens: Int?
        /// What it does now (`progress.current`).
        public var current: String? = nil

        public var isRunning: Bool {
            state == "running" || state == "pending" || state == "in_progress"
        }

        public var isWaiting: Bool {
            state == "waiting"
        }

        /// Finished: completed, failed, stopped, interrupted or ended. `waiting_background`, `unknown` and words
        /// this renderer does not know are not.
        public var isDone: Bool {
            state.map(ZeroKitTaskDismissal.doneStates.contains) ?? false
        }

        /// The task's end as dismissed (`ZeroKitTaskDismissal.key`).
        public var dismissalKey: String { ZeroKitTaskDismissal.key(self) }
    }

    public struct PendingRequestOption: Equatable, Sendable, Identifiable {
        public let id: String
        public let label: String
        public let kind: String?
        public let description: String?
        public let scope: String?
        public let rule: String?
        public let takesText: Bool
        public let inTerminal: Bool

        public init(
            id: String,
            label: String,
            kind: String? = nil,
            description: String? = nil,
            scope: String? = nil,
            rule: String? = nil,
            takesText: Bool = false,
            inTerminal: Bool = false
        ) {
            self.id = id
            self.label = label
            self.kind = kind
            self.description = description
            self.scope = scope
            self.rule = rule
            self.takesText = takesText
            self.inTerminal = inTerminal
        }
    }

    public struct PendingQuestionChoice: Equatable, Sendable, Identifiable {
        public let id: String
        public let label: String
        public let description: String?
    }

    public struct PendingRequestQuestion: Equatable, Sendable, Identifiable {
        public let id: String
        public let header: String?
        public let text: String
        public let multiSelect: Bool
        public let allowsText: Bool
        public let secretUnknown: Bool
        public let options: [PendingQuestionChoice]
    }

    /// A body held by reference (`content`), read on demand.
    public struct ContentRef: Equatable, Hashable, Sendable {
        public let id: String
        public let version: String
        public let size: UInt64
        public let mime: String?
        public init(id: String, version: String, size: UInt64, mime: String? = nil) {
            self.id = id; self.version = version; self.size = size; self.mime = mime
        }
        /// One version of one body: what is read of it is kept under this.
        public var key: String { "\(id)@\(version)" }
    }

    /// A plan document: its Markdown as carried (its text, else its preview), else the reference it is read from.
    public struct PlanBody: Equatable, Sendable {
        public let text: String?
        public let content: ContentRef?
        public init(text: String?, content: ContentRef?) { self.text = text; self.content = content }
    }

    public struct PendingRequest: Equatable, Sendable, Identifiable {
        public let id: String
        public let kind: String
        /// Empty when the request has none.
        public let title: String
        /// `requester.name`: the sub-agent that asks, when one does.
        public let requester: String?
        public let summary: String?
        public let command: String?
        public let cwd: String?
        public let paths: [String]
        public let messageText: String?
        public let diffLines: [String]
        /// `subject.url`: the address the request is about (shown, and opened on a press).
        public let url: String?
        /// `subject.plan`: the plan document, as the request carries it (a plan review).
        public let plan: PlanBody?
        /// `deadline`: when the source answers by itself (`defaultOption`, else as it does); only when it says.
        public let deadline: Date?
        public let defaultOption: String?
        public let unavailable: String?
        public let unavailableDetail: String?
        /// `lapsed`: the agent no longer holds this request while the source still offers it (an open code; the card
        /// says so in one sentence).
        public let lapsed: String?
        public let typesText: Bool
        public let answerBy: String?
        public let blocking: Bool
        public let toolCallId: String?
        public let options: [PendingRequestOption]
        public let questions: [PendingRequestQuestion]

        public init(
            id: String,
            kind: String,
            title: String = "",
            requester: String? = nil,
            summary: String? = nil,
            command: String? = nil,
            cwd: String? = nil,
            paths: [String] = [],
            messageText: String? = nil,
            diffLines: [String] = [],
            url: String? = nil,
            plan: PlanBody? = nil,
            deadline: Date? = nil,
            defaultOption: String? = nil,
            unavailable: String? = nil,
            unavailableDetail: String? = nil,
            lapsed: String? = nil,
            typesText: Bool = false,
            answerBy: String? = nil,
            blocking: Bool = true,
            toolCallId: String? = nil,
            options: [PendingRequestOption],
            questions: [PendingRequestQuestion] = []
        ) {
            self.id = id
            self.kind = kind
            self.title = title
            self.requester = requester
            self.summary = summary
            self.command = command
            self.cwd = cwd
            self.paths = paths
            self.messageText = messageText
            self.diffLines = diffLines
            self.url = url
            self.plan = plan
            self.deadline = deadline
            self.defaultOption = defaultOption
            self.unavailable = unavailable
            self.unavailableDetail = unavailableDetail
            self.lapsed = lapsed
            self.typesText = typesText
            self.answerBy = answerBy
            self.blocking = blocking
            self.toolCallId = toolCallId
            self.options = options
            self.questions = questions
        }
    }

    public struct HeaderState: Equatable, Sendable {
        public var agentName: String?
        public var title: String?
        public var cwd: String?
        public var branch: String?
        public var hasMore: Bool = false
        public var indexState: String = "ready"
        public var isWorking: Bool = false
        public var activityLabel: String?
        public var activitySince: String?
        public var infoSettings: [SettingChip] = []
        public var liveSettings: [SettingChip] = []
        public var settings: [SettingChip] = []
        public var capabilities = CapabilitiesState()
        public var usedTokens: Int?
        public var windowTokens: Int?
        public var windowEstimated: Bool = false
        public var breakdown: ContextBreakdownRef?
        public var usage: UsageSummary?
        public var links: [SessionLink] = []
        public var tasks: [LiveTaskItem] = []
        public var requests: [PendingRequest] = []
        /// The notice above the transcript (`live.limit`, `live.retry`, a stale `live.activity`).
        public var banner: ZeroKitBanner?
        /// The notice drawn: a stale activity is not one while no hub reaches the machine (sending is `unreachable`).
        /// The rows are then drawn as last seen and the line that says the machine is being reached says it; no card
        /// lies over them.
        public var shownBanner: ZeroKitBanner? {
            if case .stale = banner, capabilities.unavailable["prompt.submit"] == "unreachable" { return nil }
            return banner
        }
        /// The agent needs its own sign-in (`live.auth`).
        public var auth: ZeroKitAuth?
        /// The messages the agent holds (`live.queue`, `queued` and `steer` only).
        public var queue: [ZeroKitQueuedMessage] = []
        /// The usage meter's names of limit windows (the header's `window_names`).
        public var windowNames: [String: String] = [:]
        /// The agent's goal (`live.goal`).
        public var goal: ZeroKitGoal?
        /// Wakeups and schedules (`live.schedules`), soonest first.
        public var schedules: [ZeroKitSchedule] = []
        /// The agent's plan or todo list (`live.plan`), with at least one step.
        public var plan: ZeroKitPlan?
    }

    public struct DisplayRow: Identifiable, Equatable, Sendable {
        public internal(set) var entry: Entry
        public let indented: Bool
        public let isExpanded: Bool
        public let isLoading: Bool
        public let workRunIds: [String]
        public let workStatus: WorkFoldStatus?
        /// Drawn before the newest compaction: greyed while "Grey out compacted messages" is on.
        public var dimmed = false
        /// The usage of the ended turn this row closes: its last Worked line, else, without one, its answer.
        public var usage: UsageSummary?
        /// A run of one task's notices drawn as one row (`entry` the latest): the earlier ones, in their order. The row
        /// keeps the first notice's id, so it stays open as notices join it.
        public var earlier: [Entry] = []
        /// A message sent that the record does not show yet, or one the agent holds: its mark (nil: a recorded row).
        public var sent: ZeroKitSentBubble?

        public var id: String { earlier.first?.id ?? entry.id }

        public init(
            entry: Entry,
            indented: Bool,
            isExpanded: Bool,
            isLoading: Bool,
            workRunIds: [String] = [],
            workStatus: WorkFoldStatus? = nil
        ) {
            self.entry = entry
            self.indented = indented
            self.isExpanded = isExpanded
            self.isLoading = isLoading
            self.workRunIds = workRunIds
            self.workStatus = workStatus
        }
    }

    public private(set) var header = HeaderState()
    public private(set) var turnsById: [String: TurnRecord] = [:]
    public private(set) var itemsById: [String: Entry] = [:]
    public private(set) var orderedEntries: [Entry] = []
    private var entryIndexById: [String: Int] = [:]
    private var cachedVisibleRows: [DisplayRow]? = nil
    /// Where the last build of the rows placed each recorded message's row, by the message's id: an update that
    /// changes only what a message says replaces its row's entry there (`keepsRows`).
    private var messageRowIndex: [String: Int] = [:]
    /// How many times the rows were built from the items.
    private(set) var rowBuilds = 0
    public private(set) var outbox: [OutboxEntryValue] = []
    /// The bubbles drawn at the conversation's end (`ZeroKitOutboxRows.bubbles`), in the order sent.
    public private(set) var sent: [ZeroKitSentBubble] = []
    /// The bubble whose place a recorded user message took, by the message's id: the message keeps the bubble's
    /// frame (no fade, no move).
    public private(set) var sentReplaced: [String: String] = [:]
    /// The working line a send to an idle agent brings, while it lasts (`ZeroKitSends` decides).
    public private(set) var sendLine: ZeroKitSendLine?
    public private(set) var composer = ComposerState(mode: "send", canSend: false)
    public private(set) var isLoadingEarlier = false
    public private(set) var loadError: String?
    public private(set) var closedReason: String?

    public private(set) var expandedWorkIds: Set<String> = []
    /// The fold each loaded member of a work fold is listed in, by the member's id, as the last `visibleRows` built it.
    public private(set) var foldOfMember: [String: String] = [:]
    /// The fold and the call of a loaded launch whose `display.task_id` names a task, by the task's id.
    public private(set) var foldOfTaskLaunch: [String: (fold: String, call: String)] = [:]
    public private(set) var expandedItemIds: Set<String> = []
    public private(set) var expandedCodeBlockKeys: Set<String> = []
    public private(set) var expandedTurnChangesIds: Set<String> = []
    public private(set) var expandedTurnChangeFileKeys: Set<String> = []
    /// A read the view asked for (a row opened, its Retry): in flight from `beginRead` to `endRead`.
    public struct ItemRead: Hashable, Sendable {
        fileprivate let seq: UInt64
    }
    /// Reads in flight and the ids each asked for. Only a read's end takes it out (a reset forgets them all), so an
    /// update that delivers an item while a read of it is in flight does not end its wait.
    private var readsInFlight: [UInt64: [String]] = [:]
    private var readSeq: UInt64 = 0
    /// The ids a read in flight asked for.
    public private(set) var loadingItemIds: Set<String> = []
    /// The ids a read that failed asked for, until a new read of them begins.
    public private(set) var failedLoadIds: Set<String> = []
    /// The bodies held by reference read so far, by `ContentRef.key`.
    public private(set) var loadedContent: [String: LoadedContent] = [:]
    public private(set) var mermaidShowSourceIds: Set<String> = []
    public private(set) var revisionCounter: UInt64 = 0

    /// Settings › Appearance › Chat › "Show items Yahui can't display": unrenderable items get rows. Off: they are
    /// left out before grouping (no row, not counted in a fold), the items themselves kept.
    public var showUnrenderable = false {
        didSet { if showUnrenderable != oldValue { displaySettingChanged() } }
    }
    /// Settings › Appearance › Chat › "Show hook events": `hook` items get rows. Off: left out like unrenderable ones.
    public var showHooks = false {
        didSet { if showHooks != oldValue { displaySettingChanged() } }
    }

    private func displaySettingChanged() {
        invalidateVisibleRows()
        revisionCounter &+= 1
    }

    private func isShown(_ entry: Entry) -> Bool {
        switch entry.displayClass {
        case .unrenderable: return showUnrenderable
        case .hook: return showHooks
        case .plain, .compaction: return true
        }
    }

    public init() {}

    public func bumpLayoutRevision() {
        revisionCounter &+= 1
    }

    public func toggleMermaidSource(_ key: String) {
        if mermaidShowSourceIds.contains(key) {
            mermaidShowSourceIds.remove(key)
        } else {
            mermaidShowSourceIds.insert(key)
        }
        revisionCounter &+= 1
    }

    public func invalidateVisibleRows() {
        cachedVisibleRows = nil
    }

    /// An update of a recorded message that changes only what it says (the same kind of message, in the same turn and
    /// class, streaming or not as before, delivered the same way): no row but its own depends on that, so the rows
    /// stay as they are.
    static func keepsRows(_ old: Entry, _ new: Entry) -> Bool {
        guard old.turnId == new.turnId, old.displayClass == new.displayClass else { return false }
        switch (old.kind, new.kind) {
        case let (.assistantMessage(_, phase0, streaming0, author0, ending0), .assistantMessage(_, phase1, streaming1, author1, ending1)):
            return phase0 == phase1 && streaming0 == streaming1 && author0 == author1 && ending0 == ending1
        case let (.userMessage(_, _, _, _, delivery0), .userMessage(_, _, _, _, delivery1)):
            return delivery0 == delivery1
        default:
            return false
        }
    }

    /// Puts `entries` (each `keepsRows` of the one before it) into the rows already built, each into its own row.
    /// False when the rows are not built or one has no row of its own.
    private func replaceMessageRows(_ entries: [Entry]) -> Bool {
        guard var rows = cachedVisibleRows else { return false }
        for e in entries {
            guard let k = messageRowIndex[e.id], k < rows.count, rows[k].entry.id == e.id else { return false }
            rows[k].entry = e
        }
        cachedVisibleRows = rows
        return true
    }

    /// The bubbles at the conversation's end and the places recorded messages took (a change draws again).
    public func setSent(_ bubbles: [ZeroKitSentBubble], replaced: [String: String], line: ZeroKitSendLine? = nil) {
        guard bubbles != sent || replaced != sentReplaced || line != sendLine else { return }
        sent = bubbles
        sentReplaced = replaced
        sendLine = line
        invalidateVisibleRows()
        revisionCounter &+= 1
    }

    /// A bubble's row: the user message the record will show (its text, then its attachments' blocks: pictures drawn,
    /// files as chips), at the end of the content.
    private func sentRow(_ b: ZeroKitSentBubble) -> DisplayRow? {
        let blocks: [[String: Any]] = (b.text.isEmpty ? [] : [["type": "text", "body": ["text": b.text]]]) + b.attachments.map(\.block)
        var obj: [String: Any] = ["id": b.id, "position": "zzzzzy", "revision": "sent-\(b.mark.rawValue)", "kind": "user_message",
                                  "blocks": blocks]
        if let at = b.sentAt { obj["created_at"] = at }
        guard let data = try? JSONSerialization.data(withJSONObject: obj), let raw = String(data: data, encoding: .utf8),
              let entry = Self.parseItem(raw) else { return nil }
        var row = DisplayRow(entry: entry, indented: false, isExpanded: expandedItemIds.contains(b.id), isLoading: false)
        row.sent = b
        return row
    }

    public func apply(_ push: ChatPush) {
        switch push {
        case .reset:
            revisionCounter &+= 1
            header = HeaderState()
            turnsById.removeAll()
            itemsById.removeAll()
            orderedEntries.removeAll()
            entryIndexById.removeAll()
            invalidateVisibleRows()
            outbox.removeAll()
            loadError = nil
            closedReason = nil
            readsInFlight.removeAll()
            loadingItemIds.removeAll()
            failedLoadIds.removeAll()

        case let .apply(headerJSON, upserts, removed):
            revisionCounter &+= 1
            closedReason = nil
            let headerBefore = header
            parseHeader(headerJSON)
            var needsFullSort = !removed.isEmpty
            for id in removed {
                itemsById.removeValue(forKey: id)
                failedLoadIds.remove(id)
            }
            // Messages whose update changes only what they say; nil once an update changes more than that.
            var textOnly: [Entry]? = removed.isEmpty && header == headerBefore ? [] : nil
            for raw in upserts {
                if let entry = Self.parseItem(raw) {
                    let old = itemsById[entry.id]
                    itemsById[entry.id] = entry
                    if !needsFullSort,
                       let old,
                       old.position == entry.position,
                       let idx = entryIndexById[entry.id],
                       idx < orderedEntries.count,
                       orderedEntries[idx].id == entry.id {
                        orderedEntries[idx] = entry
                        if Self.keepsRows(old, entry) { textOnly?.append(entry) } else { textOnly = nil }
                    } else {
                        needsFullSort = true
                    }
                }
            }
            if needsFullSort {
                rebuildOrder()
            }
            if !removed.isEmpty || !upserts.isEmpty {
                // A streaming message grows by many updates: its row takes each in place; the rows are built
                // again only when an update changes where or how rows are grouped.
                let kept = !needsFullSort && textOnly.map(replaceMessageRows) == true
                if !kept { invalidateVisibleRows() }
            }

        case let .loading(on, error):
            if isLoadingEarlier != on || loadError != error {
                isLoadingEarlier = on
                loadError = error
                revisionCounter &+= 1
            }

        case .outbox(let entries):
            if outbox != entries {
                outbox = entries
                revisionCounter &+= 1
            }

        case .composer(let state):
            composer = state

        case .closed(let reason):
            if closedReason != reason {
                closedReason = reason
                revisionCounter &+= 1
            }
        }
    }

    /// A read of `ids` begins: they are loading until it ends, and no longer failed.
    public func beginRead(_ ids: [String]) -> ItemRead {
        readSeq &+= 1
        readsInFlight[readSeq] = ids
        failedLoadIds.subtract(ids)
        readsChanged()
        return ItemRead(seq: readSeq)
    }

    /// A read ended; `failed`: its ids are failed. The end of a read begun before a reset is ignored.
    public func endRead(_ read: ItemRead, failed: Bool) {
        guard let ids = readsInFlight.removeValue(forKey: read.seq) else { return }
        if failed { failedLoadIds.formUnion(ids) }
        readsChanged()
    }

    /// A part of a body read from `offset`: kept when it follows what is read (a part of an earlier read is not).
    /// The body ends at its end, at its size, or where a read did not move on.
    public func storeContent(_ ref: ContentRef, offset: UInt64, data: Data, nextOffset: UInt64, eof: Bool) {
        var loaded = loadedContent[ref.key] ?? LoadedContent()
        guard loaded.bytes == offset, !loaded.eof else { return }
        loaded.append(data, nextOffset: max(offset, nextOffset), eof: eof || nextOffset <= offset || nextOffset >= ref.size)
        loadedContent[ref.key] = loaded
        invalidateVisibleRows()
        revisionCounter &+= 1
    }

    private func readsChanged() {
        loadingItemIds = Set(readsInFlight.values.joined())
        invalidateVisibleRows()
        revisionCounter &+= 1
    }

    public func toggleTurnChangesExpanded(_ turnId: String) -> Bool {
        invalidateVisibleRows()
        if expandedTurnChangesIds.contains(turnId) {
            expandedTurnChangesIds.remove(turnId)
            revisionCounter &+= 1
            return false
        } else {
            expandedTurnChangesIds.insert(turnId)
            revisionCounter &+= 1
            return true
        }
    }

    public func toggleTurnChangeFileExpanded(_ key: String) -> Bool {
        invalidateVisibleRows()
        if expandedTurnChangeFileKeys.contains(key) {
            expandedTurnChangeFileKeys.remove(key)
            revisionCounter &+= 1
            return false
        } else {
            expandedTurnChangeFileKeys.insert(key)
            revisionCounter &+= 1
            return true
        }
    }

    public func askingLabel(forToolId toolId: String) -> String? {
        guard let req = header.requests.first(where: { $0.blocking && $0.toolCallId == toolId }) else { return nil }
        return (req.kind == "permission" || req.kind == "auto_review") ? "Needs approval" : "Waiting for your answer"
    }

    private func isLiveToolCall(_ entry: Entry, lastTurnId: String?) -> Bool {
        guard case .toolCall(let tc) = entry.kind else { return false }
        if header.tasks.contains(where: { $0.launchedBy == entry.id && $0.isRunning }) {
            return true
        }
        guard tc.state == "running" || tc.state == "preparing" else { return false }
        if let tid = entry.turnId {
            if tid == lastTurnId { return true }
            return turnsById[tid]?.state == "running"
        }
        return true
    }

    private static func stepIcon(for tc: ToolCallData) -> String {
        switch tc.displayType ?? tc.toolKind {
        case "shell", "execute": return "terminal"
        case "diff", "edit": return "pencil.line"
        case "read": return "doc.text"
        case "search": return "magnifyingglass"
        case "web", "fetch": return "globe"
        case "todo", "plan": return "checklist"
        case "task", "agent": return "person.2"
        case "delete": return "trash"
        default: return "wrench.and.screwdriver"
        }
    }

    public func toggleWorkExpanded(_ id: String) -> Bool {
        invalidateVisibleRows()
        if expandedWorkIds.contains(id) {
            expandedWorkIds.remove(id)
            revisionCounter &+= 1
            return false
        } else {
            expandedWorkIds.insert(id)
            revisionCounter &+= 1
            return true
        }
    }

    public func toggleItemExpanded(_ id: String) -> Bool {
        invalidateVisibleRows()
        if expandedItemIds.contains(id) {
            expandedItemIds.remove(id)
            revisionCounter &+= 1
            return false
        } else {
            expandedItemIds.insert(id)
            revisionCounter &+= 1
            return true
        }
    }

    /// Rows of a long diff revealed past its first ones ("Show more"), by `"<item id>:<file index>"`; kept while
    /// the row is closed and opened again.
    public private(set) var toolExtraRows: [String: Int] = [:]

    public func showMoreToolRows(_ key: String) {
        toolExtraRows[key, default: 0] += Self.diffMoreStep
        revisionCounter &+= 1
    }

    public func toggleCodeBlockExpanded(_ key: String) -> Bool {
        if expandedCodeBlockKeys.contains(key) {
            expandedCodeBlockKeys.remove(key)
            revisionCounter &+= 1
            return false
        } else {
            expandedCodeBlockKeys.insert(key)
            revisionCounter &+= 1
            return true
        }
    }

    public func childConversation(for entry: Entry) -> (conversationId: String, title: String)? {
        if let cid = entry.subagentTarget?.childConversationId, !cid.isEmpty {
            return (cid, entry.subagentTarget?.title ?? "Subagent")
        }
        let tid = entry.subagentTarget?.taskId
        let launched = entry.subagentTarget?.launchedBy ?? entry.id
        if let task = header.tasks.first(where: { (tid != nil && $0.id == tid) || $0.launchedBy == launched }),
           let cid = task.childConversationId, !cid.isEmpty {
            return (cid, task.title ?? entry.subagentTarget?.title ?? "Subagent")
        }
        return nil
    }

    /// Returns the flattened list of rows currently visible in the transcript:
    /// contiguous `work` runs, `tool_call`, `reasoning`, and `Peer` items fold into a single
    /// Worked/Working group (`indented == true` children when expanded, and live-step carousel while collapsed),
    /// plus `Edited N files` turn changes summary cards and tail `workingStatus` rows.
    public func visibleRows() -> [DisplayRow] {
        if let cached = cachedVisibleRows {
            return cached
        }
        foldOfMember = [:]
        foldOfTaskLaunch = [:]

        // Items the display settings leave out go before grouping: no row, no fold of their own, not counted.
        let entries = showUnrenderable && showHooks ? orderedEntries : orderedEntries.filter(isShown)
        let lastTurnId = entries.last(where: { $0.turnId != nil })?.turnId

        // Precompute ended-turn changes summaries & anchor insertion item IDs.
        var entriesByTurn: [String: [Entry]] = [:]
        var answerIdByTurn: [String: String] = [:]
        var lastEntryIdByTurn: [String: String] = [:]
        for e in entries {
            guard let tid = e.turnId else { continue }
            entriesByTurn[tid, default: []].append(e)
            lastEntryIdByTurn[tid] = e.id
            if case .assistantMessage = e.kind {
                answerIdByTurn[tid] = e.id
            }
        }

        var turnChangesByTurn: [String: TurnChangesData] = [:]
        for (tid, tEntries) in entriesByTurn {
            guard let turn = turnsById[tid], turn.state == "ended" else { continue }
            if tEntries.contains(where: { isLiveToolCall($0, lastTurnId: lastTurnId) }) { continue }

            var byPath: [String: TurnChangesFile] = [:]
            var pathOrder: [String] = []
            var editRunIds: [String] = []
            for item in tEntries {
                if case .workRun(_, _, _, _, let filesChanged, _, _) = item.kind {
                    if filesChanged > 0 { editRunIds.append(item.id) }
                    continue
                }
                guard case .toolCall(let tc) = item.kind,
                      tc.displayType == "diff" || !tc.diffFiles.isEmpty else { continue }
                for (fIdx, df) in tc.diffFiles.enumerated() {
                    var fileEntry = byPath[df.path] ?? {
                        pathOrder.append(df.path)
                        return TurnChangesFile(path: df.path, status: "M")
                    }()
                    if fileEntry.parts.isEmpty && df.op == "add" { fileEntry.status = "A" }
                    if df.op == "delete" { fileEntry.status = "D" }
                    if df.op == "move" {
                        fileEntry.status = "R"
                        if let mt = df.moveTo, !mt.isEmpty { fileEntry.moveTo = mt }
                    }
                    fileEntry.added += df.added ?? 0
                    fileEntry.removed += df.removed ?? 0
                    fileEntry.parts.append(TurnChangePart(itemId: item.id, fileIndex: fIdx))
                    byPath[df.path] = fileEntry
                }
            }

            let orderedFiles = pathOrder.compactMap { byPath[$0] }
            let nFiles = turn.summaryFilesChanged ?? orderedFiles.count
            guard nFiles > 0 else { continue }
            let sumAdd = turn.summaryAddedLines ?? orderedFiles.reduce(0) { $0 + $1.added }
            let sumDel = turn.summaryRemovedLines ?? orderedFiles.reduce(0) { $0 + $1.removed }
            turnChangesByTurn[tid] = TurnChangesData(
                turnId: tid,
                turnRevision: turn.revision,
                filesChanged: nFiles,
                addedLines: sumAdd,
                removedLines: sumDel,
                files: orderedFiles,
                editWorkRunIds: editRunIds
            )
        }

        var emittedChangesTurns: Set<String> = []
        func appendTurnChangesIfAnchored(forTurn tid: String?, matchingEntryIds ids: Set<String>, into rows: inout [DisplayRow]) {
            guard let tid,
                  !emittedChangesTurns.contains(tid),
                  let chg = turnChangesByTurn[tid] else { return }
            let anchorId = answerIdByTurn[tid] ?? lastEntryIdByTurn[tid]
            guard let anchorId, ids.contains(anchorId) else { return }
            emittedChangesTurns.insert(tid)
            let isChgLoading = chg.editWorkRunIds.contains { loadingItemIds.contains($0) }
                || chg.files.contains { f in f.parts.contains { loadingItemIds.contains($0.itemId) } }
            let chgEntry = Entry(
                id: "changes:\(tid)",
                position: "zzzz\(chg.turnId)",
                revision: chg.turnRevision,
                turnId: tid,
                createdAt: nil,
                kind: .turnChanges(chg)
            )
            rows.append(DisplayRow(
                entry: chgEntry,
                indented: false,
                isExpanded: expandedTurnChangesIds.contains(tid),
                isLoading: isChgLoading,
                workRunIds: chg.editWorkRunIds
            ))
        }

        var rows: [DisplayRow] = []
        rows.reserveCapacity(entries.count + turnChangesByTurn.count + 1)
        var i = 0
        while i < entries.count {
            let entry = entries[i]
            if !entry.isWorkFoldElement, case .statusEvent(let ev) = entry.kind, let task = ev.taskId {
                // Notices of one task next to each other: one row, the latest drawn, the earlier ones opened to.
                var end = i + 1
                while end < entries.count, case .statusEvent(let next) = entries[end].kind, next.taskId == task { end += 1 }
                if end - i > 1 {
                    var row = DisplayRow(entry: entries[end - 1], indented: false, isExpanded: expandedItemIds.contains(entry.id), isLoading: false)
                    row.earlier = Array(entries[i..<(end - 1)])
                    rows.append(row)
                    appendTurnChangesIfAnchored(forTurn: entry.turnId, matchingEntryIds: Set(entries[i..<end].map(\.id)), into: &rows)
                    i = end
                    continue
                }
            }
            if !entry.isWorkFoldElement {
                rows.append(DisplayRow(
                    entry: entry,
                    indented: false,
                    isExpanded: expandedItemIds.contains(entry.id),
                    isLoading: loadingItemIds.contains(entry.id)
                ))
                appendTurnChangesIfAnchored(forTurn: entry.turnId, matchingEntryIds: [entry.id], into: &rows)
                i += 1
                continue
            }

            var end = i + 1
            var groupTurn = entry.turnId
            while end < entries.count {
                let candidate = entries[end]
                guard candidate.isWorkFoldElement else { break }
                if let gt = groupTurn, let ct = candidate.turnId, gt != ct { break }
                if groupTurn == nil { groupTurn = candidate.turnId }
                end += 1
            }

            let slice = entries[i..<end]
            var workEntries: [Entry] = []
            var memberEntries: [Entry] = []
            for item in slice {
                if item.isWorkRunItem {
                    workEntries.append(item)
                } else {
                    memberEntries.append(item)
                }
            }

            if workEntries.isEmpty, memberEntries.count == 1 {
                let lone = memberEntries[0]
                let defaultExpanded: Bool
                if case .toolCall(let tc) = lone.kind {
                    defaultExpanded = (!tc.head && (tc.state == "running" || tc.state == "preparing")) || expandedItemIds.contains(lone.id)
                } else {
                    defaultExpanded = expandedItemIds.contains(lone.id)
                }
                rows.append(DisplayRow(
                    entry: lone,
                    indented: false,
                    isExpanded: defaultExpanded,
                    isLoading: loadingItemIds.contains(lone.id)
                ))
                appendTurnChangesIfAnchored(forTurn: lone.turnId, matchingEntryIds: [lone.id], into: &rows)
                i = end
                continue
            }

            let foldId = workEntries.first?.id ?? "fold:\(slice.first!.id)"
            let runIds = workEntries.map(\.id)
            var totalTools = 0
            var totalReasoning = 0
            var totalMessages = 0
            var totalFiles = 0
            var totalAdd = 0
            var totalRem = 0
            var runSpans: [(PositionKey, PositionKey)] = []
            runSpans.reserveCapacity(workEntries.count)
            for w in workEntries {
                if case .workRun(let lastPos, let tools, let reasoning, let msgs, let files, let add, let rem) = w.kind {
                    totalTools += tools
                    totalReasoning += reasoning
                    totalMessages += msgs
                    totalFiles += files
                    totalAdd += add
                    totalRem += rem
                    runSpans.append((w.positionKey, PositionKey(lastPos)))
                }
            }

            var looseCount = 0
            for m in memberEntries {
                let inCoveredRun = workEntries.contains { w in
                    (w.turnId == nil || m.turnId == nil || w.turnId == m.turnId)
                } && runSpans.contains { span in
                    span.0 <= m.positionKey && m.positionKey <= span.1
                }
                guard !inCoveredRun else { continue }
                looseCount += 1
                switch m.kind {
                case .toolCall(let tc):
                    totalTools += 1
                    if !tc.diffFiles.isEmpty {
                        totalFiles += tc.diffFiles.count
                        for df in tc.diffFiles {
                            totalAdd += df.added ?? 0
                            totalRem += df.removed ?? 0
                        }
                    }
                case .reasoning:
                    totalReasoning += 1
                case .statusEvent(let ev) where ev.badge == "Peer":
                    totalMessages += 1
                default:
                    break
                }
            }

            let turn = groupTurn.flatMap { turnsById[$0] }
            let turnEnded = (turn?.state == "ended")
            if turnEnded, let t = turn {
                if let sf = t.summaryFilesChanged { totalFiles = sf }
                if let sa = t.summaryAddedLines { totalAdd = sa }
                if let sr = t.summaryRemovedLines { totalRem = sr }
            }

            let liveCalls = memberEntries.filter { isLiveToolCall($0, lastTurnId: lastTurnId) }
            let isLastGroupOfLastTurn = (end == entries.count) && (groupTurn == nil || groupTurn == lastTurnId)
            let turnRecordRunning = (turn?.state == "running")
            let thinkingTail = liveCalls.isEmpty && isLastGroupOfLastTurn && (turnRecordRunning || header.isWorking) && !turnEnded
            let foldRunning = !liveCalls.isEmpty || thinkingTail || (turnRecordRunning && isLastGroupOfLastTurn)
            let isFoldExpanded = expandedWorkIds.contains(foldId)
            let isFoldLoading = runIds.contains { loadingItemIds.contains($0) } || loadingItemIds.contains(foldId)

            var foldAsking: String? = liveCalls.compactMap { askingLabel(forToolId: $0.id) }.first
            if foldAsking == nil && foldRunning && isLastGroupOfLastTurn {
                let memberIds = Set(memberEntries.map(\.id))
                if let req = header.requests.first(where: { $0.blocking && ($0.toolCallId == nil || memberIds.contains($0.toolCallId!)) }) {
                    foldAsking = (req.kind == "permission" || req.kind == "auto_review") ? "Needs approval" : "Waiting for your answer"
                }
            }

            var liveSteps: [WorkFoldLiveStep] = []
            if !isFoldExpanded && foldRunning {
                for call in liveCalls.prefix(3) {
                    guard case .toolCall(let tc) = call.kind else { continue }
                    liveSteps.append(WorkFoldLiveStep(
                        stepKey: call.id,
                        icon: Self.stepIcon(for: tc),
                        title: tc.name,
                        detail: !tc.summary.isEmpty ? tc.summary : tc.command,
                        isThinking: false,
                        askingLabel: askingLabel(forToolId: call.id) ?? (liveCalls.count == 1 ? foldAsking : nil)
                    ))
                }
                if liveCalls.isEmpty && thinkingTail {
                    let latestThought = memberEntries.reversed().first { if case .reasoning = $0.kind { return true }; return false }
                    var thoughtDetail: String? = nil
                    var thoughtKey = "think:live"
                    if let lt = latestThought, case .reasoning(let subj, let vis, let lines, _, _, _) = lt.kind {
                        thoughtKey = "think:\(lt.id)"
                        if let subj, !subj.isEmpty {
                            thoughtDetail = subj
                        } else if vis != "encrypted" && vis != "redacted",
                                  let first = lines.first(where: { !$0.trimmingCharacters(in: .whitespaces).isEmpty }) {
                            thoughtDetail = first.replacingOccurrences(of: "**", with: "").trimmingCharacters(in: .whitespaces)
                        }
                    }
                    liveSteps.append(WorkFoldLiveStep(
                        stepKey: thoughtKey,
                        icon: "sparkles",
                        title: "Thinking",
                        detail: thoughtDetail,
                        isThinking: true,
                        askingLabel: foldAsking
                    ))
                }
            }

            let foldStatus = WorkFoldStatus(
                isRunning: foldRunning,
                turnEnded: turnEnded,
                startedAt: turn?.startedAt ?? slice.first?.createdAt,
                durationMs: (!foldRunning ? turn?.durationMs : nil),
                liveCount: liveCalls.count,
                moreLiveCount: (liveCalls.count > 3 ? liveCalls.count - 3 : 0),
                askingLabel: foldAsking,
                liveSteps: liveSteps
            )

            let foldEntry: Entry
            if workEntries.count == 1 && looseCount == 0 && !foldRunning {
                foldEntry = workEntries[0]
            } else {
                foldEntry = Entry(
                    id: foldId,
                    position: slice.first!.position,
                    revision: slice.map(\.revision).joined(separator: ".") + (foldRunning ? ":run" : ""),
                    turnId: groupTurn,
                    createdAt: slice.first!.createdAt,
                    kind: .workRun(
                        lastPosition: slice.last!.position,
                        toolCalls: totalTools,
                        reasoning: totalReasoning,
                        messages: totalMessages,
                        filesChanged: totalFiles,
                        addedLines: totalAdd,
                        removedLines: totalRem
                    )
                )
            }

            rows.append(DisplayRow(
                entry: foldEntry,
                indented: false,
                isExpanded: isFoldExpanded,
                isLoading: isFoldLoading,
                workRunIds: runIds,
                workStatus: foldStatus
            ))

            for m in memberEntries {
                foldOfMember[m.id] = foldId
                if case .toolCall = m.kind, let tid = m.subagentTarget?.taskId, foldOfTaskLaunch[tid] == nil { foldOfTaskLaunch[tid] = (foldId, m.id) }
            }
            if isFoldExpanded {
                for m in memberEntries {
                    rows.append(DisplayRow(
                        entry: m,
                        indented: true,
                        isExpanded: expandedItemIds.contains(m.id),
                        isLoading: loadingItemIds.contains(m.id)
                    ))
                }
            }

            let sliceIds = Set(slice.map(\.id))
            appendTurnChangesIfAnchored(forTurn: groupTurn, matchingEntryIds: sliceIds, into: &rows)
            i = end
        }

        // Emit any remaining ended turn changes if not already anchored
        for tid in turnChangesByTurn.keys where !emittedChangesTurns.contains(tid) {
            if let chg = turnChangesByTurn[tid] {
                emittedChangesTurns.insert(tid)
                let chgEntry = Entry(
                    id: "changes:\(tid)",
                    position: "zzzz\(chg.turnId)",
                    revision: chg.turnRevision,
                    turnId: tid,
                    createdAt: nil,
                    kind: .turnChanges(chg)
                )
                rows.append(DisplayRow(
                    entry: chgEntry,
                    indented: false,
                    isExpanded: expandedTurnChangesIds.contains(tid),
                    isLoading: false,
                    workRunIds: chg.editWorkRunIds
                ))
            }
        }

        // The bubbles of messages sent: those sent to an idle agent before the working line, those the agent holds or
        // that were sent while it worked after it. A send to an idle agent is this turn's prompt: the line it brings
        // (`sendLine`, for as long as `ZeroKitSends` says) is one row under its message, "Waiting for <agent>…" with
        // no timer until the backend says the agent works, then in the same row the working line, in the backend's
        // words, timed from the backend; after the send's line the live state draws it.
        var working: DisplayRow?
        // Standalone Working indicator when working with no running fold/tool/streaming message
        if header.isWorking || sendLine != nil {
            let lastRowIsRunningFold = rows.last?.workStatus?.isRunning == true
                || rows.contains { $0.workStatus?.isRunning == true && ($0.entry.turnId == nil || $0.entry.turnId == lastTurnId) }
            let lastEntryIsStreamingOrRunning: Bool = {
                guard let last = entries.last else { return false }
                if isLiveToolCall(last, lastTurnId: lastTurnId) { return true }
                switch last.kind {
                case .assistantMessage(_, _, let streaming, _, _): return streaming
                case .reasoning(_, _, _, _, let streaming, _): return streaming
                default: return false
                }
            }()
            if !lastRowIsRunningFold && !lastEntryIsStreamingOrRunning {
                let lastTurnEntries = lastTurnId.flatMap { entriesByTurn[$0] } ?? entries
                let onlyPrompt = !lastTurnEntries.isEmpty && lastTurnEntries.allSatisfy {
                    if case .userMessage = $0.kind { return true }
                    return false
                }
                let isCompacting = header.activityLabel == "compacting"
                // The answer last (not a step's commentary): it is being written, or the turn ends with it. The line
                // stays under it until the turn ends, so the end of the conversation shows the running turn throughout.
                let writing: Bool = {
                    if case .assistantMessage(_, let phase, _, _, _) = entries.last?.kind { return phase != "commentary" }
                    return false
                }()
                let waits = onlyPrompt || sendLine.map { l in l.message.map { $0 == entries.last?.id } ?? true } == true
                let label: String
                if isCompacting {
                    label = "Compacting context…"
                } else if waits {
                    label = "Waiting for \(header.agentName ?? "the agent")…"
                } else if writing {
                    label = "Writing…"
                } else {
                    label = "Thinking…"
                }
                // Not working, the activity's `since` is the idle state's. A send's line has no timer while it
                // waits; working, the live state's `since`, else the start of the turn the record shows running.
                var since = header.isWorking ? header.activitySince ?? lastTurnId.flatMap { turnsById[$0]?.startedAt } : nil
                if let line = sendLine {
                    let running = lastTurnId.flatMap { turnsById[$0] }.flatMap { $0.state == "ended" ? nil : $0.startedAt }
                    since = line.working ? (header.isWorking ? header.activitySince : nil) ?? running : nil
                }
                // One id across turns: the line stays where it is when the record takes the sent message, and when
                // the answer comes above it.
                let workEntry = Entry(
                    id: "working",
                    position: "zzzzzz",
                    revision: "\(revisionCounter)",
                    turnId: lastTurnId,
                    createdAt: since,
                    kind: .workingStatus(label: label, isWaitingDots: waits && !isCompacting, startedAt: since)
                )
                working = DisplayRow(entry: workEntry, indented: false, isExpanded: false, isLoading: true)
            }
        }
        // A bubble whose entry left waits for the record's message where it was drawn then: rows recorded since go
        // under it, never it under them.
        var atEnd = sent
        for b in sent {
            guard let a = b.leftAfter,
                  let k = rows.firstIndex(where: { $0.sent == nil && ($0.earlier.first ?? $0.entry).positionKey > a }),
                  let row = sentRow(b) else { continue }
            rows.insert(row, at: k)
            atEnd.removeAll { $0.id == b.id }
        }
        // The working line stands before every message the agent holds at the end, recorded or not: the record
        // taking a held bubble keeps its frame.
        var heldRecorded: [DisplayRow] = []
        if working != nil {
            while let last = rows.last, isHeldAtEnd(last, entriesByTurn: entriesByTurn) { heldRecorded.insert(rows.removeLast(), at: 0) }
        }
        rows += atEnd.filter { !$0.held }.compactMap(sentRow)
        if let working { rows.append(working) }
        rows += heldRecorded
        rows += atEnd.filter(\.held).compactMap(sentRow)

        rows = withTurnLines(rows, entriesByTurn: entriesByTurn, answerIdByTurn: answerIdByTurn, lastTurnId: lastTurnId)

        // The newest compaction marks every row drawn before it.
        if let compactionId = entries.last(where: { $0.displayClass == .compaction })?.id,
           let compactionRow = rows.firstIndex(where: { $0.entry.id == compactionId }) {
            for k in 0..<compactionRow { rows[k].dimmed = true }
        }

        messageRowIndex = [:]
        for (k, row) in rows.enumerated() where row.sent == nil && row.earlier.isEmpty {
            switch row.entry.kind {
            case .userMessage, .assistantMessage: messageRowIndex[row.entry.id] = k
            default: break
            }
        }
        rowBuilds += 1
        cachedVisibleRows = rows
        return rows
    }

    /// A recorded user message the agent took as it worked (`delivery`) that does not begin a turn of its own: held
    /// in the running turn, not its prompt.
    private func isHeldAtEnd(_ row: DisplayRow, entriesByTurn: [String: [Entry]]) -> Bool {
        guard case .userMessage(_, _, _, _, let delivery) = row.entry.kind, delivery != nil else { return false }
        guard let tid = row.entry.turnId, turnsById[tid] != nil else { return true }
        return entriesByTurn[tid]?.first?.id != row.entry.id
    }

    /// `rows` with the lines of their turns: an origin line above a turn's first row, an outcome line under its last
    /// (a working row is not the turn's); and an ended turn's usage on its last Worked line, else on its answer.
    private func withTurnLines(
        _ rows: [DisplayRow],
        entriesByTurn: [String: [Entry]],
        answerIdByTurn: [String: String],
        lastTurnId: String?
    ) -> [DisplayRow] {
        guard !turnsById.isEmpty else { return rows }
        var first: [String: Int] = [:]
        var last: [String: Int] = [:]
        var lastFold: [String: Int] = [:]
        var answerRow: [String: Int] = [:]
        for (i, r) in rows.enumerated() {
            guard let tid = r.entry.turnId, turnsById[tid] != nil else { continue }
            if case .workingStatus = r.entry.kind { continue }
            if first[tid] == nil { first[tid] = i }
            last[tid] = i
            if r.workStatus != nil && !r.indented { lastFold[tid] = i }
            if r.entry.id == answerIdByTurn[tid] { answerRow[tid] = i }
        }
        var out = rows
        var before: [Int: DisplayRow] = [:]
        var after: [Int: DisplayRow] = [:]
        for (tid, lastIdx) in last {
            guard let turn = turnsById[tid] else { continue }
            if let firstIdx = first[tid], let line = Self.originLine(turn) {
                before[firstIdx] = statusRow(line, turn: turn)
            }
            guard turn.state == "ended",
                  !(entriesByTurn[tid] ?? []).contains(where: { isLiveToolCall($0, lastTurnId: lastTurnId) }) else { continue }
            if let u = turn.usage, u.words != nil {
                if let i = lastFold[tid] {
                    if out[i].workStatus?.isRunning != true { out[i].usage = u }
                } else if let i = answerRow[tid] {
                    out[i].usage = u
                }
            }
            var answerEnding: String?
            if let aid = answerIdByTurn[tid], case .assistantMessage(_, _, _, _, let ending) = itemsById[aid]?.kind { answerEnding = ending }
            if let line = Self.outcomeLine(turn, answerEnding: answerEnding) {
                after[lastIdx] = statusRow(line, turn: turn)
            }
        }
        guard !before.isEmpty || !after.isEmpty else { return out }
        var result: [DisplayRow] = []
        result.reserveCapacity(out.count + before.count + after.count)
        for (i, r) in out.enumerated() {
            if let o = before[i] { result.append(o) }
            result.append(r)
            if let o = after[i] { result.append(o) }
        }
        return result
    }

    private func statusRow(_ line: TurnStatusLine, turn: TurnRecord) -> DisplayRow {
        let entry = Entry(
            id: (line.isOrigin ? "origin:" : "outcome:") + turn.id,
            position: turn.position,
            revision: turn.revision,
            turnId: turn.id,
            createdAt: line.time,
            kind: .turnStatus(line)
        )
        return DisplayRow(entry: entry, indented: false, isExpanded: false, isLoading: false)
    }

    /// The line of a turn that started without the user (`origin`): its mark and words, the source's label after them.
    /// A prompt, a queued message or an unknown start shows itself (the user's message, or nothing to say); another
    /// word only with its label, which is then the line.
    static func originLine(_ turn: TurnRecord) -> TurnStatusLine? {
        guard let kind = turn.originKind, !["prompt", "queued", "unknown"].contains(kind) else { return nil }
        let words: [String: (String, String)] = [
            "schedule": ("clock", "Scheduled run"),
            "background_task": ("arrow.turn.down.right", "Started by a background task"),
            "peer": ("envelope", "Message from another session"),
            "hook": ("arrow.triangle.2.circlepath", "Started by a hook"),
            "goal": ("target", "Continuing the goal"),
            "limit_reset": ("arrow.clockwise", "Continued after the limit reset"),
            "shell": ("terminal", "You ran a shell command"),
        ]
        let label = turn.originLabel.flatMap { $0.isEmpty ? nil : $0 }
        if let (symbol, head) = words[kind] {
            return TurnStatusLine(turnId: turn.id, isOrigin: true, symbol: symbol, head: head, label: label, details: nil,
                                  time: turn.startedAt, tone: .quiet)
        }
        guard let label else { return nil }
        return TurnStatusLine(turnId: turn.id, isOrigin: true, symbol: "play.circle", head: label, label: nil, details: nil,
                              time: turn.startedAt, tone: .quiet)
    }

    /// How an ended turn ended when that is not completed and not the answer's own ending (a cut-off or declined answer
    /// says it under itself).
    static func outcomeLine(_ turn: TurnRecord, answerEnding: String?) -> TurnStatusLine? {
        guard turn.state == "ended", let outcome = turn.outcome, !outcome.isEmpty, outcome != "completed" else { return nil }
        if answerEnding != nil && (outcome == "truncated" || outcome == "refused") { return nil }
        let dur = turn.durationMs.map { " · " + Self.formatDuration($0) } ?? ""
        func line(_ symbol: String, _ head: String, _ tone: TurnStatusLine.Tone = .quiet, details: String? = nil) -> TurnStatusLine {
            TurnStatusLine(turnId: turn.id, isOrigin: false, symbol: symbol, head: head, label: nil, details: details, time: nil, tone: tone)
        }
        switch outcome {
        case "interrupted":
            return line("stop.circle", "Interrupted by you" + dur)
        case "failed":
            let reasons = [
                "transient": "Connection lost", "rate_limit": "Rate limited", "usage_limit": "Usage limit reached",
                "context_too_long": "Context too long", "compaction_failed": "Compaction failed", "auth": "Signed out",
                "policy": "Declined by policy", "invalid_request": "Invalid request",
            ]
            var reason = turn.errorCategory.flatMap { reasons[$0] } ?? "Error"
            if turn.errorCategory == "provider" {
                reason = (turn.errorCode?.range(of: "overload", options: .caseInsensitive) != nil) ? "Overloaded" : "Provider error"
            }
            let details = [turn.errorCode, turn.errorMessage].compactMap { $0?.isEmpty == false ? $0 : nil }.joined(separator: " · ")
            return line("xmark.octagon", "Failed · " + reason, .danger, details: details.isEmpty ? nil : details)
        case "replaced":
            return line("arrow.uturn.backward", "Replaced by a new prompt")
        case "budget_limited":
            return line("hourglass", "Stopped: budget reached")
        case "truncated":
            return line("exclamationmark.triangle", "Cut off at the output limit", .warning)
        case "refused":
            return line("hand.raised", "The model declined to answer", .danger)
        default:
            return line("circle", outcome + dur)
        }
    }

    /// "<1s", "42s", "3m 05s", "2h 07m".
    static func formatDuration(_ ms: Int) -> String {
        if ms < 1000 { return "<1s" }
        let s = Int((Double(ms) / 1000.0).rounded())
        if s < 60 { return "\(s)s" }
        let m = s / 60
        let r = s % 60
        if m < 60 { return String(format: "%dm %02ds", m, r) }
        return String(format: "%dh %02dm", m / 60, m % 60)
    }

    public static func plainText(for entry: Entry) -> String {
        switch entry.kind {
        case .userMessage(let blocks, _, _, _, _):
            return blocks.map(\.plainText).joined(separator: "\n\n")
        case .assistantMessage(let blocks, _, _, _, _):
            return blocks.map(\.plainText).joined(separator: "\n\n")
        case .workRun(_, let tools, let reasoning, _, let files, let add, let rem):
            var parts = ["\(tools) tool \(tools == 1 ? "call" : "calls")"]
            if reasoning > 0 { parts.append("\(reasoning) thinking") }
            if files > 0 { parts.append("\(files) files (+\(add) -\(rem))") }
            return parts.joined(separator: " · ")
        case .toolCall(let tc):
            var lines = ["\(tc.name) [\(tc.state)] \(tc.summary)".trimmingCharacters(in: .whitespaces)]
            if let cmd = tc.command, !cmd.isEmpty { lines.append("$ \(cmd)") }
            for sec in tc.sections {
                lines.append(sec.title)
                lines.append(contentsOf: sec.lines)
            }
            for v in [tc.view, tc.extraView].compactMap({ $0 }) {
                if let head = v.path ?? v.title ?? v.count { lines.append(head) }
                lines.append(contentsOf: v.rows.filter(\.isSelectable).map { r in r.detail.map { "\(r.text) \($0)" } ?? r.text })
            }
            if !tc.planBlocks.isEmpty { lines.append(ZeroKitMarkdown.SelectionText(blocks: tc.planBlocks).text) }
            for f in tc.diffFiles {
                lines.append("\(f.op) \(f.path)")
                lines.append(contentsOf: f.diffLines)
            }
            for st in tc.todoSteps {
                lines.append("[\(st.status)] \(st.text)")
            }
            if let err = tc.error, !err.isEmpty { lines.append("error: \(err)") }
            return lines.joined(separator: "\n")
        case .reasoning(let subject, _, let lines, _, _, _):
            let head = subject.map { "Thinking: \($0)" } ?? "Thinking"
            return ([head] + lines).joined(separator: "\n")
        case .statusEvent(let ev):
            return [ev.badge, ev.title, ev.detail].compactMap { $0 }.joined(separator: " · ")
        case .turnChanges(let chg):
            let header = "Edited \(chg.filesChanged) \(chg.filesChanged == 1 ? "file" : "files") +\(chg.addedLines) −\(chg.removedLines)"
            return ([header] + chg.files.map { "\($0.status) \($0.path) +\($0.added) −\($0.removed)" }).joined(separator: "\n")
        case .workingStatus(let label, _, _):
            return label
        case .turnStatus(let line):
            return [line.head, line.label, line.details].compactMap { $0 }.joined(separator: " · ")
        }
    }

    // MARK: - Ordering

    public static func comparePosition(_ a: String, _ b: String) -> ComparisonResult {
        if a == b { return .orderedSame }
        let aDigits = !a.isEmpty && a.unicodeScalars.allSatisfy { $0.value >= 48 && $0.value <= 57 }
        let bDigits = !b.isEmpty && b.unicodeScalars.allSatisfy { $0.value >= 48 && $0.value <= 57 }
        if aDigits && bDigits {
            let ta = a.drop(while: { $0 == "0" })
            let tb = b.drop(while: { $0 == "0" })
            if ta.count != tb.count {
                return ta.count < tb.count ? .orderedAscending : .orderedDescending
            }
            if ta != tb {
                return ta < tb ? .orderedAscending : .orderedDescending
            }
            return .orderedSame
        }
        return a.compare(b)
    }

    private func rebuildOrder() {
        orderedEntries = itemsById.values.sorted { lhs, rhs in
            if lhs.positionKey != rhs.positionKey {
                return lhs.positionKey < rhs.positionKey
            }
            if lhs.isWorkRunItem != rhs.isWorkRunItem {
                return lhs.isWorkRunItem
            }
            return lhs.id < rhs.id
        }
        entryIndexById.removeAll(keepingCapacity: true)
        for (i, entry) in orderedEntries.enumerated() {
            entryIndexById[entry.id] = i
        }
    }

    // MARK: - Header Parsing

    private func parseHeader(_ raw: String) {
        guard !raw.isEmpty,
              let data = raw.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              !obj.isEmpty else { return }

        if let t = obj["title"] as? String { header.title = t }
        if let hm = obj["has_more"] as? Bool { header.hasMore = hm }
        if let idx = obj["index_state"] as? String { header.indexState = idx }
        if let names = obj["window_names"] as? [String: String] { header.windowNames = names }

        // The conversation's agent (`Conversation.agent`: its kind and display name).
        if let agent = (obj["conversation"] as? [String: Any])?["agent"] as? [String: Any] {
            if let name = agent["name"] as? String, !name.isEmpty {
                header.agentName = name
            } else if let kind = agent["kind"] as? String, !kind.isEmpty {
                header.agentName = ChatSession.displayName(kind)
            }
        }

        if let caps = obj["capabilities"] as? [String: Any] {
            header.capabilities = CapabilitiesState(
                available: Set(caps["available"] as? [String] ?? []),
                unavailable: caps["unavailable"] as? [String: String] ?? [:],
                overridable: Set(caps["overridable"] as? [String] ?? []),
                gateCommand: caps["gate_command"] as? String
            )
        }

        if let info = obj["info"] as? [String: Any] {
            if let t = info["title"] as? String { header.title = t }
            if let cwd = info["cwd"] as? String { header.cwd = cwd }
            if let branch = info["branch"] as? String { header.branch = branch }
            if let settings = info["settings"] as? [[String: Any]] {
                header.infoSettings = Self.parseSettingChips(settings, fromLive: false)
            }
            if let ctx = info["context"] as? [String: Any] {
                header.usedTokens = ctx["used_tokens"] as? Int
                header.windowTokens = ctx["window_tokens"] as? Int
                header.windowEstimated = (ctx["window_estimated"] as? Bool) ?? false
                if let bd = ctx["breakdown"] as? [String: Any],
                   let content = bd["content"] as? [String: Any],
                   let cid = content["id"] as? String,
                   let ver = content["version"] as? String {
                    let size = (content["size"] as? NSNumber)?.uint64Value ?? 0
                    header.breakdown = ContextBreakdownRef(
                        contentId: cid,
                        version: ver,
                        size: size,
                        observedAt: bd["observed_at"] as? String,
                        atUsedTokens: bd["at_used_tokens"] as? Int
                    )
                } else if ctx.keys.contains("breakdown") {
                    header.breakdown = nil
                }
            }
            if let u = UsageSummary.parse(info["usage"]) {
                header.usage = u
            }
            if let links = info["links"] as? [[String: Any]] {
                header.links = links.compactMap { l in
                    guard let url = l["url"] as? String, !url.isEmpty else { return nil }
                    let kind = l["kind"] as? String
                    let label = (l["label"] as? String) ?? (kind == "pull_request" ? "Pull request" : kind) ?? url
                    return SessionLink(url: url, label: label, kind: kind)
                }
            }
        }

        if let rawTurns = obj["turns"] as? [[String: Any]] {
            var nextTurns: [String: TurnRecord] = [:]
            for t in rawTurns {
                guard let id = t["id"] as? String else { continue }
                let summary = t["summary"] as? [String: Any]
                let origin = t["origin"] as? [String: Any]
                let error = t["error"] as? [String: Any]
                var turn = TurnRecord(
                    id: id,
                    position: (t["position"] as? String) ?? "",
                    revision: (t["revision"] as? String) ?? "0",
                    state: (t["state"] as? String) ?? "ended",
                    outcome: t["outcome"] as? String,
                    startedAt: t["started_at"] as? String,
                    durationMs: t["duration_ms"] as? Int,
                    summaryToolCalls: summary?["tool_calls"] as? Int,
                    summaryFilesChanged: summary?["files_changed"] as? Int,
                    summaryAddedLines: summary?["added_lines"] as? Int,
                    summaryRemovedLines: summary?["removed_lines"] as? Int
                )
                turn.originKind = origin?["kind"] as? String
                turn.originLabel = origin?["label"] as? String
                turn.errorCategory = error?["category"] as? String
                turn.errorCode = error?["code"] as? String
                turn.errorMessage = Self.bodyText(error?["message"]) ?? (error?["message"] as? String)
                turn.usage = UsageSummary.parse(t["usage"])
                nextTurns[id] = turn
            }
            if turnsById != nextTurns {
                turnsById = nextTurns
                invalidateVisibleRows()
            }
        }

        if let live = obj["live"] as? [String: Any] {
            let prevWorking = header.isWorking
            let prevTasks = header.tasks
            let prevReqs = header.requests
            if let act = live["activity"] as? [String: Any] {
                let state = act["state"] as? String ?? "idle"
                let fresh = act["freshness"] as? String ?? "live"
                header.isWorking = (state == "working" && fresh != "stale")
                header.activityLabel = (state == "idle") ? nil : state
                header.activitySince = act["since"] as? String
            } else {
                header.isWorking = false
                header.activityLabel = nil
                header.activitySince = nil
            }
            if let liveSettings = live["settings"] as? [[String: Any]] {
                header.liveSettings = Self.parseSettingChips(liveSettings, fromLive: true)
            } else {
                header.liveSettings = []
            }
            if let tasks = live["tasks"] as? [[String: Any]] {
                header.tasks = tasks.compactMap { t in
                    guard let id = t["id"] as? String else { return nil }
                    let prog = t["progress"] as? [String: Any]
                    return LiveTaskItem(
                        id: id,
                        kind: t["kind"] as? String,
                        title: t["title"] as? String,
                        state: t["state"] as? String,
                        childConversationId: (t["child_conversation"] as? String) ?? (t["child_conversation_id"] as? String),
                        launchedBy: t["launched_by"] as? String,
                        parentTaskId: t["parent_task_id"] as? String,
                        model: t["model"] as? String,
                        lastEvent: t["last_event"] as? String,
                        startedAt: t["started_at"] as? String,
                        durationMs: t["duration_ms"] as? Int,
                        toolCalls: prog?["tool_calls"] as? Int,
                        tokens: prog?["tokens"] as? Int,
                        current: prog?["current"] as? String
                    )
                }
            } else {
                header.tasks = []
            }
            if let reqs = live["requests"] as? [[String: Any]] {
                header.requests = reqs.compactMap { Self.parsePendingRequest($0) }
            } else {
                header.requests = []
            }
            header.banner = ZeroKitBanner.parse(live: live)
            header.auth = (live["auth"] as? [String: Any]).flatMap { a in
                (a["state"] as? String).map { ZeroKitAuth(state: $0, detail: a["detail"] as? String) }
            }
            header.queue = ((live["queue"] as? [[String: Any]]) ?? []).enumerated().compactMap { ZeroKitQueuedMessage.parse($1, index: $0) }
            header.goal = (live["goal"] as? [String: Any]).map(ZeroKitGoal.parse)
            header.schedules = ZeroKitSchedule.parse(live["schedules"] as? [[String: Any]] ?? [])
            header.plan = (live["plan"] as? [String: Any]).flatMap(ZeroKitPlan.parse)
            if prevWorking != header.isWorking || prevTasks != header.tasks || prevReqs != header.requests {
                invalidateVisibleRows()
            }
        } else if obj.keys.contains("live") {
            let hadLive = header.isWorking || !header.tasks.isEmpty || !header.requests.isEmpty
            header.isWorking = false
            header.activityLabel = nil
            header.activitySince = nil
            header.liveSettings = []
            header.tasks = []
            header.requests = []
            header.banner = nil
            header.auth = nil
            header.queue = []
            header.goal = nil
            header.schedules = []
            header.plan = nil
            if hadLive { invalidateVisibleRows() }
        }

        header.settings = Self.mergeSettings(info: header.infoSettings, live: header.liveSettings)
    }

    static func parseSettingChips(_ raw: [[String: Any]], fromLive: Bool) -> [SettingChip] {
        raw.compactMap { s in
            guard let cat = s["category"] as? String else { return nil }
            let value = s["value"] as? String
            let label = (s["label"] as? String) ?? value ?? ""
            return label.isEmpty ? nil : SettingChip(category: cat, value: value, label: label, fromLive: fromLive)
        }
    }

    static func mergeSettings(info: [SettingChip], live: [SettingChip]) -> [SettingChip] {
        var out: [SettingChip] = []
        var seen: Set<String> = []
        for s in live {
            if seen.insert(s.category).inserted {
                out.append(s)
            }
        }
        for s in info where !seen.contains(s.category) {
            seen.insert(s.category)
            out.append(s)
        }
        let rank: (String) -> Int = { $0 == "model" ? 0 : ($0 == "effort" ? 1 : 2) }
        return out.sorted { rank($0.category) < rank($1.category) }
    }

    /// A plan body: its Markdown (its text, else its preview), else its reference.
    static func planBody(_ raw: Any?) -> PlanBody? {
        if let t = raw as? String { return t.isEmpty ? nil : PlanBody(text: t, content: nil) }
        guard let b = raw as? [String: Any] else { return nil }
        let text = ((b["text"] as? String) ?? (b["preview"] as? String)).flatMap { $0.isEmpty ? nil : $0 }
        let ref = (b["content"] as? [String: Any]).flatMap { c -> ContentRef? in
            guard let id = c["id"] as? String, let v = c["version"] as? String else { return nil }
            return ContentRef(id: id, version: v, size: (c["size"] as? NSNumber)?.uint64Value ?? 0)
        }
        return text == nil && ref == nil ? nil : PlanBody(text: text, content: ref)
    }

    /// An RFC 3339 time, with or without fractional seconds.
    static func parseInstant(_ s: String) -> Date? {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        if let d = f.date(from: s) { return d }
        f.formatOptions = [.withInternetDateTime]
        return f.date(from: s)
    }

    static func parsePendingRequest(_ r: [String: Any]) -> PendingRequest? {
        guard let id = r["id"] as? String else { return nil }
        let kind = r["kind"] as? String ?? "permission"
        let title = (r["title"] as? String) ?? ""
        let subj = r["subject"] as? [String: Any]
        let paths = (subj?["paths"] as? [String]) ?? []
        let command = subj?["command"] as? String
        let cwd = subj?["cwd"] as? String
        var summary: String?
        if !paths.isEmpty {
            summary = paths.joined(separator: ", ")
        } else if let cmd = command {
            summary = cmd
        } else if let url = subj?["url"] as? String {
            summary = url
        }
        let rawDiff = (subj?["diff"] as? String) ?? bodyText(subj?["diff"])
        let diffLines = rawDiff.map { $0.isEmpty ? [] : $0.components(separatedBy: "\n") } ?? []
        let messageText = (r["message"] as? [String: Any])?["text"] as? String

        let opts = ((r["options"] as? [[String: Any]]) ?? []).compactMap { o -> PendingRequestOption? in
            guard let oid = o["id"] as? String, let label = o["label"] as? String else { return nil }
            return PendingRequestOption(
                id: oid,
                label: label,
                kind: o["kind"] as? String,
                description: o["description"] as? String,
                scope: o["scope"] as? String,
                rule: o["rule"] as? String,
                takesText: o["takes_text"] as? Bool ?? false,
                inTerminal: o["in_terminal"] as? Bool ?? false
            )
        }
        let questions = ((r["questions"] as? [[String: Any]]) ?? []).compactMap { q -> PendingRequestQuestion? in
            guard let qid = q["id"] as? String else { return nil }
            let choices = ((q["options"] as? [[String: Any]]) ?? []).compactMap { c -> PendingQuestionChoice? in
                guard let cid = c["id"] as? String, let label = c["label"] as? String else { return nil }
                return PendingQuestionChoice(id: cid, label: label, description: c["description"] as? String)
            }
            return PendingRequestQuestion(
                id: qid,
                header: q["header"] as? String,
                text: (q["text"] as? String) ?? "",
                multiSelect: q["multi_select"] as? Bool ?? false,
                allowsText: q["allows_text"] as? Bool ?? false,
                secretUnknown: q["secret_unknown"] as? Bool ?? false,
                options: choices
            )
        }
        return PendingRequest(
            id: id,
            kind: kind,
            title: title,
            requester: (r["requester"] as? [String: Any])?["name"] as? String,
            summary: summary,
            command: command,
            cwd: cwd,
            paths: paths,
            messageText: messageText,
            diffLines: diffLines,
            url: (subj?["url"] as? String).flatMap { $0.isEmpty ? nil : $0 },
            plan: planBody(subj?["plan"]),
            deadline: (r["deadline"] as? String).flatMap(Self.parseInstant),
            defaultOption: r["default_option"] as? String,
            unavailable: r["unavailable"] as? String,
            unavailableDetail: r["unavailable_detail"] as? String,
            lapsed: (r["lapsed"] as? String).flatMap { $0.isEmpty ? nil : $0 },
            typesText: r["types_text"] as? Bool ?? false,
            answerBy: r["answer_by"] as? String,
            blocking: r["blocking"] as? Bool ?? true,
            toolCallId: r["tool_call"] as? String,
            options: opts,
            questions: questions
        )
    }

    // MARK: - Item Parsing

    public static func parseItem(_ raw: String) -> Entry? {
        guard let data = raw.data(using: .utf8),
              let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
              let id = obj["id"] as? String,
              let position = obj["position"] as? String,
              let kind = obj["kind"] as? String else { return nil }

        let revision = (obj["revision"] as? String) ?? "0"
        let turnId = obj["turn_id"] as? String
        let createdAt = obj["created_at"] as? String
        let isHead = (obj["head"] as? Bool) ?? false

        var rawMarkdown: String? = nil
        var prompt: String? = nil
        var subagentTarget: SubagentTarget? = nil

        let bodyKind: EntryKind
        switch kind {
        case "user_message":
            let rawBlocks = obj["blocks"] as? [[String: Any]] ?? []
            let joinedText = rawBlocks
                .filter { ($0["type"] as? String) == "text" && contentBody($0["body"]) == nil }
                .compactMap { bodyText($0["body"]) }
                .joined(separator: "\n\n")
            if !joinedText.isEmpty { rawMarkdown = joinedText }
            prompt = promptText(rawBlocks)
            let lines = joinedText.isEmpty ? [] : joinedText.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
            let totalLines = lines.count
            let isLong = totalLines > Self.userLongLines
            let isMarkdown = isLong && Self.looksLikeMarkdown(joinedText)
            let parsed = parseMessageBlocks(rawBlocks, asMarkdown: isMarkdown, hardBreaks: true)
            let previewBlocks: [ZeroKitMarkdown.Block]?
            if isLong {
                let previewText = lines.prefix(Self.userPreviewLines).joined(separator: "\n")
                let previewParsed = parseMessageBlocks(
                    [["type": "text", "body": ["text": previewText]]],
                    asMarkdown: isMarkdown,
                    hardBreaks: true
                )
                previewBlocks = previewParsed.blocks
            } else {
                previewBlocks = nil
            }
            bodyKind = .userMessage(
                blocks: parsed.blocks,
                previewBlocks: previewBlocks,
                totalLines: totalLines,
                attachments: parsed.attachments,
                delivery: obj["delivery"] as? String
            )

        case "assistant_message":
            let rawBlocks = obj["blocks"] as? [[String: Any]] ?? []
            let joinedMd = rawBlocks
                .filter { ($0["type"] as? String) == "text" && contentBody($0["body"]) == nil }
                .compactMap { bodyText($0["body"]) }
                .joined(separator: "\n\n")
            if !joinedMd.isEmpty { rawMarkdown = joinedMd }
            let parsed = parseMessageBlocks(rawBlocks, asMarkdown: true, hardBreaks: false)
            let phase = obj["phase"] as? String
            let streaming = (obj["streaming"] as? Bool) ?? false
            let author = (obj["author"] as? [String: Any]).map {
                MessageAuthor(name: $0["name"] as? String, agentType: $0["agent_type"] as? String)
            }
            let ending = (obj["ending"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            bodyKind = .assistantMessage(blocks: parsed.blocks, phase: phase, streaming: streaming, author: author, ending: ending)

        case "work":
            bodyKind = .workRun(
                lastPosition: (obj["last_position"] as? String) ?? position,
                toolCalls: (obj["tool_calls"] as? Int) ?? 0,
                reasoning: (obj["reasoning"] as? Int) ?? 0,
                messages: (obj["messages"] as? Int) ?? 0,
                filesChanged: (obj["files_changed"] as? Int) ?? 0,
                addedLines: (obj["added_lines"] as? Int) ?? 0,
                removedLines: (obj["removed_lines"] as? Int) ?? 0
            )

        case "tool_call":
            bodyKind = parseToolCall(obj, head: isHead)
            let disp = obj["display"] as? [String: Any]
            let cid = (obj["child_conversation"] as? String)
                ?? (obj["child_conversation_id"] as? String)
                ?? (disp?["child_conversation"] as? String)
                ?? (disp?["child_conversation_id"] as? String)
            let taskId = (obj["task_id"] as? String) ?? (disp?["task_id"] as? String)
            let title = (disp?["description"] as? String) ?? (obj["summary"] as? String) ?? (obj["title"] as? String)
            if cid != nil || taskId != nil || (disp?["type"] as? String) == "task" {
                subagentTarget = SubagentTarget(
                    taskId: taskId,
                    launchedBy: id,
                    childConversationId: cid,
                    title: title
                )
            }

        case "reasoning":
            let subject = obj["subject"] as? String
            let vis = (obj["visibility"] as? String) ?? "summary"
            let dur = obj["duration_ms"] as? Int
            let streaming = (obj["streaming"] as? Bool) ?? false
            let text = bodyText(obj["body"]) ?? ""
            let lines = text.isEmpty ? [] : text.components(separatedBy: "\n")
            bodyKind = .reasoning(subject: subject, visibility: vis, lines: lines, durationMs: dur, streaming: streaming, head: isHead)

        case "compaction":
            let st = (obj["state"] as? String) ?? "completed"
            let before = obj["tokens_before"] as? Int
            let after = obj["tokens_after"] as? Int
            let detail = (before != nil && after != nil) ? "\(before!) → \(after!) tokens" : st
            bodyKind = .statusEvent(StatusEvent(badge: "Compaction", title: "Context compacted (\(st))", detail: detail, isError: st == "failed"))

        case "command":
            bodyKind = .statusEvent(Self.commandEvent(obj))

        case "hook":
            bodyKind = .statusEvent(Self.hookEvent(obj))

        case "config_change":
            let cat = (obj["category"] as? String) ?? "setting"
            let val = (obj["value"] as? String) ?? ""
            bodyKind = .statusEvent(StatusEvent(badge: "Config", title: "\(cat): \(val)", detail: obj["reason"] as? String, isError: false))

        case "notice":
            let level = (obj["level"] as? String) ?? "info"
            let text = (obj["text"] as? String) ?? ""
            bodyKind = .statusEvent(StatusEvent(badge: level.capitalized, title: text, detail: obj["source_label"] as? String, isError: level == "error"))

        case "recap":
            bodyKind = .statusEvent(Self.recapEvent(obj))

        case "side_question":
            bodyKind = .statusEvent(Self.sideQuestionEvent(obj))

        case "peer_message":
            let fromObj = obj["from"] as? [String: Any]
            let from = (fromObj?["name"] as? String) ?? "Agent"
            let cid = (obj["child_conversation"] as? String)
                ?? (obj["child_conversation_id"] as? String)
                ?? (fromObj?["conversation_id"] as? String)
            if cid != nil || (obj["task_id"] as? String) != nil {
                subagentTarget = SubagentTarget(
                    taskId: obj["task_id"] as? String,
                    launchedBy: obj["launched_by"] as? String,
                    childConversationId: cid,
                    title: from
                )
            }
            bodyKind = .statusEvent(Self.peerEvent(obj))

        case "task_notice":
            let sum = bodyText(obj["summary"]) ?? (obj["summary"] as? String)
            let taskTitle = (obj["title"] as? String) ?? sum ?? (obj["state"] as? String) ?? "Background task"
            let stateWord = obj["state"] as? String
            let detail = (obj["title"] != nil && sum != nil && sum != taskTitle) ? sum : stateWord
            let cid = (obj["child_conversation"] as? String) ?? (obj["child_conversation_id"] as? String)
            subagentTarget = SubagentTarget(
                taskId: obj["task_id"] as? String,
                launchedBy: obj["launched_by"] as? String,
                childConversationId: cid,
                title: taskTitle
            )
            var notice = StatusEvent(badge: "Task", title: taskTitle, detail: detail, isError: stateWord == "failed")
            notice.taskId = (obj["task_id"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            bodyKind = .statusEvent(notice)

        case "request_record":
            let title = (obj["title"] as? String) ?? "Request"
            let decision = ((obj["decision"] as? [String: Any])?["kind"] as? String) ?? (obj["outcome"] as? String)
            bodyKind = .statusEvent(StatusEvent(badge: "Decision", title: title, detail: decision, isError: false))

        case "boundary":
            let title = (obj["label"] as? String) ?? (obj["reason"] as? String) ?? "Session boundary"
            bodyKind = .statusEvent(StatusEvent(badge: "Boundary", title: title, detail: nil, isError: false))

        case "gap":
            bodyKind = .statusEvent(Self.gapEvent(obj))

        default:
            let title = (obj["label"] as? String) ?? kind
            bodyKind = .statusEvent(StatusEvent(badge: "Item", title: title, detail: nil, isError: false))
        }

        return Entry(
            id: id,
            position: position,
            revision: revision,
            turnId: turnId,
            createdAt: createdAt,
            kind: bodyKind,
            rawMarkdown: rawMarkdown,
            prompt: prompt,
            subagentTarget: subagentTarget,
            displayClass: displayClass(kind: kind, visibility: obj["visibility"] as? String)
        )
    }

    private static func cappedLines(_ s: String, limit: Int = 2000) -> [String] {
        var split = s.replacingOccurrences(of: "\r\n", with: "\n").components(separatedBy: "\n")
        if split.count > 1, split.last?.isEmpty == true {
            split.removeLast()
        }
        if split.count > limit {
            var out = Array(split.prefix(limit))
            out.append("… (\(split.count - limit) more lines)")
            return out
        }
        return split
    }

    private static func parseToolCall(_ obj: [String: Any], head: Bool) -> EntryKind {
        let name = (obj["name"] as? String) ?? "Tool"
        let toolKind = (obj["tool_kind"] as? String) ?? "other"
        let state = (obj["state"] as? String) ?? "unknown"
        let rawSummary = (obj["summary"] as? String) ?? (obj["title"] as? String) ?? ""
        let error = obj["error"] as? String
        let dur = obj["duration_ms"] as? Int
        let disp = obj["display"] as? [String: Any]
        let dtype = disp?["type"] as? String

        var summary = rawSummary
        var endFact: String?
        var command: String?
        var exitCode: Int?
        var diffFiles: [DiffFileEntry] = []
        var todoSteps: [TodoStepEntry] = []
        var sections: [ToolSection] = []
        var images: [ZeroKitMarkdown.ImageSource] = []
        var view: ToolView?
        var planBlocks: [ZeroKitMarkdown.Block] = []
        var noAnswer: String?

        if let rawImages = obj["images"] as? [[String: Any]] {
            images = rawImages.compactMap { parseImageSource($0) }
        }

        // A body held by reference is its own view, read when drawn; only an inline one is laid out here.
        let inBody = contentBody(obj["input"])
        let outBody = contentBody(obj["output"])
        let inRaw = inBody == nil ? bodyText(obj["input"]) : nil
        let outRaw = outBody == nil ? bodyText(obj["output"]) : nil
        let outText = outBody == nil ? (obj["output"] as? [String: Any]).flatMap { $0["text"] as? String } : nil
        var outPath: String?
        var outStart: Int?

        switch dtype {
        case "shell":
            command = disp?["command"] as? String
            exitCode = disp?["exit_code"] as? Int
            let firstCmdLine = command?.components(separatedBy: "\n").first ?? ""
            if summary.isEmpty { summary = firstCmdLine }
            let outLines = outRaw.map { Self.cappedLines($0) } ?? []
            let badge: String?
            let isErr: Bool
            if state == "succeeded" && (exitCode == nil || exitCode == 0) {
                badge = "✓"
                isErr = false
            } else if let exitCode {
                badge = "exit \(exitCode)"
                isErr = state == "failed" || exitCode != 0
            } else {
                badge = nil
                isErr = state == "failed"
            }
            sections.append(ToolSection(
                key: "term",
                style: .terminal,
                title: "Tool terminal",
                headerCode: firstCmdLine,
                statusBadge: badge,
                isStatusError: isErr,
                copyText: command,
                bodyCopyText: outRaw,
                lines: outLines,
                isJSON: false
            ))

        case "diff":
            if let files = disp?["files"] as? [[String: Any]] {
                diffFiles = files.compactMap { f in
                    guard let path = f["path"] as? String else { return nil }
                    let op = (f["op"] as? String) ?? "modify"
                    let added = f["added"] as? Int
                    let removed = f["removed"] as? Int
                    let moveTo = f["move_to"] as? String
                    let dText = bodyText(f["diff"]) ?? ""
                    let dLines = dText.isEmpty ? [] : Self.cappedLines(dText, limit: 1000)
                    return DiffFileEntry(path: path, op: op, added: added, removed: removed, diffLines: dLines, moveTo: moveTo,
                                         rows: dText.isEmpty ? [] : Self.diffRows(dText, op: op), content: contentBody(f["diff"]))
                }
            }
            if let first = diffFiles.first {
                if summary.isEmpty {
                    summary = diffFiles.count > 1 ? "\(first.path) +\(diffFiles.count - 1)" : first.path
                }
                let add = diffFiles.reduce(0) { $0 + ($1.added ?? 0) }
                let rem = diffFiles.reduce(0) { $0 + ($1.removed ?? 0) }
                if add > 0 || rem > 0 {
                    endFact = "+\(add) −\(rem)"
                }
            }

        case "read":
            let path = disp?["path"] as? String
            if summary.isEmpty, let path { summary = path }
            let startL = disp?["start_line"] as? Int
            let endL = disp?["end_line"] as? Int
            let totalL = disp?["total_lines"] as? Int
            if let s = startL, let e = endL, let t = totalL {
                endFact = "\(s)–\(e) / \(t)"
            } else if let t = totalL {
                endFact = "\(t) lines"
            }
            if let outText, !outText.isEmpty {
                view = Self.readView(path: path, startLine: startL, text: outText)
            }
            (outPath, outStart) = (path, startL)

        case "search":
            let pat = disp?["pattern"] as? String
            let mode = disp?["mode"] as? String
            if summary.isEmpty, let pat { summary = "\"\(pat)\"" }
            if let matches = disp?["matches"] as? Int {
                endFact = matches == 0 ? "No matches" : "\(matches) matches"
            } else if let files = disp?["files"] as? Int {
                endFact = files == 0 ? "No matches" : "\(files) files"
            }
            if let outText, !outText.isEmpty,
               let v = Self.searchView(pattern: pat, mode: mode, matches: disp?["matches"] as? Int, files: disp?["files"] as? Int,
                                       truncated: (disp?["truncated"] as? Bool) ?? false, text: outText) {
                view = v
            } else if let outRaw, !outRaw.isEmpty {
                let title = [pat, mode].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
                sections.append(ToolSection(
                    key: "out",
                    style: .generic,
                    title: title.isEmpty ? "RESULTS" : title,
                    copyText: pat ?? outRaw,
                    bodyCopyText: outRaw,
                    lines: Self.cappedLines(outRaw),
                    isJSON: false
                ))
            }

        case "web":
            if (disp?["op"] as? String) == "search", let results = disp?["results"] as? [[String: Any]] {
                view = Self.webView(results: results)
            }

        case "question":
            view = Self.questionView(questions: disp?["questions"] as? [[String: Any]] ?? [],
                                     answers: disp?["answers"] as? [[String: Any]] ?? [], state: state,
                                     decision: obj["decision"] as? [String: Any])
            // Chosen at the timeout is an answer; the other endings are not.
            if (obj["decision"] as? [String: Any])?["outcome"] as? String != "auto_selected" {
                noAnswer = Self.questionEnding(obj["decision"] as? [String: Any])
            }
            if let v = view, !v.rows.contains(where: { $0.picked }), let outRaw, !outRaw.isEmpty {
                // Nothing chosen recorded: what the call returned, as it is.
                sections.append(ToolSection(key: "out", style: .generic, title: "OUTPUT", copyText: outRaw, bodyCopyText: outRaw,
                                            lines: Self.cappedLines(outRaw), isJSON: false))
            }

        case "skill":
            let args = (disp?["args"] as? String).flatMap { $0.isEmpty ? nil : $0 }
            let body = args.map { Self.textRows($0) }
            view = ToolView(kind: .skill, language: body?.language, title: (disp?["name"] as? String) ?? name,
                            copyText: args, copyLabel: "Copy arguments", rows: body?.rows ?? [])
            if let outRaw, !outRaw.isEmpty {
                sections.append(ToolSection(key: "out", style: .generic, title: "OUTPUT", copyText: outRaw, bodyCopyText: outRaw,
                                            lines: Self.cappedLines(outRaw), isJSON: false))
            }

        case "task":
            // The model and the state are the live task's, read when drawn; the result is the call's output.
            let facts = [(disp?["agent_type"] as? String) ?? "Sub-agent", (disp?["background"] as? Bool) == true ? "background" : nil]
            view = ToolView(kind: .task, count: facts.compactMap { $0 }.joined(separator: " · "),
                            copyText: outText, copyLabel: "Copy result", rows: outText.map { Self.textRows($0).rows } ?? [])

        case "plan":
            // A plan held by reference is read when opened and drawn as the same Markdown.
            let ref = contentBody(disp?["body"])
            let text = ref == nil ? planBody(disp?["body"])?.text : nil
            if ref != nil || text?.isEmpty == false {
                var facts: [String] = []
                if (disp?["edited_by_user"] as? Bool) == true { facts.append("Edited by you") }
                if let d = obj["decision"] as? [String: Any], let outcome = d["outcome"] as? String {
                    facts.append(([(d["label"] as? String) ?? outcome.replacingOccurrences(of: "_", with: " ").capitalized,
                                   (d["text"] as? String)].compactMap { $0 }.filter { !$0.isEmpty }).joined(separator: ": "))
                } else if state == "rejected" {
                    facts.append("Rejected")
                }
                view = ToolView(kind: .plan, path: disp?["path"] as? String,
                                count: facts.isEmpty ? nil : facts.joined(separator: " · "),
                                copyText: text, copyLabel: "Copy plan", rows: [], content: ref)
                planBlocks = text.map { ZeroKitMarkdown.parse($0, allowHerdr: true) } ?? []
            }

        case "todo":
            if let entries = disp?["entries"] as? [[String: Any]] {
                todoSteps = entries.compactMap { e in
                    guard let content = e["content"] as? String else { return nil }
                    return TodoStepEntry(status: (e["status"] as? String) ?? "pending", text: content)
                }
                if !todoSteps.isEmpty {
                    let done = todoSteps.filter { $0.status == "completed" || $0.status == "done" }.count
                    endFact = "\(done) of \(todoSteps.count) done"
                }
            }

        default:
            break
        }

        let generic = sections.isEmpty && diffFiles.isEmpty && todoSteps.isEmpty && view == nil
        var contentViews: [ToolView] = []
        if generic, let inBody {
            contentViews.append(ToolView(kind: .content, title: (dtype == "mcp" || dtype == "skill") ? "ARGUMENTS" : "INPUT", rows: [], content: inBody))
        }
        if let outBody {
            let outTitle = (dtype == "mcp" || dtype == "task" || dtype == "web") ? "RESULT" : "OUTPUT"
            contentViews.append(ToolView(kind: .content, path: outPath, line: outStart,
                                         language: outPath.map { ZeroKitViewerLanguage.detect(path: $0).id },
                                         title: outPath == nil ? outTitle : nil, rows: [], content: outBody))
        }
        if generic {
            let argFallback = disp?["args"] as? String
            if let rawIn = (inRaw?.isEmpty == false ? inRaw : argFallback), !rawIn.isEmpty {
                let formatted = Self.formatJSONIfValid(rawIn)
                let inTitle = (dtype == "mcp" || dtype == "skill") ? "ARGUMENTS" : "INPUT"
                sections.append(ToolSection(
                    key: "in",
                    style: .generic,
                    title: inTitle,
                    copyText: formatted.text,
                    bodyCopyText: formatted.text,
                    lines: Self.cappedLines(formatted.text),
                    isJSON: formatted.isJSON
                ))
            }
            if let outRaw, !outRaw.isEmpty {
                let formatted = Self.formatJSONIfValid(outRaw)
                let outTitle = (dtype == "mcp" || dtype == "task" || dtype == "web") ? "RESULT" : "OUTPUT"
                sections.append(ToolSection(
                    key: "out",
                    style: .generic,
                    title: outTitle,
                    copyText: outRaw,
                    bodyCopyText: outRaw,
                    lines: Self.cappedLines(formatted.text),
                    isJSON: formatted.isJSON
                ))
            }
        }

        if sections.isEmpty && diffFiles.isEmpty && todoSteps.isEmpty && images.isEmpty && view == nil && contentViews.isEmpty,
           let error, !error.isEmpty {
            sections.append(ToolSection(
                key: "err",
                style: .generic,
                title: "ERROR",
                copyText: error,
                bodyCopyText: error,
                lines: Self.cappedLines(error),
                isJSON: false
            ))
        }

        var extra = Self.locationRows(obj["locations"] as? [[String: Any]] ?? [], views: [view].compactMap { $0 } + contentViews,
                                      diffPaths: diffFiles.flatMap { [$0.path] + [$0.moveTo].compactMap { $0 } })
        if (obj["output_cleared"] as? Bool) == true { extra.append(ToolViewRow(kind: .note, text: "Output no longer available")) }

        return .toolCall(ToolCallData(
            name: name,
            toolKind: toolKind,
            displayType: dtype,
            state: state,
            summary: summary,
            endFact: endFact,
            command: command,
            exitCode: exitCode,
            sections: sections,
            diffFiles: diffFiles,
            todoSteps: todoSteps,
            images: images,
            error: error,
            durationMs: dur,
            head: head,
            planBody: dtype == "plan" ? planBody(disp?["body"]) : nil,
            view: view,
            extraView: extra.isEmpty ? nil : ToolView(kind: .other, rows: extra),
            planBlocks: planBlocks,
            contentViews: contentViews,
            noAnswer: noAnswer
        ))
    }

    private static func parseImageSource(_ obj: [String: Any]) -> ZeroKitMarkdown.ImageSource? {
        let mime = obj["mime"] as? String
        let name = obj["name"] as? String
        if let path = obj["path"] as? String, !path.isEmpty {
            return .localPath(path: path, mime: mime, name: name ?? (path as NSString).lastPathComponent)
        }
        if let content = obj["content"] as? [String: Any],
           let id = content["id"] as? String,
           let version = content["version"] as? String {
            let size = (content["size"] as? NSNumber)?.uint64Value ?? 0
            return .contentRef(id: id, version: version, size: size, mime: (content["mime"] as? String) ?? mime, name: name)
        }
        return nil
    }

    /// A user message's blocks as the prompt that was sent (`Entry.prompt`): every block text or paste with its
    /// whole text present (not cut short, not held by reference), joined by a blank line; nil when a block is
    /// not, or the text is blank.
    static func promptText(_ rawBlocks: [[String: Any]]) -> String? {
        guard !rawBlocks.isEmpty else { return nil }
        var texts: [String] = []
        for b in rawBlocks {
            let type = b["type"] as? String
            guard type == "text" || type == "paste", let body = b["body"] as? [String: Any],
                  let text = body["text"] as? String, body["truncated"] as? Bool != true,
                  body["content"] == nil || body["content"] is NSNull else { return nil }
            texts.append(text)
        }
        let joined = texts.joined(separator: "\n\n")
        return joined.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? nil : joined
    }

    /// The conversation's prompts as loaded, newest first: the message box's history (`ZeroKitPromptHistory`).
    public func promptHistory() -> [String] {
        orderedEntries.reversed().compactMap(\.prompt)
    }

    static func bodyText(_ raw: Any?) -> String? {
        guard let b = raw as? [String: Any] else { return nil }
        if let t = b["text"] as? String { return t }
        return b["preview"] as? String
    }

    /// A message's blocks as drawn. Text is Markdown (`asMarkdown`; `hardBreaks`: its single line breaks stay line
    /// breaks, as a user typed them), else plain: one paragraph per run of text blocks holding its lines as typed, so every
    /// line break starts a line and a blank line keeps its height.
    private static func parseMessageBlocks(_ rawBlocks: [[String: Any]], asMarkdown: Bool, hardBreaks: Bool) -> (blocks: [ZeroKitMarkdown.Block], attachments: [UserAttachment]) {
        var blocks: [ZeroKitMarkdown.Block] = []
        var attachments: [UserAttachment] = []
        /// The plain paragraph last made of a text block.
        var plainEnd: Int?
        for b in rawBlocks {
            let type = b["type"] as? String ?? ""
            switch type {
            case "text" where contentBody(b["body"]) != nil, "paste" where contentBody(b["body"]) != nil:
                if let body = contentBody(b["body"]) { blocks.append(.referenced(body)) }
            case "text":
                if let text = bodyText(b["body"]), !text.isEmpty {
                    if asMarkdown {
                        blocks.append(contentsOf: ZeroKitMarkdown.parse(text, allowHerdr: true, hardBreaks: hardBreaks))
                    } else {
                        var lines = text.replacingOccurrences(of: "\r\n", with: "\n").replacingOccurrences(of: "\r", with: "\n")
                        // Text blocks in a row read as one text with a blank line between them, as they are copied
                        // and as the message box sends them.
                        if let prev = plainEnd, prev == blocks.count - 1, case .paragraph(let inlines) = blocks[prev] {
                            lines = inlines.map(\.plainText).joined() + "\n\n" + lines
                            blocks.removeLast()
                        }
                        blocks.append(.paragraph(inlines: ZeroKitMarkdown.linkifyPlainText(lines, allowHerdr: true)))
                        plainEnd = blocks.count - 1
                    }
                }
            case "image":
                let path = b["path"] as? String
                let name = (b["name"] as? String) ?? (path.map { ($0 as NSString).lastPathComponent }) ?? "Image"
                if let src = parseImageSource(b) {
                    blocks.append(.image(source: src, alt: name))
                } else {
                    attachments.append(UserAttachment(name: name, path: path))
                }
            case "file":
                let path = b["path"] as? String
                let name = (b["name"] as? String) ?? (path.map { ($0 as NSString).lastPathComponent }) ?? type
                attachments.append(UserAttachment(name: name, path: path))
            case "mention":
                if let path = b["path"] as? String {
                    blocks.append(.paragraph(inlines: [.text("@\(path)", ZeroKitMarkdown.InlineStyle(isCode: true))]))
                }
            case "paste":
                if let text = bodyText(b["body"]), !text.isEmpty {
                    // Folded past its first lines like any long code block ("Show all N lines").
                    blocks.append(.codeBlock(language: "paste", lines: text.components(separatedBy: "\n"), isClosed: true))
                }
            case "command":
                let name = (b["name"] as? String) ?? ""
                let args = (b["args"] as? String) ?? ""
                let line = [name, args].filter { !$0.isEmpty }.joined(separator: " ")
                if !line.isEmpty {
                    blocks.append(.paragraph(inlines: [.text(line, ZeroKitMarkdown.InlineStyle(isCode: true))]))
                }
            case "link":
                let uri = (b["uri"] as? String) ?? ""
                let title = (b["title"] as? String) ?? uri
                if !uri.isEmpty {
                    blocks.append(.paragraph(inlines: [.text(title, ZeroKitMarkdown.InlineStyle(target: .link(url: uri)))]))
                }
            default:
                break
            }
        }
        return (blocks, attachments)
    }

    private static let markdownRegexes: [NSRegularExpression] = [
        #"(?m)^ {0,3}#{1,6}[ \t]+\S"#,
        #"(?m)^ {0,3}(?:[-*+]|\d{1,9}[.)])[ \t]+\S[^\n]*\n[ \t]*(?:[-*+]|\d{1,9}[.)])[ \t]+\S"#,
        #"(?m)^ {0,3}(`{3,}|~{3,})[^\n]*\n[\s\S]*?\n {0,3}\1"#,
        #"(?m)^[^\n]*\|[^\n]*\n[ \t]*\|?[ \t]*:?-+:?[ \t]*(?:\|[ \t]*:?-+:?[ \t]*)+\|?[ \t]*$"#,
        #"\*\*[^\s*](?:[^*\n]*[^\s*])?\*\*"#
    ].compactMap { try? NSRegularExpression(pattern: $0) }

    /// Mirrors `render.js` `looksLikeMarkdown`: long user messages written as Markdown
    /// render with rich headings/lists/code/tables/math when expanded.
    private static func looksLikeMarkdown(_ s: String) -> Bool {
        let len = (s as NSString).length
        let range = NSRange(location: 0, length: len)
        for rx in markdownRegexes {
            if rx.firstMatch(in: s, range: range) != nil {
                return true
            }
        }
        return s.contains("$$") || s.contains("\\[") || s.contains("\\(")
    }
}

/// Finished tasks (sub-agents, background tasks) and their dismissal, by the chat page's task rules: which tasks
/// count as finished, the key a dismissal is kept under, and when "Dismiss finished tasks automatically" takes one.
public enum ZeroKitTaskDismissal {
    /// The states of a finished task.
    public static let doneStates: Set<String> = ["completed", "failed", "stopped", "interrupted", "ended"]
    /// How long after a task is first seen finished it is dismissed automatically.
    public static let autoDismissDelay: TimeInterval = 5

    /// A finished task as dismissed: its id, with the start of the run that ended (`started_at`) where the source
    /// gives it, so a task that runs again under the same id is shown again when it ends again.
    public static func key(_ task: ZeroKitChatTimeline.LiveTaskItem) -> String {
        if let started = task.startedAt, !started.isEmpty { return "\(task.id)@\(started)" }
        return task.id
    }

    /// The tasks the strip shows: all but the finished ones whose key is dismissed.
    public static func shown(_ tasks: [ZeroKitChatTimeline.LiveTaskItem], dismissed: Set<String>) -> [ZeroKitChatTimeline.LiveTaskItem] {
        tasks.filter { !($0.isDone && dismissed.contains(key($0))) }
    }

    /// Automatic dismissal at `now`: the keys of finished tasks not yet dismissed that were first seen finished
    /// `autoDismissDelay` ago or earlier (`due`), and the next time one falls due (`next`, nil: none waiting).
    /// `firstSeen` keeps when each finished task was first seen; keys no longer among them are forgotten.
    public static func due(tasks: [ZeroKitChatTimeline.LiveTaskItem], dismissed: Set<String>,
                           firstSeen: inout [String: Date], now: Date) -> (due: [String], next: Date?) {
        var done: [String] = []
        for t in tasks where t.isDone {
            let k = key(t)
            if !dismissed.contains(k) && !done.contains(k) { done.append(k) }
        }
        let current = Set(done)
        firstSeen = firstSeen.filter { current.contains($0.key) }
        var due: [String] = []
        var next: Date?
        for k in done {
            let seen = firstSeen[k] ?? now
            firstSeen[k] = seen
            let at = seen.addingTimeInterval(autoDismissDelay)
            if at <= now { due.append(k) } else { next = min(next ?? at, at) }
        }
        return (due, next)
    }
}
