import AppState
import Foundation

/// One agent of a row's coins, as the stack's menu and the row's long-press menu list it (`HomeAgentChoices`).
public struct HomeAgentChoice: Equatable, Sendable, Identifiable {
    /// The terminal's id (the coin's).
    public let id: String
    /// The agent's kind, the key of its mark; nil without one.
    public let kind: String?
    /// The pane's name, as the coin has it (Untitled without one).
    public let name: String
    /// Its state in the lists' words: what it waits for while it asks for the user, else its status word; nil when its
    /// state has no word (the item shows the name alone).
    public let words: String?
    /// The agent asks for the user (it waits, or a request of its conversation is pending).
    public let asks: Bool
    /// The agent's row in the sidebar's Agents (`SidebarRow.id`): where a pick goes, as a Needs-you row goes there.
    public let agent: String

    public init(id: String, kind: String?, name: String, words: String?, asks: Bool, agent: String) {
        self.id = id; self.kind = kind; self.name = name; self.words = words; self.asks = asks; self.agent = agent
    }
}

/// The agents a row's coins stand for, in the order its menus list them.
@MainActor public enum HomeAgentChoices {
    /// `coins` as menu items: the agents that ask for the user first, then the others, each part in the coins' order.
    /// `needs`: a terminal's pending request (by terminal id); `agents`: a terminal's Agents row (by terminal id). A coin
    /// without an Agents row has nowhere to go and is left out.
    public static func of(_ coins: [AgentCoins.Item], needs: [String: RequestNeed], agents: [String: String]) -> [HomeAgentChoice] {
        let all = coins.compactMap { c -> HomeAgentChoice? in
            guard let agent = agents[c.id] else { return nil }
            let waits = HomeModel.waitWords(state: c.look.rawValue, need: needs[c.id])
            let word = SidebarCaption.statusWord(c.look.rawValue)
            return HomeAgentChoice(id: c.id, kind: c.kind, name: c.label, words: waits ?? (word.isEmpty ? nil : word),
                                   asks: waits != nil, agent: agent)
        }
        return all.filter(\.asks) + all.filter { !$0.asks }
    }

    /// A row's items (`row` as it is shown: an open parent has no coins and so none), from the sidebar's Agents rows and
    /// the conversations' pending requests. A row of one machine looks its agents up on that machine.
    public static func of(_ row: HomeRow, model: AppModel) -> [HomeAgentChoice] {
        guard !row.coins.isEmpty else { return [] }
        let machine: String? = switch row.kind {
        case .workspace(let ref): ref.machineId
        case .header(let m): m
        case .terminal(let m, _): m
        case .group: model.sidebar.tree.row(HomeActions.sidebarRowId(row))?.machineId
        }
        let ids = Set(row.coins.map(\.id))
        var agents: [String: String] = [:], needs: [String: RequestNeed] = [:]
        for r in model.sidebar.tree.agents.flatMap(\.flattened) where r.kind == .agent {
            guard let t = r.terminalId, ids.contains(t), agents[t] == nil, let m = r.machineId, machine == nil || machine == m else { continue }
            agents[t] = r.id
            needs[t] = model.requestNeed(m, terminalId: t)
        }
        return of(row.coins, needs: needs, agents: agents)
    }
}
