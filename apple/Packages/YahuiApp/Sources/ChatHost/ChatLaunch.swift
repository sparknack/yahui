import AppState
import Foundation

// Starting an agent in the pane's terminal (protocol/agent-launch.md), the
// chat page's side (the contract at the top of chat.js): the host pushes the
// terminal's launch, the page answers its ask and sends the first message;
// the host adds the terminal and submits through the generic submit. Every
// name of the contract is here.

@MainActor enum ChatLaunchContract {
    /// host → page: `Terminal.launch` as on the wire, or null once the terminal has none.
    static func setLaunch(_ json: String?) -> String { "yahuiChat.setLaunch(\(json ?? "null"))" }
    /// page → host: an option of the ask card `{launch_id, request_id, option_id}`; answered with `answerResult`.
    static let answer = "launchAnswer"
    /// page → host: the first waiting message while ready `{launch_id, text, id, force?}`; answered with
    /// `launchSendResult`. `force`: Send anyway (03.03 §9), also while the launch needs the terminal with `overridable`.
    static let send = "launchSend"
    /// page → host: Unblock on a message whose `launch.send` outcome is unknown `{commandId}`: `command.resolve`.
    static let resolve = "launchResolve"
    static func answerResult(_ fields: [String: Any]) -> String { "yahuiChat.answerResult(\(ChatWebController.jsonAny(fields)))" }
    static func sendResult(_ fields: [String: Any]) -> String { "yahuiChat.launchSendResult(\(ChatWebController.jsonAny(fields)))" }
}

extension ChatWebController {
    /// The page's launch messages; false when `type` is not one.
    func receiveLaunch(_ type: String, _ m: [String: Any]) -> Bool {
        switch type {
        case ChatLaunchContract.answer:
            guard let model, let launchId = m["launch_id"] as? String, let rid = m["request_id"] as? String,
                  let oid = m["option_id"] as? String else { return true }
            let input: [String: JSONValue] = ["launch_id": .string(launchId), "request_id": .string(rid), "option_id": .string(oid)]
            let reply: @MainActor (AgentLaunchReceiptFields) -> Void = { [weak self] r in
                self?.call(ChatLaunchContract.answerResult(r.fields(["requestId": rid, "optionId": oid])))
            }
            let mid = machineId, pid = paneId
            // Traced (`launch.answer`): until the launch left `asking` (the model's catalog decides).
            let trace = traceBegin("launch.answer")
            Task { @MainActor in
                // Pending: the page keeps the answer in flight until the followed outcome comes.
                let r = await TraceScope.$id.withValue(trace) {
                    await model.submitLaunchCommand("launch.answer", machineId: mid, paneId: pid, input: input,
                                                    done: { reply(.init($0)) })
                }
                model.traces.pageAnswered(trace, refused: r.receipt == "refused" ? r.reason ?? "refused" : nil)
                reply(.init(r))
            }
        case ChatLaunchContract.send:
            guard let model, let launchId = m["launch_id"] as? String, let text = m["text"] as? String,
                  let id = m["id"] as? String else { return true }
            var input: [String: JSONValue] = ["launch_id": .string(launchId), "text": .string(text)]
            if m["force"] as? Bool == true { input["force"] = .bool(true) }
            let reply: @MainActor (AgentLaunchReceiptFields) -> Void = { [weak self] r in
                self?.call(ChatLaunchContract.sendResult(r.fields(["id": id])))
            }
            let mid = machineId, pid = paneId
            Task { @MainActor in
                // A followed outcome is `unknown` to the page now, and answered again once it resolves.
                let r = await model.submitLaunchCommand("launch.send", machineId: mid, paneId: pid, input: input,
                                                        done: { reply(.init($0)) })
                reply(.init(r, pendingAs: "unknown"))
            }
        case ChatLaunchContract.resolve:
            // The source holds the terminal's input until the command is resolved; nothing is resent.
            guard let model, let id = m["commandId"] as? String else { return true }
            let mid = machineId
            // Traced (`command.unblock`): a launch's command frees the gate once resolved.
            let trace = model.traces.pageBegin("command.unblock", page: traceKey, machineId: mid, paneId: paneId, subject: id)
            Task { @MainActor in
                let error = await TraceScope.$id.withValue(trace) { await model.resolveLaunchCommand(machineId: mid, commandId: id) }
                model.traces.unblockAnswered(trace, error: error, capabilitiesJSON: nil)
            }
        default: return false
        }
        return true
    }
}

/// A launch command's receipt as the page's result fields.
struct AgentLaunchReceiptFields {
    let receipt: AppModel.LaunchReceipt
    var pendingAs: String?

    init(_ r: AppModel.LaunchReceipt, pendingAs: String? = nil) { receipt = r; self.pendingAs = pendingAs }

    func fields(_ base: [String: Any]) -> [String: Any] {
        var f = base
        f["receipt"] = receipt.receipt == "pending" ? (pendingAs ?? "pending") : receipt.receipt
        if let c = receipt.commandId { f["commandId"] = c }
        if let r = receipt.reason { f["reason"] = r }
        if let m = receipt.message { f["message"] = m }
        if receipt.receipt == "refused" && receipt.overridable { f["overridable"] = true }
        if receipt.receipt == "refused", let d = receipt.diagnosis { f["diagnosis"] = d.page }
        return f
    }
}
