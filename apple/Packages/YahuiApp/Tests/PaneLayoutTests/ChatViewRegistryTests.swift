#if os(macOS)
import AppState
import Testing
@testable import ChatHost

/// The chat pages per model: the Test Run window's shell has its own model beside the main window's.
@Suite("Chat view registry") @MainActor
struct ChatViewRegistryTests {
    @Test func modelsKeepTheirOwnPages() {
        let registry = ChatViewRegistry()
        let main = AppModel(storage: MemoryStorage()), test = AppModel(storage: MemoryStorage())
        let a = registry.controller(machineId: "m", paneId: "p", model: main)
        // The other model's page for the same pane is its own; making it did not drop the first.
        let b = registry.controller(machineId: "m", paneId: "p", model: test)
        #expect(a !== b)
        #expect(registry.existing(machineId: "m", paneId: "p", model: main) === a)
        #expect(registry.existing(machineId: "m", paneId: "p", model: test) === b)
        #expect(registry.controller(machineId: "m", paneId: "p", model: main) === a)
        // A model prunes its own pages only.
        registry.prune(model: test)
        #expect(registry.existing(machineId: "m", paneId: "p", model: main) === a)
        #expect(registry.existing(machineId: "m", paneId: "p", model: test) == nil)
        _ = registry.controller(machineId: "m2", paneId: "p", model: test)
        registry.remove(model: test)
        #expect(registry.all.map { $0 === a } == [true])
    }
}
#endif
