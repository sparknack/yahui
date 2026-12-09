import AppState
import Foundation
import Observation

/// The iPhone's sub-agent sheet: a sub-agent opened from a chat is shown in a
/// native sheet with its own chat page, not in the page's side view. One stack: a sub-agent opened
/// from inside the sheet (a nested one) is pushed and the sheet's back button pops it.
@MainActor @Observable public final class SubagentSheets {
    public static let shared = SubagentSheets()

    public struct Entry: Hashable, Identifiable, Sendable {
        public var machineId: String
        /// The pane whose chat opened the sheet (its agent's name and mark, its settings).
        public var parentPaneId: String
        public var conversationId: String
        public var title: String
        /// The task's state as the parent knows it: pending, running, completed, failed, … (nil: unknown).
        public var state: String?
        public var id: String { conversationId }
        /// The pseudo pane of its chat page (kept, so reopening returns to its reading position).
        public var paneKey: String { SubagentSheets.panePrefix + conversationId }
    }

    /// The pseudo panes of the sheets' chat pages start with it.
    nonisolated static let panePrefix = "sub:"

    public var stack: [Entry] = []
    /// The page that opened the first one (told when the sheet closes).
    @ObservationIgnored weak var opener: ChatWebController?
    @ObservationIgnored private var sessions: [String: ChatSession] = [:]
    /// Why a sheet's conversation could not be watched (its page says so instead of loading forever).
    @ObservationIgnored private var failures: [String: String] = [:]

    public var isShown: Bool { !stack.isEmpty }
    /// The tasks sheet of the message box is up: the sub-agents opened from it are pushed inside it (its own
    /// navigation stack follows `stack`), not shown in a sheet of their own.
    public var inTasks = false

    /// Why `e`'s conversation could not be watched (nil: it is watched, or not tried yet).
    public func failure(_ e: Entry) -> String? { failures[e.conversationId] }

    static func reason(_ error: any Error) -> String {
        if let e = error as? ChatSendError { return e.message.isEmpty ? e.code : e.message }
        return String(describing: error)
    }

    func open(_ e: Entry, from page: ChatWebController) {
        if stack.isEmpty { opener = page }
        if let i = stack.firstIndex(where: { $0.conversationId == e.conversationId }) {
            stack.removeSubrange((i + 1)...)
            stack[i].state = e.state ?? stack[i].state
            return
        }
        stack.append(e)
    }

    func setState(_ conversationId: String, _ state: String?) {
        if let i = stack.firstIndex(where: { $0.conversationId == conversationId }) { stack[i].state = state }
    }

    /// The watch of a sheet's conversation (made when first shown, ended when the sheet closes).
    public func session(_ e: Entry, model: AppModel) -> ChatSession? {
        if let s = sessions[e.conversationId] { return s }
        guard let client = model.client else {
            failures[e.conversationId] = "Not connected to the machine"
            return nil
        }
        let h: any ConversationHandle
        do { h = try client.watchConversation(machineId: e.machineId, conversationId: e.conversationId) } catch {
            failures[e.conversationId] = Self.reason(error)
            return nil
        }
        failures[e.conversationId] = nil
        let s = ChatSession(machineId: e.machineId, conversationId: e.conversationId, handle: h)
        sessions[e.conversationId] = s
        return s
    }

    /// The levels popped by the back button: their watches end.
    public func trim(to ids: [String]) {
        let keep = Set(ids)
        stack.removeAll { !keep.contains($0.conversationId) }
        for (k, s) in sessions where !keep.contains(k) { s.close(); sessions.removeValue(forKey: k) }
        failures = failures.filter { keep.contains($0.key) }
    }

    /// The sheet closed (Done, a swipe down): every watch ends; the pages stay, so reopening a
    /// sub-agent returns to where its page was.
    public func closeAll() {
        let first = stack.first?.conversationId
        stack = []
        for s in sessions.values { s.close() }
        sessions = [:]
        failures = [:]
        if let first { opener?.call("yahuiChat.sheetClosed(\(ChatWebController.js(first)))") }
        opener = nil
    }

    /// The meta of a sheet's page: its parent pane's, read-only, no composer.
    public static func metaJSON(_ e: Entry, model: AppModel) -> String {
        ChatMeta.json(model: model, machineId: e.machineId, paneId: e.parentPaneId,
                      extra: ["subagentSheet": true, "subagentState": e.state ?? NSNull(), "readOnly": true, "canOpenTerminal": false,
                              "dismissedTasks": [String]()])
    }

    /// The status chip's words.
    public static func stateText(_ s: String?) -> String? {
        switch s {
        case "pending": "Starting"
        case "running": "Running"
        case "waiting": "Waiting for you"
        case "completed": "Done"
        case "failed": "Failed"
        case "interrupted": "Interrupted"
        case "stopped": "Stopped"
        default: nil
        }
    }
}
