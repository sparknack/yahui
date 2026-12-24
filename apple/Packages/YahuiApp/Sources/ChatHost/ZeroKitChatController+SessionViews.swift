import AppState
import CoreGraphics
import DesignSystem
import Foundation
import ZeroKitCore

/// A button at the trailing edge of a queue row.
struct QueueRowButton {
    let hitId: String
    let label: String
    let primary: Bool
}

/// What a control of the session views does.
enum SessionAction: Equatable {
    case openTerminal
    case launchAnswer(requestId: String, optionId: String, inTerminal: Bool)
    case launchDetails
    case launchAnyway
    case heldEdit(String)
    case heldSend(String)
    case heldAnyway(String)
    case heldDismiss(String)
    case heldUnblock(String)
    case queuedEdit(String)
    case queuedSteer
}

/// The session's state around the transcript (`ZeroKitSessionViews.swift`): the launch drawn in place of the
/// conversation and the messages held for it, the banner above the transcript, the sign-in card and the messages
/// queued at the agent at the transcript's end. Shared by the Mac and the touch host; taps come through `handleAction`.
extension ZeroKitChatController {
    // MARK: - The launch and the held messages

    /// A message the composer sends now waits for the agent (the launch is starting, asking or ready).
    public var launchHoldsSends: Bool { launch?.holds == true && !(session?.viewOnly ?? false) }

    /// The agent's name as the views say it.
    var agentName: String { timeline.header.agentName ?? launch?.name ?? "The agent" }

    /// A held message signed out can be sent now: the conversation takes messages and no dialog waits.
    var canSendHeld: Bool {
        let c = timeline.composer
        return c.mode == "send" && c.canSend && timeline.header.capabilities.unavailable["prompt.submit"] != "request_pending"
    }

    /// The composer's text, sent while the launch holds or while the agent is signed out: it waits here, never typed
    /// into the terminal. For the launch it goes by itself, in order, one at a time; for the sign-in only its Send
    /// sends it. False when nothing holds it.
    @discardableResult
    public func hold(_ text: String, until: ZeroKitHeldMessage.Until) -> Bool {
        guard !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return false }
        switch until {
        case .launch:
            guard launchHoldsSends, let launch else { return false }
            heldSeq += 1
            heldMessages.append(ZeroKitHeldMessage(id: "h\(heldSeq)", text: text, state: nil, launchId: launch.id))
            pumpLaunch()
        case .signIn:
            guard launch == nil, let session, !session.viewOnly, ZeroKitSend.holdsForSignIn(timeline.composer) else { return false }
            heldSeq += 1
            heldMessages.append(ZeroKitHeldMessage(id: "h\(heldSeq)", text: text, state: nil, launchId: "", until: .signIn))
        }
        requestRender(immediateWake: true)
        return true
    }

    /// The box's text sent anyway to the launch (`launch.send` with `force`, confirmed): its row says Sending…, then
    /// Sent or what became of it; it is never sent again by itself. Not while a message of the launch is on its way or
    /// its result is unknown.
    @discardableResult
    public func sendLaunchAnyway(_ text: String) -> Bool {
        guard let l = launch, !(session?.viewOnly ?? false), !text.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty,
              !heldMessages.contains(where: { $0.state == "sending" || $0.state == "unknown" }) else { return false }
        heldSeq += 1
        let id = "h\(heldSeq)"
        heldMessages.append(ZeroKitHeldMessage(id: id, text: text, state: "sending", launchId: l.id, force: true))
        submitLaunchSend(id: id, launchId: l.id, text: text, force: true)
        requestRender(immediateWake: true)
        return true
    }

    /// A message held for the sign-in sent (its Send once signed in; `force`: Send anyway, confirmed, while still
    /// signed out).
    public func sendHeld(_ id: String, force: Bool) {
        guard heldMessages.contains(where: { $0.id == id && $0.until == .signIn && $0.state == nil }),
              !heldMessages.contains(where: { $0.state == "sending" }) else { return }
        let c = timeline.composer
        guard c.mode == "send", timeline.header.capabilities.unavailable["prompt.submit"] != "request_pending",
              force || c.canSend else { return }
        submitHeld(id, force: force)
    }

    /// Send anyway asked from a launch's card (`box`: the box's text) or a held message's row: the question goes to
    /// the box that asks it (the Mac's view when it is there, else the composer model).
    func askAnyway(_ target: ZeroKitAnywayAsk.Target) {
        let reason = target == .box ? launch?.reason : timeline.composer.sendReason
        let ask = ZeroKitAnywayAsk(target: target, question: ZeroKitSend.anywayQuestion(reason: reason, agentName: agentName))
        if let cb = onAskAnyway { cb(ask) } else { composer.ask(ask) }
    }

    /// A send of the box's text made here, refused: said where the box says its own send's refusal.
    func reportRefusal(_ r: ZeroKitComposerModel.Refusal) {
        if let cb = onSendRefused { cb(r) } else { composer.refused(r) }
    }

    /// The launch changed (`attach`). A new one: the placeholder's messages are this launch's, messages typed for
    /// another launch are never sent by this one, and one that needs the terminal gives the waiting messages back.
    /// Gone with a conversation bound (`handedOver`): they go to that conversation. Gone without one: they go back
    /// into the composer.
    func applyLaunch(_ next: ZeroKitLaunch?, handedOver: Bool) {
        let was = launch
        launch = next
        composer.launch = next
        launchDetailsOpen = launchDetailsOpen && next?.view == .terminal
        if launchAnswering != nil && next?.view != .ask { launchAnswering = nil }
        if let l = next {
            launchCarried = false
            if was?.id.isEmpty == true {
                for i in heldMessages.indices where heldMessages[i].until == .launch && heldMessages[i].launchId.isEmpty {
                    heldMessages[i].launchId = l.id
                }
            }
            heldMessages.removeAll { $0.until == .launch && $0.launchId != l.id && $0.state == "sent" }
            returnWaiting { $0.launchId != l.id }
            if !l.holds { returnWaiting() }
        } else if handedOver {
            launchStall = nil
            launchCarried = true
            heldMessages.removeAll { $0.until == .launch && $0.state == "sent" }
        } else {
            launchStall = nil
            launchCarried = false
            returnWaiting()
            heldMessages.removeAll { $0.until == .launch }
        }
        pumpLaunch()
    }

    /// Waiting launch messages (those `of` keeps, else all) back into the composer, in their order, above its text.
    func returnWaiting(_ of: (ZeroKitHeldMessage) -> Bool = { _ in true }) {
        let back = heldMessages.filter { $0.until == .launch && $0.state == nil && of($0) }
        guard !back.isEmpty else { return }
        heldMessages.removeAll { m in back.contains { $0.id == m.id } }
        takeBackToComposer(back.map(\.text), [])
    }

    /// The first waiting launch message goes when it can: with `launch.send` while the launch is ready, with
    /// `prompt.submit` once the conversation it was handed over to lists it; never while a held message is on its way
    /// or one's result is unknown.
    func pumpLaunch() {
        guard let next = heldMessages.first(where: { $0.until == .launch && $0.state == nil }),
              !heldMessages.contains(where: { $0.state == "sending" || $0.state == "unknown" }) else { return }
        if let l = launch {
            guard l.ready, launchStall != launchJSON else { return }
            setHeld(next.id) { $0.state = "sending" }
            submitLaunchSend(id: next.id, launchId: l.id, text: next.text, force: false)
        } else if launchCarried {
            guard timeline.header.capabilities.canSubmitPrompt, !composer.sending,
                  !timeline.outbox.contains(where: { $0.kind == "prompt.submit" && $0.unconfirmed == nil
                      && ($0.receipt == "pending" || ($0.receipt == "unknown" && !$0.resolved)) }) else { return }
            submitHeld(next.id, force: false)
        }
        requestRender(immediateWake: true)
    }

    /// `launch.send` of a held message; its receipt comes to `launchSent` (again once a followed outcome resolves).
    private func submitLaunchSend(id: String, launchId: String, text: String, force: Bool) {
        guard let model else { return }
        let mid = machineId, pid = paneId
        var input: [String: JSONValue] = ["launch_id": .string(launchId), "text": .string(text)]
        if force { input["force"] = .bool(true) }
        Task { @MainActor [weak self] in
            let r = await model.submitLaunchCommand("launch.send", machineId: mid, paneId: pid, input: input,
                                                    done: { [weak self] final in self?.launchSent(id, final) })
            self?.launchSent(id, r)
        }
    }

    /// A held message sent to the conversation with `prompt.submit` (`force`: anyway). Taken, the outbox follows it
    /// from here; refused, its text is the user's again with the refusal's words.
    func submitHeld(_ id: String, force: Bool) {
        guard let session, let m = heldMessages.first(where: { $0.id == id && $0.state == nil }) else { return }
        setHeld(id) { $0.state = "sending" }
        Task { @MainActor [weak self] in
            let r = await session.send(m.text, attachments: [], force: force)
            guard let self else { return }
            self.heldMessages.removeAll { $0.id == id }
            if r.receipt == "refused" {
                self.takeBackToComposer([m.text], [])
                self.reportRefusal(.init(reason: r.reason, message: r.message, overridable: r.overridable, diagnosis: r.diagnosis))
            }
            if !self.heldMessages.contains(where: { $0.until == .launch }) { self.launchCarried = false }
            self.pumpLaunch()
            self.requestRender(immediateWake: true)
        }
    }

    /// A `launch.send`'s receipt. Delivered: sent (after a hand-over the conversation's record shows it: the row goes).
    /// On its way: its result unknown until it resolves, and the messages waiting after it are the user's again.
    /// Refused not ready or the launch ended (this launch's, not sent anyway): it waits again, not sent again until
    /// the launch changes. Refused otherwise: it and the messages after it are the user's again, with the refusal's
    /// words.
    func launchSent(_ id: String, _ r: AppModel.LaunchReceipt) {
        guard let m = heldMessages.first(where: { $0.id == id }) else { return }
        switch r.receipt {
        case "delivered":
            if launch != nil { setHeld(id) { $0.state = "sent"; $0.commandId = r.commandId } } else { heldMessages.removeAll { $0.id == id } }
        case "refused":
            let ours = launch.map { m.launchId == $0.id } ?? launchCarried
            if (r.reason == "not_ready" || r.reason == "launch_ended") && ours && !m.force {
                setHeld(id) { $0.state = nil; $0.commandId = nil }
                launchStall = launchJSON
            } else {
                heldMessages.removeAll { $0.id == id }
                let after = heldMessages.filter { $0.until == .launch && $0.state == nil }
                heldMessages.removeAll { h in after.contains { $0.id == h.id } }
                takeBackToComposer([m.text] + after.map(\.text), [])
                reportRefusal(.init(reason: r.reason, message: r.message, overridable: r.overridable, diagnosis: r.diagnosis))
            }
        default:
            setHeld(id) { $0.state = "unknown"; $0.commandId = r.commandId }
            returnWaiting()
        }
        pumpLaunch()
        requestRender(immediateWake: true)
    }

    private func setHeld(_ id: String, _ change: (inout ZeroKitHeldMessage) -> Void) {
        guard let i = heldMessages.firstIndex(where: { $0.id == id }) else { return }
        change(&heldMessages[i])
    }

    /// A launch that ends without a conversation leaves the pane on its terminal, where no view updates this
    /// controller: it is told here, so its waiting messages become a draft and no later launch sends them.
    func followLaunch() {
        guard let model else { return }
        let mid = machineId, pid = paneId
        withObservationTracking {
            _ = model.paneHasChatPage(mid, pid)
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                guard let self, let model = self.model else { return }
                if self.launchJSON != nil, !model.paneHasChatPage(self.machineId, self.paneId) {
                    self.attach(session: self.session, launchJSON: nil)
                }
                self.followLaunch()
            }
        }
    }

    func handleSessionAction(_ act: SessionAction, id: String) {
        switch act {
        case .openTerminal:
            model?.showTerminal(machineId, paneId)
        case let .launchAnswer(rid, oid, inTerminal):
            // An option chosen in the terminal answers nothing here.
            if inTerminal { model?.showTerminal(machineId, paneId); return }
            guard let model, let l = launch, launchAnswering == nil else { return }
            launchAnswering = oid
            let mid = machineId, pid = paneId
            let input: [String: JSONValue] = ["launch_id": .string(l.id), "request_id": .string(rid), "option_id": .string(oid)]
            Task { @MainActor [weak self] in
                let r = await model.submitLaunchCommand("launch.answer", machineId: mid, paneId: pid, input: input, done: { [weak self] _ in
                    self?.launchAnswering = nil
                    self?.requestRender(immediateWake: true)
                })
                // Pending: kept until the followed outcome comes; otherwise the launch's next state says what became of it.
                if r.receipt != "pending" { self?.launchAnswering = nil }
                self?.requestRender(immediateWake: true)
            }
        case .launchDetails:
            launchDetailsOpen.toggle()
        case .launchAnyway:
            guard launch?.overridable == true, !(session?.viewOnly ?? false),
                  !heldMessages.contains(where: { $0.state == "sending" || $0.state == "unknown" }) else { return }
            askAnyway(.box)
        case .heldEdit(let hid):
            guard let m = heldMessages.first(where: { $0.id == hid && $0.state == nil }) else { return }
            heldMessages.removeAll { $0.id == hid }
            takeBackToComposer([m.text], [])
        case .heldDismiss(let hid):
            heldMessages.removeAll { $0.id == hid && $0.state == nil }
        case .heldSend(let hid):
            sendHeld(hid, force: false)
        case .heldAnyway(let hid):
            guard heldMessages.contains(where: { $0.id == hid && $0.state == nil }) else { return }
            askAnyway(.held(hid))
        case .heldUnblock(let hid):
            // Let go: never sent again; the terminal takes input again once its command is resolved.
            guard let m = heldMessages.first(where: { $0.id == hid && $0.state == "unknown" }) else { return }
            heldMessages.removeAll { $0.id == hid }
            if let c = m.commandId, let model {
                let mid = machineId
                Task { @MainActor in _ = await model.resolveLaunchCommand(machineId: mid, commandId: c) }
            }
            pumpLaunch()
        case .queuedEdit(let text):
            guard let session else { return }
            Task { @MainActor [weak self] in
                let r = await session.editQueued(text)
                guard let self, r.receipt != "refused" else { return }
                if let cb = self.onTakeBackToComposer { cb(r.taken.map(\.text), r.taken.flatMap(\.attachmentIds)) }
                else { self.composer.takeBack(r.taken.map(\.text), attachments: r.taken.flatMap(\.attachmentIds)) }
            }
        case .queuedSteer:
            guard let session else { return }
            Task { @MainActor in _ = await session.steer() }
        }
        requestRender(immediateWake: true)
    }

    // MARK: - Launch views

    /// The launch in place of the conversation: its view in the middle of the pane, the held messages at the bottom.
    func drawLaunch(_ l: ZeroKitLaunch, ctx: RenderContext, vpRect: CGRect, colRect: CGRect, palette: ResolvedColors,
                    zoom: Float, hoveredID: String?) {
        let clip = vpRect
        let cardW = min(colRect.width, 480)
        let cardX = colRect.midX - cardW / 2
        let held = heldMessages.filter { $0.until == .launch }
        let heldH = CGFloat(held.reduce(Float(0)) { $0 + heldRowHeight($1, width: Float(colRect.width), zoom: zoom) + 8 })
        let bottom = vpRect.maxY - CGFloat(contentInsetBottom) - 12
        // The middle of the space above the held messages.
        let midY = (vpRect.minY + CGFloat(contentInsetTop) + bottom - heldH) / 2
        switch l.view {
        case .start(let ready):
            let title = ready ? "\(l.name) is ready" : "Starting \(l.name)…"
            let size = CGFloat(15 * zoom)
            let tw = CGFloat(ctx.atlas.measureWidth(text: title, role: .semibold, sizePt: size))
            let ring: CGFloat = ready ? 0 : 26
            let x = colRect.midX - (tw + ring) / 2
            if !ready {
                drawSpinnerRing(ctx: ctx, centerX: Float(x + 8), centerY: Float(midY), radius: 6.5, dotSize: 2.6,
                                color: palette.textSecondary, alpha: 1, clip: clip)
            }
            ctx.drawText(title, xPt: Float(x + ring), yPt: Float(midY) - Float(size) * 0.62, role: .semibold, sizePt: size,
                         color: palette.textPrimary, maxWidthPt: colRect.width - ring, clipPt: clip, layer: .cards)
        case .ask:
            guard let ask = l.ask else { break }
            let c = launchAskCard(l, ask)
            let h = noticeCardHeight(c, width: Float(cardW), zoom: zoom)
            drawNoticeCard(c, rect: CGRect(x: cardX, y: midY - CGFloat(h) / 2, width: cardW, height: CGFloat(h)),
                           ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
        case .signIn:
            let c = signInCard(name: l.name, auth: ZeroKitAuth(state: "signed_out", detail: l.detail))
            let h = noticeCardHeight(c, width: Float(cardW), zoom: zoom)
            drawNoticeCard(c, rect: CGRect(x: cardX, y: midY - CGFloat(h) / 2, width: cardW, height: CGFloat(h)),
                           ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
        case .terminal:
            let c = needsTerminalCard(l)
            let h = noticeCardHeight(c, width: Float(cardW), zoom: zoom)
            let top = max(vpRect.minY + CGFloat(contentInsetTop) + 12, midY - CGFloat(h) / 2)
            drawNoticeCard(c, rect: CGRect(x: cardX, y: top, width: cardW, height: CGFloat(h)),
                           ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
        }
        var y = bottom - heldH + 8
        for m in held {
            let h = CGFloat(heldRowHeight(m, width: Float(colRect.width), zoom: zoom))
            drawHeldRow(m, rect: CGRect(x: colRect.minX, y: y, width: colRect.width, height: h), ctx: ctx, clip: clip,
                        palette: palette, zoom: zoom, hoveredID: hoveredID)
            y += h + 8
        }
    }

    /// A card of the session views: a kicker with its mark, a title, a detail line, a screen's diagnosis behind
    /// Details, and its buttons (one filled, `primary`), on as many lines as the card's width needs.
    struct NoticeCard {
        /// Something is wrong, something is under way, or the agent asks.
        enum Mark { case bad, spinner, ask }
        var mark: Mark
        var kicker: String
        var title: String?
        var detail: String?
        var diagnosis: [String]?
        var buttons: [(id: String, label: String, action: SessionAction)]
        /// The filled button's index (nil: none is).
        var primary: Int? = 0
    }

    /// A launch's ask: what it asks, and its options as the card's buttons (the first affirmative one filled); it is
    /// answered on the card, with no dock. Options that take text are answered in the terminal.
    func launchAskCard(_ l: ZeroKitLaunch, _ ask: ZeroKitChatTimeline.PendingRequest) -> NoticeCard {
        let options = Array(ask.options.filter { !$0.takesText }.prefix(4))
        let title = [ask.title, ask.questions.first?.text ?? ""].first { !$0.isEmpty }
        // Waiting for its answer, the card takes no second one.
        let buttons = launchAnswering != nil ? [] : options.map { o in
            (id: "launch-opt:\(ask.id):\(o.id)", label: o.label,
             action: SessionAction.launchAnswer(requestId: ask.id, optionId: o.id, inTerminal: o.inTerminal))
        }
        let answering = launchAnswering.flatMap { id in options.first { $0.id == id }?.label }
        return NoticeCard(mark: answering == nil ? .ask : .spinner, kicker: answering.map { "Answering · \($0)…" } ?? l.name,
                          title: title, detail: ask.summary.flatMap { $0.isEmpty ? nil : $0 }, diagnosis: nil, buttons: buttons,
                          primary: options.firstIndex { ZeroKitRequestForm.tone(ask, $0) == .primary })
    }

    func signInCard(name: String, auth: ZeroKitAuth) -> NoticeCard {
        let canOpen = composer.canOpenTerminal && !(session?.viewOnly ?? false)
        return NoticeCard(mark: auth.waiting ? .spinner : .bad,
                          kicker: auth.waiting ? "Waiting for sign-in in the terminal…" : "\(name) is signed out",
                          title: auth.waiting ? nil : "\(name) needs you to sign in",
                          detail: auth.detail.flatMap { $0.split(separator: "\n").first.map(String.init) },
                          diagnosis: nil,
                          buttons: canOpen ? [("auth-terminal", auth.waiting ? "Show terminal" : "Open terminal", .openTerminal)] : [])
    }

    func needsTerminalCard(_ l: ZeroKitLaunch) -> NoticeCard {
        let diag = l.screenShape.map { s in
            s.components(separatedBy: "\n") + (l.agentVersion.map { ["", "\(l.name) \($0)"] } ?? [])
        }
        var buttons: [(id: String, label: String, action: SessionAction)] = []
        if composer.canOpenTerminal { buttons.append(("launch-terminal", "Open terminal", .openTerminal)) }
        // Yahui holds the message back on its own reading of the screen: the user may send it anyway.
        if l.overridable && !(session?.viewOnly ?? false) { buttons.append(("launch-anyway", "Send anyway", .launchAnyway)) }
        if diag != nil { buttons.append(("launch-details", launchDetailsOpen ? "Hide details" : "Details", .launchDetails)) }
        return NoticeCard(mark: .bad, kicker: l.name, title: l.terminalText, detail: l.detail,
                          diagnosis: launchDetailsOpen ? diag : nil, buttons: buttons)
    }

    private static let cardPad: Float = 16

    private func cardTitleLines(_ c: NoticeCard, width: Float, zoom: Float) -> [String] {
        c.title.map { wrapLines($0, role: .semibold, sizePt: CGFloat(14.5 * zoom), maxWidthPt: width - Self.cardPad * 2, atlas: lastAtlas) } ?? []
    }

    private func cardDetailLines(_ c: NoticeCard, width: Float, zoom: Float) -> [String] {
        c.detail.map { Array(wrapLines($0, role: .mono, sizePt: CGFloat(11.5 * zoom), maxWidthPt: width - Self.cardPad * 2, atlas: lastAtlas).prefix(3)) } ?? []
    }

    func noticeCardHeight(_ c: NoticeCard, width: Float, zoom: Float) -> Float {
        var h = Self.cardPad + 16 * zoom
        let title = cardTitleLines(c, width: width, zoom: zoom)
        if !title.isEmpty { h += 6 + Float(title.count) * 20 * zoom }
        let detail = cardDetailLines(c, width: width, zoom: zoom)
        if !detail.isEmpty { h += 8 + Float(detail.count) * 16 * zoom }
        if let d = c.diagnosis { h += 10 + Float(min(d.count, 14)) * 15 * zoom + 12 }
        let rows = Set(cardButtonPlaces(c, width: width, zoom: zoom).map(\.row)).count
        if rows > 0 { h += 14 + Float(rows) * 30 + Float(rows - 1) * 8 }
        return h + Self.cardPad
    }

    /// Each button's line and x from the card's text edge: in order, a button that does not fit on its line starts
    /// the next one.
    func cardButtonPlaces(_ c: NoticeCard, width: Float, zoom: Float) -> [(row: Int, x: Float, width: Float)] {
        let room = width - Self.cardPad * 2
        var out: [(row: Int, x: Float, width: Float)] = []
        var row = 0, x: Float = 0
        for b in c.buttons {
            let w = Float(lastAtlas?.measureWidth(text: b.label, role: .semibold, sizePt: CGFloat(12.5 * zoom)) ?? CGFloat(b.label.count) * 7.5) + 28
            if x > 0 && x + w > room { row += 1; x = 0 }
            out.append((row, x, w))
            x += w + 8
        }
        return out
    }

    func drawNoticeCard(_ c: NoticeCard, rect: CGRect, ctx: RenderContext, clip: CGRect, palette: ResolvedColors,
                        zoom: Float, hoveredID: String?) {
        let width = Float(rect.width)
        let border = switch c.mark {
        case .bad: palette.danger.withAlpha(0.45)
        case .ask: palette.link.withAlpha(0.55)
        case .spinner: palette.line
        }
        ctx.addRect(rect, radiusPt: 12, fill: palette.codeBg, border: border, borderWidthPt: c.mark == .ask ? 1 : 0.75, continuous: true,
                    clipPt: clip, layer: .cards)
        let x = Float(rect.minX) + Self.cardPad
        var y = Float(rect.minY) + Self.cardPad
        let kSize = CGFloat(12 * zoom)
        switch c.mark {
        case .bad, .ask:
            ctx.addRect(CGRect(x: CGFloat(x), y: CGFloat(y + 4 * zoom), width: 8, height: 8), radiusPt: 4,
                        fill: c.mark == .bad ? palette.danger : palette.link, clipPt: clip, layer: .cards)
        case .spinner:
            drawSpinnerRing(ctx: ctx, centerX: x + 4, centerY: y + 8 * zoom, radius: 4.5, dotSize: 2, color: palette.textSecondary,
                            alpha: 1, clip: clip)
        }
        ctx.drawText(c.kicker, xPt: x + 16, yPt: y, role: .medium, sizePt: kSize, color: palette.textSecondary,
                     maxWidthPt: CGFloat(width - Self.cardPad * 2 - 16), clipPt: clip, layer: .cards)
        y += 16 * zoom
        let title = cardTitleLines(c, width: width, zoom: zoom)
        if !title.isEmpty {
            y += 6
            for line in title {
                ctx.drawText(line, xPt: x, yPt: y, role: .semibold, sizePt: CGFloat(14.5 * zoom), color: palette.textPrimary,
                             clipPt: clip, layer: .cards)
                y += 20 * zoom
            }
        }
        let detail = cardDetailLines(c, width: width, zoom: zoom)
        if !detail.isEmpty {
            y += 8
            for line in detail {
                ctx.drawText(line, xPt: x, yPt: y, role: .mono, sizePt: CGFloat(11.5 * zoom), color: palette.textSecondary,
                             clipPt: clip, layer: .cards)
                y += 16 * zoom
            }
        }
        if let d = c.diagnosis {
            y += 10
            let shown = Array(d.prefix(14))
            let box = CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(width - Self.cardPad * 2), height: CGFloat(Float(shown.count) * 15 * zoom + 12))
            ctx.addRect(box, radiusPt: 6, fill: palette.isLight ? SIMD4(0, 0, 0, 0.04) : SIMD4(1, 1, 1, 0.05), clipPt: clip, layer: .cards)
            var ly = y + 6
            for line in shown {
                ctx.drawText(line, xPt: x + 8, yPt: ly, role: .mono, sizePt: CGFloat(11 * zoom), color: palette.textPrimary,
                             maxWidthPt: box.width - 16, clipPt: clip, layer: .cards)
                ly += 15 * zoom
            }
            y += Float(box.height)
        }
        guard !c.buttons.isEmpty else { return }
        y += 14
        for (i, (b, place)) in zip(c.buttons, cardButtonPlaces(c, width: width, zoom: zoom)).enumerated() {
            let primary = i == c.primary
            let pill = CGRect(x: CGFloat(x + place.x), y: CGFloat(y + Float(place.row) * 38), width: CGFloat(place.width), height: 30)
            let hover = hoveredID == b.id
            ctx.addRect(pill, radiusPt: 8, fill: primary ? palette.link.withAlpha(hover ? 0.85 : 1) : (hover ? palette.codeHover : palette.codeBg),
                        border: primary ? palette.link : palette.line, borderWidthPt: 0.75, continuous: true, clipPt: clip, layer: .cards)
            ctx.drawText(b.label, xPt: Float(pill.minX) + 14, yPt: Float(pill.minY) + 7.5, role: .semibold, sizePt: CGFloat(12.5 * zoom),
                         color: primary ? (palette.isLight ? SIMD4(1, 1, 1, 1) : SIMD4(0.05, 0.05, 0.07, 1)) : palette.textPrimary,
                         clipPt: clip, layer: .cards)
            sessionActions[b.id] = b.action
            registerButton(ctx, HitRegion(id: b.id, rectPt: pill, clipRectPt: clip, zOrder: 12, role: .button, label: b.label),
                           radiusPt: 8, ink: palette.textPrimary, continuous: true)
            interactiveHitIds.insert(b.id)
        }
    }

    // MARK: - Rows: held here, queued at the agent

    /// The height of a queue row: one line, or with its buttons on a line of their own below the text where beside
    /// its badge and buttons the text would keep too little room (`queueTextRoom`).
    func queueRowHeight(badge: String, buttons: [QueueRowButton], width: Float, zoom: Float) -> Float {
        guard !buttons.isEmpty, let atlas = lastAtlas else { return 40 }
        let badgeW = Float(atlas.measureWidth(text: badge, role: .semibold, sizePt: CGFloat(11.5 * zoom)))
        let buttonsW = buttons.reduce(Float(10)) { $0 + Float(atlas.measureWidth(text: $1.label, role: .medium, sizePt: 11.5)) + 22 }
        return width - (20 + badgeW) - buttonsW < Self.queueTextRoom ? 70 : 40
    }

    /// The least room a queue row's text keeps beside its badge and buttons.
    private static let queueTextRoom: Float = 96

    /// A row in the look of an outbox row: its badge, its text, its buttons at the trailing edge; in a row taller than
    /// one line (`queueRowHeight`) the buttons are on the line below the text. `frame`: draws its card.
    func drawQueueRow(badge: String, badgeColor: SIMD4<Float>, body: String, buttons: [QueueRowButton], rect: CGRect,
                      ctx: RenderContext, clip: CGRect, zoom: Float, hoveredID: String?, palette: ResolvedColors,
                      frame: Bool = true, border: SIMD4<Float>? = nil) {
        if frame {
            ctx.addRect(rect, radiusPt: 10, fill: palette.codeBg, border: border ?? palette.line, borderWidthPt: 0.75, clipPt: clip, layer: .cards)
        }
        let stacked = rect.height > 48
        let lineMidY = stacked ? Float(rect.minY) + 20 : Float(rect.midY)
        var btnX = Float(rect.maxX) - 10
        let btnY = stacked ? Float(rect.maxY) - 10 - 22 : lineMidY - 11
        for btn in buttons.reversed() {
            let bw = Float(ctx.atlas.measureWidth(text: btn.label, role: .medium, sizePt: 11.5)) + 16
            btnX -= bw
            let pill = CGRect(x: CGFloat(btnX), y: CGFloat(btnY), width: CGFloat(bw), height: 22)
            let hover = hoveredID == btn.hitId
            let fill = hover ? palette.codeHover : (btn.primary ? palette.link.withAlpha(0.18) : palette.codeBg)
            ctx.addRect(pill, radiusPt: 6, fill: fill, border: btn.primary ? palette.link : palette.line, borderWidthPt: 0.75, clipPt: clip, layer: .cards)
            ctx.drawText(btn.label, xPt: btnX + 8, yPt: btnY + 4, role: .medium, sizePt: 11.5,
                         color: btn.primary ? palette.link : palette.textPrimary, clipPt: clip, layer: .cards)
            registerButton(ctx, HitRegion(id: btn.hitId, rectPt: pill, clipRectPt: clip, zOrder: 10, role: .button, label: btn.label),
                           radiusPt: 6, ink: palette.textPrimary)
            interactiveHitIds.insert(btn.hitId)
            btnX -= 6
        }
        let badgeW = ctx.drawText(badge, xPt: Float(rect.minX) + 12, yPt: lineMidY - 7, role: .semibold,
                                  sizePt: CGFloat(11.5 * zoom), color: badgeColor, clipPt: clip, layer: .cards)
        let textX = Float(rect.minX) + 20 + badgeW
        let textEnd = stacked ? Float(rect.maxX) - 12 : btnX - 6
        ctx.drawText(body, xPt: textX, yPt: lineMidY - 7, role: .regular, sizePt: CGFloat(12 * zoom), color: palette.textPrimary,
                     maxWidthPt: max(32, CGFloat(textEnd - textX)), clipPt: clip, layer: .cards)
    }

    /// A message held here: waiting, with Edit and Dismiss (it was never typed); on its way; sent; or its result
    /// unknown, with Unblock (never sent again). Held for the sign-in, once signed in it has Send (only that sends
    /// it); still signed out, Send anyway where the capabilities let it be overridden.
    func drawHeldRow(_ m: ZeroKitHeldMessage, rect: CGRect, ctx: RenderContext, clip: CGRect, palette: ResolvedColors,
                     zoom: Float, hoveredID: String?) {
        let signedIn = m.until == .signIn && canSendHeld
        let controls = heldRowButtons(m)
        for c in controls { sessionActions[c.button.hitId] = c.action }
        let color = m.state == "sent" || (signedIn && m.state == nil) ? palette.success : m.state == "unknown" ? palette.danger : palette.link
        drawQueueRow(badge: m.badge(signedIn: signedIn), badgeColor: color, body: m.text, buttons: controls.map(\.button), rect: rect,
                     ctx: ctx, clip: clip, zoom: zoom, hoveredID: hoveredID, palette: palette, border: palette.link.withAlpha(0.45))
    }

    func heldRowHeight(_ m: ZeroKitHeldMessage, width: Float, zoom: Float) -> Float {
        queueRowHeight(badge: m.badge(signedIn: m.until == .signIn && canSendHeld), buttons: heldRowButtons(m).map(\.button),
                       width: width, zoom: zoom)
    }

    /// A held message's buttons and what each does.
    func heldRowButtons(_ m: ZeroKitHeldMessage) -> [(button: QueueRowButton, action: SessionAction)] {
        var buttons: [(button: QueueRowButton, action: SessionAction)] = []
        let signedIn = m.until == .signIn && canSendHeld
        func add(_ kind: String, _ label: String, primary: Bool, _ act: SessionAction) {
            buttons.append((QueueRowButton(hitId: "held-\(kind):\(m.id)", label: label, primary: primary), act))
        }
        switch m.state {
        case nil:
            let busy = heldMessages.contains { $0.state == "sending" }
            if signedIn && !busy { add("send", "Send", primary: true, .heldSend(m.id)) }
            if m.until == .signIn && !signedIn && !busy && !(session?.viewOnly ?? false)
                && timeline.header.capabilities.overridable.contains("prompt.submit") {
                add("anyway", "Send anyway", primary: false, .heldAnyway(m.id))
            }
            add("edit", "Edit", primary: false, .heldEdit(m.id))
            add("dismiss", "Dismiss", primary: false, .heldDismiss(m.id))
        case "unknown":
            add("unblock", "Unblock", primary: true, .heldUnblock(m.id))
        default: break
        }
        return buttons
    }

    // MARK: - The transcript's end

    /// The height the sign-in card takes after the outbox rows (the messages waiting here are bubbles).
    func sessionFooterHeight(widthPt: Float) -> Float {
        guard launch == nil else { return 0 }
        let zoom = Float(max(70, min(200, zoomPercent))) / 100.0
        var h: Float = 0
        if let auth = timeline.header.auth {
            h += noticeCardHeight(signInCard(name: timeline.header.agentName ?? "The agent", auth: auth), width: max(180, widthPt), zoom: zoom) + 8
        }
        return h > 0 ? h + 8 : 0
    }

    /// Draws the session footer from `y`; the y after it.
    func drawSessionFooter(atY start: Float, colRect: CGRect, ctx: RenderContext, clip: CGRect, cull: (Float, Float),
                           palette: ResolvedColors, zoom: Float, hoveredID: String?) -> Float {
        guard launch == nil else { return start }
        var y = start
        func shown(_ r: CGRect) -> Bool { r.maxY >= CGFloat(cull.0) && r.minY <= CGFloat(cull.1) }
        if let auth = timeline.header.auth {
            let c = signInCard(name: timeline.header.agentName ?? "The agent", auth: auth)
            let h = noticeCardHeight(c, width: Float(colRect.width), zoom: zoom)
            let r = CGRect(x: colRect.minX, y: CGFloat(y), width: colRect.width, height: CGFloat(h))
            if shown(r) { drawNoticeCard(c, rect: r, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID) }
            y += h + 8
        }
        return y
    }

    // MARK: - The banner

    private static let bannerHeight: Float = 30

    /// The space a shown banner takes above the first row.
    static var bannerShownSpace: Float { bannerHeight + 2 }

    /// The space the banner takes above the first row (none while a launch is drawn or no banner is shown).
    var bannerSpace: Float { launch == nil && timeline.header.shownBanner != nil ? Self.bannerShownSpace : 0 }

    /// Where rows show while the banner is drawn: below it.
    func bannerRowClip(_ vpRect: CGRect) -> CGRect {
        let top = vpRect.minY + CGFloat(contentInsetTop + 8 + Self.bannerHeight + 2)
        return CGRect(x: vpRect.minX, y: top, width: vpRect.width, height: max(0, vpRect.maxY - top))
    }

    /// The banner at the top of the chat, in its own space: the title in its tone, then what follows it; the end is
    /// cut first on a narrow pane (the clock time before the countdown).
    func drawBanner(ctx: RenderContext, vpRect: CGRect, colRect: CGRect, palette: ResolvedColors, zoom: Float) {
        guard let b = timeline.header.shownBanner else { return }
        let w = b.words(now: now(), windowNames: timeline.header.windowNames)
        let rect = CGRect(x: colRect.minX, y: vpRect.minY + CGFloat(contentInsetTop) + 8, width: colRect.width, height: CGFloat(Self.bannerHeight))
        let tone: SIMD4<Float> = switch w.tone {
        case .bad: palette.danger
        case .warn: palette.isLight ? SIMD4(0.78, 0.48, 0.02, 1) : SIMD4(0.98, 0.74, 0.28, 1)
        case .plain: palette.textSecondary
        }
        ctx.addSoftShadow(rect, radiusPt: 10, sigmaPt: 5, offsetYPt: 1, color: SIMD4(0, 0, 0, palette.isLight ? 0.08 : 0.24),
                          clipPt: vpRect, layer: .overlay)
        ctx.addRect(rect, radiusPt: 10, fill: palette.floatingSurface, border: tone.withAlpha(0.5), borderWidthPt: 0.75,
                    continuous: true, clipPt: vpRect, layer: .overlay)
        var x = Float(rect.minX) + 12
        let midY = Float(rect.midY)
        ctx.addRect(CGRect(x: CGFloat(x + 1), y: CGFloat(midY - 4), width: 8, height: 8), radiusPt: 4, fill: tone, clipPt: vpRect, layer: .overlay)
        x += 18
        let size = CGFloat(12 * zoom)
        let maxX = Float(rect.maxX) - 12
        let tw = ctx.drawText(w.title, xPt: x, yPt: midY - Float(size) * 0.62, role: .semibold, sizePt: size, color: tone,
                              maxWidthPt: CGFloat(maxX - x), clipPt: vpRect, layer: .overlay)
        x += tw + 8
        if !w.detail.isEmpty && x < maxX - 24 {
            let detailRect = CGRect(x: CGFloat(x), y: rect.minY, width: CGFloat(maxX - x), height: rect.height)
            ctx.drawText(w.detail, xPt: x, yPt: midY - Float(size) * 0.62, role: .regular, sizePt: size, color: palette.textSecondary,
                         maxWidthPt: detailRect.width, clipPt: vpRect, layer: .overlay)
            if w.ticks { liveMotion.drewEverySecond(detailRect, clip: vpRect, opacity: 1) }
        }
    }
}

private extension SIMD4 where Scalar == Float {
    func withAlpha(_ a: Float) -> SIMD4<Float> { SIMD4<Float>(x, y, z, a) }
}
