#if os(iOS)
import AppState
import SwiftUI
import UIKit

/// Hosts one session surface (`HostedSurface`) in a pane on iPhone and iPad:
/// the UIKit counterpart of the Mac's `SurfaceContainerView`. Top-left
/// aligned at the pinned grid's size when it fits (letterbox), else the
/// container's size with Ghostty clipping the right and bottom cells (an
/// iPad plate shows whole rows instead: `rowsShown`); never rescaled. Reports its own size (the pane area) for the tab size.
///
/// iPad plates: while its pane is the focused one (`wantsFocus`) the terminal
/// takes the keyboard when `claims` allows it (the keyboard follows the
/// focus: `KeyboardHandoff.focusedPaneTakes`): when its pane becomes the
/// focused one, when the surface is hosted and when the view enters the window.
///
/// A terminal gives the keyboard up and leaves this host outside SwiftUI's update, never inside it (`letGo`), and
/// it gives the keyboard up as the app goes to the background (`watchScene`).
public final class SurfaceHostView: UIView {
    private(set) weak var hosted: HostedSurface?
    /// Make the terminal the first responder when it is hosted (the pane
    /// was opened to type in it: "Open terminal").
    var focusOnHost = false
    var onArea: ((CGSize) -> Void)?
    var onKeyBar: ((String?) -> Void)?
    /// Given to the hosted terminal (`TerminalSurfaceView.tapFocusesOnly`, `onFocusTap`, `pressFocusesOnly`).
    var tapFocusesOnly: (() -> Bool)? { didSet { hosted?.view.tapFocusesOnly = tapFocusesOnly } }
    var onFocusTap: (() -> Void)? { didSet { hosted?.view.onFocusTap = onFocusTap } }
    var pressFocusesOnly: (() -> Bool)? { didSet { hosted?.view.pressFocusesOnly = pressFocusesOnly } }
    /// Given to the hosted terminal (`TerminalSurfaceView.linkOwner`): the pane's machine, for its link menu.
    var linkOwner: TerminalLinkOwner? { didSet { hosted?.view.linkOwner = linkOwner } }
    /// This pane is the focused one: its terminal should have the keyboard.
    var wantsFocus = false { didSet { if wantsFocus, !oldValue { claimSoon() } } }
    /// Asked when a claim runs, with the terminal: whether it takes the keyboard now. Nil: never claims (iPhone).
    var claims: ((TerminalSurfaceView) -> Bool)?
    /// iPad: points of the pane's area hidden above the view's top (a plate over the keyboard); the area, not
    /// the view, is reported and sizes the terminal.
    var clipTop: CGFloat = 0 { didSet { if clipTop != oldValue { setNeedsLayout() } } }
    /// iPad plates (the iPhone never claims the keyboard): a grid taller than the view shows whole rows down to
    /// the cursor's row (`TouchLayout.terminalRows`) in this view, the rest of the view above them empty; only
    /// the rows shown take touches. Placed again after each frame fed meanwhile (`showsRows`, `HostedSurface.feed`).
    private let rowsShown = UIView()
    private(set) var showsRows = false
    private var lastArea: CGSize = .zero
    private var observers: [NSObjectProtocol] = []

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        accessibilityIdentifier = "terminal.host"
        rowsShown.clipsToBounds = true
        addSubview(rowsShown)
    }

    required init?(coder: NSCoder) { fatalError("not supported") }

    /// The surface this view would host: it claims it (`HostedSurface.holders`) and hosts it while it holds it. Of the
    /// views of one surface (the iPhone's and the iPad's layout for a moment) the newest holds it; an update of an
    /// older one takes nothing back. The holder takes the view back on an update when it was moved away meanwhile
    /// (parked while its tab was hidden).
    private weak var claimed: HostedSurface?

    func host(_ s: HostedSurface?) {
        if s !== claimed {
            if let old = claimed { old.holders.release(self) }
            claimed = s
            s?.holders.claim(self)
        }
        if let s, s.holders.holds(self) { attach(s) }
        if hosted == nil { onKeyBar?(nil) }
    }

    /// The surface's view in this host, wired to it.
    private func attach(_ s: HostedSurface) {
        guard s !== hosted || s.view.superview !== rowsShown else { return }
        if hosted !== s { detach() }
        hosted = s
        s.host = self
        // Moved, not removed first: a terminal moved within its window keeps the keyboard, a removed one gives it up.
        if s.view.superview !== rowsShown { rowsShown.addSubview(s.view) }
        s.view.onKeyBarChange = { [weak self] state in self?.onKeyBar?(state.caption) }
        s.view.tapFocusesOnly = tapFocusesOnly
        s.view.onFocusTap = onFocusTap
        s.view.pressFocusesOnly = pressFocusesOnly
        s.view.linkOwner = linkOwner
        onKeyBar?(s.view.keyBar.caption)
        setNeedsLayout()
        if focusOnHost {
            DispatchQueue.main.async { [weak s] in _ = s?.view.becomeFirstResponder() }
        }
        claimSoon()
    }

    /// The hosted surface's view leaves this host (another holds it now, or this one let go).
    private func detach() {
        if let old = hosted?.view, old.superview === rowsShown {
            old.onKeyBarChange = nil
            old.tapFocusesOnly = nil
            old.onFocusTap = nil
            old.pressFocusesOnly = nil
            old.linkOwner = nil
            letGo(old)
        }
        hosted = nil
    }

    /// Takes the terminal `v` out of this host. One that holds the keyboard keeps it until the next main-queue
    /// turn, then gives it up and leaves, unless it was hosted again meanwhile (here or by another host): `host` runs
    /// inside SwiftUI's update (`updateUIView`), and a first-responder change there has
    /// UIKit ask SwiftUI's hosting view for the next responder in the middle of that update, which then never ends.
    /// Until then it waits where it is.
    private func letGo(_ v: TerminalSurfaceView) {
        guard v.isFirstResponder, window != nil else {
            v.removeFromSuperview()
            return
        }
        let place = v.superview
        DispatchQueue.main.async { [weak self, weak v, weak place] in
            guard let v, let place, v.superview === place,
                  place !== self?.rowsShown || self?.hosted?.view !== v else { return }
            if v.isFirstResponder { _ = v.resignFirstResponder() }
            v.removeFromSuperview()
        }
    }

    public override func didMoveToWindow() {
        super.didMoveToWindow()
        watchScene()
        if window != nil { claimSoon() }
    }

    /// The app going to the background: the terminal gives the keyboard up then, outside any update, so that
    /// nothing holds the keyboard when the background hides the terminal (its surface dropped from this host in
    /// SwiftUI's update).
    private func watchScene() {
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        guard let scene = window?.windowScene else { return }
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: UIScene.didEnterBackgroundNotification, object: scene, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.giveUpForBackground() }
        })
    }

    private func giveUpForBackground() {
        // The hosted terminal, or one this host let go that still waits to leave.
        guard let v = rowsShown.subviews.lazy.compactMap({ $0 as? TerminalSurfaceView }).first(where: { $0.isFirstResponder }) else { return }
        _ = v.resignFirstResponder()
    }

    /// Takes the keyboard on the next turn (SwiftUI may still be inserting the view), if it should.
    func claimSoon() {
        guard wantsFocus, claims != nil else { return }
        DispatchQueue.main.async { [weak self] in self?.claim() }
    }

    private func claim() {
        guard wantsFocus, let v = hosted?.view, v.superview === rowsShown, window != nil, !v.isFirstResponder,
              claims?(v) == true else { return }
        v.becomeFirstResponder()
    }

    /// The view leaves its pane (its tab or workspace switched away, the pane closed): the terminal gives
    /// the keyboard up, unless its surface is shown elsewhere by now (the other layout of a foldable
    /// iPhone, which hosts it in a view of its own).
    func leave() {
        wantsFocus = false
        if let v = hosted?.view, v.superview === rowsShown, v.isFirstResponder {
            KeyboardHandoff.paneViewLeftHolding()
            _ = v.resignFirstResponder()
        }
        host(nil)
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        let area = CGSize(width: bounds.width, height: bounds.height + clipTop)
        if area != lastArea {
            lastArea = area
            onArea?(area)
        }
        guard let s = hosted else {
            showsRows = false
            return
        }
        var size = area
        if let g = s.grid, let p = s.view.points(forCols: g.cols, rows: g.rows) {
            size = CGSize(width: min(p.width, area.width), height: min(p.height, area.height))
        }
        var shown: TouchLayout.TerminalRows?
        var top: CGFloat = 0
        if claims != nil, let cell = s.view.points(forCols: 1, rows: 1)?.height, cell > 0,
           let rows = s.grid?.rows ?? s.view.cells(forPoints: size)?.rows {
            // The cursor's row while the cursor is shown (its cell, Ghostty's IME point, as the input methods read it).
            let caret = s.view.caretRect(for: s.view.endOfDocument)
            let cursorRow = s.cursorShown != false && caret.height > 0 ? Int(max(0, caret.midY) / cell) : nil
            shown = TouchLayout.terminalRows(room: Double(bounds.height), cell: Double(cell), cursorRow: cursorRow, rows: rows)
            if let shown {
                // The whole grid drawn (also one taller than the area), its rows above the ones shown out of view.
                if CGFloat(rows) * cell > size.height + 0.5 { size.height = CGFloat(rows) * cell }
                top = -CGFloat(shown.rows.lowerBound) * cell
            }
        }
        showsRows = shown != nil
        let inset = CGFloat(shown?.topInset ?? 0)
        let w = CGRect(x: 0, y: inset, width: bounds.width, height: max(0, bounds.height - inset))
        if rowsShown.frame != w { rowsShown.frame = w }
        let r = CGRect(origin: CGPoint(x: 0, y: top), size: size)
        if s.view.frame != r { s.view.frame = r }
    }
}

/// The surface's newest view holds it: it takes its view at once, as an older one lets it go.
extension SurfaceHostView: SurfaceHolder {
    public func holdChanged(_ surface: HostedSurface, _ holds: Bool) {
        if holds {
            attach(surface)
        } else if hosted === surface {
            detach()
            onKeyBar?(nil)
        }
    }
}

/// The terminal of one pane for SwiftUI (iPhone pane screen, iPad detail):
/// a pane's session surface, nil while its view opens.
public struct TerminalPaneHost: UIViewRepresentable {
    let surface: HostedSurface?
    let focusOnShow: Bool
    let onArea: (CGSize) -> Void
    let onKeyBar: (String?) -> Void
    /// False for a pane drawn beside the shown one (the iPhone's tab pager):
    /// hidden from accessibility and not touchable.
    let interactive: Bool
    /// iPad plates: asked when a touch lands in the terminal; true makes its
    /// tap focus the plate only (`onFocusTap`): no keyboard, nothing sent.
    let tapFocusesOnly: (@MainActor () -> Bool)?
    let onFocusTap: (@MainActor () -> Void)?
    /// iPad plates: asked when a long press begins in the terminal; true makes it focus the plate only
    /// (`onFocusTap`): no keyboard, no edit menu.
    let pressFocusesOnly: (@MainActor () -> Bool)?
    /// iPad plates: the pane is the focused one (`SurfaceHostView.wantsFocus`) and whether its terminal
    /// takes the keyboard when a claim runs.
    let wantsFocus: Bool
    let claims: (@MainActor (TerminalSurfaceView) -> Bool)?
    /// iPad plates: `SurfaceHostView.clipTop`.
    let clipTop: CGFloat
    /// The pane's machine and the app, for the terminal's link menu (`TerminalLinkOwner`).
    let linkOwner: TerminalLinkOwner?

    public init(surface: HostedSurface?, focusOnShow: Bool, interactive: Bool = true,
                onArea: @escaping (CGSize) -> Void, onKeyBar: @escaping (String?) -> Void,
                tapFocusesOnly: (@MainActor () -> Bool)? = nil, onFocusTap: (@MainActor () -> Void)? = nil,
                pressFocusesOnly: (@MainActor () -> Bool)? = nil,
                wantsFocus: Bool = false, claims: (@MainActor (TerminalSurfaceView) -> Bool)? = nil, clipTop: CGFloat = 0,
                linkOwner: TerminalLinkOwner? = nil) {
        self.surface = surface; self.focusOnShow = focusOnShow; self.interactive = interactive
        self.onArea = onArea; self.onKeyBar = onKeyBar
        self.tapFocusesOnly = tapFocusesOnly; self.onFocusTap = onFocusTap; self.pressFocusesOnly = pressFocusesOnly
        self.wantsFocus = wantsFocus; self.claims = claims; self.clipTop = clipTop; self.linkOwner = linkOwner
    }

    public func makeUIView(context: Context) -> SurfaceHostView { SurfaceHostView(frame: .zero) }

    public func updateUIView(_ view: SurfaceHostView, context: Context) {
        view.focusOnHost = focusOnShow
        view.onArea = onArea
        view.onKeyBar = onKeyBar
        view.tapFocusesOnly = tapFocusesOnly.map { f in { MainActor.assumeIsolated { f() } } }
        view.onFocusTap = onFocusTap.map { f in { MainActor.assumeIsolated { f() } } }
        view.pressFocusesOnly = pressFocusesOnly.map { f in { MainActor.assumeIsolated { f() } } }
        view.claims = claims.map { f in { v in MainActor.assumeIsolated { f(v) } } }
        view.accessibilityElementsHidden = !interactive
        view.isUserInteractionEnabled = interactive
        view.clipTop = clipTop
        view.linkOwner = linkOwner
        view.host(surface)
        view.wantsFocus = wantsFocus && surface != nil
    }

    public static func dismantleUIView(_ view: SurfaceHostView, coordinator: ()) {
        view.leave()
    }
}
#endif
