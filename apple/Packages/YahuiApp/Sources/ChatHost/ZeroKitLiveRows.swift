import CoreGraphics
import Foundation

/// The live rows over the message box, without any drawing: the agent's goal (`live.goal`), its wakeups and
/// schedules (`live.schedules`), its plan (`live.plan`) and its tasks (`live.tasks`). One family, stacked in this
/// order, each replaced whole with the live state.
public enum ZeroKitLiveRowKind: String, CaseIterable, Sendable {
    case goal, schedules, plan, tasks
}

/// The agent's goal: its status, objective, tokens and time used, when it was set.
public struct ZeroKitGoal: Equatable, Sendable {
    public var status: String
    public var objective: String
    public var tokensUsed: Int?
    public var tokenBudget: Int?
    public var timeUsedS: Double?
    public var setAt: String?

    public enum Tone: Equatable, Sendable { case plain, attention, ok, fail }

    static func parse(_ g: [String: Any]) -> ZeroKitGoal {
        let status = (g["status"] as? String).flatMap { $0.isEmpty ? nil : $0 } ?? "active"
        return ZeroKitGoal(status: status, objective: g["objective"] as? String ?? "",
                           tokensUsed: (g["tokens_used"] as? NSNumber)?.intValue, tokenBudget: (g["token_budget"] as? NSNumber)?.intValue,
                           timeUsedS: (g["time_used_s"] as? NSNumber)?.doubleValue, setAt: g["set_at"] as? String)
    }

    /// The goal's word, its tone and the reason a stop has; a status not known here is said as it is.
    public var words: (title: String, tone: Tone, why: String?) {
        switch status {
        case "active": ("Goal", .plain, nil)
        case "paused": ("Goal paused", .attention, nil)
        case "met": ("Goal met", .ok, nil)
        case "blocked": ("Goal blocked", .fail, nil)
        case "failed": ("Goal failed", .fail, nil)
        case "budget_limited": ("Goal stopped", .fail, "token budget reached")
        case "usage_limited": ("Goal stopped", .fail, "usage limit reached")
        default: ("Goal · \(status)", .plain, nil)
        }
    }

    /// Time and tokens used: "12m 05s · 40k / 200k".
    public var facts: String {
        let k = { (n: Int) in n >= 1000 ? "\(Int((Double(n) / 1000).rounded()))k" : "\(n)" }
        var parts: [String] = []
        if let t = timeUsedS, t > 0 { parts.append(ZeroKitComposerModel.duration(Int(t * 1000))) }
        if let used = tokensUsed, used > 0 { parts.append(k(used) + (tokenBudget.map { " / " + k($0) } ?? "")) }
        return parts.joined(separator: " · ")
    }

    /// Neither active nor paused: the agent no longer pursues it, and it can be dismissed.
    public var dismissable: Bool { status != "active" && status != "paused" }

    /// The goal as dismissed, kept with the conversation's dismissed tasks: its state, when it was set and its
    /// objective (hashed), so the same goal in another state, or a goal set again, shows again. The same key on every
    /// client of the conversation.
    public var key: String {
        var h: UInt32 = 0x811c_9dc5
        for u in objective.unicodeScalars { h ^= u.value; h = h &* 0x0100_0193 }
        return "goal:\(status):\(setAt ?? ""):\(String(h, radix: 36))"
    }

    /// The goal whatever its state: an open goal stays open while its state changes.
    var identity: String { "\(setAt ?? "")|\(objective)" }
}

/// A wakeup or a cron schedule the conversation set up.
public struct ZeroKitSchedule: Equatable, Sendable, Identifiable {
    public var id: String
    public var kind: String?
    public var label: String?
    public var nextAt: String?
    public var recurring: Bool?
    public var expression: String?

    /// Soonest first; one without a next time last.
    static func parse(_ list: [[String: Any]]) -> [ZeroKitSchedule] {
        let all = list.enumerated().map { i, s in
            ZeroKitSchedule(id: s["id"] as? String ?? "s\(i)", kind: s["kind"] as? String, label: s["label"] as? String,
                            nextAt: s["next_at"] as? String, recurring: s["recurring"] as? Bool, expression: s["expression"] as? String)
        }
        let at = { (s: ZeroKitSchedule) in s.nextAt.flatMap(ZeroKitBanner.date) ?? .distantFuture }
        return all.enumerated().sorted { a, b in at(a.element) != at(b.element) ? at(a.element) < at(b.element) : a.offset < b.offset }.map(\.element)
    }

    /// When it runs next: the time today, else its date and time; nil when not known.
    public func when(now: Date, calendar: Calendar = .current) -> String? {
        guard let d = nextAt.flatMap(ZeroKitBanner.date) else { return nil }
        let time = ZeroKitBanner.clockTime(d)
        if calendar.isDate(d, inSameDayAs: now) { return time }
        let f = DateFormatter()
        f.calendar = calendar
        f.setLocalizedDateFormatFromTemplate("MMMd")
        return "\(f.string(from: d)) \(time)"
    }

    /// "Next: 14:30", or "Scheduled" when the next time is not known.
    public func head(now: Date) -> String { when(now: now).map { "Next: \($0)" } ?? "Scheduled" }

    /// What runs: its label, else its schedule, else its kind in words.
    public var name: String {
        if let l = label, !l.isEmpty { return l }
        if let e = expression, !e.isEmpty { return e }
        return kind == "wakeup" ? "Wakeup" : "Schedule"
    }

    /// Its raw schedule and whether it repeats, where the label is not already that schedule.
    public var detail: String {
        var parts: [String] = []
        if let e = expression, !e.isEmpty, e != name { parts.append(e) }
        if let r = recurring { parts.append(r ? "recurring" : "once") }
        return parts.joined(separator: " · ")
    }
}

/// The agent's plan or todo list: `todo` (the whole list each time) or `tasks` (built item by item).
public struct ZeroKitPlan: Equatable, Sendable {
    public struct Step: Equatable, Sendable {
        public var content: String
        public var status: String
        public var activeForm: String?
    }

    public var kind: String
    public var steps: [Step]
    public var explanation: String?

    static func parse(_ p: [String: Any]) -> ZeroKitPlan? {
        let steps = (p["entries"] as? [[String: Any]] ?? []).map { e in
            Step(content: e["content"] as? String ?? "", status: e["status"] as? String ?? "pending", activeForm: e["active_form"] as? String)
        }
        guard !steps.isEmpty else { return nil }
        return ZeroKitPlan(kind: p["kind"] as? String ?? "todo", steps: steps, explanation: p["explanation"] as? String)
    }

    public var done: Int { steps.filter { $0.status == "completed" }.count }
    public var skipped: Int { steps.filter { $0.status == "skipped" || $0.status == "cancelled" }.count }
    /// The step under way.
    public var nowIndex: Int? { steps.firstIndex { $0.status == "in_progress" } }
    public var finished: Bool { steps.allSatisfy { ["completed", "skipped", "cancelled"].contains($0.status) } }
    public var kindWord: String { kind == "tasks" ? "Tasks" : "Plan" }

    /// The row's title and what follows it: the step under way, else how far it is.
    public var words: (title: String, detail: String) {
        let total = steps.count
        if finished { return (kindWord, "All done · \(done) of \(total)" + (skipped > 0 ? ", \(skipped) skipped" : "")) }
        if let i = nowIndex {
            let s = steps[i]
            return ("Step \(i + 1) of \(total)", (s.activeForm.flatMap { $0.isEmpty ? nil : $0 }) ?? s.content)
        }
        return (kindWord, "\(done) of \(total) done")
    }
}

/// The curve a row's height moves by when it changes in place (a fold's rows opening, a live row's card): each step
/// takes the same share of what is left, ending at rest without overshoot.
enum ZeroKitRowGrowth {
    /// The share of what is left per second, as a rate: `1 - e^(-rate·dt)` per step.
    static let rate: Float = 22

    /// The share of what is left one step of `dt` seconds takes.
    static func share(dt: Float) -> Float { 1 - expf(-max(0.001, dt) * rate) }

    /// `value` after a step of `dt` seconds toward `target`; within 0.3 pt it is there.
    static func next<T: BinaryFloatingPoint>(_ value: T, to target: T, dt: Float) -> T {
        let diff = target - value
        guard abs(diff) > 0.3 else { return target }
        return value + diff * T(share(dt: dt))
    }
}

/// How far each live row is open: the height its card shows past the closed row (with chips, the card over them and
/// its gap). A toggle, or an open card whose content grows or shrinks, moves it to the new height by the rows' curve
/// (`ZeroKitRowGrowth`); a toggle during the motion turns it round from where it is, and several rows move at once.
/// Another layout (width, zoom, room, chips) or Reduce Motion takes the new heights at once.
///
/// A row that comes grows from nothing to its closed height by the same curve, and a row that goes shrinks from the
/// height it had (its card folded in) to nothing, so the dock and the end of the conversation over it move as a
/// card's opening does. The rows in the first layout, and with Reduce Motion every row, are there or gone at once.
struct ZeroKitLiveRowOpening: Equatable {
    struct Basis: Equatable {
        var width: CGFloat
        var zoom: Float
        var maxHeight: CGFloat
        var chips: Bool
    }

    private(set) var shown: [ZeroKitLiveRowKind: CGFloat] = [:]
    private(set) var targets: [ZeroKitLiveRowKind: CGFloat] = [:]
    /// Each row's height apart from its card: the closed row's height once it is there, nothing once it is gone.
    private(set) var presence: [ZeroKitLiveRowKind: CGFloat] = [:]
    private(set) var presenceTargets: [ZeroKitLiveRowKind: CGFloat] = [:]
    private var basis: Basis?

    var isMoving: Bool { shown != targets || presence != presenceTargets }

    /// The height `k` shows; a row not seen yet shows `target`.
    func height(_ k: ZeroKitLiveRowKind, target: CGFloat) -> CGFloat { shown[k] ?? target }

    /// The rows still shrinking after they went, in their fixed order.
    var leaving: [ZeroKitLiveRowKind] { ZeroKitLiveRowKind.allCases.filter { presenceTargets[$0] == 0 } }

    /// The height `k` takes apart from its card; a row not seen yet is there.
    func presentHeight(_ k: ZeroKitLiveRowKind, rowH: CGFloat) -> CGFloat { presence[k] ?? rowH }

    /// The heights the drawn layout asks for: the cards' (a row that went is forgotten) and the rows drawn (`rows`,
    /// each `rowH` tall when closed).
    mutating func aim(_ next: [ZeroKitLiveRowKind: CGFloat], rows: [ZeroKitLiveRowKind], rowH: CGFloat, basis b: Basis, atOnce: Bool) {
        let first = basis == nil
        var p: [ZeroKitLiveRowKind: CGFloat] = [:]
        var pt: [ZeroKitLiveRowKind: CGFloat] = [:]
        for k in rows {
            // Come (or come back while it was going): from where it is, else from nothing.
            p[k] = atOnce || first || b != basis ? rowH : presence[k] ?? 0
            pt[k] = rowH
        }
        if !atOnce && !first && b == basis {
            for k in ZeroKitLiveRowKind.allCases where !rows.contains(k) {
                // Gone: from the height it had, with its card, to nothing.
                let had = presenceTargets[k] == 0 ? presence[k] : presence[k].map { $0 + (shown[k] ?? 0) }
                guard let had, had > 0.25 else { continue }
                p[k] = had
                pt[k] = 0
            }
        }
        presence = p
        presenceTargets = pt
        if atOnce || b != basis {
            shown = next
        } else {
            shown = next.reduce(into: [:]) { out, e in out[e.key] = shown[e.key] ?? e.value }
        }
        targets = next
        basis = b
    }

    /// One step of `dt` seconds toward the targets; whether anything moved. A row gone to nothing is forgotten.
    mutating func step(dt: Float) -> Bool {
        guard isMoving else { return false }
        for (k, target) in targets {
            shown[k] = ZeroKitRowGrowth.next(shown[k] ?? target, to: target, dt: dt)
        }
        for (k, target) in presenceTargets {
            let next = ZeroKitRowGrowth.next(presence[k] ?? target, to: target, dt: dt)
            if target == 0 && next == 0 {
                presence[k] = nil
                presenceTargets[k] = nil
            } else {
                presence[k] = next
            }
        }
        return true
    }
}

extension ZeroKitTaskDismissal {
    /// The keys a finished task's dismissal takes: its own and those of the rows drawn beneath it (all finished, by
    /// the nesting rule). `list`: the tasks as drawn, each with its depth.
    static func keysWith(_ id: String, in list: [(task: ZeroKitChatTimeline.LiveTaskItem, depth: Int)]) -> [String] {
        guard let i = list.firstIndex(where: { $0.task.id == id }), list[i].task.isDone else { return [] }
        var keys = [key(list[i].task)]
        var j = i + 1
        while j < list.count && list[j].depth > list[i].depth {
            if list[j].task.isDone { keys.append(key(list[j].task)) }
            j += 1
        }
        return keys
    }
}
