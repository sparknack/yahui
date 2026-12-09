#if os(macOS)
import AppKit
import AppState
import SwiftUI
import Testing
@testable import ShellUI

/// The sidebar's scroll bar shows only while the list scrolls, whatever System Settings › Appearance ›
/// Show scroll bars says: the system's scroller is never there (under "Always" it stayed in its own
/// strip); the sidebar draws its own thumb (`SidebarScrollbar`). In the sidebar list's suite: its
/// rows' frames are recorded in one place for the whole process, so no other sidebar may be drawn
/// meanwhile.
extension ShellWindowSuites.SidebarListTests {
    private func scrollViews(_ v: NSView) -> [NSScrollView] {
        ((v as? NSScrollView).map { [$0] } ?? []) + v.subviews.flatMap(scrollViews)
    }

    @Test func theListHasNoSystemScroller() async throws {
        let runtime = try #require(Self.runtime, "a Ghostty runtime for the shell")
        let model = AppModel(storage: MemoryStorage())
        model.attach(Stub(Self.tree(worktrees: 40)))
        for _ in 0..<50 where model.sidebar.shape.machines.isEmpty { try? await Task.sleep(for: .milliseconds(50)) }
        let shell = Shell(model: model, runtime: runtime)
        let root = SidebarView(shell: shell, visibility: .constant(.all)).frame(width: 280, height: 400)
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 280, height: 400), styleMask: [.titled], backing: .buffered, defer: false)
        window.isReleasedWhenClosed = false
        window.contentViewController = NSHostingController(rootView: root)
        window.orderFront(nil)
        defer { window.close() }
        try? await Task.sleep(for: .milliseconds(600))
        let list = try #require(scrollViews(window.contentView!).first {
            ($0.documentView?.frame.height ?? 0) > $0.contentView.bounds.height + 1
        }, "the list's scroll view, its rows taller than it")
        for style in [NSScroller.Style.legacy, .overlay] {
            list.scrollerStyle = style
            try? await Task.sleep(for: .milliseconds(300))
            #expect(!list.hasVerticalScroller || list.verticalScroller?.isHidden != false,
                    "a system scroller (\(style == .legacy ? "legacy" : "overlay")) is there: \(String(describing: list.verticalScroller))")
        }
    }
}

/// The sidebar's own thumb.
@Suite("Sidebar scroll bar") @MainActor
struct SidebarScrollTests {
    /// The thumb's length is the visible part of the rows, its place how far they are scrolled.
    @Test func theThumbFollowsTheScrollPosition() throws {
        typealias M = SidebarScrollbar.Metrics
        #expect(SidebarScrollbar.thumb(M(offset: 0, content: 300, visible: 400)) == nil, "every row fits: no thumb")
        let top = try #require(SidebarScrollbar.thumb(M(offset: 0, content: 1600, visible: 400, top: 10)))
        #expect(top.y == 13)
        #expect(abs(top.height - 394.0 / 4) < 0.01)
        let bottom = try #require(SidebarScrollbar.thumb(M(offset: 1200, content: 1600, visible: 400, top: 10)))
        #expect(abs(bottom.y + bottom.height - (10 + 400 - 3)) < 0.01, "at the end the thumb ends at the track's end")
        let long = try #require(SidebarScrollbar.thumb(M(offset: 50_000, content: 100_000, visible: 400)))
        #expect(long.height == SidebarScrollbar.minHeight)
    }

    /// Shown while the rows move, gone a moment after they stop; the list's first geometry and a
    /// change of its rows alone (a row collapsed) show nothing.
    @Test func theThumbShowsWhileScrollingOnly() async {
        typealias M = SidebarScrollbar.Metrics
        let bar = SidebarScrollbar()
        bar.update(M(offset: 0, content: 1600, visible: 400))
        #expect(bar.thumb != nil && !bar.shown, "at rest")
        bar.update(M(offset: 0, content: 1200, visible: 400))
        #expect(!bar.shown, "rows changed, nothing scrolled")
        bar.update(M(offset: 40, content: 1200, visible: 400))
        #expect(bar.shown)
        try? await Task.sleep(for: .milliseconds(300))
        bar.update(M(offset: 80, content: 1200, visible: 400))
        try? await Task.sleep(for: .milliseconds(300))
        #expect(bar.shown, "still scrolling 600 ms after the first movement")
        try? await Task.sleep(for: .milliseconds(500))
        #expect(!bar.shown, "gone after the rows stopped")
    }
}
#endif
