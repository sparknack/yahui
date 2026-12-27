#if os(iOS)
import AppState
import DesignSystem
import PaneLayout
import PhoneState
import SwiftUI
import TerminalKit
import TerminalSession
import UIKit

/// The peek on iPhone and iPad (`AppModel.peek`, a tap on a live unplaced terminal's Home row): the terminal live
/// in a sheet over whatever is shown, taking input, while no layout changes anywhere. Its title is the terminal's
/// name; ✕ closes it, and so does the system's swipe down, which follows the finger and lets the sheet go back;
/// Open in New Tab places it (`AppModel.openInNewTab`), and the app follows to the new tab. The terminal is its
/// own view of one terminal (`TabTerminalSession(terminalId:)`), drawn the touch plates' terminal inset in from
/// each side of the sheet (`PaneGrid.terminalInset`) and sized to that inset area (`PeekSizing`). Its terminal placed or ended elsewhere, the sheet goes.
struct TerminalPeekHost: ViewModifier {
    let env: PhoneEnvironment

    func body(content: Content) -> some View {
        let model = env.model
        content
            .sheet(item: Binding(get: { model.peekedTerminal != nil ? model.peek.map(PeekItem.init) : nil },
                                 set: { if $0 == nil { model.closePeek() } })) { item in
                TerminalPeekSheet(env: env, peek: item.peek)
            }
            .onChange(of: model.peekedTerminal == nil) { _, gone in if gone, model.peek != nil { model.closePeek() } }
    }

    struct PeekItem: Identifiable {
        let peek: TerminalPeek
        var id: String { "\(peek.machineId)/\(peek.terminalId)" }
    }
}

struct TerminalPeekSheet: View {
    let env: PhoneEnvironment
    let peek: TerminalPeek
    @State private var session: TabTerminalSession?
    @State private var sizing = PeekSizing(side: PaneGrid.terminalInset)
    @State private var caption: String?
    @Environment(\.theme) private var theme

    var body: some View {
        let model = env.model
        let (m, t) = (peek.machineId, peek.terminalId)
        let label = model.catalog.catalog(m)?.terminal(t)?.label ?? ""
        let place = model.canOpenInNewTab(terminalId: t, machineId: m)
        NavigationStack {
            ZStack(alignment: .bottom) {
                theme.color(.terminalBackground).ignoresSafeArea(edges: .bottom)
                if model.connection.machine(m)?.readOnly == true {
                    TerminalPlaceholder(symbol: "eye", title: L10n.t("plate.readOnly"),
                                        message: L10n.t("plate.readOnlyMessage", model.machineName(m)))
                } else if env.terminals.failed {
                    TerminalPlaceholder(symbol: "exclamationmark.triangle", title: L10n.t("plate.openFailed"), message: nil)
                } else {
                    terminal
                }
                TerminalCaption(caption)
            }
            .navigationTitle(label.isEmpty ? L10n.t("common.untitled") : label)
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button { model.closePeek() } label: { Image(systemName: "xmark") }
                        .accessibilityLabel(L10n.t("peek.close"))
                        .accessibilityIdentifier("peek.close")
                }
                ToolbarItem(placement: .confirmationAction) {
                    if !place.isHidden {
                        Button(L10n.t("menu.terminal.openInNewTab")) { Task { await model.openInNewTab(terminalId: t, machineId: m) } }
                            .disabled(!place.isEnabled)
                            .accessibilityHint(place.reason ?? "")
                            .accessibilityIdentifier("peek.openInNewTab")
                    }
                }
            }
        }
        // The sheet's motions: its presentation, and a finger's pull that may take it down.
        .background(SheetMotionProbe(began: { sizing.began() }, ended: { give(sizing.ended(cell: env.terminals.cellSize)) })
            .frame(width: 0, height: 0).accessibilityHidden(true))
        .presentationDetents([.large])
        .presentationDragIndicator(.visible)
        .accessibilityIdentifier("peek")
        .onChange(of: theme.id) { _, _ in
            env.terminals.apply(theme)
            session?.setTheme(env.terminals.value(theme))
        }
        .onDisappear {
            session?.close()
            session = nil
        }
    }

    @ViewBuilder private var terminal: some View {
        let terminals = env.terminals
        let tid = peek.terminalId
        let shown = session?.phase == .open && session?.surfaceIds.contains(tid) == true
        ZStack {
            // The host is always there; the surface once the view has it.
            TerminalPaneHost(surface: shown ? terminals.surface(tid) : nil, focusOnShow: false, interactive: true,
                             onArea: { _ in },
                             onKeyBar: { c in DispatchQueue.main.async { caption = c } },
                             linkOwner: TerminalLinkOwner(model: env.model, machineId: peek.machineId))
                .padding(.horizontal, CGFloat(sizing.side))
            if !shown {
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
        // The content area; `PeekSizing` takes the inset off.
        .onGeometryChange(for: CGSize.self) { $0.size } action: { a in give(sizing.measured(a, cell: terminals.cellSize)) }
        .accessibilityIdentifier("peek.terminal")
    }

    /// The size `PeekSizing` gives: the view opens at it, or resizes (it waits for the layout's rest itself).
    private func give(_ cells: TerminalCells?) {
        guard let cells, let s = session ?? makeSession() else { return }
        switch s.phase {
        case .idle: s.open(cols: cells.cols, rows: cells.rows)
        case .open, .opening: s.resize(cols: cells.cols, rows: cells.rows)
        case .ended: break
        }
    }

    /// The view of the one terminal, on the app's surfaces (not the pane screens' pool).
    private func makeSession() -> TabTerminalSession? {
        guard let client = env.model.client, env.model.connection.machine(peek.machineId)?.readOnly != true,
              let surfaces = env.terminals.surfaces else { return nil }
        env.terminals.apply(theme)
        let s = TabTerminalSession(client: client, machineId: peek.machineId, terminalId: peek.terminalId, theme: env.terminals.value(theme),
                                   makeSurface: surfaces.factory)
        s.focusTerminal(peek.terminalId)
        session = s
        return s
    }
}

/// When the sheet it is in starts and stops moving, from UIKit's appearance calls of the sheet's content: they come
/// at the start and the end of its presentation, when a finger starts to take it down, and when the finger lets it
/// go back (appeared again).
struct SheetMotionProbe: UIViewControllerRepresentable {
    let began: () -> Void
    let ended: () -> Void

    func makeUIViewController(context: Context) -> Probe { Probe() }

    func updateUIViewController(_ vc: Probe, context: Context) {
        vc.began = began
        vc.ended = ended
    }

    final class Probe: UIViewController {
        var began: () -> Void = {}
        var ended: () -> Void = {}

        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            began()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            ended()
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            began()
        }
    }
}
#endif
