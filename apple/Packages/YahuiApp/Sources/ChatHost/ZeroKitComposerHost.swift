import AppState
import Foundation

/// What the touch message box's composer model takes from the app besides the conversation: the machine's home,
/// the draft's attachments (whose they are, the box's chips, the pickers, a notice for a refused drop, those of a
/// message taken back), the dismissed tasks, the names of the calls that launched tasks, and the sub-agent sheet a
/// task row or a sub-agent's row in the conversation opens.
extension ZeroKitChatController: SubagentSheetOpener {
    /// Called as the chat's view is updated; the closures are set once.
    func hostComposer() {
        let home = model?.catalog.catalog(machineId)?.home
        if composer.home != home { composer.home = home }
        // The draft's key, as the chat store keeps the draft: the conversation's, the pane's while it shows none.
        composer.attachScope(machineId: machineId, draftKey: "\(machineId)/\(session?.conversationId ?? paneId)")
        guard composer.onOpenTask == nil else { return }
        composer.launchName = { [weak self] id in
            guard let self, case .toolCall(let call)? = self.timeline.itemsById[id]?.kind else { return nil }
            return call.summary.isEmpty ? call.name : call.summary
        }
        composer.onOpenTask = { [weak self] child, title, state in self?.openSubagentSheet(child, title: title, state: state) }
        // A sub-agent's row or Open in the conversation: its sheet, with the state its task has.
        onOpenSubagent = { [weak self] child, title in
            guard let self else { return }
            self.openSubagentSheet(child, title: title, state: self.timeline.header.tasks.first { $0.childConversationId == child }?.state)
        }
        composer.onTaskState = { child, state in SubagentSheets.shared.setState(child, state) }
        composer.onDismissTasks = { [weak self] keys in
            guard let self, let model = self.model, let conversation = self.session?.conversationId else { return }
            model.chats.dismissTasks(keys, machineId: self.machineId, conversationId: conversation)
        }
        composer.onJumpToTask = { [weak self] id in self?.handleLiveAction(.jumpToTask(id)) }
        composer.taskJumps = { [weak self] id in
            guard let self, let t = self.timeline.header.tasks.first(where: { $0.id == id }) else { return false }
            return self.liveJumpTarget(t) != nil
        }
        composer.dismissedOf = { [weak self] in
            guard let self, let model = self.model, let conversation = self.session?.conversationId else { return [] }
            return model.chats.dismissedTasks(machineId: self.machineId, conversationId: conversation)
        }
        composer.onFiles = { [weak self] chips in self?.composerLink.setFiles(chips) }
        composer.onNotice = { [weak self] text in
            guard let self, let model = self.model else { return }
            _ = model.commands.toasts.show(.error, text, key: "attach-refused:\(self.paneId)")
        }
        #if os(iOS)
        composer.onPick = { [weak self] source in
            AttachmentPickers.pick(source) { name, mime, data in self?.composer.addFile(name: name, mime: mime, data: data) }
        }
        // A held message taken back to edit: its text and its attachments go to the box.
        if onTakeBackToComposer == nil {
            onTakeBackToComposer = { [weak self] texts, attachmentIds in self?.composer.takeBack(texts, attachments: attachmentIds) }
        }
        #endif
    }

    /// The sub-agent's sheet; inside a sheet (this chat is a sub-agent's), pushed onto it.
    private func openSubagentSheet(_ child: String, title: String, state: String?) {
        let parent = SubagentSheets.shared.stack.first?.parentPaneId ?? paneId
        SubagentSheets.shared.open(.init(machineId: machineId, parentPaneId: parent, conversationId: child, title: title, state: state),
                                   from: self)
    }

    func subagentSheetClosed(_ conversationId: String) { composer.taskSheetClosed() }

    #if os(iOS)
    /// The message box takes the keyboard once its pane is the focused one (`ComposerBoxView.focusedPane`): the focus
    /// moved to this chat's plate while the keyboard was in use.
    public func focusComposer() { composerLink.requestFocus() }
    #endif
}
