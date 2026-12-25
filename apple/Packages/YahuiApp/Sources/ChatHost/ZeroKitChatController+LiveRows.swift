import AppState
import CoreGraphics
import DesignSystem
import Foundation
import ZeroKitCore

/// What a control of the live rows does.
enum LiveAction: Equatable {
    case toggle(ZeroKitLiveRowKind)
    case dismissGoal(String)
    /// A finished task (by id) and the finished rows beneath it.
    case dismissTask(String)
    /// Every finished task.
    case dismissFinished
    /// The call that launched the task (by id), brought into view and lit up.
    case jumpToTask(String)
    /// The task's own conversation (by id).
    case openTask(String)
}

/// The live rows over the message box (`ZeroKitLiveRows.swift`): the goal, the schedules, the plan and, with a pointer,
/// the tasks (the touch box has its own tasks button). One compact row each in that order; at a narrow width with
/// several, one line of chips. A row opens into its card in place (one at a time); among chips the card sits over
/// them. The dock takes its own space over the message box, so the end of the conversation is never under it.
extension ZeroKitChatController {
    // MARK: - What is shown

    /// The conversation's dismissed tasks and goals.
    var liveDismissed: Set<String> {
        guard let model, let conv = session?.conversationId ?? conversationIdForTesting else { return [] }
        return Set(model.chats.dismissedTasks(machineId: machineId, conversationId: conv))
    }

    /// The goal unless it was dismissed.
    var liveGoal: ZeroKitGoal? {
        guard let g = timeline.header.goal else { return nil }
        return g.dismissable && liveDismissed.contains(g.key) ? nil : g
    }

    /// The tasks not dismissed, as drawn: nested beneath their parents, each with its depth.
    var liveTaskList: [(task: ZeroKitChatTimeline.LiveTaskItem, depth: Int)] {
        ZeroKitComposerModel.taskList(ZeroKitTaskDismissal.shown(timeline.header.tasks, dismissed: liveDismissed))
    }

    /// The touch box lists the tasks behind its own button.
    var drawsTasksRow: Bool { inputIdiom != .touch }

    /// The rows drawn, in their fixed order.
    var liveRowKinds: [ZeroKitLiveRowKind] {
        guard launch == nil else { return [] }
        let h = timeline.header
        var out: [ZeroKitLiveRowKind] = []
        if liveGoal != nil { out.append(.goal) }
        if !h.schedules.isEmpty { out.append(.schedules) }
        if h.plan != nil { out.append(.plan) }
        if drawsTasksRow && !liveTaskList.isEmpty { out.append(.tasks) }
        return out
    }

    /// The open row while it is drawn; an open goal stays open only for the same goal.
    var liveOpenRow: ZeroKitLiveRowKind? {
        guard let k = liveOpen, liveRowKinds.contains(k) else { return nil }
        if k == .goal && liveGoal?.identity != liveOpenGoal { return nil }
        return k
    }

    // MARK: - Layout

    struct LiveDockLayout {
        /// One line of chips in place of a row each.
        var chips: Bool
        /// Each row's (or chip's) rect from the dock's top left.
        var rows: [(kind: ZeroKitLiveRowKind, rect: CGRect)]
        /// The cards open or on their way (`liveOpening`): each one's rect as tall as it is open now, how many of its
        /// lines it holds, and how far open it is (0 closed, 1 open).
        var cards: [(kind: ZeroKitLiveRowKind, rect: CGRect, lines: Int, open: CGFloat)]
        var height: CGFloat
        /// The height past closed each row moves to, and the layout that is for.
        var targets: [ZeroKitLiveRowKind: CGFloat]
        var basis: ZeroKitLiveRowOpening.Basis
    }

    var liveRowH: CGFloat { inputIdiom == .touch ? 40 : 32 }
    private static let liveGap: CGFloat = 6
    private static let liveChipsBelow: CGFloat = 520

    /// The dock at `width`; a card is at most `maxHeight` tall. Each card is as tall as it is open now
    /// (`liveOpening`; with Reduce Motion, as its state asks at once).
    func liveDockLayout(width: CGFloat, zoom: Float, maxHeight: CGFloat) -> LiveDockLayout {
        let kinds = liveRowKinds
        let chips = kinds.count > 1 && width < Self.liveChipsBelow
        let basis = ZeroKitLiveRowOpening.Basis(width: width, zoom: zoom, maxHeight: maxHeight, chips: chips)
        let atOnce = reducesEndMotion
        // The rows that went and still shrink (not among chips: the chips' line keeps its height).
        let leaving = atOnce || chips ? [] : liveOpening.leaving.filter { !kinds.contains($0) }
        guard !kinds.isEmpty || !leaving.isEmpty else {
            return LiveDockLayout(chips: false, rows: [], cards: [], height: 0, targets: [:], basis: basis)
        }
        let rowH = liveRowH, gap = Self.liveGap
        let open = liveOpenRow
        var targets: [ZeroKitLiveRowKind: CGFloat] = [:]
        var cards: [(kind: ZeroKitLiveRowKind, rect: CGRect, lines: Int, open: CGFloat)] = []
        /// Whether `k` has a card to lay out: open, or still closing.
        func hasCard(_ k: ZeroKitLiveRowKind) -> Bool {
            if k == open { return true }
            targets[k] = 0
            return !atOnce && liveOpening.height(k, target: 0) > 0.25
        }
        /// How far past closed `k` is open now, `full` being all the way.
        func opening(_ k: ZeroKitLiveRowKind, full: CGFloat) -> CGFloat {
            let target = k == open ? full : 0
            targets[k] = target
            return max(0, atOnce ? target : liveOpening.height(k, target: target))
        }
        func card(_ k: ZeroKitLiveRowKind) -> (h: CGFloat, lines: Int) {
            let unit = liveCardLineH(k, zoom: zoom)
            let all = liveCardLines(k, width: width, zoom: zoom)
            let room = max(1, Int((maxHeight - rowH - 10) / unit))
            let shown = all.count <= room ? all.count : max(1, room - 1)
            let more: CGFloat = shown < all.count ? 18 : 0
            return (rowH + CGFloat(shown) * unit + more + 10, shown)
        }
        if chips {
            var x: CGFloat = 0
            var rows: [(kind: ZeroKitLiveRowKind, rect: CGRect)] = []
            let widths = kinds.map { liveChipWidth($0, zoom: zoom) }
            let total = widths.reduce(0, +) + gap * CGFloat(kinds.count - 1)
            let scale = total > width ? (width - gap * CGFloat(kinds.count - 1)) / (total - gap * CGFloat(kinds.count - 1)) : 1
            // The cards over the chips, each with its gap, as far as each is open.
            var top: CGFloat = 0
            for k in kinds where hasCard(k) {
                let c = card(k)
                let full = c.h + gap
                let o = opening(k, full: full)
                guard o > 0.25 else { continue }
                cards.append((k, CGRect(x: 0, y: top, width: width, height: o * c.h / full), c.lines, min(1, o / full)))
                top += o
            }
            for (k, w) in zip(kinds, widths) {
                rows.append((k, CGRect(x: x, y: top, width: (w * scale).rounded(.down), height: rowH)))
                x += (w * scale).rounded(.down) + gap
            }
            return LiveDockLayout(chips: true, rows: rows, cards: cards, height: top + rowH, targets: targets, basis: basis)
        }
        var y: CGFloat = 0
        var lastGap: CGFloat = 0
        var rows: [(kind: ZeroKitLiveRowKind, rect: CGRect)] = []
        for k in ZeroKitLiveRowKind.allCases where kinds.contains(k) || leaving.contains(k) {
            // A row coming or going takes its height so far and a gap as far as it is there.
            let present = atOnce ? rowH : liveOpening.presentHeight(k, rowH: rowH)
            lastGap = gap * min(1, present / rowH)
            if kinds.contains(k), hasCard(k) {
                let c = card(k)
                let full = c.h - rowH
                let o = opening(k, full: full)
                if o > 0.25 || k == open {
                    cards.append((k, CGRect(x: 0, y: y, width: width, height: present + o), c.lines, full > 0 ? min(1, o / full) : 1))
                    y += present + o + lastGap
                    continue
                }
            }
            rows.append((k, CGRect(x: 0, y: y, width: width, height: present)))
            y += present + lastGap
        }
        return LiveDockLayout(chips: false, rows: rows, cards: cards, height: max(0, y - lastGap), targets: targets, basis: basis)
    }

    /// The live rows' heights aim at what their state asks for, before the rows are laid out above them; a motion that
    /// begins here asks for the frames it needs.
    func aimLiveOpening(width: CGFloat, zoom: Float) {
        let layout = liveDockLayout(width: width, zoom: zoom, maxHeight: liveCardMaxHeight)
        let was = liveOpening.isMoving
        liveOpening.aim(layout.targets, rows: liveRowKinds, rowH: liveRowH, basis: layout.basis, atOnce: reducesEndMotion)
        if liveOpening.isMoving && !was { requestRender(immediateWake: true) }
    }

    /// The space the dock takes over the message box (none without a row); the gap under it comes and goes with the
    /// first row's height.
    func liveDockSpace(widthPt: Float) -> Float {
        let zoom = Float(max(70, min(200, zoomPercent))) / 100.0
        let h = liveDockLayout(width: CGFloat(max(180, widthPt)), zoom: zoom, maxHeight: liveCardMaxHeight).height
        return h > 0 ? Float(h) + 8 * Float(min(1, h / liveRowH)) : 0
    }

    var liveCardMaxHeight: CGFloat { CGFloat(max(160, (lastViewportH - contentInsetTop - contentInsetBottom) * 0.5)) }

    // MARK: - Words

    /// A row's mark.
    enum LiveMark: Equatable {
        case symbol(String, Tone)
        case spinner
        enum Tone: Equatable { case plain, link, ok, fail, attention }
    }

    /// A row's line: its mark, its title (in its tone), what follows it, its quiet facts, a start it counts from.
    struct LiveHead {
        var mark: LiveMark
        var title: String
        var tone: LiveMark.Tone
        var detail: String
        var facts: String
        var since: String?
        /// The chip's few words.
        var short: String
    }

    /// An open card's line says only what its list does not: how many there are, how far the plan is.
    func liveHead(_ k: ZeroKitLiveRowKind, open: Bool) -> LiveHead {
        var head = liveHead(k)
        guard open else { return head }
        let h = timeline.header
        switch k {
        case .goal:
            head.detail = ""
            head.facts = ""
        case .schedules:
            head.title = h.schedules.count == 1 ? "1 schedule" : "\(h.schedules.count) schedules"
            head.detail = ""
            head.facts = ""
        case .plan:
            if let p = h.plan {
                head.title = p.kindWord
                head.detail = p.finished ? "All done" : "\(p.done) of \(p.steps.count) done"
                head.facts = ""
            }
        case .tasks:
            head.detail = ""
        }
        return head
    }

    func liveHead(_ k: ZeroKitLiveRowKind) -> LiveHead {
        let h = timeline.header
        switch k {
        case .goal:
            let g = liveGoal ?? ZeroKitGoal(status: "active", objective: "")
            let w = g.words
            let tone: LiveMark.Tone = switch w.tone {
            case .plain: .plain
            case .attention: .attention
            case .ok: .ok
            case .fail: .fail
            }
            return LiveHead(mark: .symbol("target", tone == .plain ? .link : tone), title: w.title, tone: tone,
                            detail: [w.why, g.objective].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · "),
                            facts: g.facts, since: nil, short: w.title)
        case .schedules:
            let first = h.schedules.first!
            let more = h.schedules.count > 1 ? "+\(h.schedules.count - 1)" : ""
            let when = first.when(now: now())
            return LiveHead(mark: .symbol("clock", .plain), title: first.head(now: now()), tone: .plain, detail: first.name,
                            facts: more, since: nil, short: [when ?? "Scheduled", more].filter { !$0.isEmpty }.joined(separator: " "))
        case .plan:
            let p = h.plan!
            let w = p.words
            return LiveHead(mark: p.finished ? .symbol("checkmark.circle.fill", .ok) : .spinner, title: w.title, tone: .plain,
                            detail: w.detail, facts: p.finished ? "" : "\(p.done) of \(p.steps.count)", since: nil,
                            short: "\(p.done)/\(p.steps.count)")
        case .tasks:
            let list = liveTaskList.map(\.task)
            let running = list.filter { ZeroKitComposerModel.taskGroup($0) == "running" }
            let done = list.filter(\.isDone).count
            let first = running.first
            let one = list.count == 1 ? list.first : nil
            let detail: String
            if let first {
                detail = liveTaskName(first) + (one?.lastEvent.map { " · \($0)" } ?? "")
            } else if let one, let ev = one.lastEvent {
                detail = "\(liveTaskName(one)) · \(ev)"
            } else {
                detail = liveTaskList.map { liveTaskName($0.task) }.joined(separator: " · ")
            }
            let mark: LiveMark = done == list.count ? .symbol("checkmark.circle.fill", .ok) : running.isEmpty ? .symbol("hourglass", .plain) : .spinner
            let title = list.count == 1 ? "1 task" : "\(list.count) tasks"
            return LiveHead(mark: mark, title: title, tone: .plain, detail: detail,
                            facts: running.isEmpty ? "" : "\(running.count) running", since: first?.startedAt,
                            short: running.isEmpty ? title : "\(running.count) running")
        }
    }

    func liveTaskName(_ t: ZeroKitChatTimeline.LiveTaskItem) -> String {
        if let title = t.title, !title.isEmpty { return title }
        if let call = t.launchedBy, case .toolCall(let c)? = timeline.itemsById[call]?.kind { return c.summary.isEmpty ? c.name : c.summary }
        return t.id
    }

    /// Under a task's name: its kind, then what it does now, its last event or its state, and its model.
    func liveTaskSub(_ t: ZeroKitChatTimeline.LiveTaskItem) -> String {
        let g = ZeroKitComposerModel.taskGroup(t)
        let now = g == "waiting" ? "Waiting on background work" : t.current.map { "now: \($0)" } ?? t.lastEvent ?? (g == "done" ? liveStateWord(t) : nil)
        return [ZeroKitComposerModel.taskKind(t.kind), now, t.model].compactMap { $0 }.filter { !$0.isEmpty }.joined(separator: " · ")
    }

    func liveStateWord(_ t: ZeroKitChatTimeline.LiveTaskItem) -> String {
        switch t.state {
        case "completed": "Completed"
        case "failed": "Failed"
        case "stopped": "Stopped"
        case "interrupted": "Interrupted"
        case "ended": "Result unknown"
        default: t.state ?? ""
        }
    }

    /// A task's facts: tool calls, tokens, how long a finished one ran.
    func liveTaskFacts(_ t: ZeroKitChatTimeline.LiveTaskItem) -> String {
        let k = { (n: Int) in n >= 1000 ? String(format: "%.1fk", Double(n) / 1000) : "\(n)" }
        var parts: [String] = []
        if let c = t.toolCalls { parts.append("\(c) tools") }
        if let n = t.tokens, n > 0 { parts.append(k(n)) }
        if t.isDone, let d = t.durationMs { parts.append(ZeroKitComposerModel.duration(d)) }
        return parts.joined(separator: " · ")
    }

    /// The fold and the call that launched a task, where the conversation has the call loaded (fold nil: the call is a
    /// row of its own).
    func liveJumpTarget(_ t: ZeroKitChatTimeline.LiveTaskItem) -> (fold: String?, call: String)? {
        _ = timeline.visibleRows()
        if let call = t.launchedBy {
            if let fold = timeline.foldOfMember[call] { return (fold, call) }
            if timeline.visibleRows().contains(where: { $0.id == call }) { return (nil, call) }
        }
        if let l = timeline.foldOfTaskLaunch[t.id] { return (l.fold, l.call) }
        return nil
    }

    /// The lines an open card holds.
    func liveCardLines(_ k: ZeroKitLiveRowKind, width: CGFloat, zoom: Float) -> [String] {
        let h = timeline.header
        switch k {
        case .goal:
            let g = liveGoal ?? ZeroKitGoal(status: "active", objective: "")
            let lines = wrapLines(g.objective, role: .regular, sizePt: CGFloat(13 * zoom), maxWidthPt: Float(width) - 30 - 14, atlas: lastAtlas)
            let facts = [g.words.why ?? "", g.facts].filter { !$0.isEmpty }.joined(separator: " · ")
            return (lines.isEmpty ? [""] : lines) + (facts.isEmpty ? [] : ["facts:" + facts])
        case .schedules: return h.schedules.map(\.id)
        case .plan:
            let note = (h.plan?.explanation).map { wrapLines($0, role: .regular, sizePt: CGFloat(12 * zoom), maxWidthPt: Float(width) - 46, atlas: lastAtlas) } ?? []
            return note.map { "note:" + $0 } + (h.plan?.steps.indices.map { "step:\($0)" } ?? [])
        case .tasks: return liveTaskList.map(\.task.id)
        }
    }

    func liveCardLineH(_ k: ZeroKitLiveRowKind, zoom: Float) -> CGFloat {
        switch k {
        case .goal: CGFloat(19 * zoom)
        case .schedules, .plan: CGFloat(24 * zoom)
        case .tasks: inputIdiom == .touch ? 50 : CGFloat(40 * zoom)
        }
    }

    func liveChipWidth(_ k: ZeroKitLiveRowKind, zoom: Float) -> CGFloat {
        let w = lastAtlas?.measureWidth(text: liveHead(k).short, role: .semibold, sizePt: CGFloat(12 * zoom)) ?? 60
        return 12 + 18 + w + 12
    }

    // MARK: - Actions

    func handleLiveAction(_ act: LiveAction) {
        let conv = session?.conversationId ?? conversationIdForTesting
        switch act {
        case .toggle(let k):
            if liveOpenRow == k { liveOpen = nil } else { liveOpen = k; liveOpenGoal = k == .goal ? liveGoal?.identity : nil }
        case .dismissGoal(let key):
            if let model, let conv { model.chats.dismissTasks([key], machineId: machineId, conversationId: conv) }
        case .dismissTask(let id):
            let keys = ZeroKitTaskDismissal.keysWith(id, in: liveTaskList)
            if let model, let conv, !keys.isEmpty { model.chats.dismissTasks(keys, machineId: machineId, conversationId: conv) }
        case .dismissFinished:
            let keys = liveTaskList.map(\.task).filter(\.isDone).map(ZeroKitTaskDismissal.key)
            if let model, let conv, !keys.isEmpty { model.chats.dismissTasks(keys, machineId: machineId, conversationId: conv) }
        case .jumpToTask(let id):
            guard let t = timeline.header.tasks.first(where: { $0.id == id }), let target = liveJumpTarget(t) else { break }
            liveOpen = nil
            if let fold = target.fold, !timeline.expandedWorkIds.contains(fold) { handleAction(id: "work:\(fold)", pointPt: .zero, modifiers: [], clickCount: 1) }
            pendingLiveJump = target.call
            liveJumpFlash = (target.call, now().addingTimeInterval(Self.liveFlashSeconds))
            #if DEBUG
            lastLiveJump = target.call
            #endif
        case .openTask(let id):
            guard let t = timeline.header.tasks.first(where: { $0.id == id }), let child = t.childConversationId else { break }
            onOpenSubagent?(child, t.title ?? ZeroKitComposerModel.taskKind(t.kind))
        }
        timeline.bumpLayoutRevision()
        requestRender(immediateWake: true)
    }

    static let liveFlashSeconds: TimeInterval = 1.6

    /// A jump asked for: the call's row at the top of the reading band, once laid out.
    func applyPendingLiveJump() {
        guard let id = pendingLiveJump, let idx = cachedRows.firstIndex(where: { $0.id == id }), idx < rowTopY.count else { return }
        pendingLiveJump = nil
        isAutoFollow = false
        anchoredRowID = nil
        // The fold the call is in at the top of the view where the call still shows well inside it, else the call.
        var top = idx
        if cachedRows[idx].indented, let fold = cachedRows[..<idx].lastIndex(where: { !$0.indented }),
           rowTopY[idx] - rowTopY[fold] < (lastViewportH - contentInsetTop - contentInsetBottom - liveSpaceAtLayout) * 0.5 {
            top = fold
        }
        let desired = max(0, min(scroll.maxOffset, rowTopY[top] - (contentInsetTop + bannerSpaceAtLayout + 12) - 8))
        if isOffsetExternal { externalTarget = desired } else { scroll.animateTo(desired) }
        scheduleSaveReadingPosition()
    }

    /// The jumped-to call lit up, fading out.
    func drawLiveJumpFlash(rowId: String, rect: CGRect, ctx: RenderContext, clip: CGRect, palette: ResolvedColors) {
        guard let f = liveJumpFlash, f.rowId == rowId else { return }
        let left = f.until.timeIntervalSince(now())
        guard left > 0 else { liveJumpFlash = nil; return }
        let a = Float(min(1, left / 0.6)) * 0.16
        let r = rect.insetBy(dx: -6, dy: -2)
        ctx.addRect(r, radiusPt: 8, fill: palette.link.withAlpha(a), border: palette.link.withAlpha(a * 3), borderWidthPt: 1,
                    continuous: true, clipPt: clip, layer: .cardOverlays)
        liveMotion.drewEveryFrame(r, clip: clip, opacity: 1)
    }

    // MARK: - Drawing

    private func toneColor(_ t: LiveMark.Tone, _ p: ResolvedColors) -> SIMD4<Float> {
        switch t {
        case .plain: p.textPrimary
        case .link: p.link
        case .ok: p.success
        case .fail: p.danger
        case .attention: p.isLight ? SIMD4(0.78, 0.48, 0.02, 1) : SIMD4(0.98, 0.74, 0.28, 1)
        }
    }

    private func drawMark(_ m: LiveMark, x: Float, midY: Float, ctx: RenderContext, clip: CGRect, palette: ResolvedColors, zoom: Float) {
        switch m {
        case .spinner:
            drawSpinnerRing(ctx: ctx, centerX: x, centerY: midY, radius: 4.5, dotSize: 2, color: palette.link, alpha: 1, clip: clip, layer: .overlay)
        case .symbol(let name, let tone):
            _ = ctx.drawSymbol(name, centerXPt: x, centerYPt: midY, pointSize: CGFloat(11.5 * zoom), role: .medium,
                               color: tone == .plain ? palette.textSecondary : toneColor(tone, palette), opacity: 1, clipPt: clip, layer: .overlay)
        }
    }

    private func register(_ ctx: RenderContext, id: String, rect: CGRect, clip: CGRect, z: Int, label: String, action: LiveAction,
                          radius: Float, palette: ResolvedColors) {
        liveActions[id] = action
        registerButton(ctx, HitRegion(id: id, rectPt: rect, clipRectPt: clip, zOrder: z, role: .button, label: label),
                       radiusPt: radius, ink: palette.textPrimary, continuous: true, layer: .overlay)
        interactiveHitIds.insert(id)
    }

    /// A small action at the trailing edge of a line (✕, ↑, a link's words); its x; finger sized on touch.
    @discardableResult
    private func drawLineAction(_ id: String, symbol: String?, text: String?, label: String, rightX: Float, midY: Float,
                                action: LiveAction, ctx: RenderContext, clip: CGRect, palette: ResolvedColors, zoom: Float,
                                hoveredID: String?) -> Float {
        let size = CGFloat(11.5 * zoom)
        let w: Float = text.map { Float(ctx.atlas.measureWidth(text: $0, role: .medium, sizePt: size)) + 14 } ?? 22
        let r = CGRect(x: CGFloat(rightX - w), y: CGFloat(midY - 11), width: CGFloat(w), height: 22)
        if hoveredID == id { ctx.addRect(r, radiusPt: 6, fill: palette.codeHover, clipPt: clip, layer: .overlay) }
        if let text {
            ctx.drawText(text, xPt: Float(r.minX) + 7, baselinePt: midY + 4 * zoom, role: .medium, sizePt: size, color: palette.link,
                         clipPt: clip, layer: .overlay)
        } else if let symbol {
            _ = ctx.drawSymbol(symbol, centerXPt: Float(r.midX), centerYPt: midY, pointSize: CGFloat(10 * zoom), role: .semibold,
                               color: palette.textSecondary, opacity: 1, clipPt: clip, layer: .overlay)
        }
        register(ctx, id: id, rect: r, clip: clip, z: 24, label: label, action: action, radius: 6, palette: palette)
        return Float(r.minX) - 2
    }

    /// The row's line in `rect`: mark, title, detail, then facts and its actions at the trailing edge.
    /// `turn`: how far the card is open, which the chevron follows from up (closed) over right to down (open).
    /// `gone`: the line of a row that went, drawn as it was, without its actions.
    private func drawLiveLine(_ k: ZeroKitLiveRowKind, rect: CGRect, open: Bool, turn: CGFloat, chip: Bool, ctx: RenderContext, clip: CGRect,
                              palette: ResolvedColors, zoom: Float, hoveredID: String?, gone: LiveHead? = nil) {
        let head = gone ?? liveHead(k, open: open)
        let midY = Float(rect.midY)
        let baseline = midY + 4.5 * zoom
        let size = CGFloat(12.5 * zoom)
        var x = Float(rect.minX) + 12
        drawMark(head.mark, x: x + 6, midY: midY, ctx: ctx, clip: clip, palette: palette, zoom: zoom)
        x += 18
        if chip {
            ctx.drawText(head.short, xPt: x, baselinePt: baseline, role: .semibold, sizePt: CGFloat(12 * zoom),
                         color: toneColor(head.tone, palette), maxWidthPt: max(8, rect.maxX - CGFloat(x) - 10), clipPt: clip, layer: .overlay)
            return
        }
        var right = Float(rect.maxX) - 8
        // The trailing controls: the chevron, then the row's own action.
        // The symbols have no turned form: the chevron turns by passing from each quarter to the next.
        let t = Float(min(1, max(0, turn))) * 2
        let quarters: [(String, Float)] = [("chevron.up", max(0, 1 - t)), ("chevron.right", 1 - abs(1 - t)), ("chevron.down", max(0, t - 1))]
        for (name, alpha) in quarters where alpha > 0.002 {
            _ = ctx.drawSymbol(name, centerXPt: right - 8, centerYPt: midY, pointSize: CGFloat(9 * zoom), role: .semibold,
                               color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .overlay)
        }
        right -= 22
        switch k {
        case .goal where gone == nil:
            if let g = liveGoal, g.dismissable {
                right = drawLineAction("live-goal-x", symbol: "xmark", text: nil, label: "Dismiss goal", rightX: right, midY: midY,
                                       action: .dismissGoal(g.key), ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
            }
        case .tasks where gone == nil:
            let list = liveTaskList.map(\.task)
            let done = list.filter(\.isDone).count
            if done > 0 {
                let label = done == list.count ? "Dismiss All" : "Dismiss Completed"
                let narrow = rect.width < 420
                right = drawLineAction("live-tasks-dismiss", symbol: narrow ? "xmark" : nil, text: narrow ? nil : label, label: label,
                                       rightX: right, midY: midY, action: .dismissFinished, ctx: ctx, clip: clip, palette: palette,
                                       zoom: zoom, hoveredID: hoveredID)
            }
        default: break
        }
        let quiet = CGFloat(11.5 * zoom)
        var facts = head.facts
        if let since = head.since.flatMap(ZeroKitBanner.date) {
            let clock = ZeroKitComposerModel.duration(Int(max(0, now().timeIntervalSince(since)) * 1000))
            facts = [facts, clock].filter { !$0.isEmpty }.joined(separator: " · ")
        }
        let tw = ctx.drawText(head.title, xPt: x, baselinePt: baseline, role: .semibold, sizePt: size, color: toneColor(head.tone, palette),
                              maxWidthPt: CGFloat(max(20, right - x)), clipPt: clip, layer: .overlay)
        x += tw + 8
        // Facts go first where the detail would keep too little room.
        let factsW = facts.isEmpty ? 0 : Float(ctx.atlas.measureWidth(text: facts, role: .regular, sizePt: quiet))
        let showFacts = !facts.isEmpty && right - x - factsW - 10 >= 80
        if showFacts {
            right -= factsW
            let r = CGRect(x: CGFloat(right), y: rect.minY, width: CGFloat(factsW), height: rect.height)
            ctx.drawText(facts, xPt: right, baselinePt: baseline, role: .regular, sizePt: quiet, color: palette.textSecondary,
                         clipPt: clip, layer: .overlay)
            if head.since != nil { liveMotion.drewEverySecond(r, clip: clip, opacity: 1) }
            right -= 10
        }
        if !head.detail.isEmpty, right - x > 24 {
            ctx.drawText(head.detail, xPt: x, baselinePt: baseline, role: .regular, sizePt: size, color: palette.textSecondary,
                         maxWidthPt: CGFloat(right - x), clipPt: clip, layer: .overlay)
        }
    }

    private func drawLiveSurface(_ rect: CGRect, open: Bool, ctx: RenderContext, clip: CGRect, palette: ResolvedColors) {
        ctx.addSoftShadow(rect, radiusPt: 10, sigmaPt: 5, offsetYPt: 1, color: SIMD4(0, 0, 0, palette.isLight ? 0.08 : 0.24),
                          clipPt: clip, layer: .overlay)
        ctx.addRect(rect, radiusPt: 10, fill: palette.floatingSurface, border: open ? palette.link.withAlpha(0.45) : palette.line,
                    borderWidthPt: 0.75, continuous: true, clipPt: clip, layer: .overlay)
    }

    /// The dock over the message box, from the bottom of the reading area up.
    func drawLiveDock(ctx: RenderContext, vpRect: CGRect, colRect: CGRect, palette: ResolvedColors, zoom: Float, hoveredID: String?) {
        let layout = liveDockLayout(width: colRect.width, zoom: zoom, maxHeight: liveCardMaxHeight)
        guard layout.height > 0 else { return }
        let top = vpRect.maxY - CGFloat(contentInsetBottom) - 8 * min(1, layout.height / liveRowH) - layout.height
        let clip = vpRect
        let open = liveOpenRow
        let shown = liveRowKinds
        for (k, r0) in layout.rows {
            let r = r0.offsetBy(dx: colRect.minX, dy: top)
            // A row coming or going: its line at the closed row's height, clipped by the row's edge.
            let line = CGRect(x: r.minX, y: r.minY, width: r.width, height: layout.chips ? r.height : liveRowH)
            let inside = r.intersection(clip)
            guard !inside.isNull, inside.height > 0.25 else { continue }
            drawLiveSurface(r, open: layout.chips && open == k, ctx: ctx, clip: clip, palette: palette)
            guard shown.contains(k) else {
                if let head = liveLastHeads[k] {
                    drawLiveLine(k, rect: line, open: false, turn: 0, chip: false, ctx: ctx, clip: inside, palette: palette, zoom: zoom,
                                 hoveredID: nil, gone: head)
                }
                continue
            }
            liveLastHeads[k] = liveHead(k)
            register(ctx, id: "live-toggle:\(k.rawValue)", rect: r, clip: clip, z: 20, label: liveAccessibility(k),
                     action: .toggle(k), radius: 10, palette: palette)
            drawLiveLine(k, rect: line, open: false, turn: 0, chip: layout.chips, ctx: ctx, clip: inside, palette: palette, zoom: zoom,
                         hoveredID: hoveredID)
        }
        // A card while it opens or closes is as tall as it is open: what it holds is clipped by its edge.
        for c in layout.cards {
            let r = c.rect.offsetBy(dx: colRect.minX, dy: top)
            let isOpen = c.kind == open
            liveLastHeads[c.kind] = liveHead(c.kind)
            let inside = r.intersection(clip)
            drawLiveSurface(r, open: isOpen, ctx: ctx, clip: clip, palette: palette)
            let headRect = CGRect(x: r.minX, y: r.minY, width: r.width, height: liveRowH)
            register(ctx, id: "live-toggle:\(c.kind.rawValue)", rect: headRect.intersection(inside), clip: inside, z: 20,
                     label: liveAccessibility(c.kind), action: .toggle(c.kind), radius: 10, palette: palette)
            drawLiveLine(c.kind, rect: headRect, open: isOpen, turn: c.open, chip: false, ctx: ctx, clip: inside, palette: palette,
                         zoom: zoom, hoveredID: hoveredID)
            drawLiveCardBody(c.kind, rect: r, lines: c.lines, ctx: ctx, clip: inside, palette: palette, zoom: zoom, hoveredID: hoveredID)
        }
    }

    func liveAccessibility(_ k: ZeroKitLiveRowKind) -> String {
        let h = liveHead(k)
        return [h.title, h.detail, h.facts].filter { !$0.isEmpty }.joined(separator: ". ")
    }

    private func drawLiveCardBody(_ k: ZeroKitLiveRowKind, rect: CGRect, lines: Int, ctx: RenderContext, clip: CGRect,
                                  palette: ResolvedColors, zoom: Float, hoveredID: String?) {
        let all = liveCardLines(k, width: rect.width, zoom: zoom)
        let unit = liveCardLineH(k, zoom: zoom)
        let x = Float(rect.minX) + 30
        var y = rect.minY + liveRowH
        // Inside the card's border, as far as the card is open now.
        let inner = CGRect(x: rect.minX, y: y, width: rect.width, height: max(0, rect.maxY - 1 - y)).intersection(clip)
        guard !inner.isNull, inner.height > 0 else { return }
        let h = timeline.header
        let body = CGFloat(12.5 * zoom), quiet = CGFloat(11.5 * zoom)
        for (i, line) in all.prefix(lines).enumerated() {
            let mid = Float(y + unit / 2)
            let base = mid + 4.5 * zoom
            switch k {
            case .goal:
                let facts = line.hasPrefix("facts:")
                ctx.drawText(facts ? String(line.dropFirst(6)) : line, xPt: x, baselinePt: base, role: .regular,
                             sizePt: facts ? quiet : CGFloat(13 * zoom), color: facts ? palette.textSecondary : palette.textPrimary,
                             clipPt: inner, layer: .overlay)
            case .schedules:
                let s = h.schedules[i]
                _ = ctx.drawSymbol(s.kind == "cron" ? "repeat" : "alarm", centerXPt: x - 12, centerYPt: mid, pointSize: CGFloat(10 * zoom),
                                   role: .medium, color: palette.textSecondary, opacity: 1, clipPt: inner, layer: .overlay)
                var right = Float(rect.maxX) - 14
                if !s.detail.isEmpty {
                    let w = Float(ctx.atlas.measureWidth(text: s.detail, role: .regular, sizePt: quiet))
                    if w < Float(rect.width) * 0.45 {
                        right -= w
                        ctx.drawText(s.detail, xPt: right, baselinePt: base, role: .regular, sizePt: quiet, color: palette.textSecondary,
                                     clipPt: inner, layer: .overlay)
                        right -= 10
                    }
                }
                let tw = ctx.drawText(s.head(now: now()), xPt: x, baselinePt: base, role: .semibold, sizePt: body, color: palette.textPrimary,
                                      maxWidthPt: CGFloat(right - x), clipPt: inner, layer: .overlay)
                if right - x - tw - 8 > 24 {
                    ctx.drawText(s.name, xPt: x + tw + 8, baselinePt: base, role: .regular, sizePt: body, color: palette.textSecondary,
                                 maxWidthPt: CGFloat(right - x - tw - 8), clipPt: inner, layer: .overlay)
                }
            case .plan:
                if line.hasPrefix("note:") {
                    ctx.drawText(String(line.dropFirst(5)), xPt: x, baselinePt: base, role: .regular, sizePt: CGFloat(12 * zoom),
                                 color: palette.textSecondary, clipPt: inner, layer: .overlay)
                } else if let si = Int(line.dropFirst(5)), let step = h.plan?.steps[si] {
                    let (sym, color): (String, SIMD4<Float>) = switch step.status {
                    case "completed": ("checkmark.circle.fill", palette.success)
                    case "in_progress": ("circle.dotted", palette.link)
                    case "skipped", "cancelled": ("minus.circle", palette.textSecondary)
                    default: ("circle", palette.textSecondary)
                    }
                    _ = ctx.drawSymbol(sym, centerXPt: x - 12, centerYPt: mid, pointSize: CGFloat(10.5 * zoom), role: .medium, color: color,
                                       opacity: 1, clipPt: inner, layer: .overlay)
                    let doneish = step.status != "in_progress" && step.status != "pending"
                    ctx.drawText(step.status == "in_progress" ? (step.activeForm ?? step.content) : step.content, xPt: x, baselinePt: base,
                                 role: step.status == "in_progress" ? .semibold : .regular, sizePt: body,
                                 color: doneish ? palette.textSecondary : palette.textPrimary,
                                 maxWidthPt: rect.maxX - CGFloat(x) - 14, clipPt: inner, layer: .overlay)
                }
            case .tasks:
                drawLiveTaskRow(liveTaskList[i], rect: CGRect(x: rect.minX + 6, y: y, width: rect.width - 12, height: unit), clip: inner,
                                ctx: ctx, palette: palette, zoom: zoom, hoveredID: hoveredID)
            }
            y += unit
        }
        if lines < all.count {
            ctx.drawText("\(all.count - lines) more", xPt: x, baselinePt: Float(y) + 12 * zoom, role: .regular, sizePt: quiet,
                         color: palette.textSecondary, clipPt: inner, layer: .overlay)
        }
    }

    private func drawLiveTaskRow(_ item: (task: ZeroKitChatTimeline.LiveTaskItem, depth: Int), rect: CGRect, clip: CGRect,
                                 ctx: RenderContext, palette: ResolvedColors, zoom: Float, hoveredID: String?) {
        let t = item.task
        let g = ZeroKitComposerModel.taskGroup(t)
        let rowId = "live-task:\(t.id)"
        if t.childConversationId != nil {
            if hoveredID == rowId { ctx.addRect(rect, radiusPt: 8, fill: palette.codeHover, clipPt: clip, layer: .overlay) }
            register(ctx, id: rowId, rect: rect, clip: clip, z: 22, label: "Open \(liveTaskName(t))", action: .openTask(t.id),
                     radius: 8, palette: palette)
        }
        let x = Float(rect.minX) + 24 + Float(item.depth) * 14
        let mid = Float(rect.midY)
        let mark: LiveMark = switch g {
        case "running": .spinner
        case "waiting": .symbol("hourglass", .plain)
        default: switch t.state {
        case "completed": .symbol("checkmark.circle.fill", .ok)
        case "failed": .symbol("xmark.circle.fill", .fail)
        default: .symbol("minus.circle", .plain)
        }
        }
        drawMark(mark, x: x - 12, midY: mid - 7 * zoom, ctx: ctx, clip: clip, palette: palette, zoom: zoom)
        var right = Float(rect.maxX) - 4
        if t.isDone {
            right = drawLineAction("live-task-x:\(t.id)", symbol: "xmark", text: nil, label: "Dismiss \(liveTaskName(t))", rightX: right,
                                   midY: mid, action: .dismissTask(t.id), ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
        }
        if liveJumpTarget(t) != nil {
            right = drawLineAction("live-task-jump:\(t.id)", symbol: "arrow.up", text: nil, label: "Show \(liveTaskName(t)) in the conversation",
                                   rightX: right, midY: mid, action: .jumpToTask(t.id), ctx: ctx, clip: clip, palette: palette, zoom: zoom,
                                   hoveredID: hoveredID)
        }
        let quiet = CGFloat(11.5 * zoom)
        let actionsEdge = right
        var facts = liveTaskFacts(t)
        if g == "running", let since = t.startedAt.flatMap(ZeroKitBanner.date) {
            facts = [facts, ZeroKitComposerModel.duration(Int(max(0, now().timeIntervalSince(since)) * 1000))].filter { !$0.isEmpty }.joined(separator: " · ")
        }
        if !facts.isEmpty {
            let w = Float(ctx.atlas.measureWidth(text: facts, role: .regular, sizePt: quiet))
            if right - x - w > 90 {
                right -= w + 6
                let r = CGRect(x: CGFloat(right), y: rect.minY, width: CGFloat(w), height: rect.height)
                ctx.drawText(facts, xPt: right, baselinePt: mid - 3 * zoom, role: .regular, sizePt: quiet, color: palette.textSecondary,
                             clipPt: clip, layer: .overlay)
                if g == "running" { liveMotion.drewEverySecond(r, clip: clip, opacity: 1) }
                right -= 8
            }
        }
        ctx.drawText(liveTaskName(t), xPt: x, baselinePt: mid - 3 * zoom, role: .semibold, sizePt: CGFloat(12.5 * zoom),
                     color: palette.textPrimary, maxWidthPt: CGFloat(max(20, right - x)), clipPt: clip, layer: .overlay)
        ctx.drawText(liveTaskSub(t), xPt: x, baselinePt: mid + 12 * zoom, role: .regular, sizePt: quiet, color: palette.textSecondary,
                     maxWidthPt: CGFloat(max(20, actionsEdge - x - 4)), clipPt: clip, layer: .overlay)
    }
}

private extension SIMD4 where Scalar == Float {
    func withAlpha(_ a: Float) -> SIMD4<Float> { SIMD4<Float>(x, y, z, a) }
}
