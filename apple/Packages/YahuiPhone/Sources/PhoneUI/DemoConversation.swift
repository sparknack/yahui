#if os(iOS) && DEBUG
import AppState
import Foundation
import UIKit

/// The demo fleet's one conversation (DemoClient: kingfish's agent on build-box), for the chat page and
/// the native message box without a hub (PhoneComposerTests and their screenshots). Made-up content;
/// the protocol's shapes. A prompt is pending for a few seconds, then delivered and in the transcript; while
/// it is pending it holds the terminal's write gate, as a source's delivery does (every intent `input_busy`,
/// `gate_command` naming it); one with "unknown" in it gets no result (Result unknown), one with "refuse" is
/// refused (the terminal's input box has text). The model and the effort change by `setting.set`; attachments upload at once. Made long
/// (`long`), it has two tasks: a sub-agent that runs (its conversation is `subagentId`, a short one of its own) and
/// a background shell that finished; and more commands than the `/` list shows at once (`moreCommands`).
final class DemoConversation: ConversationHandle, @unchecked Sendable {
    static let id = "demo-conversation"
    /// The running sub-agent's conversation.
    static let subagentId = "demo-conversation-subagent"
    let conversationId: String
    static let delivery: Duration = .seconds(4)

    private let lock = NSLock()
    private var continuation: AsyncStream<ConversationSignal>.Continuation?
    private var iterator: AsyncStream<ConversationSignal>.AsyncIterator?
    private var items: [String: String] = [:]
    /// Item revisions other than the first (an item that grows).
    private var stamps: [String: String] = [:]
    private var order: [String] = []
    /// Items not loaded yet (`earlier`), oldest first.
    private var held: [(id: String, json: String)] = []
    /// Turn ids and positions (each just before its first item).
    private var turns: [(id: String, position: Int)] = []
    private var box: [OutboxEntryValue] = []
    private var revision = 1
    private var seq = 0
    private var model = "opus"
    private var effort = "medium"
    private var working = false
    /// The record's generation (a new one: the next refresh resets the view) and the turn the record shows running.
    private var generation = "g1"
    private var runningTurn: String?
    /// When the agent began working on the running turn (`YAHUI_UITEST_DEMO_TURN`): the live state's `since` and the
    /// turn's `started_at`.
    private var workingSince: String?
    /// The pending requests (`YAHUI_UITEST_DEMO_REQUESTS`), as the live state carries them.
    private var requests: [(id: String, json: String)] = []
    /// With `YAHUI_UITEST_DEMO_HELD` (StartCacheTests): the state the client library kept from the last run, held as
    /// unreachable (every intent off, the activity stale) for that long; then this run's snapshot replaces it in
    /// place, with the answer that came meanwhile at the end.
    private var kept = false

    init(id: String = DemoConversation.id) {
        conversationId = id
        let stream = AsyncStream<ConversationSignal> { c in lock.withLock { continuation = c } }
        iterator = stream.makeAsyncIterator()
        if id == Self.subagentId {
            add(id: "s1", kind: "user_message", turn: "S1", text: "Review the compaction plan: does any step delete data before the swap?")
            add(id: "s2", kind: "assistant_message", turn: "S1",
                text: "No step deletes data before the swap. The old segments stay until the grace period ends, "
                    + "so a failed run can always fall back to them. I am now checking how the grace period is configured.")
            working = true
            return
        }
        guard !Self.empty else { return }
        add(id: "u1", kind: "user_message", turn: "T1", text: "Why does the index build take longer on the second run?")
        add(id: "a1", kind: "assistant_message", turn: "T1",
            text: "The second run rebuilds the segments the first one left sealed, so it reads every vector again. "
                + "Keeping the sealed segments, the build only reads the new ones.")
        if Self.links {
            add(id: "u2", kind: "user_message", turn: "T2", text: "Is the log in studio:w5:t2:p2 still growing?")
            add(id: "a2", kind: "assistant_message", turn: "T2",
                text: "It stopped an hour ago. The bench run in studio:w5:t1:p1 waits on you; studio:w9:t1:p1 is not there any more.")
        }
        if Self.long { addLongTranscript() }
        if Self.kinds { addKinds() }
        if Self.media { addMedia() }
        if Self.tools { addTools() }
        if DemoClient.linkFiles { addFileLinks() }
        if Self.earlier { holdEarlier() }
        if Self.stream { startStreaming() }
        requests = Self.requestKinds.compactMap { k in Self.requestJSON(k).map { (k, $0) } }
        if let wait = DemoClient.heldFor, id == Self.id {
            kept = true
            DispatchQueue.global().asyncAfter(deadline: .now() + wait) { [weak self] in self?.goLive() }
        }
    }

    /// This run's first snapshot (`kept`): the same items, the answer that came since the last run after them.
    private func goLive() {
        lock.withLock {
            kept = false
            add(id: "a-since", kind: "assistant_message", turn: "TS",
                text: "While you were away the second build finished: 41 s, reading only the new segments.")
            revision += 1
        }
        emit(.snapshot)
    }

    /// With `YAHUI_UITEST_DEMO_REQUESTS` (the ZeroKit touch chat's request tests): the requests of the kinds it names
    /// (comma separated: `permission`, `text`, `questions`, `plan`, `url`; `planref`, a plan read by reference that
    /// never arrives, `planfail`, one whose read fails; `sticky`, a sub-agent's permission that stays after its answer;
    /// `lapsed`, a question the agent dropped when its turn ended, and `lapsedform`, four of them, the last without
    /// choices: each answered with Submit or put away with Dismiss; `countform`, a form of one question that counts
    /// down to one of its choices, and `countsheet`, the same with more choices than the dock shows)
    /// wait on the user. An answer is written to `answer.out` in `YAHUI_CTL` and its request leaves (`sticky` stays);
    /// an answer naming the option `refuse` is refused.
    static let requestKinds = (ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_REQUESTS"] ?? "")
        .split(separator: ",").map(String.init)

    static func requestJSON(_ kind: String) -> String? {
        switch kind {
        case "permission":
            return #"{"id":"permission","kind":"permission","title":"Run a command","subject":{"command":"cargo test --lib","cwd":"/Users/example/src/kingfish"},"message":{"text":"The tests write to the build folder."},"options":[{"id":"o1","label":"Yes","kind":"allow_once"},{"id":"o2","label":"Always","kind":"allow_always","scope":"this folder"},{"id":"o3","label":"No","kind":"reject_once"}]}"#
        case "text":
            return #"{"id":"text","kind":"question","types_text":true,"questions":[{"id":"q1","text":"Which branch should the build use?","allows_text":true,"options":[{"id":"c1","label":"main"},{"id":"c2","label":"Type another branch"}]}],"options":[{"id":"c1","label":"main","kind":"submit"},{"id":"c2","label":"Type another branch","kind":"other","takes_text":true},{"id":"esc","label":"Cancel","kind":"cancel"}]}"#
        case "questions":
            return #"{"id":"questions","kind":"question","answer_by":"questions","types_text":true,"questions":[{"id":"q1","header":"Scope","text":"Which partitions should be compacted?","multi_select":true,"allows_text":true,"options":[{"id":"hot","label":"Hot"},{"id":"warm","label":"Warm"},{"id":"cold","label":"Cold"}]},{"id":"q2","header":"Timing","text":"When should it run?","allows_text":true,"options":[{"id":"now","label":"Now"},{"id":"night","label":"Tonight"}]}],"options":[{"id":"submit","label":"Submit answers","kind":"submit"},{"id":"decline","label":"Chat about this","kind":"decline"}]}"#
        case "plan":
            let steps = (1...30).map { "\($0). Step \($0): move the sealed segments of partition \($0) to the new layout" }.joined(separator: #"\n"#)
            return ##"{"id":"plan","kind":"plan_approval","title":"Ready to code?","types_text":true,"subject":{"plan":{"text":"# Compaction plan\n\nThe old segments stay until the swap.\n\n"## + steps
                + #"\n\n**Last**: swap the index and keep the old one for a day."}},"options":[{"id":"p1","label":"Yes, start","kind":"allow_once"},{"id":"p2","label":"Keep planning","kind":"reject_once","takes_text":true,"description":"Say what to change"}]}"#
        case "planref", "planfail":
            let ref = kind == "planref" ? "plan-slow" : "plan-gone"
            return #"{"id":""# + kind + #"","kind":"plan_approval","title":"Ready to code?","subject":{"plan":{"content":{"id":""# + ref
                + #"","version":"1","size":2048}}},"options":[{"id":"p1","label":"Yes, start","kind":"allow_once"},{"id":"p2","label":"Keep planning","kind":"reject_once"}]}"#
        case "lapsed":
            return #"{"id":"lapsed","kind":"question","answer_by":"questions","types_text":true,"blocking":false,"lapsed":"turn_ended","options":[{"id":"submit","label":"Submit","kind":"submit"},{"id":"dismiss","label":"Dismiss","kind":"dismiss"}],"questions":[{"id":"call_1/q1","header":"Colour","text":"Which colour should the banner use?","allows_text":true,"options":[{"id":"o1","label":"Red"},{"id":"o2","label":"Blue"},{"id":"o3","label":"Green"}]}]}"#
        case "lapsedform":
            return #"{"id":"lapsedform","kind":"question","answer_by":"questions","types_text":true,"blocking":false,"lapsed":"turn_ended","options":[{"id":"submit","label":"Submit","kind":"submit"},{"id":"dismiss","label":"Dismiss","kind":"dismiss"}],"questions":[{"id":"call_2/q1","header":"Colour","text":"Which colour should the banner use?","allows_text":true,"options":[{"id":"o1","label":"Red"},{"id":"o2","label":"Blue"}]},{"id":"call_2/q2","header":"Shape","text":"Which shape should the badge have?","allows_text":true,"options":[{"id":"o1","label":"Circle"},{"id":"o2","label":"Square"}]},{"id":"call_2/q3","header":"Border","text":"How wide should the border be?","allows_text":true,"options":[{"id":"o1","label":"Thin"},{"id":"o2","label":"Wide"}]},{"id":"call_2/q4","header":"Note","text":"Anything to add?","allows_text":true}]}"#
        case "countform", "countsheet":
            let due = ISO8601DateFormatter().string(from: Date().addingTimeInterval(600))
            let labels = ["Circle", "Square", "Triangle"] + (kind == "countsheet" ? ["Hexagon", "Star"] : [])
            let opts = labels.enumerated().map { #"{"id":"call_3/q1.o\#($0.offset + 1)","label":"\#($0.element)"}"# }.joined(separator: ",")
            return #"{"id":""# + kind + #"","kind":"question","answer_by":"questions","types_text":true,"deadline":""# + due
                + #"","default_option":"call_3/q1.o2","options":[{"id":"submit","label":"Submit","kind":"submit"}],"questions":[{"id":"call_3/q1","header":"Shape","text":"Which shape should the badge have?","options":["#
                + opts + "]}]}"
        case "sticky":
            return #"{"id":"sticky","kind":"permission","title":"Run a command","requester":{"name":"reviewer"},"subject":{"command":"cargo bench"},"options":[{"id":"o1","label":"Yes","kind":"allow_once"},{"id":"o2","label":"Always","kind":"allow_always"},{"id":"o3","label":"No","kind":"reject_once"}]}"#
        case "url":
            let due = ISO8601DateFormatter().string(from: Date().addingTimeInterval(600))
            return #"{"id":"url","kind":"url","title":"Sign in to the registry","subject":{"url":"https://relay.example.com/device"},"deadline":""# + due
                + #"","default_option":"u2","options":[{"id":"u1","label":"Done","kind":"allow_once"},{"id":"u2","label":"Skip","kind":"skip"}]}"#
        default: return nil
        }
    }

    /// With `YAHUI_UITEST_DEMO_QUEUE` (the ZeroKit touch chat's request tests): two messages queued at the agent.
    static let queue = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_QUEUE"] != nil
    static let queueJSON = #"[{"id":"q1","delivery":"queued","text":"Then run the benchmark again"},{"id":"q2","delivery":"queued","text":"And compare it with last week"}]"#

    /// With `YAHUI_UITEST_DEMO_EARLIER` (the ZeroKit touch chat's tests): forty more items before the first, loaded
    /// all at once by the first "load earlier".
    static let earlier = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_EARLIER"] != nil

    private func holdEarlier() {
        held = (1...40).map { i in
            let kind = i % 2 == 1 ? "user_message" : "assistant_message"
            let text = i % 2 == 1 ? "Earlier question \(i / 2 + 1): which partition was compacted first?"
                : "Earlier answer \(i / 2): the events partition, then the sessions. Each run wrote its groups in order and checked the row counts before the swap."
            return ("e\(i)", Self.itemJSON(id: "e\(i)", kind: kind, turn: "E", position: i, revision: "1", text: text))
        }
    }

    /// With `YAHUI_UITEST_DEMO_STREAM` (the ZeroKit touch chat's tests): the latest answer grows by a sentence four
    /// times a second for a minute and a half.
    static let stream = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_STREAM"] != nil

    private func startStreaming() {
        let id = "streamed"
        var text = "Writing the groups now."
        add(id: id, kind: "assistant_message", turn: "S", text: text)
        let position = order.count * 256
        Task { [weak self] in
            for i in 1...360 {
                try? await Task.sleep(for: .milliseconds(250))
                guard let self else { return }
                text += i % 3 == 0 ? "\n\nGroup \(i) is written." : " Group \(i) is written."
                let body = text
                self.lock.withLock {
                    self.items[id] = Self.itemJSON(id: id, kind: "assistant_message", turn: "S", position: position, revision: "\(i + 1)", text: body)
                    self.stamps[id] = "\(i + 1)"
                    self.revision += 1
                }
                self.emit(.patched)
            }
        }
    }

    /// With `YAHUI_UITEST_DEMO_EMPTY` (ZeroKitComposerTests): a new conversation, nothing in it yet.
    static let empty = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_EMPTY"] != nil

    /// With `YAHUI_UITEST_DEMO_LONG` (the ZeroKit touch chat's tests): several screens more of made-up turns with
    /// paragraphs, lists, a code block, a table and a tool call.
    static let long = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_LONG"] != nil

    private func addLongTranscript() {
        add(id: "lu1", kind: "user_message", turn: "L1", text: "Walk me through what the compaction job does, step by step.")
        add(id: "la1", kind: "assistant_message", turn: "L1", text: """
            The compaction job runs in four steps:

            1. It lists the sealed segments of each partition and sorts them by size.
            2. It groups small neighbours until a group reaches the target size.
            3. It writes each group as one new segment and checks its row count.
            4. It swaps the new segments in and drops the old ones after a grace period.

            Nothing is deleted before the swap, so a failed run leaves the old segments in place.
            """)
        add(id: "lu2", kind: "user_message", turn: "L2", text: "Show me the grouping code.")
        add(id: "la2", kind: "assistant_message", turn: "L2", text: """
            This is the part that builds the groups:

            ```swift
            func groups(_ segments: [Segment], target: Int) -> [[Segment]] {
                var out: [[Segment]] = []
                var current: [Segment] = []
                var size = 0
                for s in segments.sorted(by: { $0.size < $1.size }) {
                    if size + s.size > target, !current.isEmpty {
                        out.append(current)
                        current = []
                        size = 0
                    }
                    current.append(s)
                    size += s.size
                }
                if !current.isEmpty { out.append(current) }
                return out
            }
            ```

            Groups never mix partitions: the caller runs it once per partition.
            """)
        addRaw(id: "lt1", turn: "L2", json: "\"kind\":\"tool_call\",\"call_id\":\"call-lt1\",\"name\":\"Read\",\"tool_kind\":\"read\","
            + "\"state\":\"succeeded\",\"summary\":\"/Users/example/compaction/plan.swift\",\"duration_ms\":30")
        add(id: "lu3", kind: "user_message", turn: "L3", text: "How long do the runs take on machine-a?")
        add(id: "la3", kind: "assistant_message", turn: "L3", text: """
            From the last week of runs:

            | Partition | Segments in | Segments out | Minutes |
            | --- | ---: | ---: | ---: |
            | events | 412 | 37 | 18 |
            | sessions | 128 | 12 | 6 |
            | audit | 64 | 5 | 3 |

            The events partition dominates; it also has the most small segments.

            - Raising the target size halves the number of output segments.
            - Lowering it keeps each run shorter but runs more often.
            - The grace period does not change the run time.
            """)
        for i in 1...6 {
            add(id: "lu\(3 + i)", kind: "user_message", turn: "L\(3 + i)", text: "Note \(i): what should I watch while it runs?")
            add(id: "la\(3 + i)", kind: "assistant_message", turn: "L\(3 + i)", text: """
                Watch the queue of pending groups and the write rate. A queue that keeps growing means the job \
                falls behind the ingest; a write rate that drops to zero for more than a minute means a group is \
                stuck on a lock.

                If either happens, pause the job, note the group it was writing, and start it again from that group.
                """)
        }
    }

    private func addRaw(id: String, turn: String, json: String) {
        let n = order.count + 1
        items[id] = "{\"id\":\"\(id)\",\"turn_id\":\"\(turn)\",\"position\":\"\(n * 256)\",\"revision\":\"1\",\(json)}"
        order.append(id)
        if !turns.contains(where: { $0.id == turn }) { turns.append((turn, n * 256 - 1)) }
    }

    /// With `YAHUI_UITEST_DEMO_KINDS` (the ZeroKit touch chat's selection tests): one turn more whose messages each
    /// begin with another kind of text: a heading, a quote, inline code and a formula, a list, a table, a wide code
    /// block, Chinese, and a line in Arabic.
    static let kinds = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_KINDS"] != nil

    private func addKinds() {
        add(id: "ku1", kind: "user_message", turn: "K1", text: "Bubble words to select, then the rest of the question.")
        add(id: "kh", kind: "assistant_message", turn: "K1", text: "## Heading words\n\nThe paragraph under the heading.")
        add(id: "kq", kind: "assistant_message", turn: "K1", text: "> Quoted words from the plan.\n\nThe paragraph after the quote.")
        add(id: "kc", kind: "assistant_message", turn: "K1", text: "Inline `segment_size` and $a^2 + b^2$ in one line.")
        add(id: "kl", kind: "assistant_message", turn: "K1", text: "- Listed words in the first item\n- The second item")
        add(id: "kt", kind: "assistant_message", turn: "K1", text: "| Tabled | Value |\n| --- | --- |\n| events | 412 |")
        add(id: "kw", kind: "assistant_message", turn: "K1", text: "```text\nwidecode " + (1...24).map { "column\($0)" }.joined(separator: " ")
            + "\nsecond line of the wide block\n```")
        add(id: "kz", kind: "assistant_message", turn: "K1", text: "压缩任务先列出每个分区的段，再把小段合并成组。")
        add(id: "ka", kind: "assistant_message", turn: "K1", text: "مرحبا بالعالم and English after it.")
    }

    /// With `YAHUI_UITEST_DEMO_MEDIA` (the ZeroKit touch chat's viewer and menu tests): one turn more whose answer
    /// shows two images, links to a file and to a page, and an image that cannot be read; then a sub-agent's row.
    static let media = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_MEDIA"] != nil

    private func addMedia() {
        add(id: "mu1", kind: "user_message", turn: "M1", text: "Show me the layout before and after the compaction.")
        func image(_ id: String, _ name: String) -> [String: Any] {
            ["type": "image", "name": name, "content": ["id": id, "version": "1", "size": 4096, "mime": "image/png"]]
        }
        addBlocks(id: "ma1", kind: "assistant_message", turn: "M1", blocks: [
            ["type": "text", "body": ["text": "Before the run, each partition holds many small segments:"]],
            image("demo-img-before", "before.png"),
            ["type": "text", "body": ["text": "After it, a few segments of the target size:"]],
            image("demo-img-after", "after.png"),
            ["type": "text", "body": ["text": "The plan is in [plan.swift](/Users/example/compaction/plan.swift) and the notes are on "
                + "[the wiki](https://relay.example.com/notes). The chart of last week did not survive:"]],
            image("demo-img-gone", "chart.png"),
        ])
        addRaw(id: "mt1", turn: "M1", json: "\"kind\":\"task_notice\",\"title\":\"Review the compaction plan\",\"state\":\"running\","
            + "\"child_conversation\":\"\(Self.subagentId)\"")
    }

    /// With `YAHUI_UITEST_DEMO_TOOLS` (the ZeroKit touch chat's tool box tests): one turn more of tool calls whose opened
    /// views scroll in a box: a read of many lines, some wider than the screen; a log held by reference that is read in
    /// small parts; a log whose read fails; and an edit whose diff is longer than its first rows.
    static let tools = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_TOOLS"] != nil
    /// The log held by reference: its id, and its text (read `toolLogPart` bytes at a time).
    static let toolLogId = "demo-build-log"
    static let toolLogPart = 2048
    static let toolLog = Data((1...320).map { (i: Int) -> String in
        String(format: "12:%02d:%02d group %d wrote %d rows in %d ms", i / 60, i % 60, i, 4096 + i * 3, 30 + i % 17)
    }.joined(separator: "\n").utf8)

    private func addTools() {
        add(id: "tu1", kind: "user_message", turn: "R1", text: "Read the compaction plan and the last build logs.")
        let plan = (1...60).map { i in
            i % 7 == 3 ? "    let note\(i) = \"" + String(repeating: "small segments merge into groups of the target size ", count: 3) + "\""
                : "    let step\(i) = plan.step(\(i), of: partitions)"
        }.joined(separator: "\n")
        addTool(id: "tr1", turn: "R1", name: "Read", kind: "read", summary: "/Users/example/compaction/plan.swift",
                display: ["type": "read", "path": "/Users/example/compaction/plan.swift", "start_line": 1, "end_line": 60, "total_lines": 60],
                output: ["text": plan])
        addTool(id: "tr2", turn: "R1", name: "Read", kind: "read", summary: "/Users/example/logs/build.log",
                display: ["type": "read", "path": "/Users/example/logs/build.log"],
                output: ["content": ["id": Self.toolLogId, "version": "1", "size": Self.toolLog.count, "mime": "text/plain"]])
        addTool(id: "tr3", turn: "R1", name: "Read", kind: "read", summary: "/Users/example/logs/old.log",
                display: ["type": "read", "path": "/Users/example/logs/old.log"],
                output: ["content": ["id": "demo-log-gone", "version": "1", "size": 4096, "mime": "text/plain"]])
        let diff = "@@ -1,0 +1,90 @@\n" + (1...90).map { "+row \($0) of the group table" }.joined(separator: "\n")
        addTool(id: "te1", turn: "R1", name: "Write", kind: "edit", summary: "groups.txt",
                display: ["type": "diff", "files": [["path": "/Users/example/compaction/groups.txt", "op": "modify", "added": 90, "removed": 0,
                                                     "diff": ["text": diff]]]])
        add(id: "ta1", kind: "assistant_message", turn: "R1", text: "The plan merges small segments into groups; the last build wrote every group.")
    }

    /// With `YAHUI_UITEST_DEMO_FILES` (ZeroKitTouchViewerTests): one turn more whose answer links files of the meadow
    /// checkout, one link per line: code at a line, a long table, Markdown, a picture, a file too large to view, one
    /// that reads slowly, one whose first read fails, audio, audio that can't be played, and one that does not exist.
    private func addFileLinks() {
        add(id: "fu1", kind: "user_message", turn: "F1", text: "Where is the level table?")
        let links = [("Store.swift", "Sources/Meadow/Store.swift#L4"), ("Table.swift", "/Users/example/src/meadow/Sources/Meadow/Table.swift#L60"),
                     ("README.md", "README.md"), ("layout.png", "docs/layout.png"), ("dump.log", "docs/dump.log"),
                     ("Slow.swift", "Sources/Meadow/Slow.swift"), ("Flaky.swift", "Sources/Meadow/Flaky.swift"),
                     ("silence.wav", "docs/silence.wav"), ("noise.wav", "docs/noise.wav"), ("Gone.swift", "Sources/Meadow/Gone.swift")]
        add(id: "fa1", kind: "assistant_message", turn: "F1",
            text: "The files:\n\n" + links.map { "- [\($0.0)](\($0.1))" }.joined(separator: "\n"))
        if Self.imageFiles {
            add(id: "pu2", kind: "user_message", turn: "P2", text: "Is the cut done?")
            add(id: "pa2", kind: "assistant_message", turn: "P2",
                text: "The cut is done.\n\n![The full cut, with music](docs/clip.mp4)\n\n![The notes](docs/design.md)\n\n"
                    + "![The first cut, the one before the music was added](docs/first-cut.mp4)")
        }
        guard Self.paths else { return }
        add(id: "pu1", kind: "user_message", turn: "P1", text: "Where did the layout picture and the clip go?")
        add(id: "pa1", kind: "assistant_message", turn: "P1",
            text: "The picture is `docs/layout.png`, the clip docs/clip.mp4; the notes in docs/gone.md are gone.")
    }

    /// With `YAHUI_UITEST_DEMO_PATHS` beside `YAHUI_UITEST_DEMO_FILES` (paths in messages): one turn more whose answer
    /// writes a picture's path as inline code, a video's in prose and a file that does not exist.
    static let paths = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_PATHS"] != nil

    /// With `YAHUI_UITEST_DEMO_IMAGE_FILES` beside `YAHUI_UITEST_DEMO_FILES` (an image names a file): one turn more whose
    /// answer writes a video, a text file and a file that does not exist as Markdown images.
    static let imageFiles = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_IMAGE_FILES"] != nil

    private func addTool(id: String, turn: String, name: String, kind: String, summary: String, display: [String: Any],
                         output: [String: Any]? = nil) {
        var item: [String: Any] = ["kind": "tool_call", "call_id": "call-\(id)", "name": name, "tool_kind": kind, "state": "succeeded",
                                   "summary": summary, "display": display]
        if let output { item["output"] = output }
        let json = String(decoding: (try? JSONSerialization.data(withJSONObject: item)) ?? Data("{}".utf8), as: UTF8.self)
        addRaw(id: id, turn: turn, json: String(json.dropFirst().dropLast()))
    }

    private func addBlocks(id: String, kind: String, turn: String, blocks: [[String: Any]]) {
        let n = order.count + 1
        let body = String(decoding: (try? JSONSerialization.data(withJSONObject: blocks)) ?? Data("[]".utf8), as: UTF8.self)
        items[id] = "{\"id\":\"\(id)\",\"kind\":\"\(kind)\",\"turn_id\":\"\(turn)\",\"position\":\"\(n * 256)\",\"revision\":\"1\","
            + "\"created_at\":\"2026-12-01T10:0\(min(n, 9)):00Z\",\"phase\":\"answer\",\"blocks\":\(body)}"
        order.append(id)
        if !turns.contains(where: { $0.id == turn }) { turns.append((turn, n * 256 - 1)) }
    }

    /// The media turn's pictures, drawn here: a grid of many small segments (before) or of a few large ones (after).
    static func demoImage(_ id: String) -> Data? {
        let few: Bool
        switch id {
        case "demo-img-before": few = false
        case "demo-img-after": few = true
        default: return nil
        }
        let size = CGSize(width: 600, height: 400)
        let format = UIGraphicsImageRendererFormat()
        format.scale = 2
        return UIGraphicsImageRenderer(size: size, format: format).pngData { ctx in
            UIColor(red: 0.93, green: 0.95, blue: 0.98, alpha: 1).setFill()
            ctx.fill(CGRect(origin: .zero, size: size))
            let cols = few ? 3 : 12, rows = few ? 2 : 8
            let gap: CGFloat = few ? 16 : 6
            let w = (size.width - gap * CGFloat(cols + 1)) / CGFloat(cols), h = (size.height - gap * CGFloat(rows + 1)) / CGFloat(rows)
            for r in 0..<rows {
                for c in 0..<cols {
                    UIColor(hue: 0.55 + CGFloat((r * cols + c) % 7) / 35, saturation: 0.55, brightness: 0.85, alpha: 1).setFill()
                    UIBezierPath(roundedRect: CGRect(x: gap + CGFloat(c) * (w + gap), y: gap + CGFloat(r) * (h + gap), width: w, height: h),
                                 cornerRadius: few ? 12 : 4).fill()
                }
            }
        }
    }

    /// With `YAHUI_UITEST_DEMO_LINKS` (HerdrLinkTests): a second turn whose messages hold Herdr addresses: meadow's logs
    /// and bench panes on studio, and one that names no pane.
    static let links = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_LINKS"] != nil

    private func add(id: String, kind: String, turn: String, text: String) {
        let n = order.count + 1
        items[id] = Self.itemJSON(id: id, kind: kind, turn: turn, position: n * 256, revision: "1", text: text, minute: min(n, 9))
        order.append(id)
        if !turns.contains(where: { $0.id == turn }) { turns.append((turn, n * 256 - 1)) }
    }

    private static func itemJSON(id: String, kind: String, turn: String, position: Int, revision: String, text: String, minute: Int = 0) -> String {
        let phase = kind == "assistant_message" ? ",\"phase\":\"answer\"" : ""
        let body = String(decoding: (try? JSONSerialization.data(withJSONObject: [text])) ?? Data(), as: UTF8.self).dropFirst().dropLast()
        return "{\"id\":\"\(id)\",\"kind\":\"\(kind)\",\"turn_id\":\"\(turn)\",\"position\":\"\(position)\",\"revision\":\"\(revision)\","
            + "\"created_at\":\"2026-12-01T10:0\(minute):00Z\"\(phase),\"blocks\":[{\"type\":\"text\",\"body\":{\"text\":\(body)}}]}"
    }

    private func emit(_ s: ConversationSignal) { _ = lock.withLock { continuation }?.yield(s) }

    /// One reader (the session's loop), as the library's handle.
    func next() async -> ConversationSignal? { await iterator?.next() }

    func header() -> ConversationHeaderValue? {
        lock.withLock {
            let sinceJSON = workingSince.map { ",\"since\":\"\($0)\"" } ?? ""
            let startedJSON = workingSince.map { ",\"started_at\":\"\($0)\"" } ?? ""
            let turnsJSON = "[" + turns.map { t in
                t.id == runningTurn ? "{\"id\":\"\(t.id)\",\"position\":\"\(t.position)\",\"revision\":\"\(revision)\",\"state\":\"running\"\(startedJSON)}"
                    : "{\"id\":\"\(t.id)\",\"position\":\"\(t.position)\",\"revision\":\"1\",\"state\":\"ended\",\"outcome\":\"completed\",\"duration_ms\":4000}"
            }.joined(separator: ",") + "]"
            return ConversationHeaderValue(
                conversationId: conversationId, agentKind: "claude", generation: generation, revision: "\(revision)",
                title: conversationId == Self.subagentId ? "Review the compaction plan" : "Index build",
                activity: working ? "working" : "idle", hasMore: !held.isEmpty, itemCount: order.count,
                conversationJSON: "{\"id\":\"\(conversationId)\",\"agent\":{\"kind\":\"claude\"},\"generation\":\"\(generation)\"}", turnsJSON: turnsJSON,
                infoJSON: "{\"cwd\":\"/Users/example/src/kingfish\",\"settings\":[{\"category\":\"model\",\"value\":\"\(model)\"},{\"category\":\"effort\",\"value\":\"\(effort)\"}],"
                    + "\"context\":{\"used_tokens\":52000,\"window_tokens\":200000}}",
                liveJSON: "{\"activity\":{\"state\":\"\(working ? "working" : "idle")\"\(sinceJSON)\(kept ? ",\"freshness\":\"stale\"" : "")},\"requests\":[\(requests.map(\.json).joined(separator: ","))],\"queue\":\(Self.queue ? Self.queueJSON : "[]"),\"schedules\":[],\"settings\":[],"
                    + "\"tasks\":\(conversationId == Self.id && Self.long ? Self.tasksJSON : "[]")}",
                capabilitiesJSON: capabilitiesJSON(), kept: kept)
        }
    }

    /// Stop only while it works, as a source says it (03.03 §7.3); every intent waits while a prompt holds the
    /// write gate. Under `lock`.
    private func capabilitiesJSON() -> String {
        if kept {
            return "{\"available\":[],\"unavailable\":{\"prompt.submit\":\"unreachable\",\"agent.interrupt\":\"unreachable\",\"setting.set\":\"unreachable\",\"request.answer\":\"unreachable\"}}"
        }
        if !requests.isEmpty {
            return "{\"available\":[\"request.answer\",\"setting.set\"],\"unavailable\":{\"prompt.submit\":\"request_pending\",\"agent.interrupt\":\"not_working\"}}"
        }
        if let gate = box.first(where: { $0.kind == "prompt.submit" && $0.receipt == "pending" })?.commandId {
            return "{\"available\":[],\"unavailable\":{\"prompt.submit\":\"input_busy\",\"agent.interrupt\":\"input_busy\",\"setting.set\":\"input_busy\"},"
                + "\"gate_command\":\"\(gate)\"}"
        }
        return working
            ? "{\"available\":[\"prompt.submit\",\"agent.interrupt\",\"setting.set\"],\"unavailable\":{}}"
            : "{\"available\":[\"prompt.submit\",\"setting.set\"],\"unavailable\":{\"agent.interrupt\":\"not_working\"}}"
    }

    /// The long demo's tasks: a sub-agent that runs (started four minutes before the demo first showed it), a
    /// background shell that finished, launched by the transcript's Read call (`lt1`), and one that failed. With
    /// `YAHUI_UITEST_DEMO_TASKS_DONE` the sub-agent has finished too.
    static let tasksJSON = "["
        + "{\"id\":\"task-review\",\"kind\":\"subagent\",\"title\":\"Review the compaction plan\","
        + (tasksDone ? "\"state\":\"completed\",\"duration_ms\":250000,"
            : "\"state\":\"running\",\"started_at\":\"\(ISO8601DateFormatter().string(from: Date().addingTimeInterval(-240)))\",")
        + "\"child_conversation\":\"\(subagentId)\"},"
        + "{\"id\":\"task-bench\",\"kind\":\"background_shell\",\"title\":\"Benchmark the grouping on machine-a\","
        + "\"state\":\"completed\",\"duration_ms\":125000,\"launched_by\":\"lt1\"},"
        + "{\"id\":\"task-lint\",\"kind\":\"background_shell\",\"title\":\"Lint the compaction module\","
        + "\"state\":\"failed\",\"duration_ms\":8000}]"
    static let tasksDone = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_TASKS_DONE"] != nil

    func itemStamps() -> [String: ItemStampValue] {
        lock.withLock { Dictionary(uniqueKeysWithValues: order.map { ($0, ItemStampValue(revision: stamps[$0] ?? "1")) }) }
    }
    func items(ids: [String]) -> [String] { lock.withLock { ids.compactMap { items[$0] } } }
    func loadEarlier(limit: UInt32?) async throws -> Int {
        lock.withLock {
            let loaded = held
            held = []
            for (id, json) in loaded { items[id] = json }
            order.insert(contentsOf: loaded.map(\.id), at: 0)
            if !loaded.isEmpty { turns.insert(("E", 0), at: 0); revision += 1 }
            return loaded.count
        }
    }
    func readContent(id: String, version: String, size: UInt64, offset: UInt64, maxBytes: UInt64) async throws -> ContentChunkValue {
        // The plan that never arrives: the read stays in flight.
        if id == "plan-slow" { try await Task.sleep(for: .seconds(3600)) }
        if let png = Self.demoImage(id) { return ContentChunkValue(data: png, nextOffset: UInt64(png.count), eof: true, size: UInt64(png.count)) }
        // The log in small parts, each after a short wait.
        if id == Self.toolLogId {
            try await Task.sleep(for: .milliseconds(150))
            let log = Self.toolLog, start = Int(min(offset, UInt64(log.count)))
            let end = min(log.count, start + min(Self.toolLogPart, Int(maxBytes)))
            return ContentChunkValue(data: log.subdata(in: start..<end), nextOffset: UInt64(end), eof: end == log.count, size: UInt64(log.count))
        }
        throw ChatSendError(code: "not_found", message: "")
    }
    func outbox() -> [OutboxEntryValue] { lock.withLock { box } }

    func sendPrompt(_ text: String) async throws -> SentValue { try await sendPrompt(text, attachments: []) }

    func sendPrompt(_ text: String, attachments: [String]) async throws -> SentValue {
        let id: String = lock.withLock { seq += 1; return "c\(seq)" }
        let lower = text.lowercased()
        if lower.contains("refuse") {
            return SentValue(commandId: id, receipt: "refused", reason: "draft_present")
        }
        let receipt = lower.contains("unknown") ? "unknown" : "pending"
        if Self.turn && receipt == "pending" {
            lock.withLock {
                box.append(OutboxEntryValue(commandId: id, kind: "prompt.submit", text: text, receipt: receipt))
                revision += 1
            }
            emit(.outbox)
            emit(.patched)
            let start = ContinuousClock.now
            Task { [weak self] in await self?.runTurn(id, text, from: start) }
            try? await Task.sleep(until: start.advanced(by: .seconds(Self.turnSteps.receipt)), clock: .continuous)
            return SentValue(commandId: id, receipt: receipt)
        }
        lock.withLock {
            box.append(OutboxEntryValue(commandId: id, kind: "prompt.submit", text: text, receipt: receipt))
            revision += 1
        }
        emit(.outbox)
        emit(.patched)
        if receipt == "pending" {
            Task { [weak self] in
                try? await Task.sleep(for: Self.delivery)
                self?.deliver(id, text)
            }
        }
        return SentValue(commandId: id, receipt: receipt)
    }

    private func deliver(_ id: String, _ text: String) {
        lock.withLock {
            guard let i = box.firstIndex(where: { $0.commandId == id }) else { return }
            box[i].receipt = "delivered"
            add(id: "u-\(id)", kind: "user_message", turn: "T-\(id)", text: text)
            if Self.answers { working = true }
            revision += 1
        }
        emit(.outbox)
        emit(.patched)
        guard Self.answers else { return }
        Task { [weak self] in
            try? await Task.sleep(for: Self.answerTime)
            self?.answer(id)
        }
    }

    /// With `YAHUI_UITEST_DEMO_TURN` (ZeroKitComposerTests): a prompt goes as a source takes it, each event in a push
    /// of its own (`turnSteps`, seconds from the send): its entry pending at once, then the receipt (pending), the entry
    /// delivered, the live state working well after it (the waiting line comes between), the record's message with
    /// its turn running, the entry let go; then the answer grows a part at a time (`turnAnswer`, every 0.25 s) and the
    /// turn ends. With `YAHUI_UITEST_DEMO_RESET`
    /// the record's message comes with a new generation: the refresh resets the view.
    static let turn = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_TURN"] != nil
    static let resets = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_RESET"] != nil
    static let turnSteps = (receipt: 0.25, delivered: 0.3, working: 1.5, recorded: 1.6, letGo: 1.8, answer: 4.0)
    static let turnAnswer = ["Done.", " The sealed segments were kept,", " so the build read only the new ones.",
                             "\n\nThe old segments stay until the grace period ends.", " A failed run falls back to them."]

    private func runTurn(_ id: String, _ text: String, from start: ContinuousClock.Instant) async {
        func at(_ t: Double) async { try? await Task.sleep(until: start.advanced(by: .seconds(t)), clock: .continuous) }
        let s = Self.turnSteps, turn = "T-\(id)"
        await at(s.delivered)
        lock.withLock {
            if let i = box.firstIndex(where: { $0.commandId == id }) { box[i].receipt = "delivered" }
            revision += 1
        }
        emit(.outbox)
        emit(.patched)
        await at(s.working)
        lock.withLock { working = true; workingSince = ISO8601DateFormatter().string(from: Date()); revision += 1 }
        emit(.patched)
        await at(s.recorded)
        lock.withLock {
            add(id: "u-\(id)", kind: "user_message", turn: turn, text: text)
            runningTurn = turn
            if Self.resets { generation = "g-\(id)" }
            revision += 1
        }
        emit(.patched)
        await at(s.letGo)
        lock.withLock { box.removeAll { $0.commandId == id } }
        emit(.outbox)
        let answer = "a-\(id)"
        var body = ""
        var position = 0
        for (k, part) in Self.turnAnswer.enumerated() {
            await at(s.answer + Double(k) * 0.25)
            body += part
            let shown = body
            lock.withLock {
                if k == 0 {
                    add(id: answer, kind: "assistant_message", turn: turn, text: shown)
                    position = order.count * 256
                } else {
                    items[answer] = Self.itemJSON(id: answer, kind: "assistant_message", turn: turn, position: position, revision: "\(k + 1)", text: shown)
                    stamps[answer] = "\(k + 1)"
                }
                revision += 1
            }
            emit(.patched)
        }
        await at(s.answer + Double(Self.turnAnswer.count) * 0.25)
        lock.withLock { working = false; runningTurn = nil; workingSince = nil; revision += 1 }
        emit(.patched)
    }

    /// With `YAHUI_UITEST_DEMO_ANSWER` (ZeroKitComposerTests): a delivered prompt starts the agent working, and
    /// `answerTime` later its answer ends the turn.
    static let answers = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_ANSWER"] != nil
    static let answerTime: Duration = .seconds(3)
    static let answerText = "Done. The sealed segments were kept, so the build read only the new ones."

    private func answer(_ id: String) {
        lock.withLock {
            add(id: "a-\(id)", kind: "assistant_message", turn: "T-\(id)", text: Self.answerText)
            working = false
            revision += 1
        }
        emit(.patched)
    }

    func stop() async throws -> SentValue {
        lock.withLock { working = false; revision += 1 }
        emit(.patched)
        return SentValue(commandId: "stop", receipt: "delivered")
    }
    func steer() async throws -> SentValue { throw ChatSendError(code: "not_supported", message: "") }
    func answer(requestId: String, optionId: String, text: String?, answers: [QuestionAnswerValue]) async throws -> SentValue {
        guard lock.withLock({ requests.contains { $0.id == requestId } }) else { throw ChatSendError(code: "not_supported", message: "") }
        if optionId == "refuse" { return SentValue(commandId: "a", receipt: "refused", reason: "request_changed") }
        let record: [String: Any] = ["request": requestId, "option": optionId, "text": text as Any? ?? NSNull(),
                                     "answers": answers.map { a -> [String: Any] in ["question": a.questionId, "options": a.optionIds, "text": a.text as Any? ?? NSNull()] }]
        if let dir = ProcessInfo.processInfo.environment["YAHUI_CTL"], let data = try? JSONSerialization.data(withJSONObject: record, options: .sortedKeys) {
            try? data.write(to: URL(fileURLWithPath: dir).appendingPathComponent("answer.out"))
        }
        if requestId == "sticky" { return SentValue(commandId: "a", receipt: "delivered") }
        lock.withLock { requests.removeAll { $0.id == requestId }; revision += 1 }
        emit(.patched)
        return SentValue(commandId: "a", receipt: "delivered")
    }
    func check(commandId: String) async throws {}
    func resolve(commandId: String) async throws {
        lock.withLock { box.removeAll { $0.commandId == commandId } }
        emit(.outbox)
    }
    func dismiss(commandId: String) {
        lock.withLock { box.removeAll { $0.commandId == commandId } }
        emit(.outbox)
    }
    func close() { lock.withLock { continuation?.finish(); continuation = nil } }

    /// The long demo's further commands: more than the `/` list shows at once, a project command that takes an
    /// argument, one that moves the agent to a new session, one answered in the terminal, and a skill.
    static let moreCommands = ","
        + "{\"text\":\"/clear\",\"origin\":\"builtin\",\"description\":\"Start again with an empty context\"},"
        + "{\"text\":\"/new\",\"behavior\":\"session_change\",\"origin\":\"builtin\",\"description\":\"Start a new session\"},"
        + "{\"text\":\"/status\",\"origin\":\"builtin\",\"description\":\"Show the session's state\"},"
        + "{\"text\":\"/doctor\",\"behavior\":\"terminal_answer\",\"origin\":\"builtin\",\"description\":\"Check the installation\"},"
        + "{\"text\":\"/help\",\"origin\":\"builtin\",\"description\":\"List the commands\"},"
        + "{\"text\":\"/review-plan\",\"origin\":\"project\",\"argument_hint\":\"[partition]\",\"description\":\"Review a compaction plan\"},"
        + "{\"text\":\"/tidy-imports\",\"origin\":\"skill\",\"description\":\"Sort and group the imports\"}"

    /// With `YAHUI_UITEST_DEMO_FAMILY` the models' labels lead with their family's name ("Claude Opus 5.5").
    static let family = ProcessInfo.processInfo.environment["YAHUI_UITEST_DEMO_FAMILY"] != nil ? "Claude " : ""

    func commandsJSON() async throws -> String {
        "{\"agent\":\"claude\",\"commands\":["
            + "{\"text\":\"/compact\",\"origin\":\"builtin\",\"description\":\"Compact the conversation\"},"
            + "{\"text\":\"/context\",\"origin\":\"builtin\",\"description\":\"Show the context window\"},"
            + "{\"text\":\"/model\",\"behavior\":\"picker\",\"origin\":\"builtin\",\"description\":\"Choose the model\"}"
            + (Self.long ? Self.moreCommands : "") + "],"
            + "\"settings\":["
            + "{\"category\":\"model\",\"switch\":\"command\",\"terminal_command\":\"/model\",\"options\":["
            + "{\"value\":\"opus\",\"label\":\"\(Self.family)Opus 5.5\",\"description\":\"For complex work and everyday tasks\"},"
            + "{\"value\":\"sonnet\",\"label\":\"\(Self.family)Sonnet 5.5\",\"description\":\"Most efficient for simpler tasks\"},"
            + "{\"value\":\"haiku\",\"label\":\"\(Self.family)Haiku 5.5\"}]},"
            + "{\"category\":\"effort\",\"switch\":\"command\",\"options\":["
            + "{\"value\":\"low\",\"label\":\"Low\"},{\"value\":\"medium\",\"label\":\"Medium\"},{\"value\":\"high\",\"label\":\"High\"}]}],"
            + "\"notes\":[]}"
    }

    func setSetting(category: String, value: String) async throws -> SentValue {
        try? await Task.sleep(for: .milliseconds(600))
        lock.withLock {
            if category == "model" { model = value } else if category == "effort" { effort = value }
            revision += 1
        }
        emit(.patched)
        return SentValue(commandId: "set-\(category)-\(value)", receipt: "delivered", resultJSON: "{\"confirmed\":true,\"observed\":\"\(value)\",\"from\":\"screen\"}")
    }

    func attachmentPolicy() -> AttachmentPolicy? { AttachmentPolicy(maxBytes: 10 * 1024 * 1024, maxCount: 4) }
    func attachBytes(name: String, data: Data) throws -> any AttachmentUpload { DemoUpload(name: name, size: UInt64(data.count)) }
}

/// An upload that is ready at once.
private final class DemoUpload: AttachmentUpload, @unchecked Sendable {
    let name: String
    let size: UInt64
    private var done = false
    init(name: String, size: UInt64) { self.name = name; self.size = size }
    private var ready: AttachmentProgress {
        AttachmentProgress(name: name, size: size, sent: size,
                           state: .ready(AttachmentInfo(id: "att-\(name)", kind: "upload", name: name, size: size, mime: nil, path: "/tmp/\(name)")))
    }
    func progress() -> AttachmentProgress { AttachmentProgress(name: name, size: size, sent: 0, state: .uploading) }
    func next() async -> AttachmentProgress? {
        if done { return nil }
        done = true
        try? await Task.sleep(for: .milliseconds(300))
        return ready
    }
    func cancel() {}
}
#endif
