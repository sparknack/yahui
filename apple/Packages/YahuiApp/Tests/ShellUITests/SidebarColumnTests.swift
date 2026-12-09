#if os(macOS)
import AppKit
import DesignSystem
import SwiftUI
import Testing
@testable import ShellUI

/// The main window's sidebar column keeps its width range (220 to 420 pt): the split view reads it
/// only from the column's root, so a modifier after the width let a drag shrink the column to
/// about 132 pt.
@Suite("Sidebar column") @MainActor
struct SidebarColumnTests {
    /// A window showing `sidebar` as a NavigationSplitView's sidebar column, and its split view.
    private func splitView<S: View>(sidebar: S) throws -> (NSWindow, NSSplitView) {
        let root = NavigationSplitView { sidebar } detail: { Color.clear }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1100, height: 600),
                              styleMask: [.titled, .resizable], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: root)
        window.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.5))
        func find(_ v: NSView) -> NSSplitView? {
            if let s = v as? NSSplitView { return s }
            for c in v.subviews { if let s = find(c) { return s } }
            return nil
        }
        let split = try #require(window.contentView.flatMap(find), "no split view in the window")
        return (window, split)
    }

    /// Moves the sidebar's divider to `x` within the range the split view's delegate allows (what a
    /// drag of the divider is held to) and returns the column's width after.
    private func dragged(_ split: NSSplitView, to x: CGFloat) -> CGFloat {
        var p = x
        if let d = split.delegate {
            if let lo = d.splitView?(split, constrainMinCoordinate: p, ofSubviewAt: 0) { p = max(p, lo) }
            if let hi = d.splitView?(split, constrainMaxCoordinate: p, ofSubviewAt: 0) { p = min(p, hi) }
            if let c = d.splitView?(split, constrainSplitPosition: p, ofSubviewAt: 0) { p = c }
        }
        split.setPosition(p, ofDividerAt: 0)
        split.window?.layoutIfNeeded()
        RunLoop.main.run(until: Date().addingTimeInterval(0.3))
        return split.arrangedSubviews[0].frame.width
    }

    @Test func aDragStopsAtTheMinimumAndTheMaximum() throws {
        var widths: [Double] = []
        let (window, split) = try splitView(sidebar: Color.clear.modifier(SidebarWidth(narrow: false) { widths.append($0) }))
        defer { window.close() }
        let narrow = dragged(split, to: 100)
        #expect(narrow >= DesignTokens.Layout.macSidebarMin - 1, "dragged to 100 pt: \(narrow)")
        let wide = dragged(split, to: 700)
        #expect(wide <= DesignTokens.Layout.macSidebarMax + 1, "dragged to 700 pt: \(wide)")
        #expect(!widths.isEmpty, "the column's width is measured")
    }
}
#endif
