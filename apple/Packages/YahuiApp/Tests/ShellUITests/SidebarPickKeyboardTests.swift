#if os(macOS)
import AppKit
import AppState
import Testing
@testable import ShellUI

/// Where a row picked in the sidebar leaves the keyboard (`Shell.pickSidebarRow`). A click that switches
/// to another workspace hands it to the pane focused there; when that workspace was never shown, its
/// pane's view is not in the window yet, and its claim as it enters takes the keyboard only from nothing:
/// the list, which the click gave the keyboard, must let it go (it kept it, and Return renamed the row).
@Suite("Sidebar pick and the keyboard", .serialized) @MainActor
struct SidebarPickKeyboardTests {
    /// The window in front (a test process has no key window of its own).
    final class KeyWindow: NSWindow { override var isKeyWindow: Bool { true } }
    /// The sidebar list's view that holds the keyboard after a click on a row.
    final class ListView: NSView { override var acceptsFirstResponder: Bool { true } }

    typealias Fixture = ShellWindowSuites.SidebarListTests

    private func setUp() async throws -> (Shell, KeyWindow, ListView) {
        let runtime = try #require(Fixture.runtime, "a Ghostty runtime for the shell")
        let model = AppModel(storage: MemoryStorage())
        model.attach(Fixture.Stub(Fixture.tree()))
        for _ in 0..<50 where model.sidebar.shape.machines.isEmpty { try? await Task.sleep(for: .milliseconds(50)) }
        try #require(!model.sidebar.shape.machines.isEmpty, "the stub's tree reached the model")
        let shell = Shell(model: model, runtime: runtime)
        let w = KeyWindow(contentRect: NSRect(x: 0, y: 0, width: 400, height: 300), styleMask: [.titled], backing: .buffered, defer: true)
        w.isReleasedWhenClosed = false
        let list = ListView()
        w.contentView?.addSubview(list)
        shell.window = w
        model.select(rowId: "workspace:b1")
        model.focusArea = .sidebar
        w.makeFirstResponder(list)
        return (shell, w, list)
    }

    private func row(_ id: String, _ m: String) -> SidebarRow { Fixture.ws(id, m) }

    /// The next turn of the main queue (the hand-over runs there, after the click's own focus).
    private func nextTurn() async { try? await Task.sleep(for: .milliseconds(100)) }

    @Test func aClickThatSwitchesWorkspacesTakesTheKeyboardFromTheList() async throws {
        let (shell, w, _) = try await setUp()
        let takes = shell.pickSidebarRow(row("b2", "B"), clicked: true, floating: false)
        await nextTurn()
        #expect(!takes, "the list does not take the keyboard")
        #expect(shell.model.window.selectedWorkspace == WorkspaceRef(machineId: "B", workspaceId: "b2"))
        #expect(shell.model.focusArea == .panes)
        // The pane's view, entering the window now, finds nothing holding the keyboard and takes it
        // (`KeyboardHandoff.focusedPaneTakes(from: .nothing)`).
        #expect(w.firstResponder === w, "the list let the keyboard go")
    }

    @Test func aClickOnTheSelectedRowOrAnArrowKeyKeepsItInTheList() async throws {
        let (shell, w, list) = try await setUp()
        #expect(shell.pickSidebarRow(row("b1", "B"), clicked: true, floating: false), "the selected row: Return renames")
        await nextTurn()
        #expect(shell.model.focusArea == .sidebar)
        #expect(w.firstResponder === list)
        #expect(shell.pickSidebarRow(row("b2", "B"), clicked: false, floating: false), "↓ to another workspace")
        await nextTurn()
        #expect(shell.model.focusArea == .sidebar)
        #expect(w.firstResponder === list)
    }
}
#endif
