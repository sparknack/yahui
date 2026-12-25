#if os(macOS)
import AppKit
import AppState
import DesignSystem
import PaneLayout
import SwiftUI

/// The collapsed sidebar as its own panel over the panes, from the window's left edge
/// (`SidebarPeek` decides; this runs its timers and feeds it the pointer, Esc, menus, rename).
///
/// It is not a column of the split view: an overlay above the whole window content with a
/// second instance of the sidebar view bound to the same model (selection, collapsed rows,
/// rename and menus are the model's). The panes never resize, and its list never takes the
/// window's keyboard (not focusable), so the split view's collapsed column never gets the
/// focus and never shows.
struct SidebarPeekPanel: View {
    let shell: Shell
    @Binding var visibility: NavigationSplitViewVisibility
    let width: CGFloat
    @State private var peek = PeekDriver()
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private var model: AppModel { shell.model }
    private var enabled: Bool { !model.window.sidebarVisible && model.preferences.showSidebarOnHover }

    var body: some View {
        let _ = PerfProbe.count("SidebarPeekPanel")
        // Also while a workspace switch is pending, whatever the hover setting: the capsule's travel shows in it.
        let shown = !model.window.sidebarVisible
            && SidebarPeek.panelShown(visible: enabled && peek.state.visible, stepping: model.workspaceStepping.pending != nil)
        ZStack(alignment: .topLeading) {
            if enabled {
                // The edge strip: over the pane area's leading gap, never over a pane's content.
                // Every move in it (continuous hover): covered by the panel it sees no exit, and
                // the next visit after the panel left must still arm it.
                Color.clear
                    .frame(width: SidebarPeek.edgeWidth)
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
                    .onContinuousHover { phase in
                        switch phase {
                        case .active: peek.send(.enteredEdge)
                        case .ended: peek.send(.leftEdge)
                        }
                    }
                    .debugFrame("sidebar-peek-edge")
            }
            if shown {
                SidebarView(shell: shell, visibility: $visibility, floating: true,
                            onPick: { peek.send(.rowPicked) })
                    .frame(width: width)
                    .frame(maxHeight: .infinity)
                    .contentShape(Rectangle())
                    .onHover { inside in peek.send(inside ? .enteredPanel : .leftPanel) }
                    .transition(.move(edge: .leading))
                    .debugFrame("sidebar-peek")
            }
        }
        .frame(maxHeight: .infinity, alignment: .topLeading)
        .animation(reduceMotion ? nil : .easeOut(duration: SidebarPeek.slide), value: shown)
        .onChange(of: model.dialogs.rename != nil) { _, on in
            // A rename opened from the panel ended: the keyboard goes back to the panes.
            if peek.send(.hold(.rename, on)), !on { shell.keyboardToFocusedPane() }
        }
        // Toggle Sidebar (in it or anywhere): the real sidebar takes over.
        .onChange(of: model.window.sidebarVisible) { _, _ in peek.send(.reset) }
        .onChange(of: model.preferences.showSidebarOnHover) { _, _ in peek.send(.reset) }
        .onReceive(NotificationCenter.default.publisher(for: NSMenu.didBeginTrackingNotification)) { _ in peek.send(.hold(.menu, true)) }
        .onReceive(NotificationCenter.default.publisher(for: NSMenu.didEndTrackingNotification)) { _ in peek.send(.hold(.menu, false)) }
        .onAppear { peek.watchEscape(true) }
        .onDisappear { peek.watchEscape(false) }
    }
}

/// `SidebarPeek` with its timers and the Esc monitor (only while it shows).
@MainActor @Observable
final class PeekDriver {
    private(set) var state = SidebarPeek()
    @ObservationIgnored private var escMonitor: Any?
    /// The key-up of an Esc it took goes nowhere either: reaching the window it showed the
    /// split view's collapsed column.
    @ObservationIgnored private var escapeTaken = false

    /// The pointer is in the window's left edge strip.
    static func pointerAtEdge(_ window: NSWindow?) -> Bool {
        guard let f = window?.frame else { return false }
        let p = NSEvent.mouseLocation
        return p.x >= f.minX && p.x < f.minX + SidebarPeek.edgeWidth && p.y >= f.minY && p.y <= f.maxY
    }

    @discardableResult
    func send(_ event: SidebarPeek.Event) -> Bool {
        var s = state
        let r = s.send(event)
        if s.phase != state.phase { DebugFrames.shared.event("peek \(state.phase) -> \(s.phase) (\(event))") }
        if s != state { state = s }
        switch r.effect {
        case .none: break
        case .startDwell(let t):
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: SidebarPeek.dwell)
                self?.send(.dwellElapsed(timer: t, buttonDown: NSEvent.pressedMouseButtons != 0))
            }
        case .startGrace(let t):
            Task { @MainActor [weak self] in
                try? await Task.sleep(for: SidebarPeek.grace)
                self?.send(.graceElapsed(timer: t))
            }
        }
        return r.handled
    }

    /// Esc hides it (taken only when it did: a menu or a rename field keeps its own Esc), and
    /// its key-up with it.
    func watchEscape(_ on: Bool) {
        if on, escMonitor == nil {
            escMonitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .keyUp]) { [weak self] event in
                guard event.keyCode == 53 else { return event }
                let handled = MainActor.assumeIsolated { () -> Bool in
                    guard let self else { return false }
                    if event.type == .keyUp {
                        defer { self.escapeTaken = false }
                        return self.escapeTaken
                    }
                    self.escapeTaken = self.send(.escape(atEdge: Self.pointerAtEdge(event.window)))
                    return self.escapeTaken
                }
                return handled ? nil : event
            }
        } else if !on, let m = escMonitor {
            NSEvent.removeMonitor(m)
            escMonitor = nil
        }
    }
}
#endif
