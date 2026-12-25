#if os(macOS)
import AppKit
import AppState
import DesignSystem
import SwiftUI

// Ported from the old app's MacUI/WindowChrome.swift and WindowDragArea.swift
// with the AppModel reporting removed.

/// The window's backdrop behind the pane plates: the behind-window material of
/// the detail column (the side panels are the split view's glass over the
/// desktop), or with the Opaque pane background `native-backdrop` and no
/// material. The same views for every option: a switch restyles them.
struct BehindWindowBackdrop: View {
    @Environment(\.theme) private var theme
    @Environment(\.paneBackground) private var paneBackground

    var body: some View {
        BehindWindowMaterial(attached: paneBackground.behindWindowBlur)
            .background(theme.color(.nativeBackdrop).opacity(paneBackground.behindWindowBlur ? 0 : 1))
    }
}

/// The behind-window material, in the window only while `attached`: the
/// container keeps its place and takes the material out (nothing is blurred
/// behind the window then) or puts it back.
struct BehindWindowMaterial: NSViewRepresentable {
    let attached: Bool

    func makeNSView(context: Context) -> BehindWindowMaterialView { BehindWindowMaterialView() }

    func updateNSView(_ view: BehindWindowMaterialView, context: Context) {
        view.attached = attached
    }
}

final class BehindWindowMaterialView: NSView {
    private let material: NSVisualEffectView = {
        let view = NSVisualEffectView()
        view.material = .underWindowBackground
        view.blendingMode = .behindWindow
        view.state = .active
        view.autoresizingMask = [.width, .height]
        return view
    }()

    var attached = false {
        didSet {
            guard attached != oldValue else { return }
            if attached {
                material.frame = bounds
                addSubview(material)
            } else {
                material.removeFromSuperview()
            }
        }
    }
}

/// The window (its transparent titlebar; transparent or opaque as the pane
/// background and full screen say, `applyFullScreen`), and the window itself
/// for the shell (visibility, the state dump). The window takes the shell's
/// identifier (`Shell.windowIdentifier`).
struct WindowConfiguration: NSViewRepresentable {
    let shell: Shell
    let paneBackground: PaneBackground
    /// What an opaque window is painted with (`native-backdrop`).
    let backdrop: NSColor

    func makeNSView(context: Context) -> WindowConfigurationView {
        let v = WindowConfigurationView()
        v.shell = shell
        return v
    }

    func updateNSView(_ view: WindowConfigurationView, context: Context) {
        view.shell = shell
        view.paneBackground = paneBackground
        view.backdrop = backdrop
        shell.openWindowAction = context.environment.openWindow
        shell.openSettingsAction = context.environment.openSettings
        view.configure()
    }
}

final class WindowConfigurationView: NSView {
    weak var shell: Shell?
    /// What `applyFullScreen` makes the window, set from SwiftUI on every change
    /// (`WindowConfiguration`, which then calls `configure()`).
    var paneBackground = PaneBackground.default
    var backdrop = NSColor.windowBackgroundColor
    private var observers: [NSObjectProtocol] = []
    /// Full screen only: watches whether the menu bar (and the titlebar with it) is revealed.
    private var revealTimer: Timer?
    /// A full screen transition holds the layout (`LayoutRest`) from its start to its end.
    private var transitionHold: LayoutHold?
    /// Where kept terminal surfaces wait (hidden, in the window): a surface
    /// taken out of every window kept AppKit ordering the main window over
    /// Settings on a click there (macOS 26).
    private let parking: NSView = {
        let v = NSView(frame: NSRect(x: 0, y: 0, width: 10, height: 10))
        v.isHidden = true
        return v
    }()

    override func viewDidMoveToWindow() {
        super.viewDidMoveToWindow()
        configure()
        observe()
    }

    /// A theme change: the full-screen titlebar's block behind the traffic lights is made clear
    /// again, should AppKit have painted it anew (`FullScreenTitlebarBackstop`).
    override func viewDidChangeEffectiveAppearance() {
        super.viewDidChangeEffectiveAppearance()
        if let window { FullScreenTitlebarBackstop.clear(window) }
    }

    func configure() {
        DispatchQueue.main.async { [weak self] in
            guard let self, let window = self.window else { return }
            self.shell?.window = window
            if self.parking.superview !== self { self.addSubview(self.parking) }
            self.shell?.surfaces.parking = self.parking
            if let shell = self.shell { shell.toastPanel.attach(to: window, center: shell.model.commands.toasts) }
            self.applyFullScreen(window, window.styleMask.contains(.fullScreen))
            window.titlebarAppearsTransparent = true
            Self.hideToolbarView(window)
            // The window moves only by its drag areas (`windowDragArea`: the tab
            // strip's empty space, the sidebar glass's top): with the titlebar
            // strip open to clicks, AppKit moved the window as well on any drag
            // that started there, a tab being reordered included.
            window.isMovable = false
            if let id = self.shell?.windowIdentifier { window.identifier = NSUserInterfaceItemIdentifier(id) }
            if let size = self.shell?.initialContentSize {
                self.shell?.initialContentSize = nil
                window.setContentSize(size)
            }
        }
    }

    private func observe() {
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        guard let window else { return }
        let nc = NotificationCenter.default
        let update: @Sendable (Notification) -> Void = { [weak self] _ in
            MainActor.assumeIsolated {
                guard let self, let w = self.window, let shell = self.shell else { return }
                shell.windowOccluded = !w.occlusionState.contains(.visible)
                shell.windowMiniaturized = w.isMiniaturized
            }
        }
        for name in [NSWindow.didChangeOcclusionStateNotification, NSWindow.didMiniaturizeNotification,
                     NSWindow.didDeminiaturizeNotification] {
            observers.append(nc.addObserver(forName: name, object: window, queue: .main, using: update))
        }
        // Key or not: a `done` on screen is looked at only in the key window (SeenMarks.swift).
        shell?.windowKey = window.isKeyWindow
        let key: @Sendable (Notification) -> Void = { [weak self] _ in
            MainActor.assumeIsolated { if let w = self?.window { self?.shell?.windowKey = w.isKeyWindow } }
        }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            observers.append(nc.addObserver(forName: name, object: window, queue: .main, using: key))
        }
        let hide: @Sendable (Notification) -> Void = { [weak self] _ in
            MainActor.assumeIsolated { if let w = self?.window { Self.hideToolbarView(w) } }
        }
        for name in [NSWindow.didResizeNotification, NSWindow.didExitFullScreenNotification, NSWindow.didBecomeKeyNotification] {
            observers.append(nc.addObserver(forName: name, object: window, queue: .main, using: hide))
        }
        let updateReveal: @Sendable (Notification) -> Void = { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshReveal() }
        }
        for name in [NSWindow.didBecomeKeyNotification, NSWindow.didResignKeyNotification] {
            observers.append(nc.addObserver(forName: name, object: window, queue: .main, using: updateReveal))
        }
        for name in [NSApplication.didBecomeActiveNotification, NSApplication.didResignActiveNotification] {
            observers.append(nc.addObserver(forName: name, object: NSApp, queue: .main, using: updateReveal))
        }
        // Full screen: in and out (the "will" ones, so nothing is drawn the old way during the animation).
        let full: @Sendable (Notification) -> Void = { [weak self] n in
            let name = n.name
            MainActor.assumeIsolated {
                guard let self, let w = self.window else { return }
                let on = name == NSWindow.willEnterFullScreenNotification || name == NSWindow.didEnterFullScreenNotification
                let starts = name == NSWindow.willEnterFullScreenNotification || name == NSWindow.willExitFullScreenNotification
                self.transitionHold?.release()
                self.transitionHold = starts ? LayoutRest.shared.hold() : nil
                // A transition that never ends (it failed) holds no longer than this.
                if starts, let h = self.transitionHold {
                    Task { @MainActor in
                        try? await Task.sleep(for: .seconds(3))
                        h.release()
                    }
                }
                self.applyFullScreen(w, on)
                self.shell?.windowFullScreen = on
                self.watchReveal(on && name == NSWindow.didEnterFullScreenNotification)
                if !on {
                    self.shell?.fullScreenTopInset = 0
                    self.shell?.fullScreenLights = nil
                }
            }
        }
        for name in [NSWindow.willEnterFullScreenNotification, NSWindow.didEnterFullScreenNotification,
                     NSWindow.willExitFullScreenNotification, NSWindow.didExitFullScreenNotification] {
            observers.append(nc.addObserver(forName: name, object: window, queue: .main, using: full))
        }
        // Full screen entered: AppKit made the titlebar's window and its block behind the traffic
        // lights (`FullScreenTitlebarBackstop`).
        observers.append(nc.addObserver(forName: NSWindow.didEnterFullScreenNotification, object: window, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { if let w = self?.window { FullScreenTitlebarBackstop.clear(w) } }
        })
        shell?.windowFullScreen = window.styleMask.contains(.fullScreen)
        watchReveal(window.styleMask.contains(.fullScreen))
    }

    /// While in full screen: every 0.15 s, whether the menu bar and the traffic lights are revealed
    /// (no notification exists for the reveal).
    private func watchReveal(_ on: Bool) {
        revealTimer?.invalidate()
        revealTimer = nil
        guard on else { return }
        revealTimer = Timer.scheduledTimer(withTimeInterval: 0.15, repeats: true) { [weak self] _ in
            MainActor.assumeIsolated { self?.refreshReveal() }
        }
    }

    /// The shell changes only when the reveal does (the menu bar's height and the lights' place are
    /// the same through a reveal's slide): the layout moves once per reveal, not per poll.
    private func refreshReveal() {
        guard let window, let shell, shell.windowFullScreen else { return }
        let reveal = FullScreenReveal(window)
        // Revealed: the block behind the traffic lights is made clear, should AppKit have made the
        // titlebar's window only now (`FullScreenTitlebarBackstop`).
        if reveal.lights != nil, shell.fullScreenLights == nil { FullScreenTitlebarBackstop.clear(window) }
        if abs(reveal.topInset - shell.fullScreenTopInset) >= 1 { shell.fullScreenTopInset = reveal.topInset }
        if !FullScreenReveal.same(reveal.lights, shell.fullScreenLights) { shell.fullScreenLights = reveal.lights }
    }
}

/// Full screen with the menu bar revealed (by the pointer at the screen's top, or kept by the system's
/// setting). The menu bar covers the window's top only where the window reaches under it (on a
/// display with a camera housing the full-screen window starts below the menu bar's band, and nothing
/// of it is covered); the content moves down by that much and starts right under the menu bar.
/// AppKit moves the titlebar into a window of its own that slides down below the menu bar: its
/// traffic lights then lie over the content's top row, which keeps their place free (`TopRow`);
/// the titlebar's window draws nothing else (`FullScreenTitlebarBackstop`).
struct FullScreenReveal: Equatable {
    /// How far the content moves down: the part of the menu bar over the window.
    var topInset: CGFloat = 0
    /// The traffic lights while they are shown over the window, in the window content's coordinates
    /// (top-left origin, as SwiftUI's global frames).
    var lights: CGRect?

    init(topInset: CGFloat = 0, lights: CGRect? = nil) {
        self.topInset = topInset
        self.lights = lights
    }

    /// `screenTop`, `windowTop`: the screen's and the window's top edges (AppKit's screen coordinates,
    /// y up); `lights`: the three buttons' union in screen coordinates and their window's alpha (a
    /// hidden titlebar's window stays ordered in, transparent).
    init(fullScreen: Bool, keyWindow: Bool, appActive: Bool, menuBarVisible: Bool, menuBarHeight: CGFloat,
         screenTop: CGFloat, window: CGRect, lights: CGRect?, lightsAlpha: CGFloat) {
        // Menu visibility is global. Another app or window can own the visible menu bar.
        guard fullScreen, keyWindow, appActive, menuBarVisible else { return }
        topInset = max(0, min(menuBarHeight, window.maxY - (screenTop - menuBarHeight))).rounded()
        if let l = lights, lightsAlpha > 0.01, l.intersects(window) {
            self.lights = CGRect(x: l.minX - window.minX, y: window.maxY - l.maxY, width: l.width, height: l.height)
        }
    }

    init(_ window: NSWindow) {
        let buttons = [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton].compactMap { window.standardWindowButton($0) }
        let titlebar = buttons.first?.window
        let lights = titlebar.flatMap { tw in
            tw === window || !tw.isVisible ? nil
                : buttons.map { tw.convertToScreen($0.convert($0.bounds, to: nil)) }.reduce(CGRect.null) { $0.union($1) }
        }
        self.init(fullScreen: window.styleMask.contains(.fullScreen), keyWindow: window.isKeyWindow, appActive: NSApp.isActive,
                  menuBarVisible: NSMenu.menuBarVisible(), menuBarHeight: NSApp.mainMenu?.menuBarHeight ?? 0,
                  screenTop: window.screen?.frame.maxY ?? window.frame.maxY,
                  window: window.contentView.map { window.convertToScreen($0.convert($0.bounds, to: nil)) } ?? window.frame,
                  lights: lights, lightsAlpha: titlebar?.alphaValue ?? 0)
    }

    /// The lights' place changed by a point or more (or they came or went).
    static func same(_ a: CGRect?, _ b: CGRect?) -> Bool {
        switch (a, b) {
        case (nil, nil): true
        case let (a?, b?): abs(a.minX - b.minX) < 1 && abs(a.minY - b.minY) < 1 && abs(a.maxX - b.maxX) < 1 && abs(a.maxY - b.maxY) < 1
        default: false
        }
    }
}

extension WindowConfigurationView {

    /// Full screen: the window's empty toolbar would move into the full-screen titlebar that
    /// slides down with the menu bar, drawn as an opaque dark band over the tab strip and the sidebar's top;
    /// without a toolbar the menu bar overlays the content the standard way. And nothing is behind a
    /// full-screen window: it paints its background itself (`backdrop`). Windowed, the pane background
    /// decides: clear over the behind-window material, or opaque with the Opaque option.
    func applyFullScreen(_ window: NSWindow, _ on: Bool) {
        if let t = window.toolbar, t.isVisible == on { t.isVisible = !on }
        let opaque = paneBackground.opaqueWindow(fullScreen: on)
        window.isOpaque = opaque
        window.backgroundColor = opaque ? backdrop : .clear
    }

    /// The empty toolbar only sizes the titlebar: its view is hidden so that it
    /// takes no clicks. On macOS 26 the toolbar view spans the titlebar strip
    /// above the tab strip (full-size content) and swallowed every click there,
    /// real ones included: tabs, New Tab, the inspector button (macOS 27 passes
    /// them through). A hidden view is skipped by hit testing; the titlebar
    /// keeps the toolbar's height and the traffic lights stay where they were.
    static func hideToolbarView(_ window: NSWindow) {
        guard let frame = window.contentView?.superview else { return }
        func visit(_ v: NSView) {
            for s in v.subviews {
                if String(describing: type(of: s)) == "NSToolbarView" {
                    if !s.isHidden { s.isHidden = true }
                } else {
                    visit(s)
                }
            }
        }
        visit(frame)
    }
}

extension View {
    /// Behaves like a title bar: dragging moves the window and a double-click
    /// runs the system's title-bar double-click action.
    func windowDragArea(_ shell: Shell) -> some View {
        contentShape(Rectangle())
            .gesture(WindowDragGesture())
            .simultaneousGesture(TapGesture(count: 2).onEnded { shell.window?.performTitleBarDoubleClick() })
            .allowsWindowActivationEvents(true)
    }
}

private extension NSWindow {
    /// Follows System Settings › Desktop & Dock › "Double-click a window's title bar to".
    func performTitleBarDoubleClick() {
        switch UserDefaults.standard.string(forKey: "AppleActionOnDoubleClick") {
        case "Minimize": miniaturize(nil)
        case "None": break
        default: zoom(nil)
        }
    }
}
#else
import DesignSystem
import SwiftUI

/// iPad: the window's one backdrop is the canvas (no behind-window
/// material on iOS); the glass sidebar, plates and inspector sit on it.
struct BehindWindowBackdrop: View {
    @Environment(\.theme) private var theme
    var body: some View { theme.color(.nativeCanvas) }
}

extension View {
    /// iPad: no title bar to stand in for (the system moves the window).
    func windowDragArea(_ shell: Shell) -> some View { self }
}
#endif

/// The leading room the window's top rows keep for the traffic lights, where they lie over the row:
/// the same in full screen while the lights are revealed as in a window.
enum TopRow {
    /// The tab strip's leading inset: with the sidebar hidden the strip starts at the window-controls
    /// clearance (Toggle Sidebar just before it, after the traffic lights) while the lights are there,
    /// windowed always, in full screen while they are revealed. `detailX`: the strip's leading edge in
    /// the window.
    static func tabStripLeading(lightsShown: Bool, detailX: CGFloat, toggleShown: Bool) -> CGFloat {
        typealias Layout = DesignTokens.Layout
        guard lightsShown else { return Layout.macSidebarInset }
        let toggleRoom = toggleShown ? Layout.macSidebarToggle + Layout.macTabbarSpacing : 0
        return max(Layout.macSidebarInset, Layout.macWindowControlsClearance - detailX - toggleRoom)
    }

    /// How far a row's leading content moves in for the traffic lights: past their trailing edge by
    /// their own margin from the window's edge, when they lie over the row; else 0. Both in the window
    /// content's coordinates.
    static func leadingRoom(row: CGRect, lights: CGRect?) -> CGFloat {
        guard let lights, lights.minY < row.maxY, lights.maxY > row.minY, lights.minX < row.maxX else { return 0 }
        return max(0, lights.maxX + max(DesignTokens.Layout.macTabbarSpacing, lights.minX) - row.minX)
    }
}
