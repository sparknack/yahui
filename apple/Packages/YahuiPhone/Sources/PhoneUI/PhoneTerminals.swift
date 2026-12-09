#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import Observation
import PhoneState
import SwiftUI
import TerminalKit
import TerminalSession
import UIKit

/// The iPhone/iPad app's terminals: the Ghostty runtime (made on first
/// use), the session surfaces and the session pool, the same shared objects
/// the Mac's `Shell` owns (TerminalKit, TerminalSession). The pane screen
/// shows one tab's view; leaving it, or the app going to the background,
/// hides that view (kept connected) or closes it, as the Mac does for a
/// hidden window.
@MainActor @Observable public final class PhoneTerminals {
    @ObservationIgnored private let model: AppModel
    @ObservationIgnored private var made: (runtime: GhosttyRuntime, surfaces: SurfaceRegistry, pool: TerminalSessionPool)?
    @ObservationIgnored private var appliedConfig: String?
    @ObservationIgnored private var keptFor: ObjectIdentifier?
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
    public var pool: TerminalSessionPool? { parts?.pool }

    private var parts: (runtime: GhosttyRuntime, surfaces: SurfaceRegistry, pool: TerminalSessionPool)? {
        if let made { return made }
        guard !failed else { return nil }
        do {
            let runtime = try GhosttyRuntime()
            let surfaces = SurfaceRegistry(runtime: runtime)
            surfaces.keep = 8
            let pool = TerminalSessionPool(makeSurface: surfaces.factory)
            pool.maxHidden = 4
            pool.onNotice = { [weak model] title, message in model?.commands.notice(title, message) }
            surfaces.onFocus = { [weak pool] _ in pool?.current?.setFocused(true) }
            // Latency traces: the views carry the trace of the pane they open for and say when it is drawn;
            // a pane whose page or kept session shows it already waits for nothing (`pane.open` ends `cached`).
            pool.follow(model.traces)
            model.traces.isDrawn = { [weak model, weak pool] m, p in
                guard let model else { return false }
                if model.paneMode(m, p) == .chat {
                    return ChatViewRegistry.shared.existing(machineId: m, paneId: p, model: model)?.firstContentMs != nil
                }
                guard let pane = model.catalog.catalog(m)?.pane(p), let tid = pane.terminalId else { return false }
                return pool?.drawn(machineId: m, tabId: pane.tabId, terminalId: tid) ?? false
            }
            made = (runtime, surfaces, pool)
            return made
        } catch {
            failed = true
            return nil
        }
    }

    /// Shows one tab's terminal view (the pane screen shows a terminal), or
    /// none (nil: the screen left, the app went to the background).
    @discardableResult
    func display(machineId: String?, tabId: String?, terminalId: String?, theme: Theme) -> TabTerminalSession? {
        guard let parts else { return nil }
        let cid = model.client.map { ObjectIdentifier($0) }
        if cid != keptFor {
            parts.pool.closeAll()
            parts.surfaces.dropKept()
            keptFor = cid
        }
        apply(theme)
        let readOnly = machineId.flatMap { model.connection.machine($0) }?.readOnly == true
        let before = parts.pool.current
        let s = parts.pool.display(client: readOnly ? nil : model.client, machineId: machineId, tabId: tabId)
        if let s, s !== before, let themeValue { s.setTheme(themeValue) }
        s?.focusTerminal(terminalId)
        return s
    }

    /// The app theme or Settings › Terminal: Ghostty's config and rendered views follow.
    func apply(_ theme: Theme) {
        guard let runtime = parts?.runtime else { return }
        let prefs = model.terminalSettings.value
        ProgramClipboard.shared.allowed = prefs.allowClipboardWrite
        if ProgramClipboard.shared.write == nil { ProgramClipboard.shared.write = { UIPasteboard.general.string = $0 } }
        let v = TerminalTheme.value(for: theme, prefs: prefs)
        let text = TerminalTheme.configText(for: theme, prefs: prefs)
        guard v != themeValue || text != appliedConfig else { return }
        themeValue = v
        appliedConfig = text
        runtime.updateConfig(text)
        parts?.pool.current?.setTheme(v)
    }

    /// Opens a neighbouring tab's view in the background (the tab pager
    /// draws its real terminal during a drag), hidden once open.
    func warm(machineId: String, tabId: String, cols: Int, rows: Int) {
        guard let parts, model.connection.machine(machineId)?.readOnly != true else { return }
        parts.pool.warm(client: model.client, machineId: machineId, tabId: tabId, cols: cols, rows: rows)
    }

    /// The tab left the pager (quick swipes moved past it): its view stops opening, if it still does.
    func cancelWarm(machineId: String, tabId: String) {
        made?.pool.cancelWarm(machineId: machineId, tabId: tabId)
    }

    /// A neighbour's surface is drawn while the pager moves and occluded
    /// again after; never the shown tab's own (it is drawn anyway).
    func preview(_ terminalId: String, _ on: Bool) {
        guard let s = surface(terminalId) else { return }
        if let c = pool?.current, !c.hidden, c.surfaceIds.contains(terminalId) { return }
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
/// read-only device.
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
        let session = terminals.pool?.current
        ZStack(alignment: .bottom) {
            theme.color(.terminalBackground).ignoresSafeArea(edges: .bottom)
            if readOnly {
                placeholder("eye", L10n.t("plate.readOnly"), L10n.t("plate.readOnlyMessage", model.connection.machine(machineId)?.label ?? ""))
            } else if terminals.failed || tid == nil {
                placeholder("exclamationmark.triangle", L10n.t("plate.openFailed"), nil)
            } else if let tid {
                content(tid: tid, session: session)
            }
            if let caption {
                Text(caption).font(.footnote.weight(.semibold))
                    .padding(.horizontal, 14).padding(.vertical, 6)
                    .glassEffect(.regular, in: Capsule())
                    .padding(.bottom, 8)
                    .accessibilityIdentifier("terminal.combo")
            }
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

    /// A neighbour: its tab's view opens in the background at the size it
    /// would have when shown, unless the terminal has a surface already.
    private func warm(_ tid: String?) {
        guard !active, let tid, env.terminals.surface(tid) == nil, area.width > 100, area.height > 60 else { return }
        let cell = env.terminals.cellSize
        let s = PaneGeometry.phoneViewSize(tab.layout, paneId: paneId, width: area.width, height: area.height,
                                           cellWidth: cell.width, cellHeight: cell.height)
        env.terminals.warm(machineId: machineId, tabId: tab.id, cols: s.cols, rows: s.rows)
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
                                     area = a
                                     if active { report(a) } else { warm(tid) }
                                 }
                             },
                             onKeyBar: { c in DispatchQueue.main.async { if active { caption = c } } })
            if !shown, !active {
                progress(PL10n.t("terminal.connecting"))
            } else if !shown {
                switch session?.phase {
                case .ended(_, let message)?:
                    VStack(spacing: 10) {
                        placeholder("exclamationmark.triangle", L10n.t("plate.ended"), message.isEmpty ? nil : message)
                        Button(L10n.t("plate.retry")) { session?.retry() }
                            .buttonStyle(.glass)
                            .accessibilityIdentifier("terminal.retry")
                    }
                case .open?:
                    progress(L10n.t("plate.waiting"))
                default:
                    progress(PL10n.t("terminal.connecting"))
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

    /// The tab size for the pane area (`PaneGeometry.phoneViewSize`): open
    /// the view with it, or resize; the server pins what it decides. Only
    /// the area decides the size, never a grid seen earlier (correcting by an
    /// earlier grid counted a shortfall twice and pushed the bottom rows off screen):
    /// the shown pane gets at most the area, and Herdr's pane borders and
    /// scrollbar letterbox it, as on the Mac.
    private func report(_ size: CGSize) {
        guard size.width > 100, size.height > 60, let session = env.terminals.pool?.current,
              session.machineId == machineId, session.tabId == tab.id else { return }
        let cell = env.terminals.cellSize
        let s = PaneGeometry.phoneViewSize(tab.layout, paneId: paneId, width: size.width, height: size.height,
                                           cellWidth: cell.width, cellHeight: cell.height)
        env.terminals.lastReport = (size, cell, s.cols, s.rows)
        switch session.phase {
        case .idle: session.open(cols: s.cols, rows: s.rows)
        case .open, .opening: session.resize(cols: s.cols, rows: s.rows)
        case .ended: break
        }
    }

    private func placeholder(_ symbol: String, _ title: String, _ message: String?) -> some View {
        VStack(spacing: 10) {
            Image(systemName: symbol).font(.system(size: 30)).foregroundStyle(theme.color(.secondary))
            Text(title).font(.headline).multilineTextAlignment(.center)
            if let message { Text(message).font(.subheadline).foregroundStyle(.secondary).multilineTextAlignment(.center) }
        }
        .padding(.horizontal, 32)
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityIdentifier("terminal.placeholder")
    }

    private func progress(_ title: String) -> some View {
        VStack(spacing: 10) {
            ProgressView()
            Text(title).font(.subheadline).foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .accessibilityIdentifier("terminal.connecting")
    }
}
#endif
