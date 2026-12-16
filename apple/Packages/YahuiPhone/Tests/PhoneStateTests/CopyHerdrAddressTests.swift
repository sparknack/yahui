import AppState
import Foundation
import Testing
@testable import PhoneState

// The iPhone pane menu's Copy Herdr Address: the shared pane menu's entry, copying the address the Mac and the
// iPad copy.

@MainActor @Suite struct CopyHerdrAddressTests {
    /// machine-a (m1): yahui (w1), its tab chat (t1) with p1 (Herdr's `w1:t1:p1`) and p2 (no Herdr address).
    func model() -> AppModel {
        var p1 = PaneInfo(id: "p1", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x1"))
        p1.herdrAddress = "w1:t1:p1"
        let client = MuteClient()
        client.catalog = CatalogSnapshot(
            machineId: "m1", runtimes: [RuntimeInfo(id: "r1", backend: "herdr", capabilities: ["pane.close"])],
            workspaces: [WorkspaceInfo(id: "w1", runtimeId: "r1", label: "yahui", tabIds: ["t1"])],
            tabs: [TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "chat", paneIds: ["p1", "p2"])],
            panes: [p1, PaneInfo(id: "p2", runtimeId: "r1", workspaceId: "w1", tabId: "t1", content: .terminal("x2"))],
            terminals: [TerminalInfo(id: "x1", runtimeId: "r1", paneIds: ["p1"]),
                        TerminalInfo(id: "x2", runtimeId: "r1", paneIds: ["p2"])])
        let m = AppModel(storage: MemoryStorage())
        m.attach(client)
        m.flushNow()
        return m
    }

    /// A pane with a Herdr address: Copy Herdr Address with the link symbol, copying `machine:w1:t1:p1` (the
    /// model's address of the pane, which the Mac and the iPad copy). A pane without one: no entry.
    @Test func paneMenuCopiesTheHerdrAddress() {
        let m = model()
        let entry = PaneCommands.copyHerdrAddress(m, "m1", "p1")
        #expect(entry?.id == "copyHerdrAddress")
        #expect(entry?.title == "Copy Herdr Address" && entry?.symbol == MenuSymbol.copyHerdrAddress)
        #expect(entry?.availability == .enabled && entry?.destructive == false)
        #expect(entry?.kind == .action(.copy("machine-a:w1:t1:p1")))
        #expect(m.herdrAddress("m1", "p1") == "machine-a:w1:t1:p1")
        #expect(PaneCommands.copyHerdrAddress(m, "m1", "p2") == nil, "no Herdr address: no entry")
    }
}
