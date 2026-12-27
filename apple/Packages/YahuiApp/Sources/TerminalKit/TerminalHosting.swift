#if os(macOS)
import AppKit
/// The platform's view class (where surfaces are hosted and parked).
public typealias PlatformView = NSView
#else
import UIKit
public typealias PlatformView = UIView
#endif
import AppState
import DesignSystem
import Foundation
import Observation
import TerminalSession

// Session surfaces, shared by the Mac and iPhone/iPad (moved from
// PaneLayout/TerminalSurfaces.swift; only the hosting view differs).

/// The link under the pointer while ⌘ is held (Ghostty's MOUSE_OVER_LINK), what a plate's link
/// pill shows: the URI of an OSC 8 hyperlink or the matched text (for a plain link the terminal
/// wrapped, the row's part at once, then the whole link once resolved); nil: none.
@MainActor @Observable public final class TerminalLinkHover {
    public var text: String?

    public init() {}
}

/// The copies its plate's copy pill says, how many so far and the last: the user's copies of the surface's local
/// selection (`GhosttySurfaceCore.onUserCopy`) with what they put on the pasteboard, and copies a command made for the
/// pane with what the pill says for them (`label`). A program's clipboard write is not one.
@MainActor @Observable public final class TerminalCopies {
    public private(set) var count = 0
    public private(set) var text = ""
    /// The pill's own text for the last copy (a command's); nil: the last was of the selection.
    public private(set) var label: String?

    public init() {}

    /// A selection of blank cells copies no characters and is not counted.
    func note(_ copied: String) {
        guard !copied.isEmpty else { return }
        text = copied
        label = nil
        count += 1
    }

    /// A command copied something for the pane: the pill says `label`.
    public func announce(_ label: String) {
        self.label = label
        count += 1
    }
}

/// A view that hosts a session surface while it holds it (`HostedSurface.holders`).
@MainActor public protocol SurfaceHolder: AnyObject {
    /// The holder has `surface` from now on (true) and takes its view, or no longer (false) and lets the view go.
    func holdChanged(_ surface: HostedSurface, _ holds: Bool)
}

/// A `TerminalSurfaceView` as a session's surface, wired by mode
/// (architecture §11.5): stream views let Ghostty encode keys and send its
/// INPUT bytes as `bytes` and its REPLY bytes as `automatic`; rendered views
/// turn keys into semantic events and drop everything Ghostty writes.
///
/// While its tab is hidden and the view stays connected, the surface keeps
/// taking frames, parked and occluded (`setHidden`). A surface outlives its
/// session: when the tab's view closes the registry keeps it, with its last
/// screen, for the next session of that terminal.
@MainActor public final class HostedSurface: TerminalSurface {
    public let terminalId: String
    public let view: TerminalSurfaceView
    public let mode: ViewMode
    /// The grid the server pinned (letterboxing uses it).
    public private(set) var grid: (cols: Int, rows: Int)?
    /// Bytes fed (diagnostics).
    public private(set) var fed = 0
    /// Frames fed (diagnostics).
    public private(set) var frames = 0
    /// Rendered views: whether the last frame left the cursor shown (`CSI ? 25 h`
    /// after the last `CSI ? 25 l`), i.e. Herdr draws the tab's cursor here.
    public private(set) var cursorShown: Bool?
    /// Sessions that used this surface (diagnostics: > 1 means its content was kept).
    public private(set) var sessions = 0
    /// The view that hosts the surface now (the Mac's `SurfaceContainerView`,
    /// the iPhone's pane container): laid out again when the grid changes.
    public weak var host: PlatformView?
    /// The touch views that would host the surface (`NewestClaim`; the iPhone's and the iPad's layout for a moment):
    /// the newest live one holds it and has its view, an older one never takes it back, and when the holder lets go
    /// the newest remaining one takes the view at once.
    public let holders = NewestClaim<any SurfaceHolder>()
    /// Kept by the registry while no session uses it (registry bookkeeping).
    var onRelease: (@MainActor (HostedSurface) -> Void)?
    /// Parked by the registry while its session's view is hidden.
    var onPark: (@MainActor (HostedSurface) -> Void)?
    /// Its session's view is hidden: it takes output, occluded, parked.
    public private(set) var hidden = false
    private var focusedHandler: (@MainActor (String) -> Void)?
    /// Rendered views: the facts of the frame fed last, and of the frame
    /// drawn when the local selection was made (the Mac notes it when the
    /// mouse releases a selection or a binding sets one).
    public private(set) var frameFacts: TerminalFrameFacts?
    private var selectionFacts: TerminalFrameFacts?
    private var selectionReader: TerminalSelectionReader?
    /// The latest copy: an earlier copy's late answer does not overwrite it.
    private var copyGeneration = 0
    /// How the last copy got its text (checks): "drawn", "asked", "fallback".
    public private(set) var lastCopy: String?
    /// The link the pointer is over with ⌘ held, while the surface is shown and bound (its plate's pill).
    public let linkHover = TerminalLinkHover()
    /// The user's copies of the local selection (its plate's copy pill).
    public let copies = TerminalCopies()

    init(terminalId: String, mode: ViewMode, runtime: GhosttyRuntime) {
        self.terminalId = terminalId
        self.mode = mode
        view = TerminalSurfaceView(runtime: runtime, frame: CGRect(x: 0, y: 0, width: 400, height: 300), label: terminalId)
        holders.onChange = { [weak self] old, new in
            guard let self else { return }
            old?.holdChanged(self, false)
            new?.holdChanged(self, true)
        }
        view.inputRoute = mode == .stream ? .encode : .semantic
        let id = terminalId
        view.onFocusChange = { [weak self] isFocused in
            MainActor.assumeIsolated {
                // Which terminal holds the keyboard (a switch to its chat moves it to the composer).
                KeyboardHandoff.terminalFocus(id, isFocused)
                if isFocused { self?.focusedHandler?(id) }
            }
        }
        view.onLinkHover = { [weak self] text in
            MainActor.assumeIsolated { self?.linkHovered(text) }
        }
        view.core.onUserCopy = { [weak self] text in
            MainActor.assumeIsolated { self?.copies.note(text) }
        }
    }

    /// A hover the library reported: the link's text on its row, and the link at the pointer then.
    private struct LinkHoverReport: Equatable {
        var text: String
        var hit: TerminalLinkHit?
    }
    /// The report the pill is for now, the hovered link's one resolution (nil: no resolver, or no link at the pointer
    /// for the report), and how many reports and ends came so far (a resolution's answer is its report's only).
    private var hoverReport: LinkHoverReport?
    private var hoverResolution: TerminalLinkResolution?
    private var hoverReports = 0
    /// How many actions on links went to the session or were waiting (`act`): only the latest waiting one goes.
    private var linkActions = 0

    /// The library reported the link under the pointer (nil: none; a text too long to be a link counts as none:
    /// `LinkRules.offered`). The link at the pointer is resolved (`linkResolver`: a plain link the terminal wrapped is
    /// its whole text), and the pill shows nothing of it until that resolution arrived: at once when it reads nothing,
    /// else when its reads answer, while the hover is still that one. Without a resolver (no session) the pill shows
    /// the row's text. The same report again (the pointer moving along the link) leaves the pill as it is.
    private func linkHovered(_ reported: String?) {
        let text = reported.flatMap { LinkRules.offered($0) ? $0 : nil }
        let report = text.map { LinkHoverReport(text: $0, hit: view.pointerLink) }
        guard report != hoverReport else { return }
        hoverReport = report
        hoverReports += 1
        hoverResolution = nil
        guard let report, let resolve = view.linkResolver else {
            setPill(report?.text)
            return
        }
        // The pointer already left the reported link: its own report follows.
        guard let hit = report.hit, hit.text == report.text else {
            setPill(nil)
            return
        }
        let r = resolve(hit)
        hoverResolution = r
        setPill(r.now)
        guard r.now == nil else { return }
        let asked = hoverReports
        Task { @MainActor [weak self] in
            let resolved = await r.text
            guard let self, self.hoverReports == asked else { return }
            self.showResolved(resolved, for: hit)
        }
    }

    private func setPill(_ text: String?) {
        if linkHover.text != text { linkHover.text = text }
    }

    /// What the session found the hovered link `hit` stands for: the pill shows it while the hover and the pointer
    /// are still on that link.
    private func showResolved(_ text: String, for hit: TerminalLinkHit) {
        guard hoverReport?.hit == hit, view.pointerLink == hit else { return }
        setPill(text)
    }

    /// The link under the pointer shown afresh while a hover is shown: a new resolution (`linkHovered`); none when the
    /// pointer is on no link now.
    private func refreshHover() {
        guard hoverReport != nil else { return }
        hoverReport = nil
        linkHovered(view.pointerLink?.text)
    }

    /// No link shown (no session, the view hidden): an answer on its way changes nothing, an action waiting for its
    /// link's resolution goes nowhere, and a context menu waiting for its link does not open.
    private func endLinkHover() {
        hoverReport = nil
        hoverResolution = nil
        hoverReports += 1
        linkActions += 1
        linkHover.text = nil
        #if os(macOS)
        view.cancelLinkMenu()
        #endif
    }

    /// Connects the surface's input to a session (`send`) and its focus to the app.
    func bind(send: @escaping @MainActor (SurfaceInput) -> Void, focused: @escaping @MainActor (String) -> Void) {
        sessions += 1
        focusedHandler = focused
        view.mouseReporting = false
        switch mode {
        case .stream:
            // @Sendable: not main-actor isolated (Ghostty calls it on its own threads).
            view.onWrite = { @Sendable source, data in
                // Ghostty's threads: hop to the main queue in order.
                DispatchQueue.main.async {
                    MainActor.assumeIsolated { send(source == .input ? .bytes(data) : .automatic(data)) }
                }
            }
        case .rendered:
            view.onWrite = nil
            view.copySelection = { [weak self] in
                MainActor.assumeIsolated { self?.copySelection() ?? false }
            }
            #if os(macOS)
            view.onSelectionMade = { [weak self] in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.selectionFacts = self.frameFacts
                }
            }
            #endif
            view.onSemanticKey = { key in
                MainActor.assumeIsolated {
                    switch key {
                    case let .key(k):
                        send(.key(SemanticKey(key: k.name, modifiers: k.modifiers, phase: k.release ? .release : .press,
                                              isRepeat: k.isRepeat, shiftedCodepoint: k.shiftedCodepoint, generatedText: k.text,
                                              tracksRelease: !k.release, physicalKeyId: k.physicalKey)))
                    case let .text(t): send(.text(t))
                    case let .paste(t): send(.paste(t))
                    }
                }
            }
            view.onSemanticMouse = { m in
                MainActor.assumeIsolated {
                    let action = SemanticMouse.Action(rawValue: m.action.rawValue) ?? .move
                    send(.mouse(SemanticMouse(action: action, button: m.button, column: m.column, row: m.row,
                                              modifiers: m.modifiers, lines: m.lines)))
                }
            }
        }
    }

    /// No session: input goes nowhere (and the surface stays as it is).
    func unbind() {
        view.onWrite = nil
        view.copySelection = nil
        #if os(macOS)
        view.onSelectionMade = nil
        #endif
        selectionReader = nil
        frameFacts = nil
        selectionFacts = nil
        view.onSemanticKey = nil
        view.onSemanticMouse = nil
        view.mouseReporting = false
        view.onLink = nil
        view.linkResolver = nil
        endLinkHover()
    }

    public func prepareRepaint() { view.prepareRepaint() }

    public func noteFrame(_ facts: TerminalFrameFacts?) {
        frameFacts = facts
        if facts == nil { selectionFacts = nil }
    }

    public func setSelectionReader(_ reader: TerminalSelectionReader?) { selectionReader = reader }

    /// The view's links (`TerminalSurfaceHosting.onLink`) go to the session with their resolution and the text shown
    /// for them (`act`).
    public func setLinkHandler(_ handler: TerminalLinkHandler?) {
        guard let handler else {
            view.onLink = nil
            return
        }
        view.onLink = { [weak self] hit, menu, intent in
            MainActor.assumeIsolated { self?.act(hit, menu, intent, handler) }
        }
    }

    /// A link of the view acted on goes to the session with its one resolution and the text the user was shown for
    /// it: its menu's (the menu shows only its resolution's answer); for a gesture on the hovered link, the hover's
    /// resolution and the pill's text, or nothing shown while the pill waits for it; for a gesture on another link,
    /// neither (the session resolves it). An action on a link whose resolution is on its way waits for it, then goes
    /// unless a newer action came meanwhile or the view lost its session or was hidden (`endLinkHover`); the pointer
    /// leaving the link or ⌘ going up does not stop it. Refused (the cells under the link changed since it was taken):
    /// the hovered link afresh.
    private func act(_ hit: TerminalLinkHit, _ menu: TerminalMenuLink?, _ intent: LinkIntent, _ handler: @escaping TerminalLinkHandler) {
        let resolution: TerminalLinkResolution?, shown: String?
        if let menu {
            (resolution, shown) = (menu.resolution, menu.text)
        } else if hoverReport?.hit == hit, let r = hoverResolution {
            (resolution, shown) = (r, linkHover.text)
        } else {
            (resolution, shown) = (nil, nil)
        }
        linkActions += 1
        let action = linkActions
        Task { @MainActor [weak self] in
            if let resolution, resolution.now == nil {
                _ = await resolution.text
                guard self?.linkActions == action else { return }
            }
            guard let self else { return }
            let acted = await handler(hit, resolution, shown, intent)
            if !acted, self.hoverReport?.hit == hit { self.refreshHover() }
        }
    }

    /// What the view's links stand for before they are opened (`TerminalSurfaceHosting.linkResolver`): the
    /// session's resolution, whose answer the hovered link's pill and the touch link menu show, and the Mac's
    /// right-click menu is built for.
    public func setLinkResolver(_ resolver: TerminalLinkResolver?) { view.linkResolver = resolver }

    /// A copy of the local selection on a rendered view: the text as the
    /// terminal holds it (wrapped lines joined) when the view reads
    /// selections and the selection lies whole on screen; else, and on any
    /// refusal, Ghostty's own text. The pasteboard is written when the
    /// answer arrives. False: not this surface's to copy (Ghostty copies).
    func copySelection() -> Bool {
        guard mode == .rendered, let reader = selectionReader, let snap = view.core.selectionSnapshot() else { return false }
        let size = view.viewSize()
        let cols = grid?.cols ?? size?.cols ?? 0, rows = grid?.rows ?? size?.rows ?? 0
        let plan = TerminalCopyPlan.plan(snap, cols: cols, rows: rows, facts: selectionFacts ?? frameFacts, readable: true) {
            [view] start, end in view.core.viewportText(from: start, to: end)
        }
        copyGeneration += 1
        let gen = copyGeneration
        switch plan {
        case .drawn(let text):
            lastCopy = "drawn"
            YahuiPasteboard.copy(text)
            copies.note(text)
        case .ask(let request, let fallback):
            Task { @MainActor [weak self] in
                let text = await reader(request)
                guard let self, self.copyGeneration == gen else { return }
                self.lastCopy = text == nil ? "fallback" : "asked"
                YahuiPasteboard.copy(text ?? fallback)
                self.copies.note(text ?? fallback)
            }
        }
        return true
    }

    /// Rendered views: clicks select locally unless the program reports the mouse.
    public func setMouseReporting(_ on: Bool) { view.mouseReporting = on }

    public func feed(_ data: Data) {
        fed += data.count
        frames += 1
        if mode == .rendered, let shown = Self.cursorShown(after: data) { cursorShown = shown }
        #if os(iOS)
        // A plate shorter than its grid shows the rows down to the cursor's: placed again once the frame is in
        // (`SurfaceHostView.showsRows`).
        if let h = host as? SurfaceHostView, h.showsRows {
            view.feed(data) { [weak self] in DispatchQueue.main.async { self?.placeInHost() } }
            return
        }
        #endif
        view.feed(data)
    }

    #if os(iOS)
    private func placeInHost() { host?.setNeedsLayout() }
    #endif

    /// Whether `data` leaves the cursor shown (its last DECTCEM), nil without one.
    nonisolated static func cursorShown(after data: Data) -> Bool? {
        let show = Array("\u{1b}[?25h".utf8), hide = Array("\u{1b}[?25l".utf8)
        let bytes = [UInt8](data)
        guard bytes.count >= show.count else { return nil }
        for i in stride(from: bytes.count - show.count, through: 0, by: -1) {
            let slice = bytes[i..<(i + show.count)]
            if slice.elementsEqual(show) { return true }
            if slice.elementsEqual(hide) { return false }
        }
        return nil
    }

    public func pinGrid(cols: Int, rows: Int) {
        guard grid.map({ $0 != (cols, rows) }) ?? true else { return }
        grid = (cols, rows)
        view.setGrid(cols: cols, rows: rows)
        #if os(macOS)
        host?.needsLayout = true
        #else
        host?.setNeedsLayout()
        #endif
    }

    /// The session's view was hidden (its tab not shown; the view stays
    /// connected) or shown again. Hidden, the surface keeps
    /// taking frames (its screen stays current) but is parked and not drawn;
    /// shown, it draws what it has at once, before any new frame.
    public func setHidden(_ h: Bool) {
        guard h != hidden else { return }
        hidden = h
        if h {
            endLinkHover()
            onPark?(self)
        } else {
            view.setOccluded(false)
        }
    }

    /// The iPhone's tab pager shows this surface beside the shown tab while
    /// the tab capsule is dragged: drawn while previewed, occluded again
    /// after. The caller passes only a surface not in use by the shown tab
    /// (its view hidden, or kept from a closed one).
    public func setPreviewing(_ on: Bool) { view.setOccluded(!on) }

    /// The session ended for this terminal (pane closed, view ended): free it.
    public func close() {
        unbind()
        onRelease = nil
        onPark = nil
        hidden = false
        view.removeFromSuperview()
        view.close()
    }

    /// The session closed its view (another tab shown): keep the surface and
    /// its last screen for the next session of this terminal.
    public func release() {
        unbind()
        hidden = false
        if let keep = onRelease { keep(self) } else { close() }
    }

    /// The visible screen as text (checks).
    public func screenText() -> String { view.screenText() }
}

/// Makes the surfaces of terminal sessions and remembers them by terminal
/// id for hosting and for the debug state dump. Surfaces a closed session
/// released are kept, most recently used last, up to `keep` of them: a tab
/// shown again shows its last screen at once, and its new view's first
/// frame repaints it.
@MainActor public final class SurfaceRegistry {
    public let runtime: GhosttyRuntime
    private var surfaces: [String: WeakSurface] = [:]
    /// Released surfaces (no session), oldest first.
    private var kept: [HostedSurface] = []
    /// A hidden view in the main window where kept surfaces wait.
    public weak var parking: PlatformView?
    /// How many released surfaces are kept.
    public var keep = 16
    /// A surface became the first responder (a click in a pane).
    public var onFocus: (@MainActor (String) -> Void)?

    private struct WeakSurface { weak var surface: HostedSurface? }

    public init(runtime: GhosttyRuntime) { self.runtime = runtime }

    public var factory: SurfaceFactory {
        { [weak self] id, mode, send in
            guard let self else { fatalError("surface registry released") }
            let s: HostedSurface
            if let i = self.kept.lastIndex(where: { $0.terminalId == id && $0.mode == mode }) {
                s = self.kept.remove(at: i)
                s.view.setOccluded(false)
            } else {
                if let stale = self.kept.firstIndex(where: { $0.terminalId == id }) { self.kept.remove(at: stale).close() }
                s = HostedSurface(terminalId: id, mode: mode, runtime: self.runtime)
            }
            s.onRelease = { [weak self] r in self?.retain(r) }
            s.onPark = { [weak self] p in self?.park(p) }
            s.bind(send: send) { [weak self] tid in self?.onFocus?(tid) }
            self.surfaces[id] = WeakSurface(surface: s)
            return s
        }
    }

    private func retain(_ s: HostedSurface) {
        kept.removeAll { $0 === s }
        kept.append(s)
        park(s)
        while kept.count > keep { kept.removeFirst().close() }
    }

    /// Out of sight, still taking output: in the parking view, occluded.
    private func park(_ s: HostedSurface) {
        if let p = parking, s.view.superview !== p {
            s.view.removeFromSuperview()
            p.addSubview(s.view)
        }
        s.view.setOccluded(true)
    }

    /// Surfaces of hidden views (their sessions are connected, not shown).
    public var hiddenCount: Int { all.filter(\.hidden).count }

    /// Frees every kept surface (the client changed).
    public func dropKept() {
        let k = kept
        kept = []
        for s in k { s.close() }
    }

    public func surface(_ terminalId: String) -> HostedSurface? { surfaces[terminalId]?.surface }

    /// Whether this terminal's surface is kept from a closed session (not in use).
    public func isKept(_ terminalId: String) -> Bool { kept.contains { $0.terminalId == terminalId } }

    public var keptCount: Int { kept.count }

    public var all: [HostedSurface] { surfaces.values.compactMap(\.surface) }
}

/// Terminal colours from the app theme's terminal tokens (the old app's
/// `TerminalUI/TerminalThemeColors` mapping): readable on the plate in both
/// appearances, sent to Ghostty and to rendered views.
public enum TerminalTheme {
    static let ansi: [ColorToken] = [
        .ansi00, .ansi01, .ansi02, .ansi03, .ansi04, .ansi05, .ansi06, .ansi07,
        .ansi08, .ansi09, .ansi10, .ansi11, .ansi12, .ansi13, .ansi14, .ansi15
    ]

    static func hex(_ token: ColorToken, _ theme: Theme) -> String { theme.value(token).cssHex ?? "#808080" }

    public static func value(for theme: Theme, prefs: TerminalPreferences = TerminalPreferences()) -> TerminalThemeValue {
        TerminalThemeValue(appearance: theme.appearance.rawValue,
                           foreground: prefs.foreground.flatMap { TerminalPreferences.isHex($0) ? $0 : nil } ?? hex(.terminalForeground, theme),
                           background: prefs.background.flatMap { TerminalPreferences.isHex($0) ? $0 : nil } ?? hex(.terminalBackground, theme),
                           palette: ansi.map { hex($0, theme) })
    }

    /// Ghostty's config text for the theme and Settings › Terminal (the
    /// default background stays transparent over the plate).
    public static func configText(for theme: Theme, prefs: TerminalPreferences = TerminalPreferences()) -> String {
        let v = value(for: theme)
        return GhosttyRuntime.configText(foreground: v.foreground, background: v.background,
                                         cursor: hex(.terminalCursor, theme), palette: v.palette,
                                         fontSize: min(TerminalPreferences.sizes.upperBound, max(TerminalPreferences.phoneSizes.lowerBound, prefs.fontSize)),
                                         extra: prefs.configLines)
    }
}
