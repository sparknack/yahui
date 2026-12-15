#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import Testing
@testable import PaneLayout

/// The Mac's header drag once the window tracks it (`PointerTracking`): Esc, the release and the
/// focus lost end it from the application's events, also after its header left the window; the
/// header's own gesture then begins or ends nothing.
@Suite("Pane drag handler") @MainActor
struct PaneDragHandlerTests {
    static let start = CGPoint(x: 40, y: 60)

    /// A model showing tab t1 of w1 on m1 (no catalog: nothing is a target), and a handler whose drags
    /// `window` tracks (nil: none does).
    func handler(window: NSWindow?) -> (AppModel, PaneDragHandler) {
        let m = AppModel(storage: MemoryStorage())
        m.window.select(row: nil, workspace: WorkspaceRef(machineId: "m1", workspaceId: "w1"))
        m.window.selectTab("t1", in: "w1")
        let d = PaneDragHandler()
        d.window = { window }
        d.show(TabInfo(id: "t1", workspaceId: "w1", runtimeId: "r1", label: "one", paneIds: ["p1"], layout: .pane("p1")),
               plates: ["p1": CGRect(x: 0, y: 0, width: 400, height: 300)], model: m)
        return (m, d)
    }

    @Test func escEndsTheDragAndTheRestOfItsGestureBeginsNothing() {
        let (m, d) = handler(window: nil)
        d.changed("p1", CGPoint(x: 60, y: 60), from: Self.start)
        #expect(d.dragging == "p1")
        m.window.springOpen("t2", in: "w1")
        #expect(d.handle(.escape), "Esc is taken from the views")
        #expect(d.dragging == nil && m.window.selectedTabs["w1"] == "t1", "back to the tab the drag began in")
        d.changed("p1", CGPoint(x: 90, y: 60), from: Self.start)
        #expect(d.dragging == nil, "the same gesture goes on: no new drag")
        #expect(!d.handle(.escape), "nothing under way: Esc goes to the views")
        d.ended("p1", CGPoint(x: 90, y: 60), from: Self.start)
        d.changed("p1", CGPoint(x: 70, y: 80), from: CGPoint(x: 50, y: 80))
        #expect(d.dragging == "p1", "the next gesture begins one")
        d.cancel()
        #expect(d.dragging == nil)
    }

    @Test func theFocusLostEndsTheDragAndTheWindowGoesBack() {
        let (m, d) = handler(window: nil)
        d.changed("p1", CGPoint(x: 60, y: 60), from: Self.start)
        m.window.springOpen("t2", in: "w1")
        #expect(!d.handle(.lost))
        #expect(d.dragging == nil && m.window.selectedTabs["w1"] == "t1" && !m.window.sprangOpen)
    }

    @Test func whileTheWindowTracksTheDragTheHeadersGestureEndsNothing() {
        let w = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 800, height: 600), styleMask: [.titled], backing: .buffered, defer: true)
        let (m, d) = handler(window: w)
        d.changed("p1", CGPoint(x: 60, y: 60), from: Self.start)
        m.window.springOpen("t2", in: "w1")
        // A tab opened: the header left the window and its gesture ended with it.
        d.ended("p1", CGPoint(x: 250, y: 25), from: Self.start)
        #expect(d.dragging == "p1" && m.window.selectedTabs["w1"] == "t2", "the drag goes on")
        d.changed("p1", CGPoint(x: 300, y: 300), from: Self.start)
        #expect(!d.handle(.moved(CGPoint(x: 900, y: 700))))
        #expect(!d.handle(.released(CGPoint(x: 900, y: 700))), "the release reaches the views too")
        #expect(d.dragging == nil && m.window.selectedTabs["w1"] == "t1", "let go over nothing: back")
    }

    /// A press on one of the header's controls (Copy Herdr Address, Close…) and a move past the drag's
    /// threshold is that control's press: no drag begins, all through the gesture. From the title or the
    /// empty header a drag begins as before, and so it does where the controls are hidden (they take no
    /// clicks then).
    @Test func aPressOnAHeaderControlBeginsNoDrag() {
        let (m, d) = handler(window: nil)
        defer { withExtendedLifetime(m) {} }
        let copy = CGRect(x: 300, y: 6, width: 22, height: 22), close = CGRect(x: 370, y: 6, width: 22, height: 22)
        d.controls("p1", at: [copy, close])
        let onCopy = CGPoint(x: 311, y: 17), onClose = CGPoint(x: 381, y: 17)
        d.changed("p1", CGPoint(x: 250, y: 17), from: onCopy)
        d.changed("p1", CGPoint(x: 120, y: 40), from: onCopy)
        #expect(d.dragging == nil, "pressed on Copy Herdr Address")
        d.ended("p1", CGPoint(x: 120, y: 40), from: onCopy)
        d.changed("p1", CGPoint(x: 300, y: 80), from: onClose)
        #expect(d.dragging == nil, "pressed on Close")
        d.ended("p1", CGPoint(x: 300, y: 80), from: onClose)
        d.changed("p1", CGPoint(x: 90, y: 60), from: Self.start)
        #expect(d.dragging == "p1", "from the title")
        d.cancel()
        d.changed("p1", CGPoint(x: 250, y: 17), from: CGPoint(x: 200, y: 17))
        #expect(d.dragging == "p1", "from the empty header between the title and the controls")
        d.cancel()
        d.controls("p1", at: [])
        d.changed("p1", CGPoint(x: 250, y: 17), from: onCopy)
        #expect(d.dragging == "p1", "the controls hidden: the header there drags")
        d.cancel()
    }

    @Test func aDragBeginsOutsideTheControlsOnly() {
        let controls = [CGRect(x: 300, y: 6, width: 22, height: 22)]
        #expect(!PaneDragHandler.begins(at: CGPoint(x: 300, y: 6), controls: controls), "the control's corner")
        #expect(!PaneDragHandler.begins(at: CGPoint(x: 311, y: 17), controls: controls))
        #expect(PaneDragHandler.begins(at: CGPoint(x: 299, y: 17), controls: controls))
        #expect(PaneDragHandler.begins(at: CGPoint(x: 311, y: 17), controls: []), "no controls")
    }

    @Test func theWindowSpaceIsTopLeftInTheContentView() {
        #expect(PointerTracking.windowSpace(CGPoint(x: 10, y: 20), height: 600, flipped: true) == CGPoint(x: 10, y: 20))
        #expect(PointerTracking.windowSpace(CGPoint(x: 10, y: 20), height: 600, flipped: false) == CGPoint(x: 10, y: 580))
    }
}
#endif
