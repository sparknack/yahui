#if os(macOS)
import AppKit
import AppState
import DesignSystem
import SharedUI
import SwiftUI
import TerminalKit
import TerminalSession

/// A live unplaced terminal over the pane area (`AppModel.peek`): its own view of the terminal
/// (`TabTerminalSession(terminalId:)`), sized by the overlay's content and taking the keyboard; nothing
/// under it changes. Open in New Tab places it; the close control and a click outside end the peek; Esc
/// is the terminal's. The view closes with the overlay. The open and every resize go at rest: the
/// overlay's appear animation holds the layout, and a new content size waits until it has stayed. The
/// view has the window's terminal theme: it opens with it and takes each change.
public struct TerminalPeekOverlay: View {
    let model: AppModel
    let terminal: TerminalInfo
    let machineId: String
    let surfaces: SurfaceRegistry
    @State private var session: TabTerminalSession?
    @State private var content: CGSize?
    @State private var shown = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// The share of the pane area the overlay takes, each way.
    static let share: CGFloat = 0.8
    static let bar: CGFloat = 34
    static let appear = Spring(duration: 0.2, bounce: 0)

    public init(model: AppModel, terminal: TerminalInfo, machineId: String, surfaces: SurfaceRegistry) {
        self.model = model
        self.terminal = terminal
        self.machineId = machineId
        self.surfaces = surfaces
    }

    public var body: some View {
        GeometryReader { area in
            ZStack {
                Color.black.opacity(0.12)
                    .contentShape(Rectangle())
                    .onTapGesture { model.closePeek() }
                    .debugFrame("peek-outside")
                panel
                    .frame(width: area.size.width * Self.share, height: area.size.height * Self.share)
                    .scaleEffect(shown ? 1 : 0.97)
                    .opacity(shown ? 1 : 0)
            }
        }
        .onAppear(perform: start)
        .onChange(of: terminalTheme) { _, v in session?.setTheme(v) }
        .onDisappear {
            session?.close()
            session = nil
        }
    }

    private var panel: some View {
        VStack(spacing: 0) {
            HStack(spacing: 8) {
                Spacer(minLength: 0)
                let a = model.canOpenInNewTab(terminalId: terminal.id, machineId: machineId)
                if !a.isHidden {
                    Button(L10n.t("menu.terminal.openInNewTab")) {
                        Task { await model.openInNewTab(terminalId: terminal.id, machineId: machineId) }
                    }
                    .disabled(!a.isEnabled)
                    .help(a.reason ?? "")
                    .debugFrame("peek-open-in-new-tab")
                }
                Button { model.closePeek() } label: { Image(systemName: "xmark") }
                    .buttonStyle(.borderless)
                    .accessibilityLabel(L10n.t("peek.close"))
                    .help(L10n.t("peek.close"))
                    .debugFrame("peek-close")
            }
            .padding(.horizontal, 10)
            .frame(height: Self.bar)
            terminalContent
                .onGeometryChange(for: CGSize.self) { $0.size } action: { s in
                    content = s
                    LayoutRest.shared.areaChanged()
                    session?.fit(area: s, cell: surfaces.runtime.cellSize)
                }
                .padding([.horizontal, .bottom], PaneGrid.contentInset)
        }
        .background(RoundedRectangle(cornerRadius: DesignTokens.Radius.plate).fill(theme.color(.terminalBackground)))
        .overlay(RoundedRectangle(cornerRadius: DesignTokens.Radius.plate).strokeBorder(theme.color(.nativeSeparator)))
        .clipShape(RoundedRectangle(cornerRadius: DesignTokens.Radius.plate))
        .shadow(radius: 18)
        // A click on the panel is not a click outside.
        .contentShape(Rectangle())
        .onTapGesture {}
        .debugFrame("peek")
    }

    @ViewBuilder private var terminalContent: some View {
        if case .ended(_, let message)? = session?.phase {
            Text(message).foregroundStyle(theme.color(.nativeSecondary)).frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            // Read from the session: its surface comes once its view opens.
            let surface = session.flatMap { $0.surfaceIds.contains(terminal.id) ? $0.surface(terminal.id) as? HostedSurface : nil }
            PeekTerminalContent(surface: surface)
                .debugFrame("peek-terminal:\(terminal.id)")
        }
    }

    /// The terminal theme the window's tab views have (the app theme with Settings › Terminal).
    private var terminalTheme: TerminalThemeValue { TerminalTheme.value(for: theme, prefs: model.terminalSettings.value) }

    private func start() {
        guard session == nil, let client = model.client else { return }
        let s = TabTerminalSession(client: client, machineId: machineId, terminalId: terminal.id, theme: terminalTheme,
                                   makeSurface: surfaces.factory)
        s.rest = LayoutRest.shared
        session = s
        // The appear animation holds the layout: the view opens at the size the overlay comes to rest at.
        LayoutRest.shared.hold(.popup, settling: reduceMotion ? nil : Self.appear)
        withAnimation(reduceMotion ? nil : .spring(Self.appear)) { shown = true }
        if let content { s.fit(area: content, cell: surfaces.runtime.cellSize) }
    }
}

/// The peek's terminal: the surface hosted as a plate hosts it (`SurfaceContainerView`). It takes the
/// keyboard when it comes (the click that opened the peek was the sidebar's), and a click in it.
private struct PeekTerminalContent: NSViewRepresentable {
    let surface: HostedSurface?

    func makeNSView(context: Context) -> SurfaceContainerView { SurfaceContainerView(frame: .zero) }

    func updateNSView(_ view: SurfaceContainerView, context: Context) {
        let had = view.hosted
        view.host(surface)
        guard let s = surface, s !== had else { return }
        DispatchQueue.main.async { [weak view] in
            guard let w = view?.window, s.view.window === w else { return }
            w.makeFirstResponder(s.view)
        }
    }

    static func dismantleNSView(_ view: SurfaceContainerView, coordinator: ()) { view.host(nil) }
}
#endif
