import Foundation
import Testing
@testable import AppState

// Herdr addresses in chat messages: what a written address names among the machines and catalogs the client holds
// (all three forms, what is left out taken from the message's pane, the machine by Herdr's name or Yahui's label,
// no pane, several panes), and the jump: asked first, "Don't ask again" kept on the device, nothing moves without
// a unique pane.

@MainActor @Suite struct HerdrLinkTests {
    static func pane(_ id: String, _ w: String, _ t: String, _ address: String?) -> PaneInfo {
        var p = PaneInfo(id: id, runtimeId: "r1", workspaceId: w, tabId: t, content: .terminal("x-" + id))
        p.herdrAddress = address
        return p
    }

    /// m1 (Herdr names it machine-a, Yahui's label Studio): workspace a (Herdr w1G) with tab ta (t1) holding p1 and
    /// p2, workspace b (w2K) with tab tb (t1) holding p3, a pane with no Herdr address. m2 (devbox, no Herdr name):
    /// p9 at the same `w1G:t1:p1` as m1's p1.
    static let machines = [HerdrAddressMachine(id: "m1", label: "Studio", herdrName: "machine-a"),
                           HerdrAddressMachine(id: "m2", label: "devbox", herdrName: nil)]
    static let catalogs = [
        CatalogSnapshot(machineId: "m1", panes: [pane("p1", "a", "ta", "w1G:t1:p1"), pane("p2", "a", "ta", "w1G:t1:p2"),
                                                 pane("p3", "b", "tb", "w2K:t1:p1"), pane("p4", "b", "tb", nil)]),
        CatalogSnapshot(machineId: "m2", panes: [pane("p9", "c", "tc", "w1G:t1:p1")]),
    ]
    static func resolve(_ s: String, from machine: String = "m1", workspace: String? = "a",
                        machines: [HerdrAddressMachine] = machines, catalogs: [CatalogSnapshot] = catalogs) -> HerdrAddressMatch {
        HerdrAddressRules.resolve(s, machineId: machine, workspaceId: workspace, machines: machines, catalogs: catalogs)
    }
    static func at(_ m: String, _ w: String, _ t: String, _ p: String) -> HerdrAddressMatch {
        .pane(PaneLocation(machineId: m, workspaceId: w, tabId: t, paneId: p))
    }

    @Test func machineWorkspaceTabPane() {
        #expect(Self.resolve("machine-a:w1G:t1:p2", from: "m2", workspace: "c") == Self.at("m1", "a", "ta", "p2"), "Herdr's name of the machine")
        #expect(Self.resolve("MACHINE-A:w1G:t1:p2", from: "m2") == Self.at("m1", "a", "ta", "p2"), "letter case aside")
        #expect(Self.resolve("studio:w1G:t1:p2", from: "m2") == Self.at("m1", "a", "ta", "p2"), "Yahui's label of the machine")
        #expect(Self.resolve("devbox:w1G:t1:p1") == Self.at("m2", "c", "tc", "p9"), "a machine Herdr does not name: its label")
    }

    @Test func workspaceTabPaneIsOnTheMessagesMachine() {
        #expect(Self.resolve("w1G:t1:p1", from: "m1") == Self.at("m1", "a", "ta", "p1"))
        #expect(Self.resolve("w1G:t1:p1", from: "m2", workspace: "c") == Self.at("m2", "c", "tc", "p9"))
        #expect(Self.resolve("w2K:t1:p1", from: "m1", workspace: "a") == Self.at("m1", "b", "tb", "p3"), "another workspace of the machine")
    }

    @Test func tabPaneIsInTheMessagesWorkspace() {
        #expect(Self.resolve("t1:p1", workspace: "a") == Self.at("m1", "a", "ta", "p1"))
        #expect(Self.resolve("t1:p1", workspace: "b") == Self.at("m1", "b", "tb", "p3"))
        #expect(Self.resolve("t1:p1", workspace: nil) == .none, "no workspace known")
    }

    @Test func noPane() {
        #expect(Self.resolve("machine-a:w9:t1:p1") == .none, "no such workspace")
        #expect(Self.resolve("nobody:w1G:t1:p1") == .none, "no such machine")
        #expect(Self.resolve("t1:p7") == .none)
        #expect(Self.resolve("w1G:t1:p1", from: "m3") == .none, "a machine without a catalog")
        for bad in ["", "p1", "a:b:c:d:e", ":t1:p1", "t1:", "machine-a::t1:p1"] {
            #expect(Self.resolve(bad) == .none, "not an address: \(bad)")
        }
        #expect(HerdrAddressRules.parts("machine-a:w1G:t1:p2") == ["machine-a", "w1G", "t1", "p2"])
    }

    /// Herdr's IDs after `w`, `t`, `p` may start with a capital letter (the tenth tab is `tA`, pane 92 is `p2T`).
    @Test func idsWithLettersResolve() {
        let cats = Self.catalogs + [CatalogSnapshot(machineId: "m1", panes: [Self.pane("p6", "e", "te", "w11:tF:p2T"),
                                                                             Self.pane("p7", "e", "tz", "w11:tA:pZ")])]
        #expect(Self.resolve("machine-a:w11:tF:p2T", catalogs: cats) == Self.at("m1", "e", "te", "p6"))
        #expect(Self.resolve("w11:tF:p2T", catalogs: cats) == Self.at("m1", "e", "te", "p6"))
        #expect(Self.resolve("tF:p2T", workspace: "e", catalogs: cats) == Self.at("m1", "e", "te", "p6"))
        #expect(Self.resolve("tA:pZ", workspace: "e", catalogs: cats) == Self.at("m1", "e", "tz", "p7"))
        #expect(Self.resolve("tF:p2t", workspace: "e", catalogs: cats) == .none, "Herdr's IDs have no lower case")
    }

    @Test func severalPanes() {
        let twin = HerdrAddressMachine(id: "m3", label: "other", herdrName: "machine-a")
        let cats = Self.catalogs + [CatalogSnapshot(machineId: "m3", panes: [Self.pane("p5", "d", "td", "w1G:t1:p2")])]
        #expect(Self.resolve("machine-a:w1G:t1:p2", machines: Self.machines + [twin], catalogs: cats) == .several,
                "two machines Herdr names alike")
        #expect(Self.resolve("studio:w1G:t1:p2", machines: Self.machines + [twin], catalogs: cats) == Self.at("m1", "a", "ta", "p2"),
                "the label tells them apart")
    }

    // MARK: The index

    /// herdr-core panes carry their terminal's ID: m1 (machine-a / Studio) has `t2w` and `t5k`, m2 (devbox) `t2w`.
    static let coreCatalogs = catalogs + [
        CatalogSnapshot(machineId: "m1", panes: [pane("c1", "w9", "t9", "t2w"), pane("c2", "w9", "t9", "t5k")]),
        CatalogSnapshot(machineId: "m2", panes: [pane("c3", "w8", "t8", "t2w")]),
    ]

    @Test func everyFormOfBothRuntimes() {
        let index = HerdrAddressIndex(machines: Self.machines, catalogs: Self.coreCatalogs)
        func m(_ s: String, from machine: String = "m1", workspace: String? = "a") -> HerdrAddressMatch {
            index.match(s, machineId: machine, workspaceId: workspace)
        }
        #expect(m("machine-a:w1G:t1:p2", from: "m2") == Self.at("m1", "a", "ta", "p2"))
        #expect(m("w2K:t1:p1") == Self.at("m1", "b", "tb", "p3"))
        #expect(m("t1:p2", workspace: "a") == Self.at("m1", "a", "ta", "p2"))
        #expect(m("machine-a/t2w", from: "m2") == Self.at("m1", "w9", "t9", "c1"), "herdr-core: machine/terminal")
        #expect(m("Studio/t5k", from: "m2") == Self.at("m1", "w9", "t9", "c2"), "Yahui's label, letter case aside")
        #expect(m("devbox/t2w") == Self.at("m2", "w8", "t8", "c3"))
        #expect(m("t2w") == Self.at("m1", "w9", "t9", "c1"), "a bare ID: the message's machine")
        #expect(m("t2w", from: "m2") == Self.at("m2", "w8", "t8", "c3"))
        #expect(m("t5k", from: "m2") == .none, "an ID of another machine only")
        #expect(m("machine-a/T2W") == .none, "IDs as written")
        for bad in ["w1G", "machine-a/", "/t2w", "a/b/t2w", "machine-a:t2w", "machine-a/w1G:t1:p1"] {
            #expect(m(bad) == .none, "not an address: \(bad)")
        }
        #expect(index.names("devbox/t2w", machineId: "m1", workspaceId: nil) && !index.names("t9z", machineId: "m1", workspaceId: nil))
        let twin = HerdrAddressMachine(id: "m3", label: "devbox", herdrName: nil)
        let twins = HerdrAddressIndex(machines: Self.machines + [twin],
                                      catalogs: Self.coreCatalogs + [CatalogSnapshot(machineId: "m3", panes: [Self.pane("c4", "w7", "t7", "t2w")])])
        #expect(twins.match("devbox/t2w", machineId: "m1", workspaceId: nil) == .several, "two machines with one name")
        #expect(twins.names("devbox/t2w", machineId: "m1", workspaceId: nil), "still a pane's address")
    }

    /// The counter moves exactly when the set of addresses does: not for a title, a status or a stale mark.
    @Test func theGenerationFollowsTheSetOfAddresses() {
        var index = HerdrAddressIndex(machines: Self.machines, catalogs: [])
        var g = index.generation
        func moved(_ change: (inout HerdrAddressIndex) -> Void) -> Bool {
            change(&index)
            defer { g = index.generation }
            return index.generation != g
        }
        var c1 = Self.catalogs[0]
        #expect(moved { $0.setCatalog("m1", c1) }, "a machine's panes arrive")
        #expect(!moved { $0.setCatalog("m1", c1) }, "the same catalog")
        c1.panes[0].title = "renamed"
        c1.terminals = [TerminalInfo(id: "x-p1", runtimeId: "r1", status: "working")]
        c1.stale = true
        #expect(!moved { $0.setCatalog("m1", c1) }, "a title, a status, stale: the same addresses")
        c1.panes.append(Self.pane("p8", "a", "ta", nil))
        #expect(!moved { $0.setCatalog("m1", c1) }, "a pane without an address")
        c1.panes.append(Self.pane("p9", "a", "ta", "t2w"))
        #expect(moved { $0.setCatalog("m1", c1) }, "a herdr-core pane opens")
        c1.panes.removeLast()
        #expect(moved { $0.setCatalog("m1", c1) }, "and closes")
        #expect(!moved { $0.setMachines(Self.machines) })
        #expect(moved { $0.setMachines([HerdrAddressMachine(id: "m1", label: "Studio", herdrName: "machine-b")]) }, "renamed")
        #expect(index.match("machine-b:w1G:t1:p1", machineId: "m2", workspaceId: nil) == Self.at("m1", "a", "ta", "p1"))
        #expect(!moved { $0.setCatalog("m2", CatalogSnapshot(machineId: "m2")) }, "a machine without addresses")
        #expect(moved { $0.setCatalog("m1", nil) }, "a machine no longer known loses its addresses")
        #expect(index.match("w1G:t1:p1", machineId: "m1", workspaceId: nil) == .none)
    }

    /// Building the index for 5,000 panes on 20 machines stays far inside a bound a quadratic build would miss.
    @Test func buildingTheIndexIsCheap() {
        let machines = (0..<20).map { HerdrAddressMachine(id: "m\($0)", label: "machine-\($0)", herdrName: $0 % 2 == 0 ? "h\($0)" : nil) }
        let catalogs = (0..<20).map { m in
            CatalogSnapshot(machineId: "m\(m)", panes: (0..<250).map { i in
                Self.pane("p\(i)", "w\(i % 10)", "t\(i % 25)", i % 2 == 0 ? "w\(i % 10):t\(i % 25):p\(i)" : "t\(i)k")
            })
        }
        let start = Date()
        let index = HerdrAddressIndex(machines: machines, catalogs: catalogs)
        let ms = Date().timeIntervalSince(start) * 1000
        print("[cost] index of 5000 panes on 20 machines: \(String(format: "%.1f", ms)) ms")
        #expect(index.match("machine-3:w2:t2:p2", machineId: "m0", workspaceId: nil) == Self.at("m3", "w2", "t2", "p2"))
        #expect(ms < 1000, "\(ms) ms")
    }

    // MARK: The jump

    /// The fixture machine `mac` (m1) with Herdr addresses: alpha (w1) is `w1:…`, beta (w2) is `w2:…`.
    func model(storage: MemoryStorage = MemoryStorage()) async -> (AppModel, FakeClient) {
        let c = Fixture.client()
        var cat = Fixture.catalog()
        for i in cat.panes.indices {
            let p = cat.panes[i]
            cat.panes[i].herdrAddress = "\(p.workspaceId):\(p.tabId):\(p.id)"
        }
        c.catalogs["m1"] = cat
        let m = AppModel(storage: storage)
        m.attach(c)
        await settle { m.refreshCount > 0 && m.catalog.catalog("m1") != nil }
        m.select(workspace: WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        m.window.selectTab("t1", in: "w1")
        m.window.focusPane("p1", in: "t1")
        return (m, c)
    }

    static let beta = PaneLocation(machineId: "m1", workspaceId: "w2", tabId: "t3", paneId: "p4")
    static let alpha1 = PaneLocation(machineId: "m1", workspaceId: "w1", tabId: "t1", paneId: "p1")

    @Test func asksFirstThenJumps() async {
        let (m, _) = await model()
        m.openHerdrAddress("mac:w2:t3:p4", machineId: "m1", paneId: "p1")
        let ask = m.dialogs.herdrJump
        #expect(ask?.target == Self.beta && ask?.from == Self.alpha1 && ask?.address == "mac:w2:t3:p4")
        #expect(ask?.targetName.hasPrefix("mac › beta › three › ") == true, "the target in words: \(ask?.targetName ?? "")")
        #expect(ask?.message == ask?.targetName, "no way back offered here: the target only")
        #expect(m.currentLocation == Self.alpha1, "nothing moved while it asks")
        m.cancelHerdrJump()
        #expect(m.dialogs.herdrJump == nil && m.currentLocation == Self.alpha1, "Cancel: nothing moves")

        m.openHerdrAddress("w2:t3:p4", machineId: "m1", paneId: "p1")
        m.confirmHerdrJump()
        #expect(m.dialogs.herdrJump == nil)
        #expect(m.currentLocation == Self.beta, "Jump: the window shows the pane")
        #expect(m.herdrLinks.jumpsWithoutAsking == false)
        m.openHerdrAddress("t1:p1", machineId: "m1", paneId: "p1")
        #expect(m.dialogs.herdrJump?.target == Self.alpha1, "asked again: the message's workspace for `tab:pane`")
    }

    /// A click on an agent's mark: the window shows the agent's pane (its terminal's first), its workspace selected,
    /// its tab shown, the pane focused, the keyboard's area the panes; a row of several machines finds the machine
    /// whose catalog has the terminal; a terminal without a pane here moves nothing.
    @Test func anAgentsMarkShowsItsPane() async {
        let (m, _) = await model()
        m.select(workspace: WorkspaceRef(machineId: "m1", workspaceId: "w2"))
        m.focusArea = .sidebar
        #expect(m.agentPane(terminalId: "x3", machineId: "m1") == PaneLocation(machineId: "m1", workspaceId: "w1", tabId: "t2", paneId: "p3"))
        #expect(m.showAgentPane(terminalId: "x3", machineId: "m1"))
        #expect(m.window.selectedWorkspace == WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        #expect(m.currentLocation == PaneLocation(machineId: "m1", workspaceId: "w1", tabId: "t2", paneId: "p3"))
        #expect(m.focusArea == .panes)
        #expect(m.showAgentPane(terminalId: "x2", machineId: nil))
        #expect(m.currentLocation == PaneLocation(machineId: "m1", workspaceId: "w1", tabId: "t1", paneId: "p2"))
        #expect(!m.showAgentPane(terminalId: "x9", machineId: nil))
        #expect(!m.showAgentPane(terminalId: "x3", machineId: "m2"))
        #expect(m.currentLocation == PaneLocation(machineId: "m1", workspaceId: "w1", tabId: "t1", paneId: "p2"), "nothing moved")
    }

    @Test func dontAskAgainIsKeptOnTheDevice() async {
        let storage = MemoryStorage()
        let (m, _) = await model(storage: storage)
        m.openHerdrAddress("w2:t3:p4", machineId: "m1", paneId: "p1")
        m.confirmHerdrJump(dontAskAgain: true)
        #expect(m.herdrLinks.jumpsWithoutAsking && m.currentLocation == Self.beta)
        m.openHerdrAddress("w1:t1:p1", machineId: "m1", paneId: "p4")
        #expect(m.dialogs.herdrJump == nil && m.currentLocation == Self.alpha1, "no question: jumped at once")
        // A new model on the same device's storage (a relaunch): still not asked.
        let (again, _) = await model(storage: storage)
        #expect(again.herdrLinks.jumpsWithoutAsking)
        again.openHerdrAddress("w2:t3:p4", machineId: "m1", paneId: "p1")
        #expect(again.dialogs.herdrJump == nil && again.currentLocation == Self.beta)
        // Another device (other storage) asks.
        let (other, _) = await model()
        other.openHerdrAddress("w2:t3:p4", machineId: "m1", paneId: "p1")
        #expect(other.dialogs.herdrJump != nil)
    }

    @Test func settingsTurnTheQuestionBackOn() async {
        let storage = MemoryStorage()
        let (m, _) = await model(storage: storage)
        #expect(m.herdrLinks.asksBeforeJumping, "asks by default")
        m.openHerdrAddress("w2:t3:p4", machineId: "m1", paneId: "p1")
        m.confirmHerdrJump(dontAskAgain: true)
        #expect(!m.herdrLinks.asksBeforeJumping, "Don't ask again shows as the setting off")
        m.herdrLinks.asksBeforeJumping = true
        m.openHerdrAddress("w1:t1:p1", machineId: "m1", paneId: "p4")
        #expect(m.dialogs.herdrJump?.target == Self.alpha1 && m.currentLocation == Self.beta, "asked again, nothing moved")
        let (again, _) = await model(storage: storage)
        #expect(again.herdrLinks.asksBeforeJumping, "kept on the device")
        #expect(L10n.t("settings.askBeforeHerdrJump") == "Ask before jumping to a pane")
    }

    @Test func noUniquePaneSaysSoAndNothingMoves() async {
        let (m, _) = await model()
        m.openHerdrAddress("t9:p9", machineId: "m1", paneId: "p1")
        #expect(m.dialogs.herdrJump == nil && m.currentLocation == Self.alpha1)
        #expect(m.commands.toasts.toasts.last?.message == "No pane matches t9:p9")
    }

    @Test func thePlatformMayShowThePaneItsOwnWay() async {
        let (m, _) = await model()
        var shown: [(PaneLocation, PaneLocation?)] = []
        m.paneJump = { to, from in shown.append((to, from)); return true }
        m.jumpOffersReturn = { true }
        m.openHerdrAddress("w2:t3:p4", machineId: "m1", paneId: "p1")
        #expect(m.dialogs.herdrJump?.message.hasSuffix("After the jump, the Pane menu can bring you back to this pane.") == true)
        m.confirmHerdrJump()
        #expect(shown.count == 1 && shown.first?.0 == Self.beta && shown.first?.1 == Self.alpha1)
        #expect(m.currentLocation == Self.alpha1, "the platform's way, not the window's selection")
        // A platform that leaves it to the window (the iPad's window): the window's selection.
        m.paneJump = { _, _ in false }
        m.openHerdrAddress("w2:t3:p4", machineId: "m1", paneId: "p1")
        m.confirmHerdrJump()
        #expect(m.currentLocation == Self.beta)
    }
}
