#if os(macOS)
import AppKit
import AppState
import DesignSystem
import PaneLayout
import SwiftUI

// Test Run (a developer window): the real shell of a second AppModel
// connected to `yahui-gateway testrun hub`, drawn exactly as the app's own
// window (screenshots are taken of it), and its controls in a panel under
// that window, outside it. The app's TestRunController (YahuiMac) runs the
// gateway and feeds the session; this file only draws it and sends the
// actions (AppState/TestRun.swift).

/// What the Test Run window shows and sends.
@MainActor @Observable public final class TestRunSession {
    /// The test hub's shell (its own model, in-memory storage, its own window identifier).
    public let shell: Shell
    public var menu = TestRunMenu()
    public var state: TestRunState?
    /// The message type chosen last: the timeline marks the points that cover it.
    public var chosenType: String?
    /// The last failed action or the end of the player's feed (shown until the next action).
    public var problem: String?
    /// The hub is up and the catalog read: the controls act.
    public var ready = false
    /// Runs an action (the controller's `ctl` calls).
    @ObservationIgnored public var perform: (TestRunAction) -> Void = { _ in }
    /// The controls' panel under the window (the controller closes it with the session).
    @ObservationIgnored public let controls = TestRunControlsPanel()

    public init(shell: Shell) { self.shell = shell }

    public func send(_ action: TestRunAction) {
        problem = nil
        if case .choose(let c) = action { chosenType = c.type }
        perform(action)
    }

    /// What a playback control (a bar button, a Test Run menu item) does now; nil: disabled.
    public func action(_ control: TestRunControl) -> TestRunAction? { ready ? state?.action(control) : nil }
}

public struct TestRunWindow: View {
    let session: TestRunSession

    public static let windowIdentifier = "yahui-testrun"
    public static let controlsIdentifier = "yahui-testrun-controls"

    public init(session: TestRunSession) { self.session = session }

    public var body: some View {
        // Nothing of Test Run's inside the window: its controls are a panel of their own.
        MainWindow(shell: session.shell)
            .background(TestRunControlsAnchor(session: session))
        // One machine, one workspace: shown as soon as it is listed.
        .onChange(of: session.shell.model.workspaceOrder, initial: true) { _, order in
            let model = session.shell.model
            if model.window.selectedWorkspace == nil, let first = order.first { model.select(workspace: first) }
        }
        // The Test Run menu acts on the key window's session.
        .focusedSceneValue(session)
    }
}

private enum Metrics {
    static let rowHeight: CGFloat = 38
    static let padding: CGFloat = 12
    static let spacing: CGFloat = 10
    static let trackHeight: CGFloat = 20
    static let trackInset: CGFloat = 6
    /// A wait point's mark on the track.
    static let waitMark: CGFloat = 11
    static let logRows = 3
    /// The forks under the track: a row (and a dot's cell) is `TestRunForks.cell` high.
    static let forkRow = CGFloat(TestRunForks.cell)
    static let forkTop: CGFloat = 2
    static let forkDot: CGFloat = 5
    static let forkActive: CGFloat = 7

    /// The middle of a fork row.
    static func forkY(_ row: Int) -> CGFloat { forkTop + (CGFloat(row) + 0.5) * forkRow }
}

private struct TestRunBar: View {
    let session: TestRunSession
    /// The scrubber's position while it is dragged.
    @State private var dragged: Int?
    /// The fork under the pointer.
    @State private var hovered: TestRunFork?

    private var state: TestRunState? { session.state }

    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            HStack(spacing: Metrics.spacing) {
                chooser
                controls
                Text(state?.position(at: dragged, fork: hovered) ?? "")
                    .monospacedDigit()
                    .lineLimit(1)
                Spacer(minLength: Metrics.spacing)
                if let problem = session.problem ?? state?.playbackError {
                    Label(problem, systemImage: "exclamationmark.triangle")
                        .foregroundStyle(.red)
                        .lineLimit(1)
                        .help(problem)
                } else if let s = state, s.waiting, let hint = s.hint {
                    Label(hint, systemImage: "hand.raised")
                        .foregroundStyle(Color.accentColor)
                        .lineLimit(1)
                        .help(s.expects.joined(separator: "\n"))
                }
            }
            .padding(.horizontal, Metrics.padding)
            .frame(height: Metrics.rowHeight)
            if let s = state, s.total > 0 {
                TestRunTrack(state: s, chosenType: session.chosenType, dragged: $dragged, hovered: $hovered) { session.send($0) }
                    .padding(.horizontal, Metrics.padding)
            }
            if let s = state, !s.log.isEmpty {
                TestRunLog(entries: s.recentLog(Metrics.logRows))
                    .padding(.horizontal, Metrics.padding)
            }
        }
        .padding(.vertical, 6)
        .disabled(!session.ready)
        .onChange(of: state?.recording) { hovered = nil }
    }

    private var chooser: some View {
        Menu {
            ForEach(session.menu.agents) { agent in
                Menu(agent.name) {
                    ForEach(agent.conversations) { item($0, systemImage: "play") }
                    if !agent.conversations.isEmpty && !agent.types.isEmpty { Divider() }
                    ForEach(agent.types) { item($0, systemImage: nil) }
                }
            }
        } label: {
            Label(state?.name ?? state?.recording ?? "", systemImage: "rectangle.stack")
        }
        .menuStyle(.borderlessButton)
        .fixedSize()
    }

    @ViewBuilder private func item(_ it: TestRunMenu.Item, systemImage: String?) -> some View {
        Button {
            if let c = it.choice { session.send(.choose(c)) }
        } label: {
            if let systemImage { Label(it.title, systemImage: systemImage) } else { Text(it.title) }
            if let d = it.detail { Text(d) }
        }
        .disabled(it.choice == nil)
        .help(it.detail ?? "")
    }

    private var controls: some View {
        // Icons with their names (the accessibility label; an image alone reads as its symbol's name).
        HStack(spacing: 2) {
            Button { session.send(.restart) } label: { Label("Restart", systemImage: "backward.end.fill") }
                .help("Restart")
            control(.stepBack, systemImage: "backward.frame.fill")
            control(.step, systemImage: "forward.frame.fill")
            control(.playPause, systemImage: state?.playing == true ? "pause.fill" : "play.fill")
            Menu {
                ForEach(TestRunAction.speeds, id: \.self) { v in
                    Button(TestRunAction.speedTitle(v)) { session.send(.speed(v)) }
                }
            } label: {
                Text(TestRunAction.speedTitle(state?.speed ?? 1)).monospacedDigit()
            }
            .menuStyle(.borderlessButton)
            .fixedSize()
            .help("Speed")
        }
        .labelStyle(.iconOnly)
        .buttonStyle(.borderless)
        .disabled(state?.recording == nil)
    }

    /// A playback control: its title (the accessibility label) and shortcut in the help; disabled while it does nothing.
    private func control(_ c: TestRunControl, systemImage: String) -> some View {
        let title = c.title(state)
        let action = session.action(c)
        return Button { if let action { session.send(action) } } label: { Label(title, systemImage: systemImage) }
            .help("\(title) (\(c.chord.display))")
            .disabled(action == nil)
    }
}

/// Where the controls' panel goes: under the tested window, as wide as it, `gap` below its bottom
/// edge. Where the screen has no room below, it is moved up into the visible frame (over the
/// window's bottom edge; a capture of the window alone still leaves it out); likewise sideways.
enum TestRunControlsPlacement {
    static let gap: CGFloat = 6

    static func frame(window: CGRect, height: CGFloat, visible: CGRect) -> CGRect {
        var f = CGRect(x: window.minX, y: window.minY - gap - height, width: window.width, height: height)
        if f.minY < visible.minY { f.origin.y = visible.minY }
        if f.maxX > visible.maxX { f.origin.x = visible.maxX - f.width }
        if f.minX < visible.minX { f.origin.x = visible.minX }
        return f
    }
}

/// The controls' panel: a child window of the tested window (it moves, hides and closes with it),
/// placed by `TestRunControlsPlacement`. It never becomes key, so the tested window keeps the
/// keyboard, the Test Run menu and its shortcuts while the panel's controls are clicked.
@MainActor public final class TestRunControlsPanel {
    private(set) var panel: NSPanel?
    private weak var parent: NSWindow?
    /// The bar's height (as laid out at the panel's width).
    private var height: CGFloat = Metrics.rowHeight + 12
    private var observers: [NSObjectProtocol] = []

    public init() {}

    func attach(to window: NSWindow, session: TestRunSession) {
        guard parent !== window else { return }
        close()
        parent = window
        let p = NSPanel(contentRect: .zero, styleMask: [.titled, .utilityWindow, .nonactivatingPanel],
                        backing: .buffered, defer: true)
        p.title = "Test Run"
        p.becomesKeyOnlyIfNeeded = true
        p.hidesOnDeactivate = false
        p.isReleasedWhenClosed = false
        p.isMovable = false
        p.identifier = NSUserInterfaceItemIdentifier(TestRunWindow.controlsIdentifier)
        let host = NSHostingView(rootView: TestRunControls(session: session) { [weak self] h in self?.resized(h) })
        // The panel's frame is set here only (no constraints from the content: see `TestRunForkLane`).
        host.sizingOptions = []
        p.contentView = host
        panel = p
        place()
        window.addChildWindow(p, ordered: .above)
        let nc = NotificationCenter.default
        for name in [NSWindow.didResizeNotification, NSWindow.didMoveNotification, NSWindow.didChangeScreenNotification,
                     NSWindow.didExitFullScreenNotification] {
            observers.append(nc.addObserver(forName: name, object: window, queue: .main) { [weak self] _ in
                MainActor.assumeIsolated { self?.place() }
            })
        }
    }

    public func close() {
        observers.forEach(NotificationCenter.default.removeObserver)
        observers = []
        if let p = panel {
            p.parent?.removeChildWindow(p)
            p.orderOut(nil)
        }
        panel = nil
        parent = nil
    }

    private func resized(_ h: CGFloat) {
        guard h > 0, h != height else { return }
        height = h
        place()
    }

    private func place() {
        guard let p = panel, let w = parent else { return }
        let visible = (w.screen ?? NSScreen.main)?.visibleFrame ?? w.frame
        let frameHeight = p.frameRect(forContentRect: NSRect(x: 0, y: 0, width: w.frame.width, height: ceil(height))).height
        let f = TestRunControlsPlacement.frame(window: w.frame, height: frameHeight, visible: visible)
        if p.frame != f { p.setFrame(f, display: true) }
    }
}

/// The panel's content: the bar at the panel's width, its height told to the panel.
private struct TestRunControls: View {
    let session: TestRunSession
    let resized: (CGFloat) -> Void

    var body: some View {
        TestRunBar(session: session)
            .fixedSize(horizontal: false, vertical: true)
            .onGeometryChange(for: CGFloat.self) { $0.size.height } action: { resized($0) }
            .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
    }
}

/// Gives the controls' panel the window this view is in (the tested window), once it has one.
private struct TestRunControlsAnchor: NSViewRepresentable {
    let session: TestRunSession

    func makeNSView(context: Context) -> AnchorView {
        let v = AnchorView()
        v.session = session
        return v
    }

    func updateNSView(_ view: AnchorView, context: Context) {
        view.session = session
        view.attach()
    }

    final class AnchorView: NSView {
        weak var session: TestRunSession?

        override func viewDidMoveToWindow() {
            super.viewDidMoveToWindow()
            attach()
        }

        func attach() {
            DispatchQueue.main.async { [weak self] in
                guard let self, let window = self.window, let session = self.session else { return }
                session.controls.attach(to: window, session: session)
            }
        }
    }
}

/// The timeline and the forks under it, as wide as the bar gives them.
struct TestRunTrack: View {
    let state: TestRunState
    let chosenType: String?
    @Binding var dragged: Int?
    @Binding var hovered: TestRunFork?
    let send: (TestRunAction) -> Void

    var body: some View {
        VStack(spacing: 0) {
            TestRunTimeline(state: state, chosenType: chosenType, dragged: $dragged) { send(.seek($0)) }
            TestRunForkLane(state: state, head: dragged ?? state.index, hovered: $hovered, send: send)
        }
    }
}

/// One mark per point (taller where playback waits, the accent where the
/// point covers the chosen type), the played part, the playhead. A click or a
/// drag seeks (on release).
private struct TestRunTimeline: View {
    let state: TestRunState
    let chosenType: String?
    @Binding var dragged: Int?
    let seek: (Int) -> Void

    var body: some View {
        GeometryReader { g in
            let width = max(0, g.size.width - 2 * Metrics.trackInset)
            let x = { (p: Int) -> CGFloat in Metrics.trackInset + CGFloat(TestRunScrub.x(position: p, width: Double(width), total: state.total)) }
            let at = { (location: CGFloat) -> Int in TestRunScrub.position(x: Double(location - Metrics.trackInset), width: Double(width), total: state.total) }
            let head = dragged ?? state.index
            ZStack(alignment: .leading) {
                Capsule().fill(.quaternary)
                    .frame(width: width, height: 3)
                    .offset(x: Metrics.trackInset)
                Capsule().fill(Color.accentColor.opacity(0.45))
                    .frame(width: max(0, x(head) - Metrics.trackInset), height: 3)
                    .offset(x: Metrics.trackInset)
                ForEach(0..<state.total, id: \.self) { i in
                    let mark = Self.mark(state.timeline.indices.contains(i) ? state.timeline[i] : nil, chosenType: chosenType)
                    Rectangle()
                        .fill(mark.covers ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.secondary))
                        .opacity(i < head ? 1 : 0.55)
                        .frame(width: mark.covers ? 3 : 1.5, height: mark.covers ? 14 : (mark.wait ? Metrics.waitMark : 6))
                        .offset(x: x(i + 1) - (mark.covers ? 1.5 : 0.75))
                }
                Circle().fill(Color.accentColor)
                    .frame(width: 9, height: 9)
                    .offset(x: x(head) - 4.5)
            }
            .frame(width: g.size.width, height: g.size.height)
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0)
                .onChanged { v in dragged = at(v.location.x) }
                .onEnded { v in
                    let p = at(v.location.x)
                    dragged = nil
                    if p != state.index { seek(p) }
                })
        }
        .frame(height: Metrics.trackHeight)
    }

    static func mark(_ point: TestRunPoint?, chosenType: String?) -> (wait: Bool, covers: Bool) {
        (point?.wait ?? false, chosenType.map { point?.covers.contains($0) ?? false } ?? false)
    }
}

/// The branches of the points that have them (`TestRunForks`): a dot per branch
/// on a stem from the point's mark; the branch the player is on larger and in
/// the accent; hollow where taking it needs the user's own message; dimmed
/// after the playhead. A click takes the branch (or goes to its point); the
/// pointer shows its name in the position text and its help.
///
/// The dots are placed for the width the lane is offered, in the same layout
/// pass (`TestRunForkLayout`), and its height follows that width. A width
/// measured after layout and given back as the lane's frame made the bar's
/// minimum width its own last width: in the window's split view every
/// constraint pass changed the column's minimum again, until AppKit raised
/// "more Update Constraints in Window passes than there are views" and the
/// app aborted.
private struct TestRunForkLane: View {
    let state: TestRunState
    let head: Int
    @Binding var hovered: TestRunFork?
    let send: (TestRunAction) -> Void

    var body: some View {
        let forks = TestRunForks.forks(state.timeline, total: state.total)
        if !forks.isEmpty {
            TestRunForkLayout(timeline: state.timeline, total: state.total) {
                ForEach(forks, id: \.self) { dot($0) }
            }
            .background(alignment: .topLeading) {
                TestRunForkStems(timeline: state.timeline, total: state.total).stroke(.tertiary, lineWidth: 1)
            }
        }
    }

    private func dot(_ fork: TestRunFork) -> some View {
        let active = state.fork == fork
        let lit = active || hovered == fork
        let style = lit ? AnyShapeStyle(Color.accentColor) : AnyShapeStyle(.secondary)
        let size = active ? Metrics.forkActive : Metrics.forkDot
        return Button {
            if let a = TestRunForks.action(fork, in: state) { send(a) }
        } label: {
            Group {
                if active || state.branch(fork)?.takes == true {
                    Circle().fill(style)
                } else {
                    Circle().strokeBorder(style, lineWidth: 1)
                }
            }
            .frame(width: size, height: size)
            .frame(width: Metrics.forkRow, height: Metrics.forkRow)
            .contentShape(Rectangle())
        }
        .buttonStyle(.plain)
        .opacity(active || fork.point < head ? 1 : 0.55)
        .help(TestRunForks.help(fork, in: state))
        .accessibilityLabel(state.name(of: fork) ?? "")
        .onHover { inside in
            if inside { hovered = fork } else if hovered == fork { hovered = nil }
        }
    }
}

/// The dots of `TestRunForks.forks` (its subviews, in that order) where
/// `TestRunForks.layout` puts them for the offered width (the track is inset
/// in it). Its width is the offer's; its height is the rows that width needs.
private struct TestRunForkLayout: Layout {
    let timeline: [TestRunPoint]
    let total: Int

    func sizeThatFits(proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) -> CGSize {
        let width = proposal.width ?? 0
        let rows = TestRunForks.rows(TestRunForks.layout(timeline, total: total, width: Double(width - 2 * Metrics.trackInset)))
        return CGSize(width: width, height: rows == 0 ? 0 : Metrics.forkTop + CGFloat(rows) * Metrics.forkRow)
    }

    func placeSubviews(in bounds: CGRect, proposal: ProposedViewSize, subviews: Subviews, cache: inout ()) {
        let marks = TestRunForks.layout(timeline, total: total, width: Double(bounds.width - 2 * Metrics.trackInset))
        let cell = ProposedViewSize(width: Metrics.forkRow, height: Metrics.forkRow)
        for (i, dot) in subviews.enumerated() {
            // A track too narrow for dots (the window's minimum width is far wider): at its corner.
            guard i < marks.count else { dot.place(at: bounds.origin, proposal: .zero); continue }
            dot.place(at: CGPoint(x: bounds.minX + Metrics.trackInset + CGFloat(marks[i].x), y: bounds.minY + Metrics.forkY(marks[i].row)),
                      anchor: .center, proposal: cell)
        }
    }
}

/// A stem down from each point's mark (on the track above the lane) to its
/// last row; a line along each row to its dots. Laid out like `TestRunForkLayout`.
private struct TestRunForkStems: Shape {
    let timeline: [TestRunPoint]
    let total: Int

    func path(in rect: CGRect) -> Path {
        let marks = TestRunForks.layout(timeline, total: total, width: Double(rect.width - 2 * Metrics.trackInset))
        let x = { (m: TestRunForks.Mark) in rect.minX + Metrics.trackInset + CGFloat(m.x) }
        let y = { (row: Int) in rect.minY + Metrics.forkY(row) }
        return Path { p in
            for ms in Dictionary(grouping: marks, by: \.fork.point).values {
                let x0 = ms.map(x).min() ?? 0
                p.move(to: CGPoint(x: x0, y: rect.minY + (Metrics.waitMark - Metrics.trackHeight) / 2))
                p.addLine(to: CGPoint(x: x0, y: y(ms.map(\.row).max() ?? 0)))
                for m in ms where m.column > 0 {
                    p.move(to: CGPoint(x: x0, y: y(m.row)))
                    p.addLine(to: CGPoint(x: x(m), y: y(m.row)))
                }
            }
        }
    }
}

/// The last inputs and how the recording reacted, newest last.
private struct TestRunLog: View {
    let entries: [TestRunState.LogEntry]

    var body: some View {
        VStack(alignment: .leading, spacing: 1) {
            ForEach(Array(entries.enumerated()), id: \.offset) { _, e in
                HStack(spacing: 6) {
                    Text(e.at).foregroundStyle(.secondary)
                    Text(e.input)
                    Image(systemName: "arrow.right").foregroundStyle(.tertiary)
                    Text(e.reaction).foregroundStyle(.secondary)
                }
                .lineLimit(1)
            }
        }
        .font(.caption.monospaced())
        .frame(maxWidth: .infinity, alignment: .leading)
    }
}

/// While the Test Run window (or a sheet of it) is key, the menu bar's
/// shortcuts would act on the main window's shell: those `TestRunKeys` does
/// not keep are swallowed before the menu bar sees them.
@MainActor public final class TestRunKeyGuard {
    private var monitor: Any?

    public init() {}

    public func install(windowId: String) {
        guard monitor == nil else { return }
        monitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { event in
            guard let chord = KeyChord(event: event) else { return event }
            let swallow = MainActor.assumeIsolated { () -> Bool in
                guard let w = event.window, (w.sheetParent ?? w).identifier?.rawValue == windowId,
                      let menu = NSApp.mainMenu else { return false }
                return TestRunKeys.swallows(chord, menu: Self.chords(in: menu))
            }
            return swallow ? nil : event
        }
    }

    public func uninstall() {
        if let monitor { NSEvent.removeMonitor(monitor) }
        monitor = nil
    }

    /// The chords of every item of `menu` and its submenus.
    static func chords(in menu: NSMenu) -> Set<KeyChord> {
        var out = Set<KeyChord>()
        func visit(_ m: NSMenu) {
            for item in m.items {
                if let sub = item.submenu { visit(sub) } else if let c = chord(of: item) { out.insert(c) }
            }
        }
        visit(menu)
        return out
    }

    /// The chord a menu item's key equivalent stands for (an uppercase key implies ⇧).
    static func chord(of item: NSMenuItem) -> KeyChord? {
        guard !item.keyEquivalent.isEmpty else { return nil }
        var mods: KeyChord.Modifiers = []
        let f = item.keyEquivalentModifierMask
        if f.contains(.control) { mods.insert(.control) }
        if f.contains(.option) { mods.insert(.option) }
        if f.contains(.shift) { mods.insert(.shift) }
        if f.contains(.command) { mods.insert(.command) }
        var key = item.keyEquivalent
        if key != key.lowercased() { mods.insert(.shift); key = key.lowercased() }
        if let s = KeyChord.Special.allCases.first(where: { String(KeyChord($0).keyEquivalent.character) == key }) {
            return KeyChord(s, mods)
        }
        return KeyChord(key, mods)
    }
}
#endif
