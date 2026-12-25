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
public final class SurfaceContainerView: NSView, TerminalMenuHost {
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
    /// terminal does not report to its program ends up here
    /// (`terminalMenu`), with the link under it, if any.
    var contextMenu: (@MainActor (PaneMenuLink?) -> NSMenu?)?
    private var observers: [NSObjectProtocol] = []

    /// A right-click beside the letterboxed grid: no link.
    public override func menu(for event: NSEvent) -> NSMenu? {
        contextMenu?(nil) ?? super.menu(for: event)
    }

    /// A right-click in the terminal, for the link under it as its session resolved it; the link's Copy
    /// and Open go to the view's `onLink` with that link (its resolution and the text the menu shows).
    public func terminalMenu(for event: NSEvent, link: TerminalMenuLink?) -> NSMenu? {
        let v = hosted?.view
        let pane = link.map { l in PaneMenuLink(hit: l.hit, text: l.text) { [weak v] intent in v?.onLink?(l.hit, l, intent) } }
        return contextMenu?(pane) ?? super.menu(for: event)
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
    var contextMenu: (@MainActor (PaneMenuLink?) -> NSMenu?)? = nil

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

/// Mac: whether the focused pane takes its window's keyboard when the focus moved to it
/// (`KeyboardHandoff.focusedPaneTakes`), from what holds it now, seen from the pane's own views. A pane whose
/// views are not in a window takes nothing: they claim the keyboard as they enter.
@MainActor public enum PaneKeyboard {
    /// The pane's terminal or chat page `own`.
    public static func takes(own: NSView, explicit: Bool = false) -> Bool {
        guard let w = own.window else { return false }
        return KeyboardHandoff.focusedPaneTakes(from: KeyboardHandoff.holder(of: w, for: own), explicit: explicit)
    }

    /// The pane's native chat: what of it holds the keyboard keeps it (`ZeroKitChatController.owns`: its box, its
    /// conversation, a field or card drawn in it).
    public static func takes(zeroKit zk: ZeroKitChatController, explicit: Bool = false) -> Bool {
        guard let w = zk.composerTextView?.window ?? zk.canvasView?.window else { return false }
        return KeyboardHandoff.focusedPaneTakes(from: KeyboardHandoff.holder(of: w, owns: zk.owns), explicit: explicit)
    }
}
#else
import AppState
import ChatHost
import SwiftUI
import TerminalKit
import UIKit

/// The terminal content of one plate on iPad: the pane's session surface
/// in TerminalKit's UIKit host (`TerminalPaneHost`, as on iPhone), with the
/// iPhone's modifier caption (`TerminalCaption`). The keyboard comes with a
/// tap in the terminal: the first tap in an unfocused plate only focuses it
/// (`tapFocusesOnly`, then `onFocusTap`), and so does a long press there; a
/// tap that raises the keyboard focuses the plate through the surface
/// registry's `onFocus`. When the focus comes to this pane by other means
/// (a shortcut, a split, Back / Forward, a pane picked in a list), its
/// terminal takes the keyboard if it was in use (`PaneKeyboard`). Over the
/// keyboard it shows its bottom part (`clipTop`), its size unchanged.
struct TerminalPaneContent: View {
    let surface: HostedSurface?
    let focused: Bool
    var stillWants: (@MainActor () -> Bool)? = nil
    var contextMenu: (@MainActor () -> Void)? = nil
    var tapFocusesOnly: (@MainActor () -> Bool)? = nil
    var onFocusTap: (@MainActor () -> Void)? = nil
    var clipTop: Double = 0
    /// The plate's machine, for the terminal's link menu.
    var linkOwner: TerminalLinkOwner? = nil
    @State private var caption: String?

    var body: some View {
        let _ = PerfProbe.count("TerminalPaneContent")
        ZStack(alignment: .bottom) {
            TerminalPaneHost(surface: surface, focusOnShow: false, onArea: { _ in },
                             onKeyBar: { c in DispatchQueue.main.async { if caption != c { caption = c } } },
                             tapFocusesOnly: tapFocusesOnly, onFocusTap: onFocusTap,
                             pressFocusesOnly: { [stillWants] in !(stillWants?() ?? true) },
                             wantsFocus: focused,
                             claims: { [stillWants] v in (stillWants?() ?? true) && PaneKeyboard.takes(own: v) },
                             clipTop: clipTop, linkOwner: linkOwner)
            TerminalCaption(caption)
        }
    }
}

/// iPad: whether the focused pane's view takes the keyboard when the focus
/// moved to it (`KeyboardHandoff.focusedPaneTakes`), from what holds it now:
/// the window's first responder, seen from the pane's own view.
@MainActor public enum PaneKeyboard {
    /// What holds the keyboard, seen from `own` (the pane's terminal or chat page; `paneKey`, `machine/pane`,
    /// names its chat for the native message box, which says when it holds the keyboard).
    public static func holder(own: UIView?, paneKey: String? = nil, now: Date = Date()) -> KeyboardHandoff.Holder {
        guard let r = FirstResponder.find() else {
            // A message box says itself when it holds the keyboard; its field is not always found as the window's
            // first responder.
            if let c = KeyboardHandoff.chat, c.held { return c.id == paneKey ? .thisPane : .otherPane }
            return KeyboardHandoff.holderOfNothing(left: KeyboardHandoff.paneViewLeft, now: now)
        }
        if let v = r as? UIView, let own, v === own || v.isDescendant(of: own) { return .thisPane }
        if r is TerminalSurfaceView { return .otherPane }
        if let v = r as? UIView, ChatViewRegistry.shared.all.contains(where: { v.isDescendant(of: $0.webView) }) { return .otherPane }
        if let c = KeyboardHandoff.chat, c.held { return c.id == paneKey ? .thisPane : .otherPane }
        return .elsewhere
    }

    /// Whether the pane's view `own` takes the keyboard now (`explicit`: the user moved the focus there on purpose).
    public static func takes(own: UIView?, paneKey: String? = nil, explicit: Bool = false) -> Bool {
        KeyboardHandoff.focusedPaneTakes(from: holder(own: own, paneKey: paneKey), hardwareKeyboard: SoftwareKeyboard.shared.hardware,
                                         explicit: explicit)
    }
}

/// The key window's first responder (UIKit has no getter: an action sent to
/// nil reaches it first). The action goes to the first responder that can
/// perform it: a terminal performs only copy and paste, so it reaches the
/// terminal's superview, and with no first responder the window; the first
/// responder is then looked for below the one reached.
@MainActor enum FirstResponder {
    fileprivate static var found: UIResponder?

    static func find() -> UIResponder? {
        found = nil
        UIApplication.shared.sendAction(#selector(UIResponder.yahuiReportFirstResponder(_:)), to: nil, from: nil, for: nil)
        defer { found = nil }
        guard let r = found else { return nil }
        if r.isFirstResponder { return r }
        guard let root = (r as? UIView) ?? (r as? UIViewController)?.viewIfLoaded else { return nil }
        return firstResponder(in: root)
    }

    private static func firstResponder(in view: UIView) -> UIView? {
        if view.isFirstResponder { return view }
        for s in view.subviews { if let r = firstResponder(in: s) { return r } }
        return nil
    }
}

extension UIResponder {
    @objc fileprivate func yahuiReportFirstResponder(_ sender: Any?) { FirstResponder.found = self }
}
#endif
