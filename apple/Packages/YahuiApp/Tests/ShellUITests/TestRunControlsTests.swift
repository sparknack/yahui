#if os(macOS)
import AppKit
import AppState
import SwiftUI
import Testing
@testable import ShellUI

extension ShellWindowSuites {
/// Screenshots of the app are taken of the Test Run window, so it draws the shell exactly as the
/// app's own window: Test Run's controls are a panel under it, outside it. They were a bar under
/// the panes, inside the window.
@Suite("Test Run controls", .serialized) @MainActor
struct TestRunControlsTests {
    private let screen = CGRect(x: 0, y: 0, width: 1440, height: 875)

    @Test func thePanelSitsUnderTheWindowAsWideAsIt() {
        let window = CGRect(x: 100, y: 300, width: 1000, height: 500)
        let f = TestRunControlsPlacement.frame(window: window, height: 90, visible: screen)
        #expect(f == CGRect(x: 100, y: 300 - TestRunControlsPlacement.gap - 90, width: 1000, height: 90))
        #expect(!f.intersects(window))
    }

    @Test func withNoRoomBelowItMovesUpIntoTheScreen() {
        let window = CGRect(x: 0, y: 0, width: 1440, height: 875)
        let f = TestRunControlsPlacement.frame(window: window, height: 90, visible: screen)
        #expect(f == CGRect(x: 0, y: 0, width: 1440, height: 90))
    }

    @Test func itStaysOnTheScreenSideways() {
        let right = TestRunControlsPlacement.frame(window: CGRect(x: 900, y: 400, width: 800, height: 400), height: 60, visible: screen)
        #expect(right.maxX == screen.maxX && right.width == 800)
        let left = TestRunControlsPlacement.frame(window: CGRect(x: -200, y: 400, width: 800, height: 400), height: 60, visible: screen)
        #expect(left.minX == screen.minX)
    }

    /// Every label, title and tooltip of the views under `view`. By the view tree: SwiftUI builds its
    /// accessibility elements only for an assistive client, so there are none in a test.
    private func labels(_ view: NSView) -> [String] {
        var out = [view.accessibilityLabel(), view.accessibilityTitle(), (view as? NSButton)?.title, view.toolTip]
            .compactMap { $0 }.filter { !$0.isEmpty }
        for child in view.subviews { out += labels(child) }
        return out
    }

    @Test func theWindowHoldsNoneOfTestRunsControls() async throws {
        let runtime = try #require(SidebarListTests.runtime, "a Ghostty runtime for the shell")
        let model = AppModel(storage: MemoryStorage(), windowId: "testrun")
        let shell = Shell(model: model, runtime: runtime, windowIdentifier: TestRunWindow.windowIdentifier)
        let session = TestRunSession(shell: shell)
        session.state = TestRunState(recording: "test-recording", index: 1, total: 4,
                                     timeline: (0..<4).map { TestRunPoint(id: "p\($0)", kind: "k", wait: false, branches: []) })
        session.ready = true
        let window = NSWindow(contentRect: NSRect(x: 100, y: 400, width: 1000, height: 480),
                              styleMask: [.titled, .closable, .resizable, .fullSizeContentView], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let host = NSHostingController(rootView: TestRunWindow(session: session))
        host.sizingOptions = []
        window.contentViewController = host
        window.setContentSize(NSSize(width: 1000, height: 480))
        window.orderFront(nil)
        defer {
            session.controls.close()
            window.close()
        }
        // Awaited, not a nested run loop: the anchor attaches the panel from the main queue, which a run
        // loop nested in this test (itself a main-queue job) does not drain.
        try await Task.sleep(for: .seconds(1.5))

        let panel = try #require(session.controls.panel, "the controls' panel")
        #expect(panel.parent === window)
        #expect(panel.isVisible)
        #expect(panel.becomesKeyOnlyIfNeeded)
        #expect(panel.frame.width == window.frame.width)
        #expect(panel.frame.maxY <= window.frame.minY, "panel \(panel.frame), window \(window.frame)")

        let inWindow = labels(try #require(window.contentView))
        let inPanel = labels(try #require(panel.contentView))
        // The bar's menus (the recording, the speed) are AppKit controls with titles; its buttons are icons.
        #expect(inPanel.contains("test-recording") && inPanel.contains("1×"), "\(inPanel)")
        #expect(!inWindow.contains("test-recording") && !inWindow.contains("1×"), "\(inWindow)")

        session.controls.close()
        #expect(session.controls.panel == nil && !(window.childWindows ?? []).contains(panel), "\(window.childWindows ?? [])")
    }
}
}
#endif
