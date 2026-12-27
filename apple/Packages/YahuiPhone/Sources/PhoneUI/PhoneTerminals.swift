#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import Observation
import PaneLayout
import PhoneState
import ShellUI
import SwiftUI
import TerminalKit
import TerminalSession
import UIKit

/// The app's terminals, one set per process: the Ghostty runtime (made on
/// first use), the session surfaces and the session pool (`Shell.terminals`,
/// as the Mac's window has them). The iPhone's screens and the iPad's window
/// (`shell`, made once on the same objects) take turns showing the pool's
/// view (`SharedSessionPool`): the newest that displays and has not left shows it, and a size
/// class change swaps them without a second runtime or pool. The pane screen
/// shows one tab's view; leaving it, or the app going to the background,
/// hides that view (kept connected) or closes it, as the Mac does for a
/// hidden window. A displayed tab whose shown pane is not drawn as a terminal
/// has no view at all (`OnePaneViews`).
@MainActor @Observable public final class PhoneTerminals: SessionScreen {
    @ObservationIgnored private let model: AppModel
    @ObservationIgnored private var made: (runtime: GhosttyRuntime, surfaces: SurfaceRegistry, sessions: SharedSessionPool, views: OnePaneViews)?
    @ObservationIgnored private var windowShell: Shell?
    /// The window shows, not the iPhone's screens (`windowShown`).
    @ObservationIgnored private var windowOn = false
    @ObservationIgnored private var appliedConfig: String?
    private var themeValue: TerminalThemeValue?
    /// Ghostty could not start (shown instead of a terminal).
    public private(set) var failed = false
    /// The terminal pane on screen (a new pane's appearing may come before
    /// the old one's disappearing): only the owner hides the view.
    @ObservationIgnored var owner: UUID?
    /// The last tab size reported for the shown pane (diagnostics): the
    /// pane area in points, the cell size used, the cells asked for.
    @ObservationIgnored var lastReport: (area: CGSize, cell: CGSize, cols: Int, rows: Int)?

    init(model: AppModel) { self.model = model }

    var runtime: GhosttyRuntime? { parts?.runtime }
    var surfaces: SurfaceRegistry? { parts?.surfaces }
    public var pool: TerminalSessionPool? { parts?.sessions.pool }
    /// The view the iPhone's screens show: the pool's, while they show it (not the window's).
    var current: TabTerminalSession? { parts.flatMap { $0.sessions.current(for: self) } }

    /// The iPad's window (regular width; the Duo laid flat): made once, on the same runtime,
    /// surfaces and pool, and kept through every size-class change. Nil when Ghostty could not start.
    public var shell: Shell? {
        if let windowShell { return windowShell }
        guard let parts else { return nil }
        let s = Shell(model: model, surfaces: parts.surfaces, sessions: parts.sessions, shown: windowOn)
        windowShell = s
        return s
    }

    private var parts: (runtime: GhosttyRuntime, surfaces: SurfaceRegistry, sessions: SharedSessionPool, views: OnePaneViews)? {
        if let made { return made }
        guard !failed else { return nil }
        do {
            let runtime = try GhosttyRuntime()
            // Notices, latency traces (a pane whose page or kept session shows it already waits for
            // nothing: `pane.open` ends `cached`) and the terminals' focus, wired once for both layouts.
            let t = Shell.terminals(model: model, runtime: runtime)
            t.surfaces.keep = 8
            t.sessions.pool.maxHidden = 4
            made = (runtime, t.surfaces, t.sessions, OnePaneViews(model: model, sessions: t.sessions, on: !windowOn))
            return made
        } catch {
            failed = true
            return nil
        }
    }

    /// The window shows (regular width) or the iPhone's screens do: the window's shell, once made,
    /// shows the pool's view or leaves it to them (`Shell.shown`).
    func windowShown(_ on: Bool) {
        windowOn = on
        windowShell?.shown = on
        made?.views.on = !on
    }

    /// A tap put the keyboard in the shown pane's terminal.
    public func terminalFocused(_ terminalId: String) {
        current?.setFocused(true)
    }

    /// Shows one tab's terminal view (the pane screen shows a terminal), or
    /// none (nil: the screen left, the app went to the background; the
    /// window's view, if it shows one by now, stays). The view left is
    /// closed, not hidden, when the displayed tab's pane now shows its chat.
    @discardableResult
    func display(machineId: String?, tabId: String?, terminalId: String?, theme: Theme) -> TabTerminalSession? {
        guard let parts else { return nil }
        let sessions = parts.sessions
        sessions.follow(model.client)
        guard let machineId, let tabId else {
            parts.views.leave(self)
            return nil
        }
        apply(theme)
        let readOnly = model.connection.machine(machineId)?.readOnly == true
        let s = sessions.display(for: self, client: readOnly ? nil : model.client, machineId: machineId, tabId: tabId,
                                 theme: value(theme))
        s?.focusTerminal(terminalId)
        return s
    }

    /// The terminal theme a view opens with and takes for the app theme `theme` (with Settings › Terminal).
    func value(_ theme: Theme) -> TerminalThemeValue { TerminalTheme.value(for: theme, prefs: model.terminalSettings.value) }

    /// The app theme or Settings › Terminal: Ghostty's config and the views follow.
    func apply(_ theme: Theme) {
        guard let runtime = parts?.runtime else { return }
        let prefs = model.terminalSettings.value
        ProgramClipboard.shared.allowed = prefs.allowClipboardWrite
        if ProgramClipboard.shared.write == nil { ProgramClipboard.shared.write = { UIPasteboard.general.string = $0 } }
        let v = value(theme)
        let text = TerminalTheme.configText(for: theme, prefs: prefs)
        guard v != themeValue || text != appliedConfig else { return }
        themeValue = v
        appliedConfig = text
        // The window's shell applies the same text to the same runtime: the runtime keeps it once.
        runtime.updateConfig(text)
        current?.setTheme(v)
    }

    /// Opens a neighbouring tab's view in the background (the tab pager
    /// draws its real terminal during a drag), hidden once open; only for a
    /// direct neighbour (`slot` ±1), not for a pane that shows its chat
    /// (`OnePaneViews.warm`), with the terminal theme of the app theme `theme`.
    func warm(machineId: String, tabId: String, paneId: String, slot: Int, cols: Int, rows: Int, theme: Theme,
              terminals: [String: TerminalCells]) {
        guard let parts, model.connection.machine(machineId)?.readOnly != true else { return }
        parts.views.warm(client: model.client, machineId: machineId, tabId: tabId, paneId: paneId, slot: slot, cols: cols, rows: rows,
                         theme: value(theme), terminals: terminals)
    }

    /// A kept page moved to `slot`: two away, its view stops opening, if it still does (`OnePaneViews.moved`).
    func moved(machineId: String, tabId: String, slot: Int) {
        made?.views.moved(machineId: machineId, tabId: tabId, slot: slot)
    }

    /// The tab left the pager (quick swipes moved past it): its view stops opening, if it still does.
    func cancelWarm(machineId: String, tabId: String) {
        made?.sessions.pool.cancelWarm(machineId: machineId, tabId: tabId)
    }

    /// A neighbour's surface is drawn while the pager moves and occluded
    /// again after; never the shown tab's own (it is drawn anyway).
    func preview(_ terminalId: String, _ on: Bool) {
        guard let s = surface(terminalId) else { return }
        if let c = current, !c.hidden, c.surfaceIds.contains(terminalId) { return }
        s.setPreviewing(on)
    }

    func surface(_ terminalId: String) -> HostedSurface? { made?.surfaces.surface(terminalId) }
    func isKept(_ terminalId: String) -> Bool { made?.surfaces.isKept(terminalId) ?? false }
    var cellSize: CGSize { made?.runtime.cellSize ?? CGSize(width: 8, height: 17) }
}

/// A pane's terminal on the pane screen (design: Terminal keys; the pane
/// screen of Workspace window › iPhone): the tab's session surface for the
/// pane, filling the screen below the top bar; the key bar rides on the
/// software keyboard; the pending modifiers show in a glass capsule above
/// it. Placeholders while the view opens, when it ended (Try Again), for a
/// read-only device. Caption and placeholders are an iPad plate's too
/// (PaneLayout's `TerminalPaneParts`).
struct TerminalPane: View {
    let env: PhoneEnvironment
    let machineId: String
    let tab: TabInfo
    let paneId: String
    /// The shown tab's pane (false: a neighbour in the tab pager, which only
    /// draws the terminal's surface and never opens, sizes or focuses).
    var active = true
    /// The pager is moving: a neighbour's surface is drawn.
    var previewing = false
    /// The page's slot in the tab pager (0: the shown tab's; `TabPagerPages`): only a direct neighbour's
    /// view opens in the background (`OnePaneViews.warms`).
    var slot = 0
    @State private var caption: String?
    @State private var area: CGSize = .zero
    @State private var token = UUID()
    @Environment(\.theme) private var theme
    @Environment(\.scenePhase) private var phase

    var body: some View {
        let model = env.model
        let terminals = env.terminals
        let tid = model.catalog.catalog(machineId)?.pane(paneId)?.terminalId
        let readOnly = model.connection.machine(machineId)?.readOnly == true
        let session = terminals.current
        ZStack(alignment: .bottom) {
            theme.color(.terminalBackground).ignoresSafeArea(edges: .bottom)
            if readOnly {
                TerminalPlaceholder(symbol: "eye", title: L10n.t("plate.readOnly"),
                                    message: L10n.t("plate.readOnlyMessage", model.machineName(machineId)))
            } else if terminals.failed || tid == nil {
                TerminalPlaceholder(symbol: "exclamationmark.triangle", title: L10n.t("plate.openFailed"), message: nil)
            } else if let tid {
                content(tid: tid, session: session)
            }
            TerminalCaption(caption)
        }
        .accessibilityIdentifier(active ? "pane.terminal" : "pane.terminal.neighbour")
        .onAppear { if active { show(tid) } else { warm(tid) } }
        .onChange(of: tid) { _, t in if active { show(t) } }
        .onChange(of: active) { _, on in
            if on {
                show(tid)
            } else if terminals.owner == token {
                // Swiped away: hidden (kept connected); the page stays as a neighbour.
                terminals.owner = nil
                terminals.display(machineId: nil, tabId: nil, terminalId: nil, theme: theme)
            }
        }
        .onChange(of: previewing) { _, on in if !active, let tid { terminals.preview(tid, on) } }
        // A neighbour moved two away: its view stops opening; back beside the shown tab: it opens again.
        .onChange(of: slot) { _, s in
            guard !active else { return }
            terminals.moved(machineId: machineId, tabId: tab.id, slot: s)
            warm(tid)
        }
        .onChange(of: model.client.map { ObjectIdentifier($0) }) { _, _ in if active { show(tid) } }
        .onChange(of: theme.id) { _, _ in terminals.apply(theme) }
        .onChange(of: model.terminalSettings.value) { _, _ in
            terminals.apply(theme)
            // Another font size is another cell: ask for the grid that fills the pane again.
            if active { report(area) }
        }
        .onChange(of: phase) { _, p in
            if p == .background, terminals.owner == token { terminals.display(machineId: nil, tabId: nil, terminalId: nil, theme: theme) }
            if p == .active, active { show(tid) }
        }
        .onChange(of: session?.phase) { _, _ in if active { report(area) } }
        .onChange(of: tab.layout) { _, _ in if active { report(area) } }
        .onDisappear {
            if !active, let tid { terminals.preview(tid, false) }
            // A neighbour left the pager: its view stops opening (an open one stays hidden).
            if !active { terminals.cancelWarm(machineId: machineId, tabId: tab.id) }
            guard terminals.owner == token else { return }
            terminals.owner = nil
            terminals.display(machineId: nil, tabId: nil, terminalId: nil, theme: theme)
        }
    }

    /// A direct neighbour: its tab's view opens in the background at the
    /// size it would have when shown, unless the terminal has a surface
    /// already; a page two away opens none (`OnePaneViews.warm`).
    private func warm(_ tid: String?) {
        guard !active, let tid, env.terminals.surface(tid) == nil, area.width > 100, area.height > 60 else { return }
        let cell = env.terminals.cellSize
        let s = PaneGeometry.phoneViewSize(tab.layout, paneId: paneId, width: area.width, height: area.height,
                                           cellWidth: cell.width, cellHeight: cell.height)
        let shown = PaneGeometry.phoneTerminalCells(width: area.width, height: area.height, cellWidth: cell.width, cellHeight: cell.height)
        env.terminals.warm(machineId: machineId, tabId: tab.id, paneId: paneId, slot: slot, cols: s.cols, rows: s.rows, theme: theme,
                           terminals: [tid: shown])
    }

    @ViewBuilder private func content(tid: String, session: TabTerminalSession?) -> some View {
        let terminals = env.terminals
        // A neighbour learns of a warmed surface through the pool's lists.
        let _ = active ? 0 : (terminals.pool?.hidden.count ?? 0) + (terminals.pool?.warming.count ?? 0)
        // A neighbour draws whatever surface the terminal has (a hidden or
        // warmed view's, or the kept one with its last screen).
        let shown = active
            ? (session?.phase == .open && session?.surfaceIds.contains(tid) == true) || terminals.isKept(tid)
            : terminals.surface(tid) != nil
        ZStack {
            // The host is always there (it measures the area); the surface once the view has it.
            TerminalPaneHost(surface: shown ? terminals.surface(tid) : nil, focusOnShow: active && focusOnShow, interactive: active,
                             onArea: { a in
                                 DispatchQueue.main.async {
                                     // A new area is reported once it has stayed (`LayoutRest`: the frames of a motion).
                                     if active, area != .zero, a != area { LayoutRest.shared.hold(.paneArea, for: LayoutRest.settle) }
                                     area = a
                                     if active { report(a) } else { warm(tid) }
                                 }
                             },
                             onKeyBar: { c in DispatchQueue.main.async { if active { caption = c } } },
                             linkOwner: TerminalLinkOwner(model: env.model, machineId: machineId))
            if !shown, !active {
                TerminalProgress(PL10n.t("terminal.connecting"))
            } else if !shown {
                switch session?.phase {
                case .ended(_, let message)?:
                    TerminalEnded(message: message.isEmpty ? nil : message) { session?.retry() }
                case .open?:
                    TerminalProgress(L10n.t("plate.waiting"))
                default:
                    TerminalProgress(PL10n.t("terminal.connecting"))
                }
            }
        }
    }

    /// The keyboard comes up with the terminal when the user asked for the
    /// terminal of a chat pane ("Open terminal", the Show Terminal menu):
    /// the design shows it with the key bar ready. A shell pane waits for a tap.
    private var focusOnShow: Bool {
        env.model.canToggleChat(machineId, paneId).isEnabled && env.model.paneMode(machineId, paneId) == .terminal
    }

    private func show(_ tid: String?) {
        env.terminals.owner = token
        env.terminals.display(machineId: machineId, tabId: tab.id, terminalId: tid, theme: theme)
        report(area)
    }

    /// The tab size for the pane area (`PaneGeometry.phoneViewSize`), and the
    /// shown terminal's own size, the whole area (`phoneTerminalCells`, for a
    /// view that sizes each terminal): open the view with them, or resize;
    /// the server pins what it decides. Only
    /// the area decides the size, never a grid seen earlier (correcting by an
    /// earlier grid counted a shortfall twice and pushed the bottom rows off screen):
    /// the shown pane gets at most the area, and Herdr's pane borders and
    /// scrollbar letterbox it, as on the Mac.
    private func report(_ size: CGSize) {
        guard size.width > 100, size.height > 60, let session = env.terminals.current,
              session.machineId == machineId, session.tabId == tab.id else { return }
        let cell = env.terminals.cellSize
        let s = PaneGeometry.phoneViewSize(tab.layout, paneId: paneId, width: size.width, height: size.height,
                                           cellWidth: cell.width, cellHeight: cell.height)
        env.terminals.lastReport = (size, cell, s.cols, s.rows)
        var own: [String: TerminalCells] = [:]
        if let tid = env.model.catalog.catalog(machineId)?.pane(paneId)?.terminalId {
            own[tid] = PaneGeometry.phoneTerminalCells(width: size.width, height: size.height, cellWidth: cell.width, cellHeight: cell.height)
        }
        switch session.phase {
        case .idle: session.open(cols: s.cols, rows: s.rows, terminals: own)
        case .open, .opening: session.resize(cols: s.cols, rows: s.rows, terminals: own)
        case .ended: break
        }
    }
}
#endif
