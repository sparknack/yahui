import Foundation

// The iPad inspector's Info tab draws a pane's account usage (`AccountUsageRules.pane`) as text rows that keep the
// tab's one row height: one card per reading, the session's own first, then every agent of the list.

/// One card of the Info tab's Account Usage: its rows, top to bottom.
public struct InfoUsageCard: Equatable, Sendable, Identifiable {
    /// `session`, else the agent kind.
    public var id: String
    public var rows: [InfoUsageRow]
}

/// One row of a card, one line: its title on the left, its value on the right.
public struct InfoUsageRow: Equatable, Sendable, Identifiable {
    public enum Style: Equatable, Sendable {
        /// The card's first row: the agent's mark and name (or This Session), the machine that reads it.
        case heading
        /// An account: its label, its plan.
        case account
        /// A quota group: its name, above its windows.
        case group
        /// A window: its name; the percent and the time left.
        case window
        /// The reading's state in words, or when the session's reading was observed.
        case note
    }

    /// Unique among the rows of all cards: "claude", "claude.0", "claude.0.five_hour", "session.300m"; a quota
    /// group's rows carry the group: "agy.0.gemini-models", "agy.0.gemini-models.five_hour".
    public var id: String
    public var style: Style
    /// The agent kind, on a heading row (its mark).
    public var kind: String? = nil
    public var title: String
    public var value: String? = nil
    /// A window's level (its value's ink).
    public var level: UsageLevel = .normal
}

extension AccountUsageRules {
    /// The Info tab's cards: the session's own reading, headed This Session, when the pane's session carries one;
    /// then one card per agent of the list (the pane's agent first): its name and the machine that reads it, then
    /// per account its label and plan and per quota group its name (when it has one) and a row per window, or the
    /// reading's state. No account is marked as the session's. Empty: nothing to show, and the tab has no Account
    /// Usage.
    public static func infoCards(_ p: PaneAccountUsage) -> [InfoUsageCard] {
        var cards: [InfoUsageCard] = []
        if let s = p.session, let h = p.block?.heading {
            cards.append(InfoUsageCard(id: "session", rows: [InfoUsageRow(id: "session", style: .heading, kind: h.kind, title: h.title)]
                                       + infoRows(s, id: "session")))
        }
        for a in p.agents {
            var rows = [InfoUsageRow(id: a.id, style: .heading, kind: a.heading.kind, title: a.heading.title, value: a.heading.machine)]
            if let status = a.status { rows.append(InfoUsageRow(id: "\(a.id).status", style: .note, title: status)) }
            for acc in a.accounts {
                let id = "\(a.id).\(acc.id)"
                // Named by its label, else by its plan; neither: its windows alone.
                if let who = acc.label ?? acc.plan {
                    rows.append(InfoUsageRow(id: id, style: .account, title: who, value: acc.label == nil ? nil : acc.plan))
                }
                rows += infoRows(acc.windows, id: id)
            }
            cards.append(InfoUsageCard(id: a.id, rows: rows))
        }
        return cards
    }

    /// Per quota group its name, when it has one, then a row per window, "40% · resets in 3h 12m" (no clock time:
    /// the row is one line); then when the reading was observed when the windows say it.
    private static func infoRows(_ w: PaneAccountUsage.Windows, id: String) -> [InfoUsageRow] {
        var rows: [InfoUsageRow] = []
        for s in w.sections {
            let sid = s.group.map { "\(id).\($0)" } ?? id
            if let name = s.name { rows.append(InfoUsageRow(id: sid, style: .group, title: name)) }
            rows += s.rows.map { r -> InfoUsageRow in
                let value = [r.percentText, r.resetsIn ?? r.detail].compactMap { $0 }.joined(separator: " · ")
                return InfoUsageRow(id: "\(sid).\(r.window)", style: .window, title: r.name, value: value.isEmpty ? nil : value, level: r.level)
            }
        }
        if let u = w.updated { rows.append(InfoUsageRow(id: "\(id).updated", style: .note, title: u)) }
        return rows
    }
}
