#if os(macOS)
import AppKit
import AppState
import PaneLayout
import SwiftUI
import Testing
@testable import ShellUI

/// A press on a workspace row with a pointer: a click unless the pointer moves 8 pt first
/// (`SidebarRowPress`), then the row's drag (`SidebarRowDrag`), which lands where the system's drag
/// landed (`WorkspaceDrop`): before a row it is over (its upper part) or after it, among the rows beside
/// the dragged one; refused on its own row and in another group. The system's drag began after 3 to
/// 4 pt and took the release of a click whose pointer moved that much: the click selected nothing.
///
/// The press is driven through the drag's own entry points (`changed`, `ended`), as the row's gesture
/// calls them: mouse events made in the test process reach none of SwiftUI's tap and drag gestures (a
/// `Button` only), whether sent through the application, the window or its event queue.
@Suite("Sidebar row press and drag", .serialized) @MainActor
struct SidebarRowDragTests {
    typealias Fixture = ShellWindowSuites.SidebarListTests

    /// Machine A's catalog: its runtime moves workspaces, so its plain workspaces can be dragged.
    static func catalog() -> CatalogSnapshot {
        let rt = "rt-A"
        return CatalogSnapshot(
            machineId: "A", runtimes: [RuntimeInfo(id: rt, backend: "herdr", capabilities: ["workspace.move"])],
            workspaces: ["h1", "h2", "support", "docs"].enumerated().map { i, id in
                WorkspaceInfo(id: id, runtimeId: rt, label: "ws \(id)", order: i)
            })
    }

    @Test func aPressThatMovesLessThanTheSlopIsAClick() {
        let start = CGPoint(x: 100, y: 200)
        for (dx, dy) in [(3.0, 2.0), (0, 3), (-4, 4), (7.9, 0), (0, -7.9)] {
            var p = SidebarRowPress(at: start)
            let begins = p.moved(to: CGPoint(x: start.x + dx, y: start.y + dy))
            #expect(!begins)
            #expect(!p.dragging, "moved \(dx), \(dy)")
        }
    }

    @Test func theMoveThatReachesTheSlopBeginsTheDragOnce() {
        var p = SidebarRowPress(at: CGPoint(x: 100, y: 200))
        let begins = [CGPoint(x: 105, y: 200), CGPoint(x: 100, y: 208), CGPoint(x: 100, y: 230), CGPoint(x: 100, y: 200)]
            .map { p.moved(to: $0) }
        #expect(begins == [false, true, false, false], "5 pt: not yet; 8 pt: begins; then begun already")
        #expect(p.dragging, "back where it started: still a drag")
    }

    /// The row under the pointer and its half (the first 14 pt of a row from its top: before it), in the
    /// list's visible part only.
    @Test func aDropIsOverTheRowUnderThePointerInTheListsVisiblePart() {
        let a = WorkspaceRef(machineId: "A", workspaceId: "a"), b = WorkspaceRef(machineId: "A", workspaceId: "b")
        let c = WorkspaceRef(machineId: "A", workspaceId: "c")
        // c scrolled out of the list, under its header.
        let rows = [a: CGRect(x: 8, y: 100, width: 240, height: 28), b: CGRect(x: 8, y: 128, width: 240, height: 44),
                    c: CGRect(x: 8, y: 60, width: 240, height: 28)]
        let list = CGRect(x: 0, y: 90, width: 260, height: 400)
        func hit(_ y: CGFloat) -> String? {
            WorkspaceDrop.row(at: CGPoint(x: 50, y: y), rows: rows, list: list).map { "\($0.ref.workspaceId) \($0.upper ? "before" : "after")" }
        }
        #expect(hit(105) == "a before")
        #expect(hit(120) == "a after")
        #expect(hit(130) == "b before")
        #expect(hit(150) == "b after", "a taller row: its first 14 pt only")
        #expect(hit(95) == nil, "in the list, over no row")
        #expect(hit(70) == nil, "a row scrolled out of the list")
        #expect(WorkspaceDrop.row(at: CGPoint(x: 50, y: 105), rows: rows, list: .null) == nil, "no list yet")
    }

    // MARK: The drag over a model

    static let support = WorkspaceRef(machineId: "A", workspaceId: "support")
    static let docs = WorkspaceRef(machineId: "A", workspaceId: "docs")
    static let h1 = WorkspaceRef(machineId: "A", workspaceId: "h1")

    /// Machine A as the sidebar shows it (Home [h1, h2], meadow, support, docs), its runtime moving
    /// workspaces; the rows of support, docs and h1 laid out in a list, as the Mac's list reports them.
    private func setUp() async throws -> (SidebarRowDrag, AppModel) {
        let stub = Fixture.Stub(Fixture.tree())
        stub.catalogs = ["A": Self.catalog()]
        let model = AppModel(storage: MemoryStorage())
        model.attach(stub)
        for _ in 0..<60 where model.sidebar.shape.machines.isEmpty || !model.catalog.isMovable(Self.support) {
            try? await Task.sleep(for: .milliseconds(50))
        }
        try #require(model.catalog.isMovable(Self.support), "the stub's catalog reached the model")
        let drag = SidebarRowDrag()
        // No window: the press drives the drag (no tracking, no row drawn over the window).
        drag.window = { nil }
        drag.list = CGRect(x: 0, y: 100, width: 280, height: 600)
        drag.frame(Self.h1, CGRect(x: 8, y: 140, width: 260, height: 28))
        drag.frame(Self.support, CGRect(x: 8, y: 300, width: 260, height: 28))
        drag.frame(Self.docs, CGRect(x: 8, y: 328, width: 260, height: 28))
        return (drag, model)
    }

    private func events(since n: Int) -> [String] {
        Array(DebugFrames.shared.events.suffix(max(0, DebugFrames.shared.eventsTotal - n))).filter { $0.hasPrefix("drag") }
    }

    private let none: @MainActor () -> AnyView = { AnyView(EmptyView()) }

    @Test func aPressThatMovesThreePointsIsAClickAndDragsNothing() async throws {
        let (drag, model) = try await setUp()
        let n = DebugFrames.shared.eventsTotal
        let start = CGPoint(x: 60, y: 314)
        drag.changed(Self.support, at: start, from: start, model: model, ghost: none)
        drag.changed(Self.support, at: CGPoint(x: 63, y: 316), from: start, model: model, ghost: none)
        #expect(drag.dragged == nil)
        #expect(drag.ended(Self.support, at: CGPoint(x: 63, y: 316), from: start), "a click: the row is picked")
        #expect(events(since: n) == [])
    }

    @Test func aPressThatMovesTheSlopDragsTheRowAndIsNoClick() async throws {
        let (drag, model) = try await setUp()
        let n = DebugFrames.shared.eventsTotal
        let start = CGPoint(x: 60, y: 304)
        drag.changed(Self.support, at: start, from: start, model: model, ghost: none)
        drag.changed(Self.support, at: CGPoint(x: 60, y: 312), from: start, model: model, ghost: none)
        #expect(drag.dragged == Self.support)
        #expect(drag.line == nil && drag.refused, "over its own row: refused, the not-allowed cursor")
        #expect(events(since: n) == ["drag-validate support dragging=support allowed=false"])
        #expect(!drag.ended(Self.support, at: CGPoint(x: 60, y: 312), from: start), "no click")
        #expect(drag.dragged == nil && drag.line == nil && !drag.refused)
        #expect(model.commands.log.isEmpty, "nothing moved")
    }

    @Test func theLineAndTheDropAreWhereTheRowsBesideItTakeIt() async throws {
        let (drag, model) = try await setUp()
        let start = CGPoint(x: 60, y: 314)
        drag.changed(Self.support, at: start, from: start, model: model, ghost: none)
        func move(_ y: CGFloat) { drag.changed(Self.support, at: CGPoint(x: 60, y: y), from: start, model: model, ghost: none) }
        move(333)
        #expect(drag.line == SidebarRowDrag.Line(target: Self.docs, before: true), "docs' upper part: before docs")
        #expect(!drag.refused)
        #expect(drag.line(at: Self.docs) == true && drag.line(at: Self.support) == nil)
        move(350)
        #expect(drag.line == SidebarRowDrag.Line(target: Self.docs, before: false), "docs' lower part: after it, the end")
        move(145)
        #expect(drag.line == nil && drag.refused, "Home is another group")
        move(500)
        #expect(drag.line == nil && !drag.refused, "over no row")
        let n = DebugFrames.shared.eventsTotal
        move(331)
        #expect(!drag.ended(Self.support, at: CGPoint(x: 60, y: 331), from: start))
        #expect(events(since: n) == ["drag-validate docs dragging=support allowed=true", "drag-drop docs allowed=true before=docs"])
        #expect(drag.dragged == nil && drag.line == nil)
        for _ in 0..<40 where model.commands.log.isEmpty { try? await Task.sleep(for: .milliseconds(25)) }
        let sent = try #require(model.commands.log.last)
        #expect(sent.kind == "workspace.move")
        #expect(sent.input.jsonText.contains(#""before_workspace_id":"docs""#), "\(sent.input.jsonText)")
    }

    /// A row that left the screen takes no drop until it shows again.
    @Test func aRowNotOnScreenTakesNoDrop() async throws {
        let (drag, model) = try await setUp()
        let start = CGPoint(x: 60, y: 314)
        drag.changed(Self.support, at: start, from: start, model: model, ghost: none)
        drag.shown(Self.docs, false)
        drag.changed(Self.support, at: CGPoint(x: 60, y: 333), from: start, model: model, ghost: none)
        #expect(drag.line == nil)
        drag.shown(Self.docs, true)
        drag.changed(Self.support, at: CGPoint(x: 60, y: 334), from: start, model: model, ghost: none)
        #expect(drag.line == SidebarRowDrag.Line(target: Self.docs, before: true))
        drag.cancel()
        #expect(drag.dragged == nil && drag.line == nil)
    }

    /// What the window's tracking reports: Esc ends the drag and is taken from the views; the rest of the
    /// press begins nothing and is no click; the window losing the focus ends it too.
    @Test func escAndALostWindowEndTheDragWithNothingSent() async throws {
        let (drag, model) = try await setUp()
        let start = CGPoint(x: 60, y: 314)
        #expect(!drag.handle(.escape), "no drag: Esc is the views'")
        drag.changed(Self.support, at: start, from: start, model: model, ghost: none)
        drag.changed(Self.support, at: CGPoint(x: 60, y: 333), from: start, model: model, ghost: none)
        #expect(drag.line != nil)
        #expect(drag.handle(.escape), "Esc ends the drag and is taken")
        #expect(drag.dragged == nil && drag.line == nil)
        drag.changed(Self.support, at: CGPoint(x: 60, y: 335), from: start, model: model, ghost: none)
        #expect(drag.dragged == nil, "the rest of the press begins nothing")
        #expect(!drag.ended(Self.support, at: CGPoint(x: 60, y: 335), from: start), "and is no click")

        let again = CGPoint(x: 70, y: 314)
        drag.changed(Self.support, at: again, from: again, model: model, ghost: none)
        drag.changed(Self.support, at: CGPoint(x: 70, y: 333), from: again, model: model, ghost: none)
        #expect(drag.dragged == Self.support)
        #expect(!drag.handle(.lost))
        #expect(drag.dragged == nil && drag.line == nil)
        #expect(model.commands.log.isEmpty, "nothing moved")
    }
}
#endif
