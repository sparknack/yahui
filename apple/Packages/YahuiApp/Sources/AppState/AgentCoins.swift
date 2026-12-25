import Foundation

/// The agents a sidebar row shows at its end as round marks, "coins" (`SidebarRow.marks`, ordered and cut by the
/// library: asking for the user first, then done, then working). The one rule for the Mac's stack
/// (`SidebarAgentStack`) and the touch rows: which agents, at most `limit`, in that order, each with its look.
public enum AgentCoins {
    public static let limit = 3

    /// How a coin is drawn: working turns a ring on its edge; blocked and error carry the mark of an agent that waits
    /// on the user; done is the mark alone.
    public enum Look: String, Equatable, Sendable {
        case blocked, error, done, working

        /// The agent waits on the user: its coin carries the waiting mark.
        public var waits: Bool { self == .blocked || self == .error }

        /// The coin says the agent asks for the user (blocked, error, done: the states that count as attention).
        public var asksForUser: Bool { self != .working }
    }

    public struct Item: Equatable, Identifiable, Sendable {
        /// The terminal's id.
        public let id: String
        public let kind: String?
        public let look: Look
        /// The pane's name, Untitled without one.
        public let label: String

        public init(id: String, kind: String?, look: Look, label: String) {
            self.id = id; self.kind = kind; self.look = look; self.label = label
        }
    }

    /// The coins a row draws from its marks: a state without a look is left out, at most `limit`.
    public static func items(_ marks: [SidebarRowAgent]) -> [Item] {
        let all = marks.compactMap { m in
            Look(rawValue: m.state).map {
                Item(id: m.terminalId, kind: m.kind, look: $0, label: m.title.isEmpty ? L10n.t("common.untitled") : m.title)
            }
        }
        return Array(all.prefix(limit))
    }

    /// Whether a row that asks for the user (`attention`) still draws its attention dot beside its coins: only when no
    /// coin says it (a terminal in no pane, a bell or a pending request of a terminal whose coin says working).
    public static func showsDot(attention: Bool, coins: [Item]) -> Bool {
        attention && !coins.contains { $0.look.asksForUser }
    }
}
