#if os(macOS)
import AppKit
import AppState
import Foundation
import Testing
@testable import PaneLayout

/// Copy Herdr Address through the command registry (the menu bar, ⇧⌘C, the pane's context menu): the pane's address on
/// the pasteboard and its copy pill told what to say; disabled with the reason where the pane has no address.
@Suite("Copy Herdr Address command") @MainActor
struct CopyHerdrAddressCommandTests {
    static let p1 = MenuTarget(machineId: "A", workspaceId: "w1", tabId: "t1", paneId: "p1")
    static let p2 = MenuTarget(machineId: "A", workspaceId: "w1", tabId: "t1", paneId: "p2")

    @Test func itCopiesThePanesAddressAndItsPillSaysIt() async throws {
        let stub = MuteMenuTests.Stub()
        stub.edit { $0.panes[0].herdrAddress = "w1:t1:p1" }
        let m = AppModel(storage: MemoryStorage())
        m.attach(stub)
        for _ in 0..<100 where m.catalog.catalog("A") == nil { try? await Task.sleep(for: .milliseconds(20)) }
        let address = try #require(m.herdrAddress("A", "p1"), "p1 has an address")

        #expect(m.entry(.copyHerdrAddress, on: Self.p1).availability == .enabled)
        let name = "local.yahui.test.copy-herdr-address.\(ProcessInfo.processInfo.processIdentifier)"
        let board = NSPasteboard(name: NSPasteboard.Name(name))
        defer { board.releaseGlobally() }
        YahuiPasteboard.$scoped.withValue(name) {
            board.clearContents()
            #expect(m.perform(.copyHerdrAddress, on: Self.p1))
        }
        #expect(board.string(forType: .string) == address)
        let copy = try #require(m.paneCopy)
        #expect(copy.machineId == "A" && copy.paneId == "p1" && copy.text == "Copied \(address)")

        YahuiPasteboard.$scoped.withValue(name) { m.copyHerdrAddress("A", "p1") }
        #expect(m.paneCopy?.serial == copy.serial + 1, "the same copy again is a new one for the pill")

        #expect(m.entry(.copyHerdrAddress, on: Self.p2).availability == .disabled("This pane is not in a Herdr session"))
        YahuiPasteboard.$scoped.withValue(name) {
            board.clearContents()
            #expect(!m.perform(.copyHerdrAddress, on: Self.p2))
        }
        #expect(board.string(forType: .string) == nil && m.paneCopy?.paneId == "p1", "nothing copied, no pill")
    }
}
#endif
