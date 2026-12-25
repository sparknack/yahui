#if os(macOS)
import AppKit
import AppState
import DesignSystem
import PaneLayout
import SwiftUI
import Testing
@testable import ShellUI

extension ShellWindowSuites {
/// The sidebar and the inspector are the split view's own glass panels (macOS 26 draws each
/// column as one): their content fills them, the inspector reaches the window's top like the
/// sidebar, and both toggles sit on the tab row's line. A glass or a plate of ours inside a
/// system panel showed two edges (a bright line beside the sidebar, through the gap above it).
/// The inspector's tab group and Hide Inspector share that line, Hide Inspector at its trailing end.
@Suite("Side panels", .serialized) @MainActor
struct SidePanelTests {
    private typealias Layout = DesignTokens.Layout
    /// The tab row's middle line below the window content's top.
    private let rowMid = Layout.macSidebarInset + Layout.macTabCapsuleHeight / 2

    /// Full screen: the content moves down by the part of the menu bar over the window only, not by the
    /// titlebar below it (none where the full-screen window starts below the menu bar's band); the
    /// traffic lights count while their window shows them over this one, in the window content's
    /// coordinates. The menu bar of another app or window counts for nothing.
    @Test func theRevealMovesTheContentByTheMenuBarOverTheWindow() {
        func reveal(window: CGRect = CGRect(x: 0, y: 0, width: 1512, height: 982), key: Bool = true, active: Bool = true,
                    menuVisible: Bool = true, lights: CGRect? = nil, alpha: CGFloat = 1) -> FullScreenReveal {
            FullScreenReveal(fullScreen: true, keyWindow: key, appActive: active, menuBarVisible: menuVisible, menuBarHeight: 24,
                             screenTop: 982, window: window, lights: lights, lightsAlpha: alpha)
        }
        #expect(reveal().topInset == 24)
        #expect(reveal(window: CGRect(x: 0, y: 0, width: 1512, height: 958)).topInset == 0)
        #expect(reveal(key: false) == FullScreenReveal())
        #expect(reveal(active: false) == FullScreenReveal())
        #expect(reveal(menuVisible: false) == FullScreenReveal())
        // The lights 9 pt below the menu bar and in from the screen's edge (AppKit's coordinates, y up).
        let lights = CGRect(x: 9, y: 982 - 24 - 9 - 14, width: 60, height: 14)
        #expect(reveal(lights: lights).lights == CGRect(x: 9, y: 33, width: 60, height: 14))
        // Their window is ordered in but transparent (hidden), or they lie above this window.
        #expect(reveal(lights: lights, alpha: 0).lights == nil)
        #expect(reveal(window: CGRect(x: 0, y: 0, width: 1512, height: 900), lights: lights).lights == nil)
    }

    /// The top rows keep the traffic lights' place: the tab strip with the sidebar hidden, windowed and in
    /// full screen while they are revealed; a sidebar's first row only where they lie over it.
    @Test func theTopRowsKeepTheLightsPlace() {
        let clearance = Layout.macWindowControlsClearance - Layout.macSidebarToggle - Layout.macTabbarSpacing
        #expect(TopRow.tabStripLeading(lightsShown: true, detailX: 0, toggleShown: true) == clearance)
        #expect(TopRow.tabStripLeading(lightsShown: false, detailX: 0, toggleShown: true) == Layout.macSidebarInset)
        // The sidebar open: the strip starts past it, nothing to clear.
        #expect(TopRow.tabStripLeading(lightsShown: true, detailX: 228, toggleShown: false) == Layout.macSidebarInset)
        let lights = CGRect(x: 9, y: 9, width: 60, height: 14)
        // Under the lights the row's content starts their own margin past them.
        #expect(TopRow.leadingRoom(row: CGRect(x: 16, y: 6, width: 204, height: 28), lights: lights) == CGFloat(9 + 60 + 9 - 16))
        // The row below them (the panel starts lower), right of them, or no lights.
        #expect(TopRow.leadingRoom(row: CGRect(x: 16, y: 38, width: 204, height: 28), lights: lights) == 0)
        #expect(TopRow.leadingRoom(row: CGRect(x: 236, y: 8, width: 900, height: 40), lights: lights) == 0)
        #expect(TopRow.leadingRoom(row: CGRect(x: 16, y: 6, width: 204, height: 28), lights: nil) == 0)
    }

    /// Full screen (no titlebar over the panel): Toggle Sidebar ends the search field's row, beside the
    /// field and not over it, and no strip lies over the field to take its clicks. With the traffic lights
    /// revealed over the row the field starts after them; its end and the filter row stay.
    @Test func inFullScreenTheToggleSitsBesideTheSearchField() throws {
        let (window, _, _, shell) = try host(titlebar: false)
        defer { window.close() }
        func settle() { RunLoop.main.run(until: Date().addingTimeInterval(1.0)) }
        shell.windowFullScreen = true
        settle()
        var f = DebugFrames.shared.frames
        let field = try #require(f["sidebar-search"]), toggle = try #require(f["sidebar-toggle"])
        let filters = try #require(f["sidebar-filters"]), sidebar = try #require(f["sidebar"])
        #expect(!field.intersects(toggle) && field.maxX <= toggle.minX, "field \(field), toggle \(toggle)")
        #expect(near(field.midY, toggle.midY) && near(toggle.maxX, sidebar.maxX - Layout.macSidebarInset), "field \(field), toggle \(toggle)")
        #expect(f["sidebar-drag-strip"].map { !$0.intersects(field) } ?? true, "strip \(String(describing: f["sidebar-drag-strip"])), field \(field)")
        let lights = CGRect(x: 9, y: field.minY, width: 60, height: 14)
        shell.fullScreenLights = lights
        settle()
        f = DebugFrames.shared.frames
        let given = try #require(f["sidebar-search"])
        #expect(near(given.minX, lights.maxX + 9) && near(given.maxX, field.maxX) && near(given.midY, field.midY), "field \(given), lights \(lights)")
        #expect(f["sidebar-filters"] == filters, "filters \(String(describing: f["sidebar-filters"])), before \(filters)")
        shell.fullScreenLights = nil
        shell.windowFullScreen = false
        settle()
    }

    @Test func theToggleRowFollowsThePanelsInset() {
        // A panel inset 8 pt from the window's top under a 52 pt title bar, one at the top, full screen.
        let inset = PanelStripMetrics(panelTop: 8, safeTop: 44)
        #expect(inset.rowTop == 0 && inset.height == 44)
        let top = PanelStripMetrics(panelTop: 0, safeTop: 52)
        #expect(top.rowTop == 8 && top.height == 52)
        let fullScreen = PanelStripMetrics(panelTop: 0, safeTop: 0)
        #expect(fullScreen.rowTop == 8 && fullScreen.height == 48)
    }

    /// The main window with both side panels; its frames (window coordinates, top-left origin) and
    /// the system's glass panels.
    /// `titlebar`: false stands in for full screen's window content (no titlebar over it, no safe area).
    private func host(titlebar: Bool = true) throws -> (NSWindow, [CGRect], AppModel, Shell) {
        let runtime = try #require(SidebarListTests.runtime, "a Ghostty runtime for the shell")
        DebugFrames.recordsAll = true
        let model = AppModel(storage: MemoryStorage())
        // No rows: the frames recorded here are shared, and the sidebar list's tests count rows.
        model.attach(SidebarListTests.Stub(SidebarTree()))
        model.window.sidebarVisible = true
        model.window.inspectorVisible = true
        let shell = Shell(model: model, runtime: runtime)
        let window = NSWindow(contentRect: NSRect(x: 60, y: 60, width: 1200, height: 700),
                              styleMask: titlebar ? [.titled, .closable, .resizable, .miniaturizable, .fullSizeContentView] : [.borderless, .resizable],
                              backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        let host = NSHostingController(rootView: MainWindow(shell: shell))
        host.sceneBridgingOptions = [.toolbars, .title]
        host.sizingOptions = []
        window.contentViewController = host
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.toolbarStyle = .unified
        window.setContentSize(NSSize(width: 1200, height: 700))
        window.orderFront(nil)
        RunLoop.main.run(until: Date().addingTimeInterval(1.5))
        let frame = try #require(window.contentView?.superview)
        func all(_ v: NSView) -> [NSView] { [v] + v.subviews.flatMap(all) }
        let panels = all(frame).compactMap { $0 as? NSGlassEffectView }.map { v -> CGRect in
            let r = v.convert(v.bounds, to: nil)
            return CGRect(x: r.minX, y: frame.bounds.height - r.maxY, width: r.width, height: r.height)
        }
        return (window, panels, model, shell)
    }

    private func near(_ a: CGFloat, _ b: CGFloat) -> Bool { abs(a - b) <= 1 }

    @Test func theContentFillsTheSystemPanels() throws {
        let (window, panels, _, _) = try host()
        defer { window.close() }
        let f = DebugFrames.shared.frames
        let sidebar = try #require(f["sidebar-glass"], "the sidebar's panel")
        let inspector = try #require(f["inspector"], "the inspector")
        let strip = try #require(f["inspector-drag-strip"], "the inspector's top strip")
        let sidePanel = try #require(panels.first { $0.contains(CGPoint(x: sidebar.midX, y: sidebar.midY)) }, "a system panel under the sidebar: \(panels)")
        let inspectorPanel = try #require(panels.first { $0.contains(CGPoint(x: inspector.midX, y: inspector.midY)) },
                                          "a system panel under the inspector: \(panels)")
        // The sidebar's content is the panel: no inset of its own inside the system's.
        #expect(near(sidebar.minX, sidePanel.minX) && near(sidebar.maxX, sidePanel.maxX)
                && near(sidebar.minY, sidePanel.minY) && near(sidebar.maxY, sidePanel.maxY), "sidebar \(sidebar), panel \(sidePanel)")
        // The inspector reaches the panel's top: its strip starts there and covers the title bar.
        #expect(near(inspector.minX, inspectorPanel.minX) && near(inspector.maxX, inspectorPanel.maxX)
                && near(inspector.maxY, inspectorPanel.maxY), "inspector \(inspector), panel \(inspectorPanel)")
        #expect(near(strip.minY, inspectorPanel.minY) && strip.maxY >= window.frame.height - window.contentLayoutRect.height - 1,
                "strip \(strip), panel \(inspectorPanel)")
        // The tab content under the strip, not in the title bar's band.
        let content = try #require(f["inspector-empty"], "the Info tab's empty line")
        #expect(content.minY >= strip.maxY - 1, "content \(content), strip \(strip)")
    }

    @Test func theTogglesSitOnTheTabRow() throws {
        let (window, _, _, _) = try host()
        defer { window.close() }
        let f = DebugFrames.shared.frames
        let sidebarToggle = try #require(f["sidebar-toggle"])
        let inspectorToggle = try #require(f["inspector-hide"])
        let inspector = try #require(f["inspector"])
        #expect(near(sidebarToggle.midY, rowMid), "Toggle Sidebar \(sidebarToggle)")
        let tabs = try #require(f["inspector-tabs"], "the inspector's tab row")
        let group = try #require(f["inspector-tab-group"], "Info · Files · Changes")
        #expect(near(inspectorToggle.midY, rowMid), "Hide Inspector \(inspectorToggle)")
        #expect(near(group.midY, rowMid), "Info · Files · Changes \(group)")
        // One row on the tab row's line: the tab group from the inspector's leading inset, Hide
        // Inspector right after it at the trailing inset, where the tab bar's Show Inspector sits
        // while the inspector is hidden.
        #expect(near(tabs.minX, inspector.minX + Layout.macSidebarInset) && near(group.minX, tabs.minX),
                "row \(tabs), group \(group), inspector \(inspector)")
        #expect(near(inspectorToggle.maxX, inspector.maxX - Layout.macSidebarInset), "Hide Inspector \(inspectorToggle), inspector \(inspector)")
        #expect(near(inspectorToggle.minX, group.maxX + Layout.macTabbarSpacing), "Hide Inspector \(inspectorToggle), group \(group)")
        // Info, Files, Changes in that order inside the group.
        let each = try SidebarTab.allCases.map { try #require(f["inspector-tab:\($0.rawValue)"], "the \($0.rawValue) tab") }
        #expect(each.allSatisfy { near($0.midY, rowMid) && $0.minX >= group.minX && $0.maxX <= group.maxX }, "\(each), group \(group)")
        #expect(zip(each, each.dropFirst()).allSatisfy { $0.maxX <= $1.minX + 1 }, "\(each)")
        // A click on Hide Inspector or on a tab reaches the inspector's content, not the title bar.
        let frame = try #require(window.contentView?.superview)
        for target in [inspectorToggle, try #require(f["inspector-tab:changes"])] {
            let hit = frame.hitTest(NSPoint(x: target.midX, y: frame.bounds.height - target.midY))
            #expect(hit.map { String(describing: type(of: $0)).hasPrefix("NSHostingView") } == true, "hit \(String(describing: hit)) at \(target)")
        }
    }

    /// Hide Inspector and the tab bar's Show Inspector are two frames, and only the one on the screen
    /// has one: the hidden inspector column keeps its views (nothing disappears), so its frames are
    /// taken away as it hides and come back as it shows.
    @Test func onlyTheShownToggleHasAFrame() throws {
        let (window, _, model, _) = try host()
        defer { window.close() }
        func settle() { RunLoop.main.run(until: Date().addingTimeInterval(1.0)) }
        var f = DebugFrames.shared.frames
        let hide = try #require(f["inspector-hide"], "Hide Inspector while the inspector shows")
        #expect(f["inspector-show"] == nil, "no Show Inspector while the inspector shows")
        model.window.inspectorVisible = false
        settle()
        f = DebugFrames.shared.frames
        let show = try #require(f["inspector-show"], "Show Inspector while the inspector is hidden")
        #expect(f["inspector-hide"] == nil && f["inspector"] == nil && f["inspector-tabs"] == nil,
                "the hidden inspector reports no frames: \(String(describing: f["inspector-hide"]))")
        #expect(near(show.midY, rowMid) && show.maxX <= CGFloat(window.contentLayoutRect.width), "Show Inspector \(show)")
        model.window.inspectorVisible = true
        settle()
        f = DebugFrames.shared.frames
        #expect(f["inspector-show"] == nil, "Show Inspector went with the tab bar's button")
        let again = try #require(f["inspector-hide"], "Hide Inspector once the inspector shows again")
        #expect(near(again.midX, hide.midX) && near(again.midY, hide.midY), "at its place: \(again), before \(hide)")
    }
}
}
#endif
