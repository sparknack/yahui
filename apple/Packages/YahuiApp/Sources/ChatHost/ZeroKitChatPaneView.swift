#if os(macOS)
import AppKit
import AppState
import DesignSystem
import SwiftUI
import UniformTypeIdentifiers
import ZeroKitMac

/// SwiftUI bridge mounting `ZeroKitChatContainerView` inside a Yahui pane plate.
public struct ZeroKitChatCanvasRepresentable: NSViewRepresentable {
    let controller: ZeroKitChatController
    let session: ChatSession?
    let launchJSON: String?
    let theme: Theme
    let messageWidth: MessageWidth
    let zoomPercent: Int
    let settings: ZeroKitChatSettings
    let showFrameRate: Bool
    let contextMenu: (@MainActor () -> [NSMenuItem])?

    public func makeNSView(context: Context) -> ZeroKitChatContainerView {
        let container = try! ZeroKitChatContainerView(controller: controller)
        controller.canvasClaims.claim(container)
        return container
    }

    public func updateNSView(_ container: ZeroKitChatContainerView, context: Context) {
        if let old = container.canvasView.controller as? ZeroKitChatController, old !== controller {
            old.canvasClaims.release(container)
            container.canvasView.controller = controller
            controller.canvasClaims.claim(container)
        }
        let appearanceChanged = controller.theme.id != theme.id
            || controller.messageWidth != messageWidth
            || controller.zoomPercent != zoomPercent
            || controller.showFrameRate != showFrameRate
        controller.theme = theme
        controller.messageWidth = messageWidth
        controller.zoomPercent = zoomPercent
        controller.showFrameRate = showFrameRate
        controller.paneMenu = contextMenu
        container.canvasView.isLightMode = (theme.appearance == .light)
        controller.attach(session: session, launchJSON: launchJSON)
        let settingsChanged = settings.apply(to: controller)
        if appearanceChanged || settingsChanged {
            controller.requestRender()
        }
    }

    public static func dismantleNSView(_ container: ZeroKitChatContainerView, coordinator: ()) {
        (container.canvasView.controller as? ZeroKitChatController)?.canvasClaims.release(container)
    }
}

/// Experimental ZeroKit Metal chat pane: ZeroKit Metal transcript above + native
/// SwiftUI composer below with full attachment, command, setting, and context parity.
public struct ZeroKitChatPaneContent: View {
    let model: AppModel
    let machineId: String
    let paneId: String
    let session: ChatSession?
    let launchJSON: String?
    let focused: Bool
    let automaticallyHideComposer: Bool
    let contextMenu: (@MainActor () -> [NSMenuItem])?
    let onActivatePane: (() -> Void)?

    @State private var headerState = ZeroKitChatTimeline.HeaderState()
    @State private var outbox: [OutboxEntryValue] = []
    @State private var composerState = ComposerState(mode: "send", canSend: false)
    @State private var draftText = ""
    @State private var composerHeight: CGFloat = 22
    /// The height of the chat and its message box: the request dock takes a share of it at most.
    @State private var paneHeight: CGFloat = 0
    @State private var cursorUTF16Offset: Int = 0
    @State private var sendError: String?
    @State private var sending = false
    /// Its last send as Stop sees it (`ComposerPrimaryButton.canInterrupt`), and the task that waits for its receipt.
    @State private var ownSend: ComposerPrimaryButton.OwnSend?
    @State private var sendTask: Task<Void, Never>?
    @State private var mediaModal: (items: [ZeroKitMediaModalItem], index: Int)?

    @State private var attachmentManager = ZeroKitAttachmentManager()
    @State private var mentionCompleter = ZeroKitMentionCompleter()
    @State private var breakdownModel = ZeroKitContextBreakdownModel()
    @State private var commandCatalog: ZeroKitCommandCatalog?
    @State private var commandsLoading = false
    @State private var slashClosedFor: String?
    @State private var mentionClosedFor: String?
    @State private var popupSelectionIndex: Int = 0
    /// The model or effort option the pointer is on.
    @State private var hoveredPopupRow: String?
    /// The pointer over the `/` or `@` popup.
    @State private var popupPointer = ZeroKitPopupSelection.Pointer()
    @State private var activeChipPopover: String?
    @State private var chipFilterQuery: String = ""
    @State private var settingBusyCategory: String?
    /// The launch the chips and the attach control stand on (`ZeroKitLaunchHold`).
    @State private var launchHold = ZeroKitLaunchHold()
    @State private var showContextPopover = false
    @State private var showLinksPopover = false
    @State private var queuedSendAfterUpload = false
    /// Send anyway asked, waiting for the user's yes (the question shown above the box).
    @State private var anywayAsk: ZeroKitAnywayAsk?
    /// The refusal `sendError` says, when it may be sent anyway: its words and its reason.
    @State private var overridableRefusal: (text: String, reason: String?)?
    @State private var verifyingSession = false
    @State private var verifyNote: String?
    @State private var isDropTargeted = false
    @State private var subagentPanel: ZeroKitSubagentPanelState?
    @State private var isFindBarVisible = false
    @State private var findQuery = ""
    @State private var findCurrent = 0
    @State private var findTotal = 0
    @FocusState private var isFindFieldFocused: Bool

    @Environment(\.theme) private var theme

    public init(
        model: AppModel,
        machineId: String,
        paneId: String,
        session: ChatSession?,
        launchJSON: String? = nil,
        focused: Bool,
        automaticallyHideComposer: Bool = false,
        contextMenu: (@MainActor () -> [NSMenuItem])? = nil,
        onActivatePane: (() -> Void)? = nil
    ) {
        self.model = model
        self.machineId = machineId
        self.paneId = paneId
        self.session = session
        self.launchJSON = launchJSON
        self.focused = focused
        self.automaticallyHideComposer = automaticallyHideComposer
        self.contextMenu = contextMenu
        self.onActivatePane = onActivatePane
    }

    private var controller: ZeroKitChatController {
        ZeroKitChatRegistry.shared.controller(machineId: machineId, paneId: paneId, model: model)
    }

    private var draftKey: String {
        if let conv = session?.conversationId {
            return "\(machineId)/\(conv)"
        }
        return "\(machineId)/\(paneId)"
    }

    private var workspaceId: String? {
        model.catalog.catalog(machineId)?.pane(paneId)?.workspaceId
    }

    /// The composer is hidden: by the automatic rule ("Hide input of muted panes" and the like) or by the user
    /// (Pane menu › Show or Hide Composer, kept per pane in the chat store).
    private var composerHidden: Bool {
        automaticallyHideComposer || model.chats.composerHidden(machineId: machineId, paneId: paneId)
    }

    private var boxMaxWidth: CGFloat? {
        let zoom = CGFloat(max(70, min(200, model.preferences.chatZoomPercent))) / 100.0
        return ChatColumn.boxMaxWidth(model.preferences.messageWidth, zoom: zoom)
    }

    /// The pane's launch, else the ready launch it handed over to the conversation (until its own settings show).
    private var chipLaunch: ZeroKitLaunch? { launchHold.standing(ZeroKitLaunch.parse(launchJSON)) }

    private var agentDisplayName: String {
        headerState.agentName ?? ZeroKitLaunch.parse(launchJSON)?.name ?? "The agent"
    }

    /// The box as Send finds it: the rule (`ZeroKitSend`) is the touch box's too.
    private var sendBox: ZeroKitSend.Box {
        ZeroKitSend.Box(text: draftText, hasFiles: !attachmentManager.chips.isEmpty, busy: sending, readOnly: session?.viewOnly ?? false,
                        dialogOpen: headerState.capabilities.unavailable["prompt.submit"] == "request_pending",
                        launch: ZeroKitLaunch.parse(launchJSON), composer: composerState, hasSession: session != nil,
                        agentName: agentDisplayName)
    }

    private var activeSlashQuery: (sigil: Character, word: String)? {
        ZeroKitCommandCatalog.slashQuery(draftText)
    }

    private var slashMatches: [ZeroKitCommandCatalog.CommandMatch]? {
        guard activeSlashQuery != nil, composerState.mode == "send" else { return nil }
        return commandCatalog?.slashMatches(for: draftText, closedFor: slashClosedFor)
    }

    private var isSlashPopupShowing: Bool {
        guard activeSlashQuery != nil, composerState.mode == "send" else { return false }
        if slashClosedFor == draftText { return false }
        if let m = slashMatches { return !m.isEmpty || commandsLoading }
        return commandsLoading
    }

    private var activeMentionPopup: Bool {
        !isSlashPopupShowing && !mentionCompleter.candidates.isEmpty && composerState.mode == "send"
    }

    private var hasSelectablePopupRows: Bool {
        if let m = slashMatches, !m.isEmpty { return true }
        return !mentionCompleter.candidates.isEmpty
    }

    public var body: some View {
        let ctrl = controller
        HStack(spacing: 0) {
            VStack(spacing: 0) {
                ZeroKitChatCanvasRepresentable(
                    controller: ctrl,
                    session: session,
                    launchJSON: launchJSON,
                    theme: theme,
                    messageWidth: model.preferences.messageWidth,
                    zoomPercent: model.preferences.chatZoomPercent,
                    settings: ZeroKitChatSettings(model.preferences),
                    showFrameRate: model.preferences.showFrameRate,
                    contextMenu: contextMenu
                )
                .zeroKitPointerStyle(ctrl.pointer)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .overlay(alignment: .topTrailing) {
                    if isFindBarVisible {
                        findBarView(controller: ctrl)
                            .padding(.top, 10)
                            .padding(.trailing, 14)
                            .transition(.opacity.combined(with: .move(edge: .top)))
                    }
                }

                if !composerHidden {
                    composerStack(controller: ctrl)
                }
            }
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { paneHeight = $0 }

            if let panel = subagentPanel {
                Divider()
                subagentSidePanelView(panel)
                    .frame(minWidth: 280, idealWidth: 360, maxWidth: 460)
                    .frame(maxHeight: .infinity)
                    .transition(.move(edge: .trailing))
            }
        }
        .overlay {
            if let modal = mediaModal, !modal.items.isEmpty {
                let idxBinding = Binding<Int>(
                    get: { mediaModal?.index ?? 0 },
                    set: { newIdx in
                        if var cur = mediaModal {
                            cur.index = newIdx
                            mediaModal = cur
                        }
                    }
                )
                ZeroKitPaneMediaModal(
                    items: modal.items,
                    selectedIndex: idxBinding,
                    isLocalOnThisMac: model.isThisMac(machineId),
                    onClose: { mediaModal = nil }
                )
                .transition(.opacity)
            }
        }
        .onAppear {
            syncInitial(controller: ctrl)
        }
        .onDisappear {
            if subagentPanel != nil {
                closeSubagentPanel()
            }
        }
        .task(id: session?.conversationId) {
            await loadCommandsIfNeeded(force: true)
        }
        .onChange(of: session?.conversationId) { _, _ in
            if subagentPanel != nil {
                closeSubagentPanel()
            }
            if isFindBarVisible || !findQuery.isEmpty {
                dismissFindBar(controller: ctrl)
            }
        }
        .onChange(of: draftKey) { _, newKey in
            draftText = model.chats.draft(key: newKey)
            attachmentManager.sync(draftKey: newKey)
            queuedSendAfterUpload = false
            ownSend = nil
            anywayAsk = nil
            verifyNote = nil
            slashClosedFor = nil
            mentionClosedFor = nil
            mentionCompleter.clear()
        }
        .onChange(of: mediaModal?.items.count ?? -1) { _, _ in
            ctrl.isMediaModalOpen = (mediaModal != nil)
        }
        .onChange(of: draftText) { _, newValue in
            model.chats.setDraft(newValue, key: draftKey)
            ctrl.composerHasText = !newValue.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
            popupSelectionIndex = 0
            updateMentionSuggestions()
        }
        .onChange(of: cursorUTF16Offset) { _, _ in
            updateMentionSuggestions()
        }
        .onChange(of: composerHidden) { _, hidden in
            ctrl.showsRequestsInNativeDock = !hidden
            if hidden, let tv = ctrl.composerTextView, let w = tv.window,
               w.firstResponder === tv, let canvas = ctrl.canvasView {
                w.makeFirstResponder(canvas)
            }
        }
        .onChange(of: ctrl.requests.pending.map(\.id)) { _, _ in
            // A card that held the keyboard left: the message box takes it, once AppKit has let it go.
            if focused { DispatchQueue.main.async { ctrl.focusComposerIfLost() } }
        }
        .onChange(of: model.chats.composerHidden(machineId: machineId, paneId: paneId)) { _, userHidden in
            // Shown again by the user: it takes the keyboard, as the web page's composer does.
            if !userHidden && !automaticallyHideComposer && focused {
                DispatchQueue.main.async { ctrl.focusComposer() }
            }
        }
    }

    private func syncInitial(controller ctrl: ZeroKitChatController) {
        draftText = model.chats.draft(key: draftKey)
        attachmentManager.sync(draftKey: draftKey)
        attachmentManager.onUploadsSettled = {
            if queuedSendAfterUpload {
                queuedSendAfterUpload = false
                if !attachmentManager.hasFailed {
                    submitPrompt(controller: ctrl, force: false)
                }
            }
        }
        headerState = ctrl.timeline.header
        outbox = ctrl.timeline.outbox
        composerState = ctrl.timeline.composer
        ctrl.showsRequestsInNativeDock = !composerHidden
        ctrl.onComposerEvent = { h, o, c in
            headerState = h
            outbox = o
            composerState = c
            if !h.capabilities.canVerifySession {
                verifyNote = nil
            }
        }
        ctrl.onTakeBackToComposer = { texts, attIds in
            let joined = texts.filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.joined(separator: "\n")
            if !joined.isEmpty {
                draftText = draftText.isEmpty ? joined : "\(joined)\n\(draftText)"
            }
            attachmentManager.restoreTakenBack(attIds)
            ctrl.focusComposer()
        }
        ctrl.onAskAnyway = { ask in askAnyway(ask, controller: ctrl) }
        ctrl.onSendRefused = { r in
            let text = ZeroKitSend.refusalWords(reason: r.reason, message: r.message, agentVersion: r.diagnosis?.agentVersion,
                                                agentName: ctrl.agentName)
            sendError = text
            overridableRefusal = r.overridable ? (text, r.reason) : nil
        }
        ctrl.onComposerDraftMoved = { draft in draftText = draft }
        ctrl.onPresentMediaModal = { items, index in
            guard !items.isEmpty else { return }
            mediaModal = (items, max(0, min(items.count - 1, index)))
            ctrl.isMediaModalOpen = true
        }
        ctrl.onOpenSubagent = { convId, title in
            openSubagentPanel(conversationId: convId, title: title)
        }
        ctrl.onRequestFindBar = {
            openFindBar(controller: ctrl)
        }
        ctrl.onDismissFindBar = {
            dismissFindBar(controller: ctrl)
        }
        ctrl.onSearchStateChanged = { current, total in
            findCurrent = current
            findTotal = total
        }
        if !composerHidden && focused && model.focusArea == .panes {
            DispatchQueue.main.async { ctrl.focusComposer() }
        }
    }

    private func loadCommandsIfNeeded(force: Bool = false) async {
        guard let session else {
            commandCatalog = nil
            return
        }
        if !force && commandCatalog != nil { return }
        commandsLoading = true
        let raw = await session.commandsJSON()
        commandsLoading = false
        // No answer leaves the list as it was (asked again next time).
        if raw != nil, let parsed = ZeroKitCommandCatalog.parse(raw) {
            commandCatalog = parsed
        } else if force {
            commandCatalog = nil
        }
    }

    private func updateMentionSuggestions() {
        mentionCompleter.update(
            text: draftText,
            cursorUTF16: cursorUTF16Offset,
            closedForToken: mentionClosedFor,
            machineId: machineId,
            workspaceId: workspaceId,
            filesAPI: model.filesAPI
        )
    }

    @ViewBuilder
    private func composerStack(controller ctrl: ZeroKitChatController) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if !ctrl.requests.pending.isEmpty {
                ZeroKitRequestDockView(
                    requests: ctrl.requests,
                    theme: theme,
                    preferences: model.preferences,
                    autoFocus: draftText.isEmpty,
                    onLeave: { ctrl.focusComposer() },
                    maxHeight: paneHeight > 0 ? paneHeight * DesignTokens.Scale.requestDockPaneShare : .infinity
                )
            }
            if isSlashPopupShowing || activeMentionPopup {
                autocompletePopup(controller: ctrl)
            }
            composerMount(controller: ctrl)
        }
        .frame(maxWidth: boxMaxWidth ?? .infinity)
        .padding(.horizontal, DesignTokens.Spacing.chatContentGutter)
        .padding(.top, 4)
        .padding(.bottom, 10)
    }

    @ViewBuilder
    private func subagentSidePanelView(_ panel: ZeroKitSubagentPanelState) -> some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Text(panel.title)
                    .font(.callout.weight(.semibold))
                    .foregroundStyle(theme.color(.text))
                    .lineLimit(1)
                Text("Read-only")
                    .font(.caption2.weight(.medium))
                    .foregroundStyle(theme.color(.secondary))
                    .padding(.horizontal, 6)
                    .padding(.vertical, 2)
                    .background(
                        theme.color(.code).opacity(0.7),
                        in: RoundedRectangle(cornerRadius: 5, style: .continuous)
                    )
                Spacer(minLength: 0)
                Button {
                    closeSubagentPanel()
                } label: {
                    Image(systemName: "xmark")
                        .font(.caption.weight(.semibold))
                        .foregroundStyle(theme.color(.secondary))
                        .frame(width: 22, height: 22)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .help("Close sub-agent panel")
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 8)
            .background(theme.color(.code).opacity(0.5))

            Divider()

            if let err = panel.error {
                VStack(spacing: 8) {
                    Spacer(minLength: 0)
                    Image(systemName: "exclamationmark.triangle")
                        .font(.title3)
                        .foregroundStyle(theme.color(.secondary))
                    Text(err)
                        .font(.caption)
                        .foregroundStyle(theme.color(.secondary))
                        .multilineTextAlignment(.center)
                    Spacer(minLength: 0)
                }
                .padding(16)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            } else {
                ZeroKitChatCanvasRepresentable(
                    controller: panel.controller,
                    session: panel.session,
                    launchJSON: nil,
                    theme: theme,
                    messageWidth: model.preferences.messageWidth,
                    zoomPercent: model.preferences.chatZoomPercent,
                    settings: ZeroKitChatSettings(model.preferences).forSubagent,
                    showFrameRate: model.preferences.showFrameRate,
                    contextMenu: nil
                )
                .zeroKitPointerStyle(panel.controller.pointer)
                .frame(maxWidth: .infinity, maxHeight: .infinity)
            }
        }
        .background(Color.clear)
    }

    @ViewBuilder
    private func findBarView(controller ctrl: ZeroKitChatController) -> some View {
        HStack(spacing: 6) {
            Image(systemName: "magnifyingglass")
                .font(.caption)
                .foregroundStyle(theme.color(.secondary))
            TextField("Find…", text: $findQuery)
                .textFieldStyle(.plain)
                .font(.callout)
                .foregroundStyle(theme.color(.text))
                .frame(width: 170)
                .focused($isFindFieldFocused)
                .onChange(of: findQuery) { _, newValue in
                    ctrl.updateSearchQuery(newValue, jumpToFirst: true)
                }
                .onSubmit {
                    if NSApp.currentEvent?.modifierFlags.contains(.shift) == true {
                        ctrl.stepSearchMatch(delta: -1)
                    } else {
                        ctrl.stepSearchMatch(delta: 1)
                    }
                }
                .onExitCommand {
                    dismissFindBar(controller: ctrl)
                }

            if !findQuery.isEmpty {
                Text(findTotal > 0 ? "\(findCurrent) / \(findTotal)" : "0 / 0")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(findTotal > 0 ? theme.color(.secondary) : theme.color(.danger))
            }

            Button {
                ctrl.stepSearchMatch(delta: -1)
            } label: {
                Image(systemName: "chevron.up")
                    .font(.caption.weight(.medium))
            }
            .buttonStyle(.plain)
            .disabled(findTotal == 0)
            .help("Previous match (⇧⌘G)")

            Button {
                ctrl.stepSearchMatch(delta: 1)
            } label: {
                Image(systemName: "chevron.down")
                    .font(.caption.weight(.medium))
            }
            .buttonStyle(.plain)
            .disabled(findTotal == 0)
            .help("Next match (⌘G)")

            Button {
                dismissFindBar(controller: ctrl)
            } label: {
                Image(systemName: "xmark")
                    .font(.caption.weight(.semibold))
            }
            .buttonStyle(.plain)
            .help("Close Find (Esc)")
        }
        .foregroundStyle(theme.color(.text))
        .padding(.horizontal, 10)
        .padding(.vertical, 6)
        .background(
            .regularMaterial,
            in: RoundedRectangle(cornerRadius: 10, style: .continuous)
        )
        .overlay(
            RoundedRectangle(cornerRadius: 10, style: .continuous)
                .stroke(theme.color(.line), lineWidth: 1)
        )
        .shadow(color: Color.black.opacity(0.18), radius: 10, y: 4)
    }

    @ViewBuilder
    private func autocompletePopup(controller ctrl: ZeroKitChatController) -> some View {
        VStack(alignment: .leading, spacing: 0) {
            if isSlashPopupShowing {
                if commandsLoading && (slashMatches?.isEmpty ?? true) {
                    HStack(spacing: 8) {
                        ProgressView().controlSize(.small)
                        Text("Loading commands from \(agentDisplayName)…")
                            .font(.caption)
                            .foregroundStyle(theme.color(.secondary))
                    }
                    .padding(.horizontal, 12)
                    .padding(.vertical, 8)
                } else if let matches = slashMatches, !matches.isEmpty {
                    popupList(count: matches.count, onPick: { applySlashMatch(matches[$0], controller: ctrl) }) { idx in
                        let match = matches[idx]
                        HStack(spacing: 8) {
                            Image(systemName: match.item.origin == "skill" ? "sparkles" : "command")
                                .font(.caption)
                                .foregroundStyle(theme.color(.link))
                                .frame(width: 14)
                            Text(match.item.text)
                                .font(.system(size: 12.5, weight: .semibold, design: .monospaced))
                                .foregroundStyle(theme.color(.text))
                            if let hint = match.item.argumentHint, !hint.isEmpty {
                                Text(hint)
                                    .font(.caption2)
                                    .foregroundStyle(theme.color(.secondary))
                            }
                            if let desc = match.item.description, !desc.isEmpty {
                                Text(desc)
                                    .font(.caption)
                                    .foregroundStyle(theme.color(.secondary))
                                    .lineLimit(1)
                            }
                            Spacer(minLength: 4)
                            if let tag = slashBehaviorTag(match.item.behavior) {
                                Text(tag)
                                    .font(.caption2)
                                    .padding(.horizontal, 5)
                                    .padding(.vertical, 1)
                                    .background(theme.color(.code), in: Capsule())
                                    .foregroundStyle(theme.color(.secondary))
                            }
                        }
                    }
                }
            } else if activeMentionPopup {
                let candidates = mentionCompleter.candidates
                popupList(count: candidates.count, onPick: { applyMentionCandidate(candidates[$0], controller: ctrl) }) { idx in
                    let cand = candidates[idx]
                    HStack(spacing: 8) {
                        Image(systemName: cand.isDirectory ? "folder.fill" : "doc.text")
                            .font(.caption)
                            .foregroundStyle(cand.isDirectory ? theme.color(.link) : theme.color(.secondary))
                            .frame(width: 14)
                        Text(cand.insertPath + (cand.isDirectory ? "/" : ""))
                            .font(.system(size: 12.5, design: .monospaced))
                            .foregroundStyle(theme.color(.text))
                            .lineLimit(1)
                        Spacer(minLength: 0)
                    }
                }
            }
        }
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: 12, style: .continuous))
    }

    /// The `/` and `@` popups' rows, in a list that scrolls: one highlighted row (`ZeroKitPopupSelection`), for the
    /// keys and the pointer alike, kept in view.
    private func popupList<Row: View>(count: Int, onPick: @escaping (Int) -> Void,
                                      @ViewBuilder row: @escaping (Int) -> Row) -> some View {
        let current = ZeroKitPopupSelection.row(popupSelectionIndex, count: count)
        return ScrollViewReader { proxy in
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(0..<count, id: \.self) { idx in
                        Button {
                            onPick(idx)
                        } label: {
                            row(idx)
                                .padding(.horizontal, 10)
                                .padding(.vertical, 5)
                                .frame(maxWidth: .infinity, alignment: .leading)
                                .background(popupRowFill(idx == current), in: RoundedRectangle(cornerRadius: 6, style: .continuous))
                                .contentShape(Rectangle())
                        }
                        .buttonStyle(.plain)
                        .onContinuousHover(coordinateSpace: .global) { phase in
                            if case .active(let at) = phase, let r = popupPointer.over(row: idx, at: at) {
                                popupSelectionIndex = r
                            }
                        }
                        .id(idx)
                    }
                }
                .padding(6)
            }
            .frame(maxHeight: 230)
            .onHover { inside in
                if !inside { popupPointer.left() }
            }
            .onChange(of: current) { _, row in proxy.scrollTo(row) }
        }
    }

    /// A popup row's fill: the highlighted row's, else none.
    private func popupRowFill(_ highlighted: Bool) -> Color {
        highlighted ? theme.color(.link).opacity(0.18) : Color.clear
    }

    private func slashBehaviorTag(_ behavior: String?) -> String? {
        switch behavior {
        case "session_change": return "new session"
        case "picker", "terminal_answer": return "terminal"
        default: return nil
        }
    }

    @ViewBuilder
    private func composerMount(controller ctrl: ZeroKitChatController) -> some View {
        VStack(alignment: .leading, spacing: 6) {
            if let sendError {
                HStack(spacing: 6) {
                    Image(systemName: "exclamationmark.triangle.fill")
                        .foregroundStyle(theme.color(.danger))
                    Text(sendError)
                        .font(.caption)
                        .foregroundStyle(theme.color(.danger))
                        .lineLimit(2)
                    Spacer(minLength: 0)
                    // The refusal it says, when that may be overridden; else the send gate's.
                    let refusal = overridableRefusal.flatMap { $0.text == sendError ? $0 : nil }
                    let gateAnyway = composerState.sendReason != nil && headerState.capabilities.overridable.contains("prompt.submit")
                    if ZeroKitSend.offersAnyway(sendBox, overridable: refusal != nil || gateAnyway) {
                        Button("Send anyway") {
                            askAnyway(refusal.map { ZeroKitAnywayAsk(target: .box, question: ZeroKitSend.anywayQuestion(reason: $0.reason, agentName: agentDisplayName)) }
                                          ?? boxAnyway,
                                      controller: ctrl)
                        }
                        .buttonStyle(.plain)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(theme.color(.link))
                    }
                    Button("Dismiss") { self.sendError = nil }
                        .buttonStyle(.plain)
                        .font(.caption)
                        .foregroundStyle(theme.color(.secondary))
                }
                .padding(.horizontal, 14)
                .padding(.top, 8)
            }

            if let ask = anywayAsk {
                HStack(spacing: 8) {
                    Text(ask.question)
                        .font(.caption)
                        .foregroundStyle(theme.color(.text))
                        .lineLimit(3)
                    Spacer(minLength: 0)
                    Button("Cancel") {
                        anywayAsk = nil
                        ctrl.focusComposer()
                    }
                    .buttonStyle(.plain)
                    .font(.caption)
                    .foregroundStyle(theme.color(.secondary))
                    Button("Send anyway") {
                        anywayAsk = nil
                        if case .held(let id) = ask.target { ctrl.sendHeld(id, force: true) } else { submitPrompt(controller: ctrl, force: true) }
                    }
                    .buttonStyle(.borderedProminent)
                    .controlSize(.mini)
                }
                .padding(.horizontal, 14)
                .padding(.top, 8)
            }

            if let warn = commandCatalog?.warning(for: draftText, agentName: agentDisplayName) {
                HStack(spacing: 6) {
                    Image(systemName: warn.needsTerminal ? "terminal" : "info.circle")
                        .font(.caption)
                        .foregroundStyle(theme.color(.link))
                    Text(warn.text)
                        .font(.caption)
                        .foregroundStyle(theme.color(.secondary))
                        .lineLimit(2)
                    Spacer(minLength: 0)
                    if warn.needsTerminal {
                        Button("Open Terminal") {
                            model.showTerminal(machineId, paneId)
                        }
                        .buttonStyle(.plain)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(theme.color(.link))
                    }
                }
                .padding(.horizontal, 14)
                .padding(.top, 8)
            }

            // Signed out, the sign-in's card and the held rows say it. An answer of this box's own on its way keeps
            // the line as it was at the click (`ZeroKitRequests.line`).
            let line = ctrl.requests.line(composerState)
            if line.mode == "send", !line.canSend, !ZeroKitSend.holdsForSignIn(line),
               !ZeroKitSend.previousSendWaits(line),
               let reason = line.sendReason, reason != "request_pending" {
                let desc = ZeroKitCommandCatalog.reasonDescription(reason, agentName: agentDisplayName)
                HStack(spacing: 8) {
                    Image(systemName: desc.helpsInTerminal ? "terminal" : "exclamationmark.circle")
                        .font(.caption)
                        .foregroundStyle(theme.color(.secondary))
                    Text(verifyNote ?? desc.text)
                        .font(.caption)
                        .foregroundStyle(theme.color(.secondary))
                        .lineLimit(2)
                    Spacer(minLength: 0)
                    if headerState.capabilities.canVerifySession {
                        Button(verifyingSession ? "Checking…" : "Check session") {
                            verifyCurrentSession()
                        }
                        .buttonStyle(.plain)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(theme.color(.link))
                        .disabled(verifyingSession)
                    }
                    if reason == "outcome_unknown", let gateCmd = headerState.capabilities.gateCommand {
                        Button("Unblock") {
                            Task { @MainActor in _ = await session?.resolve(gateCmd) }
                        }
                        .buttonStyle(.plain)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(theme.color(.link))
                    }
                    if desc.helpsInTerminal {
                        Button("Open Terminal") {
                            model.showTerminal(machineId, paneId)
                        }
                        .buttonStyle(.plain)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(theme.color(.link))
                    }
                    if ZeroKitSend.offersAnyway(sendBox, overridable: headerState.capabilities.overridable.contains("prompt.submit")) {
                        Button("Send anyway") {
                            askAnyway(boxAnyway, controller: ctrl)
                        }
                        .buttonStyle(.plain)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(theme.color(.link))
                    }
                }
                .padding(.horizontal, 14)
                .padding(.top, 8)
            }

            if composerState.mode == "readonly" {
                HStack(spacing: 8) {
                    Image(systemName: "lock.fill")
                        .font(.footnote)
                    Text(composerState.reason.isEmpty ? "Read only" : composerState.reason)
                        .font(.callout)
                    Spacer(minLength: 0)
                    if model.offersChatRendererSwitch {
                        Button("Web View") {
                            model.toggleChatRenderer(machineId, paneId)
                        }
                        .buttonStyle(.plain)
                        .font(.caption.weight(.medium))
                        .foregroundStyle(theme.color(.link))
                    }
                }
                .foregroundStyle(theme.color(.secondary))
                .padding(.horizontal, 14)
                .padding(.vertical, 10)
            } else {
                if !attachmentManager.chips.isEmpty || queuedSendAfterUpload {
                    attachmentChipsRow
                        .padding(.horizontal, 12)
                        .padding(.top, 8)
                }

                ZeroKitComposerTextView(
                    text: $draftText,
                    measuredHeight: $composerHeight,
                    cursorUTF16Offset: $cursorUTF16Offset,
                    textColor: NSColor(theme.color(.text)),
                    placeholderColor: NSColor(theme.color(.secondary)),
                    accentColor: NSColor(theme.color(.link)),
                    isDisabled: false,
                    canAttach: session?.attachmentPolicy != nil,
                    hasPopup: hasSelectablePopupRows,
                    hasMenu: isSlashPopupShowing || activeMentionPopup || activeChipPopover != nil,
                    hasActiveFind: isFindBarVisible && findTotal > 0,
                    controller: ctrl,
                    onActivatePane: { onActivatePane?() },
                    onMovePopupSelection: { delta in movePopupSelection(delta: delta) },
                    onAcceptPopup: { acceptPopupSelection(controller: ctrl) },
                    onCancelPopup: { cancelPopupOrQueuedSend() },
                    onAttachFileURLs: { urls in
                        for u in urls { attachmentManager.addFile(path: u.path, session: session) }
                    },
                    onAttachImageData: { data, name, mime in
                        attachmentManager.addBytes(name: name, mime: mime, data: data, session: session)
                    },
                    onRequestFindBar: { openFindBar(controller: ctrl) },
                    onStepFindMatch: { delta in ctrl.stepSearchMatch(delta: delta) },
                    onHistoryText: { text in showHistoryText(text) },
                    onSubmit: { submitPrompt(controller: ctrl, force: false) }
                )
                .frame(height: composerHeight)
                .padding(.horizontal, 10)
                .padding(.top, attachmentManager.chips.isEmpty ? 10 : 4)

                bottomControlsBar(controller: ctrl)
                    .padding(.horizontal, 12)
                    .padding(.bottom, 8)
            }
        }
        .contentShape(Rectangle())
        .onTapGesture {
            onActivatePane?()
            ctrl.focusComposer()
        }
        .onDrop(of: [.fileURL, .png, .tiff, .image], isTargeted: $isDropTargeted) { providers in
            handleDroppedProviders(providers)
        }
        .overlay {
            if isDropTargeted {
                RoundedRectangle(cornerRadius: DesignTokens.Radius.bubble, style: .continuous)
                    .stroke(session?.attachmentPolicy != nil ? theme.color(.link) : theme.color(.danger), lineWidth: 2)
            }
        }
        .glassEffect(.regular, in: RoundedRectangle(cornerRadius: DesignTokens.Radius.bubble, style: .continuous))
    }

    @ViewBuilder
    private var attachmentChipsRow: some View {
        ScrollView(.horizontal, showsIndicators: false) {
            HStack(spacing: 6) {
                ForEach(attachmentManager.chips, id: \.id) { chip in
                    let isBusy = chip.state == "preparing" || chip.state == "uploading"
                    let isFailed = chip.state == "failed"
                    HStack(spacing: 6) {
                        if let thumb = chip.thumb, !isFailed, let nsImg = decodeDataURLImage(thumb) {
                            Image(nsImage: nsImg)
                                .resizable()
                                .aspectRatio(contentMode: .fill)
                                .frame(width: 24, height: 24)
                                .clipShape(RoundedRectangle(cornerRadius: 4, style: .continuous))
                        } else {
                            let ext = (chip.name as NSString).pathExtension.uppercased()
                            Text(ext.isEmpty ? "FILE" : String(ext.prefix(4)))
                                .font(.system(size: 9, weight: .bold, design: .monospaced))
                                .padding(.horizontal, 4)
                                .padding(.vertical, 3)
                                .background(theme.color(.code), in: RoundedRectangle(cornerRadius: 4))
                                .foregroundStyle(theme.color(.secondary))
                        }

                        VStack(alignment: .leading, spacing: 1) {
                            Text(chip.name)
                                .font(.caption.weight(.medium))
                                .foregroundStyle(theme.color(.text))
                                .lineLimit(1)
                                .frame(maxWidth: 160, alignment: .leading)
                            if isFailed {
                                Text(chip.error ?? "Failed")
                                    .font(.caption2)
                                    .foregroundStyle(theme.color(.danger))
                                    .lineLimit(1)
                            } else if isBusy {
                                let pct = chip.size > 0 ? Int((Double(chip.sent) / Double(chip.size) * 100).rounded()) : 0
                                Text(chip.state == "preparing" ? "Preparing…" : "\(pct)% · \(formatBytes(chip.size))")
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(theme.color(.secondary))
                            } else {
                                Text(formatBytes(chip.size))
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(theme.color(.secondary))
                            }
                        }

                        if isFailed && (chip.path != nil || chip.data != nil) {
                            Button("Retry") {
                                attachmentManager.retry(chip.id, session: session)
                            }
                            .buttonStyle(.plain)
                            .font(.caption2.weight(.medium))
                            .foregroundStyle(theme.color(.link))
                        }

                        Button {
                            attachmentManager.remove(chip.id)
                            if !attachmentManager.hasUploading {
                                queuedSendAfterUpload = false
                            }
                        } label: {
                            Image(systemName: "xmark.circle.fill")
                                .font(.caption)
                                .foregroundStyle(theme.color(.secondary))
                        }
                        .buttonStyle(.plain)
                        .help(isBusy ? "Cancel upload" : "Remove")
                    }
                    .padding(.horizontal, 8)
                    .padding(.vertical, 5)
                    .background(
                        theme.color(.code).opacity(0.6),
                        in: RoundedRectangle(cornerRadius: 8, style: .continuous)
                    )
                    .overlay(
                        RoundedRectangle(cornerRadius: 8, style: .continuous)
                            .stroke(isFailed ? theme.color(.danger) : theme.color(.line), lineWidth: 0.75)
                    )
                }

                if queuedSendAfterUpload {
                    Text("Sends when upload finishes · Esc cancels")
                        .font(.caption2)
                        .foregroundStyle(theme.color(.secondary))
                        .padding(.leading, 4)
                }
            }
        }
    }

    @ViewBuilder
    private func bottomControlsBar(controller ctrl: ZeroKitChatController) -> some View {
        HStack(spacing: 8) {
            ZeroKitAttachControl(state: attachState) {
                if let err = attachmentManager.pickFiles(window: ctrl.composerTextView?.window, session: session) {
                    sendError = err
                }
            }

            if !headerState.links.isEmpty {
                sessionLinksControl
            }

            settingChipsRow

            let button = primaryButton
            Button {
                if button.kind == .stop { stopAgent() } else { submitPrompt(controller: ctrl, force: false) }
            } label: {
                Group {
                    if button.kind == .stop {
                        Image(systemName: "stop.circle.fill")
                            .font(.system(size: 20))
                            .foregroundStyle(theme.color(.danger))
                    } else {
                        Image(systemName: "arrow.up.circle.fill")
                            .font(.system(size: 22))
                            .foregroundStyle(button.enabled ? theme.color(.link) : theme.color(.nativeTertiary))
                    }
                }
                .frame(width: 24, height: 24)
            }
            .buttonStyle(.plain)
            .disabled(!button.enabled)
            .help(button.kind == .stop ? "Stop agent" : "Send message (Return · Shift+Return for newline)")
        }
        .onChange(of: launchJSON, initial: true) { launchHold.see(launch: ZeroKitLaunch.parse(launchJSON), header: headerState) }
        .onChange(of: headerState.settings) { launchHold.see(launch: ZeroKitLaunch.parse(launchJSON), header: headerState) }
    }

    /// Live while the conversation takes attachments; off in its place while a ready launch stands for the
    /// conversation to come (not on a device that only views).
    private var attachState: ZeroKitBoxChips.Attach {
        let state = ZeroKitBoxChips.attach(takesAttachments: session?.attachmentPolicy != nil, header: headerState, launch: chipLaunch)
        return state == .waiting && session?.viewOnly == true ? .none : state
    }

    /// The one button at the end of the box: Stop or Send, by the composer's rule (the touch box's too).
    private var primaryButton: ComposerPrimaryButton {
        ComposerPrimaryButton.of(sendBox, caps: headerState.capabilities, failedFile: attachmentManager.hasFailed, own: ownSend)
    }

    @ViewBuilder
    private var sessionLinksControl: some View {
        if headerState.links.count == 1, let first = headerState.links.first {
            Button {
                openSessionLink(first.url)
            } label: {
                HStack(spacing: 4) {
                    Image(systemName: "globe")
                        .font(.caption2)
                    Text(first.label)
                        .font(.caption)
                        .lineLimit(1)
                }
                .foregroundStyle(theme.color(.link))
            }
            .buttonStyle(.plain)
            .help(first.url)
        } else {
            Button {
                showLinksPopover.toggle()
            } label: {
                HStack(spacing: 3) {
                    Image(systemName: "globe")
                        .font(.caption2)
                    Text("\(headerState.links.count) links")
                        .font(.caption)
                }
                .foregroundStyle(theme.color(.link))
            }
            .buttonStyle(.plain)
            .popover(isPresented: $showLinksPopover, arrowEdge: .top) {
                VStack(alignment: .leading, spacing: 6) {
                    ForEach(headerState.links) { link in
                        Button {
                            showLinksPopover = false
                            openSessionLink(link.url)
                        } label: {
                            HStack(spacing: 6) {
                                Image(systemName: "globe")
                                    .foregroundStyle(theme.color(.link))
                                Text(link.label)
                                    .foregroundStyle(theme.color(.text))
                                    .lineLimit(1)
                            }
                            .frame(maxWidth: .infinity, alignment: .leading)
                        }
                        .buttonStyle(.plain)
                    }
                }
                .padding(10)
                .frame(minWidth: 200)
            }
        }
    }

    /// The setting chips and the context reading, fitted to the row's width by `ZeroKitChipFit`: a chip that opens
    /// nothing (a read-only label) leaves whole into the "…" item, the model shortens, the effort never does. Before
    /// any conversation, a ready launch's settings are its read-only chips.
    @ViewBuilder
    private var settingChipsRow: some View {
        let launch = chipLaunch
        let modelValue = ZeroKitBoxChips.chip("model", header: headerState, launch: launch, catalog: commandCatalog)?.value
        let entries = ZeroKitChipEntry.settings(header: headerState, launch: launch, catalog: commandCatalog,
                                                busy: settingBusyCategory) { cat in
            settingChipState(category: cat, launch: launch, activeModelValue: modelValue)?.interactive ?? false
        }
        ZeroKitChipStrip(
            entries: entries,
            chip: { e in settingChipButton(category: e.id, launch: launch, activeModelValue: modelValue) },
            look: { e, text in
                let s = settingChipState(category: e.id, launch: launch, activeModelValue: modelValue)
                ZeroKitSettingChipLabel(text: text, interactive: s?.interactive ?? false, busy: settingBusyCategory == e.id)
            },
            hasTrailing: (headerState.windowTokens ?? 0) > 0 && headerState.usedTokens != nil,
            trailing: { withText in contextReading(showsText: withText) },
            trailingLook: { withText in
                ZeroKitContextRingLabel(used: headerState.usedTokens ?? 0, window: max(1, headerState.windowTokens ?? 1),
                                        estimated: headerState.windowEstimated, showsText: withText)
            }
        )
    }

    @ViewBuilder
    private func contextReading(showsText: Bool) -> some View {
        if let used = headerState.usedTokens, let win = headerState.windowTokens, win > 0 {
            let est = headerState.windowEstimated ? "~" : ""
            Button {
                showContextPopover.toggle()
                if showContextPopover {
                    breakdownModel.loadIfNeeded(ref: headerState.breakdown, windowTokens: win, session: session)
                }
            } label: {
                ZeroKitContextRingLabel(used: used, window: win, estimated: headerState.windowEstimated, showsText: showsText)
            }
            .buttonStyle(.plain)
            .help("Context \(ZeroKitContextBreakdownModel.formatTokens(used)) / \(est)\(ZeroKitContextBreakdownModel.formatTokens(win))")
            .popover(isPresented: $showContextPopover, arrowEdge: .top) {
                contextPopoverView(used: used, window: win, est: est)
            }
        }
    }

    /// A category's chip as it is now and what pressing it does (a launch's chip: nothing).
    private func settingChipState(category: String, launch: ZeroKitLaunch?, activeModelValue: String?)
        -> (chip: ZeroKitCommandCatalog.ResolvedSettingChip, action: ZeroKitCommandCatalog.ChipMenuAction, interactive: Bool)? {
        guard let chip = ZeroKitBoxChips.chip(category, header: headerState, launch: launch, catalog: commandCatalog) else { return nil }
        if ZeroKitBoxChips.fromLaunch(headerState, launch) { return (chip, .none(fixed: false), false) }
        let gate = ZeroKitSend.chips(composerState, headerState.capabilities)
        let action = commandCatalog?.chipAction(
            category: category,
            header: headerState,
            canSet: gate.canSet,
            canType: gate.canType,
            activeModelValue: activeModelValue
        ) ?? .none(fixed: false)
        let interactive: Bool = switch action {
        case .none: false
        case .menu, .terminal: true
        }
        return (chip, action, interactive)
    }

    @ViewBuilder
    private func settingChipButton(category: String, launch: ZeroKitLaunch?, activeModelValue: String?) -> some View {
        if let state = settingChipState(category: category, launch: launch, activeModelValue: activeModelValue) {
            let (chip, action, interactive) = state
            let isBusy = settingBusyCategory == category
            let isOpen = Binding<Bool>(
                get: { activeChipPopover == category },
                set: { val in
                    if val {
                        chipFilterQuery = ""
                        hoveredPopupRow = nil
                        activeChipPopover = category
                    } else if activeChipPopover == category {
                        activeChipPopover = nil
                    }
                }
            )

            Button {
                switch action {
                case .menu:
                    chipFilterQuery = ""
                    hoveredPopupRow = nil
                    activeChipPopover = (activeChipPopover == category) ? nil : category
                case .terminal(let cmd):
                    runPickerInTerminal(cmd)
                case .none:
                    break
                }
            } label: {
                ZeroKitSettingChipLabel(text: chip.label, interactive: interactive, busy: isBusy)
            }
            .buttonStyle(.plain)
            .disabled(!interactive || isBusy)
            .popover(isPresented: isOpen, arrowEdge: .top) {
                if case .menu(let options, let current, let note, let needsFilter) = action {
                    settingMenuPopover(category: category, options: options, current: current, note: note, needsFilter: needsFilter, activeModelValue: activeModelValue)
                }
            }
        }
    }

    @ViewBuilder
    private func settingMenuPopover(
        category: String,
        options: [ZeroKitCommandCatalog.SettingOption],
        current: String?,
        note: String?,
        needsFilter: Bool,
        activeModelValue: String?
    ) -> some View {
        let filtered = needsFilter ? ZeroKitCommandCatalog.filterOptions(options, query: chipFilterQuery) : options
        VStack(alignment: .leading, spacing: 6) {
            if needsFilter {
                TextField("Filter…", text: $chipFilterQuery)
                    .textFieldStyle(.roundedBorder)
                    .controlSize(.small)
            }
            ScrollView {
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(filtered) { opt in
                        let selected = (opt.value == current)
                        let rowID = "setting:\(category):\(opt.value)"
                        // One highlighted row: the one the pointer was last on inside the list, else the current option.
                        let highlighted = hoveredPopupRow.map { $0 == rowID } ?? selected
                        Button {
                            activeChipPopover = nil
                            applySetting(category: category, value: opt.value, activeModelValue: activeModelValue)
                        } label: {
                            HStack(spacing: 8) {
                                Image(systemName: "checkmark")
                                    .font(.caption2.weight(.semibold))
                                    .opacity(selected ? 1 : 0)
                                    .foregroundStyle(theme.color(.link))
                                VStack(alignment: .leading, spacing: 1) {
                                    Text(opt.label)
                                        .font(.callout.weight(selected ? .semibold : .regular))
                                        .foregroundStyle(theme.color(.text))
                                    if let desc = opt.description, !desc.isEmpty {
                                        Text(desc)
                                            .font(.caption2)
                                            .foregroundStyle(theme.color(.secondary))
                                    }
                                }
                                Spacer(minLength: 4)
                            }
                            .padding(.horizontal, 8)
                            .padding(.vertical, 5)
                            .background(popupRowFill(highlighted),
                                        in: RoundedRectangle(cornerRadius: 6))
                            .popupRowHover(rowID, hovered: $hoveredPopupRow)
                        }
                        .buttonStyle(.plain)
                    }
                    if filtered.isEmpty {
                        Text("No matching options")
                            .font(.caption)
                            .foregroundStyle(theme.color(.secondary))
                            .padding(.horizontal, 8)
                            .padding(.vertical, 6)
                    }
                }
                .popupRowList(hovered: $hoveredPopupRow)
            }
            .frame(maxHeight: 280)

            if let note {
                Divider()
                Text(note)
                    .font(.caption2)
                    .foregroundStyle(theme.color(.secondary))
            }
        }
        .padding(10)
        .frame(width: 260)
    }

    @ViewBuilder
    private func contextPopoverView(used: Int, window: Int, est: String) -> some View {
        let pct = Int((Double(used) / Double(window) * 100.0).rounded())
        VStack(alignment: .leading, spacing: 10) {
            HStack {
                Text("\(est)\(pct)% used")
                    .font(.headline.monospacedDigit())
                Spacer()
                Text("\(ZeroKitContextBreakdownModel.formatTokens(used)) / \(est)\(ZeroKitContextBreakdownModel.formatTokens(window))")
                    .font(.caption.monospacedDigit())
                    .foregroundStyle(theme.color(.secondary))
            }
            ProgressView(value: min(1.0, max(0.0, Double(used) / Double(window))))
                .progressViewStyle(.linear)

            if let u = headerState.usage {
                let parts: [(String, Int?)] = [
                    ("Input", u.inputTokens),
                    ("Output", u.outputTokens),
                    ("Cache read", u.cacheReadTokens),
                    ("Cache write", u.cacheWriteTokens)
                ]
                let nonNil = parts.compactMap { k, v in v.map { (k, $0) } }
                if !nonNil.isEmpty {
                    Divider()
                    ForEach(nonNil, id: \.0) { label, count in
                        HStack {
                            Text(label).font(.caption).foregroundStyle(theme.color(.secondary))
                            Spacer()
                            Text(ZeroKitContextBreakdownModel.formatTokens(count))
                                .font(.caption.monospacedDigit())
                        }
                    }
                }
            }

            if headerState.breakdown != nil {
                Divider()
                if breakdownModel.isLoading {
                    HStack(spacing: 6) {
                        ProgressView().controlSize(.small)
                        Text("Loading breakdown…").font(.caption).foregroundStyle(theme.color(.secondary))
                    }
                } else if let err = breakdownModel.errorText {
                    Text(err).font(.caption).foregroundStyle(theme.color(.danger))
                } else if !breakdownModel.categories.isEmpty {
                    ForEach(breakdownModel.categories) { row in
                        HStack {
                            Text(row.label)
                                .font(.caption)
                                .foregroundStyle(row.part == "deferred" ? theme.color(.secondary) : theme.color(.text))
                            Spacer()
                            Text(ZeroKitContextBreakdownModel.formatTokens(row.tokens))
                                .font(.caption.monospacedDigit())
                                .foregroundStyle(theme.color(.secondary))
                            if !row.percentText.isEmpty {
                                Text(row.percentText)
                                    .font(.caption2.monospacedDigit())
                                    .foregroundStyle(theme.color(.secondary))
                                    .frame(width: 42, alignment: .trailing)
                            }
                        }
                    }
                }
            }
        }
        .padding(12)
        .frame(width: 280)
    }

    // MARK: - Actions

    private func applySlashMatch(_ match: ZeroKitCommandCatalog.CommandMatch, controller ctrl: ZeroKitChatController) {
        draftText = ZeroKitCommandCatalog.insertion(for: match.item)
        if match.item.argumentHint == nil || match.item.argumentHint?.isEmpty == true {
            slashClosedFor = draftText
        } else {
            slashClosedFor = nil
        }
        popupSelectionIndex = 0
        ctrl.focusComposer()
        if let tv = ctrl.composerTextView {
            let len = (tv.string as NSString).length
            tv.setSelectedRange(NSRange(location: len, length: 0))
            cursorUTF16Offset = len
        }
    }

    private func applyMentionCandidate(_ cand: ZeroKitMentionCompleter.Candidate, controller ctrl: ZeroKitChatController) {
        guard let range = mentionCompleter.activeRange else { return }
        let replacement = "@" + cand.insertPath + (cand.isDirectory ? "/" : " ")
        let ns = draftText as NSString
        guard range.location + range.length <= ns.length else { return }
        draftText = ns.replacingCharacters(in: range, with: replacement)
        let newCursor = range.location + (replacement as NSString).length
        cursorUTF16Offset = newCursor
        if !cand.isDirectory {
            mentionCompleter.clear()
        }
        popupSelectionIndex = 0
        ctrl.focusComposer()
        DispatchQueue.main.async {
            ctrl.composerTextView?.setSelectedRange(NSRange(location: newCursor, length: 0))
        }
    }

    private func movePopupSelection(delta: Int) {
        let count: Int
        if isSlashPopupShowing, let m = slashMatches {
            count = m.count
        } else if activeMentionPopup {
            count = mentionCompleter.candidates.count
        } else {
            count = 0
        }
        guard count > 0 else { return }
        popupSelectionIndex = ZeroKitPopupSelection.moved(popupSelectionIndex, by: delta, count: count)
    }

    private func acceptPopupSelection(controller ctrl: ZeroKitChatController) {
        if isSlashPopupShowing, let m = slashMatches, !m.isEmpty {
            applySlashMatch(m[ZeroKitPopupSelection.row(popupSelectionIndex, count: m.count)], controller: ctrl)
        } else if activeMentionPopup {
            let candidates = mentionCompleter.candidates
            if !candidates.isEmpty {
                applyMentionCandidate(candidates[ZeroKitPopupSelection.row(popupSelectionIndex, count: candidates.count)], controller: ctrl)
            }
        }
    }

    /// A prompt recalled from history is in the box: it is text until edited, so neither the `/` list nor the `@`
    /// list opens for it.
    private func showHistoryText(_ text: String) {
        slashClosedFor = text
        let end = (text as NSString).length
        mentionClosedFor = ZeroKitMentionCompleter.activeMentionRange(in: text, cursorUTF16: end)?.token
        cursorUTF16Offset = end
        draftText = text
    }

    private func cancelPopupOrQueuedSend() {
        if isSlashPopupShowing {
            slashClosedFor = draftText
        } else if activeMentionPopup, let tok = mentionCompleter.activeToken {
            mentionClosedFor = tok
            mentionCompleter.clear()
        } else if queuedSendAfterUpload {
            queuedSendAfterUpload = false
        }
    }

    private func applySetting(category: String, value: String, activeModelValue: String?) {
        guard let session else { return }
        settingBusyCategory = category
        sendError = nil
        let followEffort: String? = (category == "model")
            ? commandCatalog?.effortAfter(newModel: value, currentEffort: commandCatalog?.resolvedChip(category: "effort", header: headerState)?.value)
            : nil
        Task { @MainActor in
            let r = await session.setSetting(category: category, value: value)
            if r.receipt == "refused" {
                settingBusyCategory = nil
                sendError = ZeroKitCommandCatalog.reasonDescription(r.reason, agentName: agentDisplayName, fallback: r.message).text
                return
            }
            if let followEffort {
                _ = await session.setSetting(category: "effort", value: followEffort)
            }
            settingBusyCategory = nil
        }
    }

    private func runPickerInTerminal(_ cmd: String) {
        guard let session else { return }
        Task { @MainActor in
            let r = await session.sendCommand(cmd)
            if r.receipt == "refused" {
                sendError = ZeroKitCommandCatalog.reasonDescription(r.reason, agentName: agentDisplayName, fallback: r.message).text
            } else {
                model.showTerminal(machineId, paneId)
            }
        }
    }

    private func verifyCurrentSession() {
        guard let session, !verifyingSession else { return }
        verifyingSession = true
        verifyNote = nil
        Task { @MainActor in
            let r = await session.verifySession()
            verifyingSession = false
            if r.receipt == "refused" {
                verifyNote = ZeroKitCommandCatalog.reasonDescription(r.reason, agentName: agentDisplayName, fallback: r.message).text
            } else if let res = r.resultJSON,
                      let data = res.data(using: .utf8),
                      let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
                      obj["outcome"] as? String == "not_verified" {
                verifyNote = ZeroKitCommandCatalog.reasonDescription(obj["reason"] as? String, agentName: agentDisplayName).text
            }
        }
    }

    private func openSessionLink(_ raw: String) {
        let pane = model.catalog.catalog(machineId)?.pane(paneId)
        let source = LinkSource(
            machineId: machineId,
            workspaceId: pane?.workspaceId,
            terminalId: pane?.terminalId,
            conversationId: session?.conversationId
        )
        Task { @MainActor in
            await model.openLink(raw, from: source)
        }
    }

    private func handleDroppedProviders(_ providers: [NSItemProvider]) -> Bool {
        guard session?.attachmentPolicy != nil else {
            sendError = "This agent takes no attachments"
            return false
        }
        var accepted = false
        for p in providers {
            if p.hasItemConformingToTypeIdentifier(UTType.fileURL.identifier) {
                accepted = true
                p.loadItem(forTypeIdentifier: UTType.fileURL.identifier, options: nil) { item, _ in
                    let url: URL?
                    if let u = item as? URL {
                        url = u
                    } else if let d = item as? Data {
                        url = URL(dataRepresentation: d, relativeTo: nil)
                    } else {
                        url = nil
                    }
                    guard let fileURL = url, fileURL.isFileURL else { return }
                    Task { @MainActor in
                        attachmentManager.addFile(path: fileURL.path, session: session)
                    }
                }
            } else if let imgType = [UTType.png, UTType.jpeg, UTType.tiff, UTType.image].first(where: { p.hasItemConformingToTypeIdentifier($0.identifier) }) {
                accepted = true
                let suggested = (p.suggestedName ?? "Dropped image") + "." + (imgType.preferredFilenameExtension ?? "png")
                let mime = imgType.preferredMIMEType
                p.loadDataRepresentation(forTypeIdentifier: imgType.identifier) { data, _ in
                    guard let data else { return }
                    Task { @MainActor in
                        attachmentManager.addBytes(name: suggested, mime: mime, data: data, session: session)
                    }
                }
            }
        }
        return accepted
    }

    /// Send anyway with the box's text as the box's line asks it.
    private var boxAnyway: ZeroKitAnywayAsk {
        ZeroKitAnywayAsk(target: .box, question: ZeroKitSend.anywayQuestion(reason: composerState.sendReason, agentName: agentDisplayName))
    }

    /// Send anyway asked: the question above the box until it is answered; for the box's text with nothing in the
    /// box, the box takes the keyboard instead.
    private func askAnyway(_ ask: ZeroKitAnywayAsk, controller ctrl: ZeroKitChatController) {
        guard !(session?.viewOnly ?? false), composerState.mode != "readonly", !sending else { return }
        if ask.target == .box && draftText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty && attachmentManager.chips.isEmpty {
            ctrl.focusComposer()
            return
        }
        anywayAsk = ask
    }

    private func submitPrompt(controller ctrl: ZeroKitChatController, force: Bool) {
        let text = draftText.trimmingCharacters(in: .whitespacesAndNewlines)
        let decision = ZeroKitSend.of(sendBox, force: force)
        switch decision {
        case .nothing:
            return
        case .refuse(let why):
            if let why { sendError = why }
            return
        case .holdForLaunch, .holdForSignIn, .launchAnyway:
            let taken = decision == .launchAnyway ? ctrl.sendLaunchAnyway(draftText)
                : ctrl.hold(draftText, until: decision == .holdForLaunch ? .launch : .signIn)
            guard taken else { return }
            sendError = nil
            draftText = ""
            model.chats.setDraft("", key: draftKey)
            ctrl.showOwnSend()
            return
        case .submit:
            break
        }
        guard let session else { return }
        if attachmentManager.hasFailed {
            sendError = "Remove or retry the attachment that failed"
            return
        }
        if attachmentManager.hasUploading {
            if force {
                sendError = "Wait for the upload to finish"
                return
            }
            queuedSendAfterUpload = true
            return
        }
        queuedSendAfterUpload = false
        let original = draftText
        // The box clears, then the bubble appears in its final place: one frame (`ZeroKitPromptSend`).
        guard let sent = ZeroKitPromptSend.begin(text, machineId: machineId, files: attachmentManager, bubbles: ctrl, clearBox: {
            ownSend = ComposerPrimaryButton.OwnSend(stop: ComposerPrimaryButton.canInterrupt(sendBox, caps: headerState.capabilities, own: ownSend))
            sending = true
            sendError = nil
            overridableRefusal = nil
            draftText = ""
            slashClosedFor = nil
            mentionClosedFor = nil
            mentionCompleter.clear()
        }) else {
            sendError = "An attachment is not ready yet"
            return
        }
        sendTask = Task { @MainActor in
            let (receipt, giveBack) = await sent.finish(
                session: session, force: force, files: attachmentManager, machineId: machineId,
                boxEmpty: { draftText.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty })
            sending = false
            ownSend?.command = receipt.commandId
            guard giveBack else { return }
            draftText = ZeroKitPromptSend.givenBack(original, into: draftText)
            let words = ZeroKitSend.refusalWords(reason: receipt.reason, message: receipt.message,
                                                 agentVersion: receipt.diagnosis?.agentVersion, agentName: agentDisplayName)
            sendError = words
            overridableRefusal = receipt.overridable ? (words, receipt.reason) : nil
        }
    }

    /// Stop; while its own send holds the terminal's write gate, once that send's receipt is in (the gate is let go
    /// with it, and refuses a stop until then).
    private func stopAgent() {
        guard let session else { return }
        let first = sending ? sendTask : nil
        Task { @MainActor in
            await first?.value
            let r = await session.stop()
            if r.receipt == "refused" {
                sendError = ZeroKitCommandCatalog.reasonDescription(r.reason, agentName: agentDisplayName, fallback: r.message).text
            }
        }
    }

    private func openSubagentPanel(conversationId: String, title: String) {
        let trimmedId = conversationId.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmedId.isEmpty else { return }
        let childSession = model.chats.session(machineId: machineId, conversationId: trimmedId)
        let subCtrl: ZeroKitChatController
        if let existing = subagentPanel, existing.conversationId == trimmedId {
            subCtrl = existing.controller
        } else {
            subCtrl = ZeroKitChatController(machineId: machineId, paneId: paneId, model: model)
        }
        subCtrl.showsRequestsInNativeDock = false
        subCtrl.onPresentMediaModal = { items, index in
            guard !items.isEmpty else { return }
            mediaModal = (items, max(0, min(items.count - 1, index)))
            subCtrl.isMediaModalOpen = true
        }
        subCtrl.onOpenSubagent = { nextId, nextTitle in
            openSubagentPanel(conversationId: nextId, title: nextTitle)
        }
        subagentPanel = ZeroKitSubagentPanelState(
            conversationId: trimmedId,
            title: title.isEmpty ? "Sub-agent" : title,
            controller: subCtrl,
            session: childSession,
            error: childSession == nil ? "Unable to load sub-agent conversation." : nil
        )
        model.showSubagent(trimmedId, machineId: machineId, paneId: paneId)
    }

    private func closeSubagentPanel() {
        subagentPanel = nil
        model.showSubagent(nil, machineId: machineId, paneId: paneId)
    }

    private func openFindBar(controller ctrl: ZeroKitChatController) {
        isFindBarVisible = true
        isFindFieldFocused = true
        if !findQuery.isEmpty {
            ctrl.updateSearchQuery(findQuery, jumpToFirst: true)
        }
    }

    private func dismissFindBar(controller ctrl: ZeroKitChatController) {
        isFindBarVisible = false
        findQuery = ""
        findCurrent = 0
        findTotal = 0
        ctrl.updateSearchQuery("", jumpToFirst: false)
        if !automaticallyHideComposer {
            ctrl.focusComposer()
        } else if let canvas = ctrl.canvasView, let w = canvas.window {
            w.makeFirstResponder(canvas)
        }
    }

    private func decodeDataURLImage(_ url: String) -> NSImage? {
        guard let comma = url.firstIndex(of: ","),
              let data = Data(base64Encoded: String(url[url.index(after: comma)...])) else { return nil }
        return NSImage(data: data)
    }

    private func formatBytes(_ n: UInt64) -> String {
        ByteCountFormatter.string(fromByteCount: Int64(n), countStyle: .file)
    }
}

private struct ZeroKitSubagentPanelState: Equatable {
    let conversationId: String
    var title: String
    var controller: ZeroKitChatController
    var session: ChatSession?
    var error: String?

    static func == (lhs: Self, rhs: Self) -> Bool {
        lhs.conversationId == rhs.conversationId
            && lhs.title == rhs.title
            && lhs.error == rhs.error
            && lhs.session === rhs.session
    }
}

/// Which row of a popup list the pointer's highlight is on. A row keeps it until the pointer enters another row or
/// leaves the list: between two rows the pointer is on no row, and giving the highlight up there made it jump to
/// the chosen row and back on every move from one row to the next.
enum PopupRowHover {
    enum Event: Equatable { case rowEntered(String), rowLeft(String), listLeft }

    static func next(_ current: String?, _ event: Event) -> String? {
        switch event {
        case .rowEntered(let id): return id
        case .rowLeft: return current
        case .listLeft: return nil
        }
    }
}

extension View {
    /// A popup row: the whole row takes the pointer and clicks; `hovered` names the row the pointer was last on.
    fileprivate func popupRowHover(_ id: String, hovered: Binding<String?>) -> some View {
        contentShape(Rectangle())
            .onHover { inside in
                let next = PopupRowHover.next(hovered.wrappedValue, inside ? .rowEntered(id) : .rowLeft(id))
                if next != hovered.wrappedValue { hovered.wrappedValue = next }
            }
    }

    /// The rows of a popup list: the pointer leaving them gives the highlight back. The gaps between the rows are the
    /// list's too: without a shape there, the pointer crossing from one row to the next left the list for a moment and
    /// the highlight went to the current option in between.
    fileprivate func popupRowList(hovered: Binding<String?>) -> some View {
        contentShape(Rectangle()).onHover { inside in
            if !inside, hovered.wrappedValue != nil { hovered.wrappedValue = PopupRowHover.next(hovered.wrappedValue, .listLeft) }
        }
    }
}

/// AppKit NSTextView composer supporting Return to submit (when IME is idle),
/// Shift+Return / Option+Return to insert newlines, file/image paste & drop, popup key handling, and auto-growing 1..8 lines.
struct ZeroKitComposerTextView: NSViewRepresentable {
    @Binding var text: String
    @Binding var measuredHeight: CGFloat
    @Binding var cursorUTF16Offset: Int
    let textColor: NSColor
    let placeholderColor: NSColor
    let accentColor: NSColor
    let isDisabled: Bool
    let canAttach: Bool
    let hasPopup: Bool
    /// A list or popup that keeps the arrow keys is open (the `/`, `$`, `@` list, the model or effort popup).
    let hasMenu: Bool
    let hasActiveFind: Bool
    weak var controller: ZeroKitChatController?
    let onActivatePane: () -> Void
    let onMovePopupSelection: (Int) -> Void
    let onAcceptPopup: () -> Void
    let onCancelPopup: () -> Void
    let onAttachFileURLs: ([URL]) -> Void
    let onAttachImageData: (Data, String, String?) -> Void
    let onRequestFindBar: () -> Void
    let onStepFindMatch: (Int) -> Void
    /// The box shows a prompt from history (or its own text back): the draft follows.
    let onHistoryText: (String) -> Void
    let onSubmit: () -> Void

    func makeCoordinator() -> Coordinator {
        Coordinator(parent: self)
    }

    func makeNSView(context: Context) -> ComposerScrollView {
        let scroll = ComposerScrollView()
        scroll.drawsBackground = false
        scroll.hasVerticalScroller = false
        scroll.hasHorizontalScroller = false
        scroll.borderType = .noBorder
        scroll.autohidesScrollers = true
        scroll.automaticallyAdjustsContentInsets = false

        let tv = ZeroKitInputTextView(frame: .zero)
        tv.drawsBackground = false
        tv.isRichText = false
        tv.importsGraphics = false
        tv.isAutomaticQuoteSubstitutionEnabled = false
        tv.isAutomaticDashSubstitutionEnabled = false
        tv.isAutomaticTextReplacementEnabled = false
        tv.allowsUndo = true
        tv.registerForDraggedTypes([.fileURL, .png, .tiff])
        tv.font = .systemFont(ofSize: 13.5)
        tv.textColor = textColor
        tv.placeholderColor = placeholderColor
        tv.insertionPointColor = accentColor
        tv.textContainerInset = NSSize(width: 4, height: 2)
        tv.textContainer?.widthTracksTextView = true
        tv.textContainer?.containerSize = NSSize(width: 400, height: CGFloat.greatestFiniteMagnitude)
        tv.isHorizontallyResizable = false
        tv.isVerticallyResizable = true
        tv.maxSize = NSSize(width: CGFloat.greatestFiniteMagnitude, height: CGFloat.greatestFiniteMagnitude)
        tv.minSize = NSSize(width: 0, height: 20)
        tv.delegate = context.coordinator
        // The box's height follows the text's layout, whatever changed it (typing, text an input method has not
        // committed yet, a paste, a programmatic change, a new width).
        tv.layoutManager?.delegate = context.coordinator
        context.coordinator.textView = tv
        wireCallbacks(on: tv, coordinator: context.coordinator)
        tv.string = text
        tv.selectedRanges = Self.selection(afterSetting: text, over: "", selection: []).map { NSValue(range: $0) }

        scroll.documentView = tv
        scroll.textView = tv
        controller?.composerTextView = tv
        return scroll
    }

    /// Where the caret is after the box's text was set from outside (not typed): text that arrives in an empty box
    /// (the pane's draft, when its tab is shown again) has the caret at its end, where typing goes on; over text
    /// that was there, the selection stays where it was, cut to the new length (ranges past it are dropped).
    static func selection(afterSetting new: String, over old: String, selection: [NSRange]) -> [NSRange] {
        let length = (new as NSString).length
        if old.isEmpty { return [NSRange(location: length, length: 0)] }
        return selection.compactMap { r in
            r.location <= length ? NSRange(location: r.location, length: min(r.length, length - r.location)) : nil
        }
    }

    func updateNSView(_ scroll: ComposerScrollView, context: Context) {
        context.coordinator.parent = self
        guard let tv = scroll.textView else { return }
        if controller?.composerTextView !== tv {
            controller?.composerTextView = tv
        }
        if tv.string != text && !tv.hasMarkedText() {
            tv.history.edited()
            let sel = Self.selection(afterSetting: text, over: tv.string, selection: tv.selectedRanges.map(\.rangeValue))
            tv.string = text
            if !sel.isEmpty { tv.selectedRanges = sel.map { NSValue(range: $0) } }
        }
        tv.isEditable = !isDisabled
        tv.canAttach = canAttach
        tv.hasPopup = hasPopup
        tv.hasMenu = hasMenu
        tv.hasActiveFind = hasActiveFind
        // The text's colour is set again only when it changed, and never while an input method composes: setting it
        // edits the attributes of the whole text, which is then laid out again from its start, apart from the
        // input method's own edit, so the lines of text that did not change could move between the two passes.
        if tv.appliedTextColor != textColor && !tv.hasMarkedText() {
            tv.appliedTextColor = textColor
            tv.textColor = textColor
        }
        tv.placeholderColor = placeholderColor
        tv.insertionPointColor = accentColor
        wireCallbacks(on: tv, coordinator: context.coordinator)
    }

    private func wireCallbacks(on tv: ZeroKitInputTextView, coordinator: Coordinator) {
        tv.onSubmit = { [weak coordinator] in coordinator?.parent.onSubmit() }
        tv.onActivatePane = { [weak coordinator] in coordinator?.parent.onActivatePane() }
        tv.onMovePopupSelection = { [weak coordinator] d in coordinator?.parent.onMovePopupSelection(d) }
        tv.onAcceptPopup = { [weak coordinator] in coordinator?.parent.onAcceptPopup() }
        tv.onCancelPopup = { [weak coordinator] in coordinator?.parent.onCancelPopup() }
        tv.onAttachFileURLs = { [weak coordinator] urls in coordinator?.parent.onAttachFileURLs(urls) }
        tv.onAttachImageData = { [weak coordinator] data, name, mime in coordinator?.parent.onAttachImageData(data, name, mime) }
        tv.onRequestFindBar = { [weak coordinator] in coordinator?.parent.onRequestFindBar() }
        tv.onStepFindMatch = { [weak coordinator] d in coordinator?.parent.onStepFindMatch(d) }
        tv.promptHistory = { [weak coordinator] in coordinator?.parent.controller?.timeline.promptHistory() ?? [] }
        tv.onHistoryText = { [weak coordinator] text in coordinator?.parent.onHistoryText(text) }
    }

    static func dismantleNSView(_ scroll: ComposerScrollView, coordinator: Coordinator) {
        if let tv = scroll.textView, coordinator.parent.controller?.composerTextView === tv {
            coordinator.parent.controller?.composerTextView = nil
        }
    }

    @MainActor final class Coordinator: NSObject, NSTextViewDelegate, NSLayoutManagerDelegate {
        var parent: ZeroKitComposerTextView
        weak var textView: ZeroKitInputTextView?
        init(parent: ZeroKitComposerTextView) { self.parent = parent }

        /// The text's layout is complete: the height is measured again, after the layout pass.
        nonisolated func layoutManager(_ layoutManager: NSLayoutManager, didCompleteLayoutFor textContainer: NSTextContainer?,
                                       atEnd layoutFinishedFlag: Bool) {
            guard layoutFinishedFlag else { return }
            Task { @MainActor [weak self] in self?.recomputeHeight() }
        }

        func textDidChange(_ notification: Notification) {
            guard let tv = notification.object as? NSTextView else { return }
            if parent.text != tv.string {
                parent.text = tv.string
            }
            let loc = tv.selectedRange().location
            if parent.cursorUTF16Offset != loc {
                parent.cursorUTF16Offset = loc
            }
        }

        func textViewDidChangeSelection(_ notification: Notification) {
            guard let tv = notification.object as? NSTextView else { return }
            let loc = tv.selectedRange().location
            if parent.cursorUTF16Offset != loc {
                parent.cursorUTF16Offset = loc
            }
        }

        /// The height of the text as laid out (marked text included): one line to the box's maximum, scrolling beyond.
        func recomputeHeight() {
            guard let tv = textView,
                  let lm = tv.layoutManager,
                  let tc = tv.textContainer else { return }
            if tv.string.isEmpty {
                let target: CGFloat = 22
                if abs(parent.measuredHeight - target) > 0.5 {
                    parent.measuredHeight = target
                }
                if let sv = tv.enclosingScrollView, sv.hasVerticalScroller {
                    sv.hasVerticalScroller = false
                }
                return
            }
            lm.ensureLayout(for: tc)
            let used = lm.usedRect(for: tc)
            let raw = ceil(used.height + tv.textContainerInset.height * 2 + 2)
            let target = min(166, max(22, raw))
            if abs(parent.measuredHeight - target) > 0.5 {
                parent.measuredHeight = target
            }
            if let sv = tv.enclosingScrollView {
                let needsScroll = raw > ComposerClipView.scrollsAbove
                if sv.hasVerticalScroller != needsScroll {
                    sv.hasVerticalScroller = needsScroll
                }
            }
        }
    }

    final class ComposerScrollView: NSScrollView {
        weak var textView: ZeroKitInputTextView?
        private var lastW: CGFloat = 0

        override init(frame frameRect: NSRect) {
            super.init(frame: frameRect)
            contentView = ComposerClipView()
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) {
            fatalError("init(coder:) is not supported")
        }

        override func layout() {
            super.layout()
            let w = contentSize.width
            if abs(w - lastW) > 1 {
                lastW = w
                // The text container follows the view's width less its insets (`widthTracksTextView`).
                textView?.frame.size.width = w
            }
        }
    }

    /// The box's lines never scroll while its text fits the box's tallest height: the box grows to them instead.
    /// The text is laid out a frame before the box takes its new height, and keeping the caret's new line in view
    /// in that frame scrolled every line up by one and back down when the box grew, a flicker at each new line.
    final class ComposerClipView: NSClipView {
        /// The tallest the text gets without scrolling (`Coordinator.recomputeHeight`).
        static let scrollsAbove: CGFloat = 168

        override func constrainBoundsRect(_ proposedBounds: NSRect) -> NSRect {
            var r = super.constrainBoundsRect(proposedBounds)
            if let doc = documentView, doc.frame.height <= Self.scrollsAbove { r.origin.y = 0 }
            return r
        }
    }

    /// The message box: a pane's keyboard view (the focus moved to another pane takes the keyboard from it).
    final class ZeroKitInputTextView: NSTextView, PaneKeyboardView {
        var placeholderColor: NSColor = .secondaryLabelColor
        /// The text colour last applied to the text.
        var appliedTextColor: NSColor?
        var canAttach: Bool = false
        var hasPopup: Bool = false
        var hasMenu: Bool = false
        var hasActiveFind: Bool = false
        var onSubmit: (() -> Void)?
        var onActivatePane: (() -> Void)?
        var onMovePopupSelection: ((Int) -> Void)?
        var onAcceptPopup: (() -> Void)?
        var onCancelPopup: (() -> Void)?
        var onAttachFileURLs: (([URL]) -> Void)?
        var onAttachImageData: ((Data, String, String?) -> Void)?
        var onRequestFindBar: (() -> Void)?
        var onStepFindMatch: ((Int) -> Void)?
        /// The conversation's prompts, newest first.
        var promptHistory: (() -> [String])?
        var onHistoryText: ((String) -> Void)?
        var history = ZeroKitPromptHistory()

        override var acceptsFirstResponder: Bool { isEditable }

        override func performKeyEquivalent(with event: NSEvent) -> Bool {
            if event.type == .keyDown {
                let mods = event.modifierFlags.intersection(.deviceIndependentFlagsMask)
                let chars = event.charactersIgnoringModifiers?.lowercased()
                if mods == .command, chars == "f" {
                    onRequestFindBar?()
                    return true
                }
                if hasActiveFind, mods == .command, chars == "g" {
                    onStepFindMatch?(1)
                    return true
                }
                if hasActiveFind, mods == [.command, .shift], chars == "g" {
                    onStepFindMatch?(-1)
                    return true
                }
            }
            return super.performKeyEquivalent(with: event)
        }

        @objc override func performFindPanelAction(_ sender: Any?) {
            dispatchFindTag(sender)
        }

        @objc override func performTextFinderAction(_ sender: Any?) {
            dispatchFindTag(sender)
        }

        private func dispatchFindTag(_ sender: Any?) {
            let tag = (sender as? NSControl)?.tag ?? (sender as? NSMenuItem)?.tag ?? 1
            if hasActiveFind && tag == 2 {
                onStepFindMatch?(1)
            } else if hasActiveFind && tag == 3 {
                onStepFindMatch?(-1)
            } else {
                onRequestFindBar?()
            }
        }

        override func mouseDown(with event: NSEvent) {
            if let w = window, w.firstResponder !== self {
                w.makeFirstResponder(self)
            }
            onActivatePane?()
            super.mouseDown(with: event)
        }

        /// The pasteboard Paste reads (the general one; tests use their own).
        var pasteboard: NSPasteboard = .general

        enum PastedAttachment: Equatable {
            case files([URL])
            case image(Data)
        }

        /// What a paste or drop of `pb` attaches: file URLs as files; image data (as PNG) when there is no
        /// text besides it, or the text is only the image's address (a browser's copied image). Text with an
        /// image (an editor's mixed selection) is not an attachment: it pastes as text.
        static func pastedAttachment(from pb: NSPasteboard) -> PastedAttachment? {
            if let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL], !urls.isEmpty {
                return .files(urls)
            }
            let hasImage = pb.availableType(from: [.png, .tiff]) != nil
            guard hasImage else { return nil }
            if let text = pb.string(forType: .string)?.trimmingCharacters(in: .whitespacesAndNewlines), !text.isEmpty {
                let isAddress = !text.contains(where: \.isWhitespace) && URL(string: text)?.scheme != nil
                guard isAddress else { return nil }
            }
            if let png = pb.data(forType: .png), !png.isEmpty {
                return .image(png)
            }
            if let tiff = pb.data(forType: .tiff),
               let rep = NSBitmapImageRep(data: tiff),
               let png = rep.representation(using: .png, properties: [:]) {
                return .image(png)
            }
            return nil
        }

        // A plain text view reads only text, so AppKit disables Paste (and ⌘V never arrives) when the
        // pasteboard holds just an image or a file. Attachments are readable here whenever they can be attached.
        override var readablePasteboardTypes: [NSPasteboard.PasteboardType] {
            let base = super.readablePasteboardTypes
            guard canAttach else { return base }
            return base + [.fileURL, .png, .tiff].filter { !base.contains($0) }
        }

        override func validateUserInterfaceItem(_ item: any NSValidatedUserInterfaceItem) -> Bool {
            if item.action == #selector(paste(_:)) {
                guard isEditable else { return false }
                if canAttach && Self.pastedAttachment(from: pasteboard) != nil { return true }
                return pasteboard.availableType(from: super.readablePasteboardTypes) != nil
            }
            return super.validateUserInterfaceItem(item)
        }

        override func validateMenuItem(_ menuItem: NSMenuItem) -> Bool {
            if menuItem.action == #selector(paste(_:)) {
                return validateUserInterfaceItem(menuItem)
            }
            return super.validateMenuItem(menuItem)
        }

        override func paste(_ sender: Any?) {
            if canAttach && handlePasteboardAttachments(pasteboard) {
                return
            }
            _ = readSelection(from: pasteboard)
        }

        override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
            if canAttach && Self.pastedAttachment(from: sender.draggingPasteboard) != nil {
                return .copy
            }
            return super.draggingEntered(sender)
        }

        override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
            if canAttach && handlePasteboardAttachments(sender.draggingPasteboard) {
                return true
            }
            return super.performDragOperation(sender)
        }

        private func handlePasteboardAttachments(_ pb: NSPasteboard) -> Bool {
            switch Self.pastedAttachment(from: pb) {
            case .files(let urls)?:
                onAttachFileURLs?(urls)
                return true
            case .image(let png)?:
                onAttachImageData?(png, "Pasted image.png", "image/png")
                return true
            case nil:
                return false
            }
        }

        override func keyDown(with event: NSEvent) {
            if hasMarkedText() {
                super.keyDown(with: event)
                return
            }
            // Only the modifiers a person holds: the arrow keys carry the numeric-pad and function flags, Caps Lock its own.
            let mods = event.modifierFlags.intersection([.shift, .control, .option, .command])
            if hasPopup && mods.isEmpty {
                switch event.keyCode {
                case 125: // Down
                    onMovePopupSelection?(1)
                    return
                case 126: // Up
                    onMovePopupSelection?(-1)
                    return
                case 48: // Tab
                    onAcceptPopup?()
                    return
                case 53: // Esc
                    onCancelPopup?()
                    return
                case 36, 76: // Return
                    onAcceptPopup?()
                    return
                default:
                    break
                }
            }
            if let key: ZeroKitPromptHistory.Key = event.keyCode == 126 ? .up : event.keyCode == 125 ? .down
                : event.keyCode == 53 ? .escape : nil {
                let outcome = history.key(key, text: string, selection: selectedRange(), isMultiline: showsSeveralLines,
                                          modified: !mods.isEmpty, blocked: !isEditable || hasMenu,
                                          prompts: { self.promptHistory?() ?? [] })
                switch outcome {
                case .pass:
                    break
                case .consumed:
                    return
                case .show(let text):
                    showHistoryText(text)
                    return
                }
            }
            if event.keyCode == 53 && mods.isEmpty { // Esc for queued upload send cancellation
                onCancelPopup?()
            }
            if event.keyCode == 36 || event.keyCode == 76 {
                if mods.contains(.shift) || mods.contains(.option) {
                    insertNewlineIgnoringFieldEditor(nil)
                    return
                }
                if !mods.contains(.command) && !mods.contains(.control) {
                    onSubmit?()
                    return
                }
            }
            super.keyDown(with: event)
        }

        /// The text as laid out takes more than one line (wrapped, or with a line break).
        private var showsSeveralLines: Bool {
            guard let lm = layoutManager, let tc = textContainer else { return false }
            lm.ensureLayout(for: tc)
            let glyphs = lm.numberOfGlyphs
            guard glyphs > 0 else { return false }
            var first = NSRange()
            lm.lineFragmentRect(forGlyphAt: 0, effectiveRange: &first)
            return NSMaxRange(first) < glyphs
        }

        /// A change of the text by browsing, not an edit.
        private var recalling = false

        override func didChangeText() {
            if !recalling { history.edited() }
            super.didChangeText()
        }

        /// A recalled prompt (or the box's own text) in the box, the caret at its end, as one change Undo takes back.
        private func showHistoryText(_ text: String) {
            let whole = NSRange(location: 0, length: (string as NSString).length)
            recalling = true
            if shouldChangeText(in: whole, replacementString: text) {
                replaceCharacters(in: whole, with: text)
                didChangeText()
            }
            recalling = false
            let end = (text as NSString).length
            setSelectedRange(NSRange(location: end, length: 0))
            scrollRangeToVisible(NSRange(location: end, length: 0))
            onHistoryText?(text)
        }

        override func draw(_ dirtyRect: NSRect) {
            super.draw(dirtyRect)
            if string.isEmpty {
                let attrs: [NSAttributedString.Key: Any] = [
                    .font: font ?? NSFont.systemFont(ofSize: 13.5),
                    .foregroundColor: placeholderColor.withAlphaComponent(0.68)
                ]
                let x = textContainerInset.width + (textContainer?.lineFragmentPadding ?? 5)
                let y = textContainerInset.height
                ("Message…" as NSString).draw(at: NSPoint(x: x, y: y), withAttributes: attrs)
            }
        }
    }
}
#endif
