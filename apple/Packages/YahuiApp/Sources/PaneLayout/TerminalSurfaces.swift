#if os(macOS)
import AppKit
import AppState
import ChatHost
import DesignSystem
import SwiftUI
import TerminalKit
import TerminalSession

/// Hosts one session surface in a pane: top-left aligned at the pinned
/// grid's size when it fits (letterbox), else the container's size with
/// Ghostty clipping the right and bottom cells. Never rescaled.
///
/// Keyboard focus: while its pane is the window's focused pane and the panes
/// have the focus (`wantsFocus`), the container makes its terminal the first
/// responder whenever it can: when set, when its pane becomes the focused
/// one, when the terminal or the container enters the window, when the
/// window becomes key and when a sheet ends. It takes the keyboard from
/// nothing or from another pane's view (`KeyboardHandoff.focusedPaneTakes`);
/// a text field being edited keeps it.
public final class SurfaceContainerView: NSView {
    private(set) weak var hosted: HostedSurface?
    /// This pane's terminal should have the keyboard focus.
    var wantsFocus = false { didSet { if wantsFocus, !oldValue { claimFocusSoon() } } }
    /// The same, asked when a claim runs: `wantsFocus` is SwiftUI's last
    /// update, and a claim scheduled before a click on a sidebar row (a
    /// view opening, a catalog refresh) ran after it and took the keyboard
    /// back from the list (Return then reached the
    /// terminal instead of renaming the row).
    var stillWants: (@MainActor () -> Bool)?
    /// The pane's context menu (`PaneContextMenu`): a right-click the
    /// terminal does not report to its program ends up here.
    var contextMenu: (@MainActor () -> NSMenu?)?
    private var observers: [NSObjectProtocol] = []

    public override func menu(for event: NSEvent) -> NSMenu? {
        contextMenu?() ?? super.menu(for: event)
    }

    public override var isFlipped: Bool { true }

    public override init(frame: NSRect) {
        super.init(frame: frame)
        wantsLayer = true
        layer?.masksToBounds = true
    }

    required init?(coder: NSCoder) { fatalError("not supported") }

    func host(_ s: HostedSurface?) {
        guard s !== hosted || s?.view.superview !== self else { return }
        // Only from here: a kept surface may already wait in the parking view.
        if let old = hosted?.view, old.superview === self { old.removeFromSuperview() }
        hosted = s
        guard let s else { return }
        s.host = self
        s.view.removeFromSuperview()
        addSubview(s.view)
        needsLayout = true
        claimFocusSoon()
    }

    public override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        guard let w = window else { return }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didEndSheetNotification] {
            observers.append(NotificationCenter.default.addObserver(forName: name, object: w, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.claimFocusSoon() }
            })
        }
        claimFocusSoon()
    }

    /// Makes the terminal the first responder on the next turn (SwiftUI may
    /// still be inserting the view) if this pane wants the focus.
    func claimFocusSoon() {
        guard wantsFocus else { return }
        DispatchQueue.main.async { [weak self] in self?.claimFocus() }
    }

    func claimFocus() {
        // Only in the key window: another window of the app (Settings) keeps
        // its keyboard; the claim comes again when this window becomes key.
        // From nothing (the pane's chat just left, a tab or workspace switched in) or from another pane (the
        // focus moved to this one: a split, Back / Forward): never from a text field, the sidebar or the
        // viewer (KeyboardHandoff.focusedPaneTakes).
        guard wantsFocus, stillWants?() ?? true, let v = hosted?.view, let w = window, v.window === w, w.isKeyWindow, w.attachedSheet == nil,
              KeyboardHandoff.focusedPaneTakes(from: KeyboardHandoff.holder(of: w, for: v)) else { return }
        w.makeFirstResponder(v)
    }

    public override func layout() {
        super.layout()
        guard let s = hosted else { return }
        var size = bounds.size
        if let g = s.grid, let p = s.view.points(forCols: g.cols, rows: g.rows) {
            size = CGSize(width: min(p.width, bounds.width), height: min(p.height, bounds.height))
        }
        let r = NSRect(origin: .zero, size: size)
        if s.view.frame != r { s.view.frame = r }
    }

    public override func mouseDown(with event: NSEvent) {
        // A click beside the letterboxed grid focuses the terminal too.
        if let v = hosted?.view { window?.makeFirstResponder(v) }
    }
}

/// The terminal content of one plate.
struct TerminalPaneContent: NSViewRepresentable {
    let surface: HostedSurface?
    let focused: Bool
    var stillWants: (@MainActor () -> Bool)? = nil
    var contextMenu: (@MainActor () -> NSMenu?)? = nil

    func makeNSView(context: Context) -> SurfaceContainerView { SurfaceContainerView(frame: .zero) }

    func updateNSView(_ view: SurfaceContainerView, context: Context) {
        PerfProbe.count("TerminalPaneContent")
        view.wantsFocus = focused && surface != nil
        view.stillWants = stillWants
        view.contextMenu = contextMenu
        view.host(surface)
        view.claimFocusSoon()
    }

    static func dismantleNSView(_ view: SurfaceContainerView, coordinator: ()) {
        view.wantsFocus = false
        view.host(nil)
    }
}
#else
import AppState
import ChatHost
import SwiftUI
import TerminalKit

/// The terminal content of one plate on iPad: the pane's session surface
/// in TerminalKit's UIKit host (`TerminalPaneHost`, as on iPhone). The
/// keyboard comes with a tap in the terminal (the Mac's focus claiming is
/// AppKit's first-responder model); the plate's focus follows the tap
/// through the surface registry's `onFocus`.
struct TerminalPaneContent: View {
    let surface: HostedSurface?
    let focused: Bool
    var stillWants: (@MainActor () -> Bool)? = nil
    var contextMenu: (@MainActor () -> Void)? = nil

    var body: some View {
        let _ = PerfProbe.count("TerminalPaneContent")
        TerminalPaneHost(surface: surface, focusOnShow: false, onArea: { _ in }, onKeyBar: { _ in })
    }
}
#endif
