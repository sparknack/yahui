import AppState
import Foundation
import Testing
@testable import PhoneState

/// A row's coins as the items of their menu and the first section of the row's long-press menu: the agents that ask for
/// the user first, then the others in the coins' order; each its name, its state in the lists' words, and the Agents row
/// a pick goes to.
@MainActor @Suite struct HomeAgentChoicesTests {
    func coin(_ id: String, _ look: AgentCoins.Look, _ label: String) -> AgentCoins.Item {
        AgentCoins.Item(id: id, kind: "claude", look: look, label: label)
    }

    @Test func theAgentsThatAskForTheUserComeFirst() {
        // The coins' order (the library's: asking for the user first, then done, then working), with a working agent
        // whose conversation asks for an approval.
        let coins = [coin("t1", .done, "Scratch"), coin("t2", .working, "Index"), coin("t3", .blocked, "Compaction")]
        let agents = ["t1": "agent:t1", "t2": "agent:t2", "t3": "agent:t3"]
        let items = HomeAgentChoices.of(coins, needs: ["t2": .approval], agents: agents)
        #expect(items.map(\.name) == ["Index", "Compaction", "Scratch"], "the ones that ask, in the coins' order, then the rest")
        #expect(items.map(\.asks) == [true, true, false])
        #expect(items.map(\.agent) == ["agent:t2", "agent:t3", "agent:t1"], "each goes to its own agent")
    }

    @Test func theStateIsSaidInTheListsWords() {
        let coins = [coin("t1", .blocked, "A"), coin("t2", .error, "B"), coin("t3", .done, "C"), coin("t4", .working, "D"),
                     coin("t5", .working, "E")]
        let agents = Dictionary(uniqueKeysWithValues: coins.map { ($0.id, "agent:\($0.id)") })
        let items = HomeAgentChoices.of(coins, needs: ["t5": .answer], agents: agents)
        let words = Dictionary(uniqueKeysWithValues: items.map { ($0.name, $0.words) })
        // What it waits for while it asks for the user (a Needs-you row's words at its end), else the status word.
        #expect(words["A"] == HomeModel.waitWords(state: "blocked", need: nil))
        #expect(words["B"] == HomeModel.waitWords(state: "error", need: nil))
        #expect(words["E"] == RequestNeed.answer.text)
        #expect(words["C"] == HomeModel.statusWord("done"))
        #expect(words["D"] == HomeModel.statusWord("working"))
        #expect(items.map(\.name) == ["A", "B", "E", "C", "D"])
    }

    @Test func oneCoinIsOneItem() {
        let items = HomeAgentChoices.of([coin("t1", .done, "Untitled")], needs: [:], agents: ["t1": "agent:t1"])
        #expect(items == [HomeAgentChoice(id: "t1", kind: "claude", name: "Untitled", words: HomeModel.statusWord("done"),
                                          asks: false, agent: "agent:t1")])
    }

    @Test func aCoinWithoutAnAgentRowIsLeftOut() {
        let coins = [coin("t1", .blocked, "A"), coin("t2", .done, "B")]
        let items = HomeAgentChoices.of(coins, needs: [:], agents: ["t2": "agent:t2"])
        #expect(items.map(\.name) == ["B"], "nowhere to go")
        #expect(HomeAgentChoices.of([], needs: [:], agents: [:]).isEmpty)
    }

    /// From the model: a workspace row's coins, each to its Agents row on the row's machine (another machine's terminal
    /// with the same id is not it); an open parent shows no coins and so has no items.
    @Test func aRowsItemsFromTheModel() {
        func agent(_ m: String, _ t: String) -> SidebarRow {
            SidebarRow(id: "agent:\(m)/\(t)", kind: .agent, title: t, machineId: m, terminalId: t)
        }
        var ws = SidebarRow(id: "ws", kind: .workspace, title: "meadow", machineId: "m1", workspaceId: "w1")
        ws.marks = [SidebarRowAgent(terminalId: "t1", kind: "claude", state: "blocked", title: "Compaction"),
                    SidebarRowAgent(terminalId: "t2", kind: "claude", state: "done", title: "Scratch")]
        let tree = SidebarTree(machines: [SidebarRow(id: "m", kind: .machine, title: "studio", machineId: "m1", children: [ws])],
                               agents: [agent("m2", "t1"), agent("m1", "t2"), agent("m1", "t1")])
        let m = AppModel(storage: MemoryStorage())
        m.attach(StaticClient(catalogs: [:], tree: tree, machines: [MachineInfo(id: "m1", label: "studio", reachable: true)]))
        m.flushNow()
        let row = HomeRow(id: "ws", kind: .workspace(WorkspaceRef(machineId: "m1", workspaceId: "w1")), title: "meadow", subtitle: nil,
                          icon: "folder", attention: true, disabled: false, children: [], coins: AgentCoins.items(ws.marks))
        let items = HomeAgentChoices.of(row, model: m)
        #expect(items.map(\.name) == ["Compaction", "Scratch"])
        #expect(items.map(\.agent) == ["agent:m1/t1", "agent:m1/t2"], "on the row's machine")
        #expect(HomeAgentChoices.of(row.shown(open: true), model: m).isEmpty, "open: none")
    }
}
