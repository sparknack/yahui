#if os(macOS)
import AppKit
import Observation
import PaneLayout
import SwiftUI
import Testing

extension ShellWindowSuites {
/// `debugFrame` keeps the frame of the view drawn under an id while another view of the same id comes and goes
/// beside it, in whatever order SwiftUI reports their moves and their leaving. A row's view is built again when a
/// modifier above it switches branch (the sidebar's press during a rename): the view it replaced can still report
/// a move after the new one recorded, and its leaving then took the drawn row's frame with it.
@Suite("Debug frames", .serialized) @MainActor
struct DebugFramesTests {
    @MainActor @Observable final class Stage {
        var older = true
        var newer = false
        var olderTop: CGFloat = 0
    }

    /// Two views recording the same id: the older at the top left, moved down by `olderTop`; the newer 100 pt to
    /// the right.
    struct Two: View {
        let stage: Stage
        let id: String
        var body: some View {
            ZStack(alignment: .topLeading) {
                if stage.older {
                    Color.red.frame(width: 40, height: 20).debugFrame(id).padding(.top, stage.olderTop)
                }
                if stage.newer {
                    Color.blue.frame(width: 40, height: 20).debugFrame(id).padding(.leading, 100)
                }
            }
            .frame(width: 200, height: 200, alignment: .topLeading)
        }
    }

    private func pump(_ seconds: Double = 0.3) async {
        try? await Task.sleep(for: .seconds(seconds))
    }

    @Test func theDrawnViewKeepsItsFrameWhenTheOneItReplacedMovesAndLeavesAfterIt() async throws {
        DebugFrames.recordsAll = true
        let id = "debug-frames-test:replaced"
        let stage = Stage()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: Two(stage: stage, id: id))
        window.orderFront(nil)
        defer { window.close() }
        await pump()
        let first = try #require(DebugFrames.shared.frames[id], "the older view's frame")

        stage.newer = true
        await pump()
        let drawn = try #require(DebugFrames.shared.frames[id], "a frame with both shown")
        #expect(drawn.minX >= 100, "the newer view's frame: \(drawn) (the older's \(first))")

        // The older view moves after the newer one recorded, then leaves.
        stage.olderTop = 50
        await pump()
        #expect(DebugFrames.shared.frames[id] == drawn, "the newer view's frame while both are shown")
        stage.older = false
        await pump()
        #expect(DebugFrames.shared.frames[id] == drawn, "the view still drawn keeps its frame: \(String(describing: DebugFrames.shared.frames[id]))")
    }

    /// The other order: the later view leaves first and the earlier one stays; its next move gives the id its frame.
    /// The main window's content built again (when the app's hub starts) showed a second Add Machine… for a moment,
    /// and after it left the one drawn never had a frame again.
    @Test func theDrawnViewHasTheFrameWhenALaterOneLeavesBeforeIt() async throws {
        DebugFrames.recordsAll = true
        let id = "debug-frames-test:later-left"
        let stage = Stage()
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 200, height: 200), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: Two(stage: stage, id: id))
        window.orderFront(nil)
        defer { window.close() }
        await pump()
        let first = try #require(DebugFrames.shared.frames[id], "the older view's frame")

        stage.newer = true
        await pump()
        let later = try #require(DebugFrames.shared.frames[id], "a frame with both shown")
        #expect(later.minX >= 100, "the newer view's frame: \(later) (the older's \(first))")

        stage.newer = false
        await pump()
        stage.olderTop = 50
        await pump()
        #expect(DebugFrames.shared.frames[id] == first.offsetBy(dx: 0, dy: 50),
                "the older view, still drawn, moved: \(String(describing: DebugFrames.shared.frames[id])) (it was \(first))")
    }
}
}
#endif
