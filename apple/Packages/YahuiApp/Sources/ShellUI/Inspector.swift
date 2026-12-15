import AppState
import ChatHost
import DesignSystem
import Observation
import PaneLayout
#if os(iOS)
import QuartzCore
#endif
import SwiftUI
import TerminalSession

/// The inspector column: Info · Files · Changes; Directory and Branch offer Copy on hover (on touch, always).
/// Unknown values are left out. Ported from the old app's Inspector / InspectorInfo.
///
/// On the Mac the panel is the column's own: the system draws the inspector column as a glass
/// panel from the window's top to its bottom, and the content fills it, nothing of ours drawn over
/// it (a plate inside it showed a second edge). On touch it is the content of Yahui's own panel
/// (`InspectorPanelOverlay`), the same as a column and sliding over the plates. Its header is one
/// row on the tab row's line: Info · Files · Changes in a Liquid Glass tab group, then Hide
/// Inspector, the round glass button the tab bar shows as Show Inspector at the same place while
/// the inspector is hidden. The tab content sits under the header.
///
/// On the Mac the panel reaches under the titlebar and the header is its top strip, which also
/// moves the window (`PanelTopStrip`). On touch there is no titlebar: the header is the first row
/// of the panel inside the safe area (below the status bar), and the content follows it.
struct InspectorView: View {
    let shell: Shell
    @Environment(\.theme) private var theme
    #if os(iOS)
    /// Counts the moments Info's account usage changes its words (`PaneAccountUsage.nextTick`), so it draws again then.
    @State private var usageTick = 0
    #endif

    private var model: AppModel { shell.model }

    var body: some View {
        let _ = PerfProbe.count("InspectorView")
        #if os(macOS)
        content
            // Below the titlebar, not under it: windowed the safe area keeps the content under the
            // strip; in full screen (no titlebar) the strip's height does.
            .padding(.top, shell.windowFullScreen ? DesignTokens.Layout.macSidebarInset + DesignTokens.Layout.macTabCapsuleHeight : 0)
            .modifier(PanelTopStrip(shell: shell, id: "inspector-drag-strip", alignment: .topTrailing) {
                // SwiftUI buttons above the strip's drag area take their clicks in the title bar's band
                // (the old AppKit segmented control there did not: AppKit's titlebar took them).
                header
                    // The strip adds the trailing inset outside the row, like the tab bar's padding around its glass.
                    .padding(.leading, DesignTokens.Layout.macSidebarInset)
            })
            .debugFrame("inspector")
            // The hidden column keeps these views: none of them reports a frame then.
            .debugFramesHidden(!model.window.inspectorVisible)
        #else
        VStack(spacing: 0) {
            // The tab row's top inset and height, so the header lines up with the tab capsule.
            header
                .padding([.top, .horizontal], DesignTokens.Layout.macSidebarInset)
            content
        }
        .debugFrame("inspector")
        #endif
    }

    /// Info · Files · Changes and Hide Inspector.
    private var header: some View {
        // The Changes tab's count: the uncommitted files (none shown at 0, even when the branch has changes).
        let count = shell.changes?.status.map { Int($0.counts.uncommitted) } ?? 0
        let hide = L10n.t("menu.hideInspector")
        return GlassEffectContainer(spacing: DesignTokens.Layout.macTabbarSpacing) {
            HStack(spacing: DesignTokens.Layout.macTabbarSpacing) {
                InspectorTabGroup(selected: model.filePanel.sidebarTab, changes: count) {
                    model.filePanel.sidebarTab = $0; shell.syncFiles()
                }
                RoundGlassButton(systemImage: "sidebar.right", label: hide, id: "inspector-hide") {
                    model.window.inspectorVisible = false
                }
                .help([hide, model.shortcuts.chord(.toggleInspector)?.display].compactMap { $0 }.joined(separator: " "))
            }
        }
        // The row's frame is the tab group and Hide Inspector, not the insets around them.
        .debugFrame("inspector-tabs")
    }

    /// Info · Files · Changes (the file panel's narrow width; docs/01-overview/01.04, 01.05).
    private var content: some View {
        VStack(spacing: 0) {
            switch model.filePanel.sidebarTab {
            case .files: FileTreePane(shell: shell)
            case .changes: ChangesPane(shell: shell)
            case .info: info
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .top)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("inspector.content")
    }

    @ViewBuilder private var info: some View {
        if let tab = model.displayedTab, let c = model.displayedCatalog {
            let paneId = model.window.focusedPane(in: tab)
            let pane = paneId.flatMap { c.pane($0) }
            let term = pane?.terminalId.flatMap { c.terminal($0) }
            // A muted pane keeps its state's words here.
            let mark = StatusMark.pane(term)
            let m = model.window.selectedWorkspace?.machineId ?? ""
            #if os(iOS)
            let _ = usageTick
            let now = Date()
            // The session's own windows (`info.rate_limits`): the focused pane's chat page passes them in its composer
            // state, which is observed, so Info follows it. No pane: no agent, the list alone.
            let link = paneId.flatMap { ChatViewRegistry.shared.existing(machineId: m, paneId: $0, model: model)?.composerLink }
            let session = link?.stateJSON.flatMap(ComposerBox.decode)?.sessionWindows ?? []
            let usage = model.paneAccountUsage(machineId: m, paneId: paneId ?? "", session: session, now: now)
            // A chat pane whose page is made in this same update (the registry is not observed): read once more after it.
            let pageDue = link == nil && paneId.map { model.paneMode(m, $0) == .chat } == true ? paneId : nil
            let redraw = InfoUsageRedraw(tick: usage.nextTick(after: now), pageDue: pageDue)
            #endif
            Form {
                Section(L10n.t("inspector.pane")) {
                    InspectorRow(L10n.t("inspector.title"), value: pane?.title ?? term?.label)
                    InspectorRow(L10n.t("inspector.agent"), value: term?.agentName ?? term?.agentKind.map { L10n.agentName($0) })
                    InspectorRow(L10n.t("inspector.status"), value: [mark?.text, term?.statusReason].compactMap { $0 }.joined(separator: " · "))
                    // Shown under ~ like the plate header; Copy copies the full path.
                    InspectorRow(L10n.t("inspector.directory"), value: term?.cwd.map { model.displayPath($0, machineId: m) },
                                 copyValue: term?.cwd)
                }
                Section(L10n.t("inspector.location")) {
                    InspectorRow(L10n.t("inspector.machine"), value: model.selectedMachine.map { model.machineName($0.id) })
                    InspectorRow(L10n.t("inspector.runtime"), value: model.selectedRuntime?.displayName)
                    InspectorRow(L10n.t("inspector.workspace"), value: model.selectedWorkspace?.label)
                    InspectorRow(L10n.t("inspector.branch"), value: model.selectedWorkspace?.branch, copyable: true)
                    InspectorRow(L10n.t("inspector.tab"), value: tab.label)
                }
                #if os(iOS)
                // Touch only: the Mac shows account usage in the sidebar footer's meters.
                InfoAccountUsage(cards: AccountUsageRules.infoCards(usage))
                #endif
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .font(.yahui(.macBody))
            .modifier(InfoRows(height: InspectorRows.height(model.preferences.rowDensity)))
            #if os(iOS)
            .task(id: redraw) {
                if redraw.pageDue != nil { usageTick &+= 1 }
                // A moment late, so the next reading of the clock is past the tick.
                guard let tick = redraw.tick else { return }
                try? await Task.sleep(for: .seconds(max(0, tick.timeIntervalSinceNow) + 0.05))
                if !Task.isCancelled { usageTick &+= 1 }
            }
            #endif
        } else if let row = model.selectedRow, let m = row.machineId, model.catalog.catalog(m) == nil,
                  model.connection.machines.first(where: { $0.id == m })?.reachable != true {
            // Inspector empty states (overview): nothing cached for an offline machine.
            InspectorEmptyLine(text: L10n.t("inspector.empty.machineOffline", model.machineName(m)))
        } else if let row = model.selectedRow {
            let ws = row.kind == .workspace ? model.selectedWorkspace : nil
            let m = row.machineId ?? ""
            Form {
                Section(L10n.t("inspector.kind.\(row.kind.rawValue)")) {
                    InspectorRow(L10n.t("inspector.name"), value: row.title)
                    if ws != nil {
                        // A workspace (project) selection: Name, Machine, Branch, Directory, Catalog.
                        InspectorRow(L10n.t("inspector.machine"), value: model.selectedMachine.map { model.machineName($0.id) })
                        InspectorRow(L10n.t("inspector.branch"), value: ws?.branch, copyable: true)
                        let dir = ws?.checkoutPath ?? ws?.folder
                        InspectorRow(L10n.t("inspector.directory"), value: dir.map { model.displayPath($0, machineId: m) }, copyValue: dir)
                        InspectorRow(L10n.t("inspector.catalog"),
                                     value: L10n.t(model.catalog.catalog(m)?.stale == true ? "inspector.catalogUpdating" : "inspector.catalogCurrent"))
                    } else {
                        InspectorRow(L10n.t("inspector.backend"), value: row.backend)
                        InspectorRow(L10n.t("inspector.state"), value: row.upgradeRequired ? L10n.t("inspector.needsUpgrade")
                                     : !row.reachable ? L10n.t("inspector.offline") : row.stale ? L10n.t("inspector.catalogUpdating") : nil)
                    }
                }
            }
            .formStyle(.grouped)
            .scrollContentBackground(.hidden)
            .font(.yahui(.macBody))
            .modifier(InfoRows(height: InspectorRows.height(model.preferences.rowDensity)))
        } else {
            InspectorEmptyLine(text: L10n.t("inspector.empty.noPane"))
        }
    }
}

#if os(iOS)
/// When Info's Account Usage is drawn again: at the next countdown tick, and once more when the focused chat pane's
/// page was not there yet (`pageDue`: that pane).
private struct InfoUsageRedraw: Equatable {
    var tick: Date?
    var pageDue: String?
}

/// Touch: Info's Account Usage (`AccountUsageRules.infoCards`), one card per reading, the first headed Account Usage;
/// nothing when there is nothing to show. The Mac's Info has none (its sidebar footer's meters show account usage).
private struct InfoAccountUsage: View {
    let cards: [InfoUsageCard]

    var body: some View {
        ForEach(cards) { card in
            if card.id == cards.first?.id {
                Section(L10n.t("accountUsage.title")) { rows(card) }
            } else {
                Section { rows(card) }
            }
        }
    }

    private func rows(_ card: InfoUsageCard) -> some View {
        ForEach(card.rows) { InfoUsageRowView(row: $0) }
    }
}

/// A row of Info's Account Usage at the tab's one height, as `InspectorRow`: the title on the left (a card's first row
/// with the agent's mark), the value on the right in one line. Only a reading's state may take a second line.
private struct InfoUsageRowView: View {
    let row: InfoUsageRow
    @Environment(\.theme) private var theme
    /// The Row density's height (`InfoRows`).
    @Environment(\.defaultMinListRowHeight) private var rowHeight

    var body: some View {
        LabeledContent {
            if let value = row.value {
                Text(value).monospacedDigit().foregroundStyle(theme.color(ink)).truncationMode(.middle)
            }
        } label: {
            HStack(spacing: 6) {
                if let kind = row.kind { AgentMark(kind: kind, size: 16, tint: .nativeText) }
                Text(row.title)
                    .fontWeight(row.style == .heading ? .semibold : nil)
                    .foregroundStyle(theme.color(row.style == .note ? .nativeSecondary : .nativeText))
                    .truncationMode(row.style == .note ? .tail : .middle)
            }
        }
        .lineLimit(row.style == .note ? 2 : 1)
        .frame(minHeight: rowHeight)
        .listRowInsets(.vertical, 0)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("inspector.usage.\(row.id)")
    }

    /// A window's value from 80 %: the meters' colours.
    private var ink: ColorToken {
        switch row.level {
        case .normal: .nativeSecondary
        case .attention: .attention
        case .danger: .danger
        }
    }
}
#endif

/// Info · Files · Changes: one Liquid Glass capsule like the tab bar's, the selected tab drawn
/// like the selected tab there. It takes the row's width. On touch each tab takes taps over the
/// capsule's whole height (44 pt), not only its drawn pill.
private struct InspectorTabGroup: View {
    let selected: SidebarTab
    /// The Changes tab's count.
    let changes: Int
    let select: (SidebarTab) -> Void
    @State private var hovered: SidebarTab?
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    private typealias Layout = DesignTokens.Layout

    var body: some View {
        HStack(spacing: 0) {
            ForEach(SidebarTab.allCases, id: \.self) { tab in
                let on = tab == selected
                Button { select(tab) } label: {
                    Text(tab.title(changes: changes))
                        .font(.yahui(on ? .macTabLabelSelected : .macTabLabel))
                        .foregroundStyle(theme.color(on ? .nativeText : .nativeSecondary))
                        .lineLimit(1)
                        // Touch: each label whole (Changes with its count), the room left shared out.
                        .fixedSize(horizontal: !Platform.isMac, vertical: false)
                        .padding(.horizontal, 6)
                        .frame(maxWidth: .infinity)
                        .frame(height: Platform.touch(Layout.macTabHeight, pad: 36))
                        .background {
                            if on {
                                Color.clear.yahuiSurface(.tabSelected, in: Capsule()).yahuiShadow(.tabSelected)
                            } else if hovered == tab {
                                Capsule().fill(theme.color(.nativeHoverFill))
                            }
                        }
                        .padding(.vertical, Platform.isMac ? 0 : Layout.macTabCapsulePadding)
                        .contentShape(Platform.isMac ? AnyShape(Capsule()) : AnyShape(Rectangle()))
                }
                .buttonStyle(.plain)
                .onHover { h in
                    withAnimation(reduceMotion ? nil : .timingCurve(DesignTokens.Easing.easeStandard, duration: DesignTokens.Motion.durInstant)) {
                        hovered = h ? tab : (hovered == tab ? nil : hovered)
                    }
                }
                .accessibilityAddTraits(on ? .isSelected : [])
                .debugFrame("inspector-tab:\(tab.rawValue)")
            }
        }
        .padding(.horizontal, Layout.macTabCapsulePadding)
        .padding(.vertical, Platform.isMac ? Layout.macTabCapsulePadding : 0)
        .frame(maxWidth: .infinity)
        .frame(height: Platform.touch(Layout.macTabCapsuleHeight))
        .yahuiSurface(.tabCapsule, in: Capsule())
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("inspector.tabs")
        .debugFrame("inspector-tab-group")
    }
}

/// An inspector empty state (overview › Inspector empty states): one quiet
/// line in the middle of the plate, secondary, no icon.
private struct InspectorEmptyLine: View {
    let text: String
    @Environment(\.theme) private var theme

    var body: some View {
        Text(text)
            .font(.yahui(.macBody))
            .foregroundStyle(theme.color(.nativeSecondary))
            .multilineTextAlignment(.center)
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .debugFrame("inspector-empty")
    }
}

private struct InspectorRow: View {
    let title: String
    let value: String?
    var copyable = false
    /// What Copy copies when it differs from the shown value (a full path shown under ~).
    var copyValue: String?
    @State private var hovered = false
    @Environment(\.theme) private var theme
    /// Touch: the Row density's height (`InfoRows`).
    @Environment(\.defaultMinListRowHeight) private var rowHeight

    init(_ title: String, value: String?, copyable: Bool = false, copyValue: String? = nil) {
        self.title = title; self.value = value; self.copyable = copyable || copyValue != nil; self.copyValue = copyValue
    }

    var body: some View {
        if let value, !value.isEmpty {
            LabeledContent(title) {
                HStack(spacing: 6) {
                    Text(value).foregroundStyle(theme.color(.nativeSecondary)).textSelection(.enabled).lineLimit(2)
                        .truncationMode(.middle)
                    // Touch: always shown (no hover to reveal it); with a pointer, while hovered.
                    if copyable && PointerInput.shared.showsHoverControl(hovered: hovered) {
                        Button {
                            Platform.copy(copyValue ?? value)
                        } label: {
                            // Touch: a tap within the touch target's square around the word copies; the word
                            // alone is laid out, so the row keeps its height.
                            Text(L10n.t("inspector.copy"))
                                .contentShape(HitSquare(side: Platform.isMac ? 0 : DesignTokens.Layout.touchTarget))
                        }
                        .linkButtonStyle()
                        .controlSize(.small)
                        .debugFrame("inspector-copy:\(title)")
                    }
                }
            }
            .onHover { hovered = $0 }
            #if os(iOS)
            // Every row one height, with Copy or without it: the list's own insets above and below go.
            .frame(minHeight: rowHeight)
            .listRowInsets(.vertical, 0)
            #endif
        }
    }
}

/// Touch: Info's rows at the Row density's height, as the Files and Changes rows (`InspectorRows`):
/// the list's minimum row height, which each row takes (`InspectorRow`); larger text makes a row
/// taller. The Mac keeps the system's rows.
private struct InfoRows: ViewModifier {
    let height: CGFloat

    func body(content: Content) -> some View {
        #if os(iOS)
        content.environment(\.defaultMinListRowHeight, height)
        #else
        content
        #endif
    }
}

/// A hit shape at least `side` wide and high, centred on the view: a small control keeps its touch
/// target without making its row taller.
private struct HitSquare: Shape {
    let side: CGFloat

    func path(in rect: CGRect) -> Path {
        Path(rect.insetBy(dx: -max(0, side - rect.width) / 2, dy: -max(0, side - rect.height) / 2))
    }
}

/// Touch: where the inspector panel is on screen: `PanelMotion` run on a display link (a touch that
/// catches the spring needs the position on screen, which a SwiftUI animation does not tell; the
/// iPhone's tab pager runs its pages the same way). The views read `shown` only in small modifiers
/// (`PanelSlot`, `InspectorTabRowRoom`), so a frame moves them without asking for new bodies.
/// The Mac's inspector is the split view's column and does not use it.
@MainActor @Observable final class InspectorSlide {
    /// How far the panel moves between hidden and in place: its width and its inset from the
    /// window's edge. Also the room a column takes from the plates and the tab row.
    static let travel = DesignTokens.Layout.macInspectorIdeal + DesignTokens.Layout.macSidebarInset

    /// How much of the panel is on screen: 0 hidden, 1 in place (a little more while pulled past it).
    private(set) var shown: CGFloat = 0
    /// The panel is in the window: some of it shows, a finger moves it, or the spring runs.
    private(set) var present = false

    @ObservationIgnored private var motion = PanelMotion(travel: Double(InspectorSlide.travel))
    #if os(iOS)
    @ObservationIgnored private var link: CADisplayLink?
    @ObservationIgnored private var lastFrame: CFTimeInterval = 0
    #endif

    var dragging: Bool { motion.dragging }
    /// Reduce Motion: the panel fades instead of sliding and goes to rest at once.
    var reduceMotion: Bool {
        get { motion.reduceMotion }
        set { motion.reduceMotion = newValue }
    }

    /// A finger came down: a running spring stops where it is.
    func begin() {
        stopLink()
        motion.begin()
        publish()
    }

    /// The finger moved `dx` points since it came down (negative: to the left).
    func change(_ dx: CGFloat) {
        motion.change(Double(dx))
        publish()
    }

    /// The finger lifted; returns whether the panel settles in place.
    func end(velocity: CGFloat) -> Bool {
        let open = motion.end(velocity: Double(velocity))
        run()
        return open
    }

    /// The model's visibility changed (a button, the menu, a shortcut, a commit): to rest there.
    func set(open: Bool, animated: Bool) {
        motion.set(open: open, animated: animated)
        run()
    }

    private func run() {
        if motion.settling {
            publish()
            startLink()
        } else if motion.reduceMotion {
            withAnimation(.easeInOut(duration: DesignTokens.Motion.durBase)) { publish() }
        } else {
            publish()
        }
    }

    private func publish() {
        let s = CGFloat(motion.shown)
        if shown != s { shown = s }
        let p = motion.shown > 0 || motion.dragging || motion.settling
        if present != p { present = p }
    }

    #if os(iOS)
    private func startLink() {
        stopLink()
        lastFrame = CACurrentMediaTime()
        let l = CADisplayLink(target: Proxy(self), selector: #selector(Proxy.frame(_:)))
        l.preferredFrameRateRange = CAFrameRateRange(minimum: 60, maximum: 120, preferred: 120)
        l.add(to: .main, forMode: .common)
        link = l
    }

    private func stopLink() {
        link?.invalidate()
        link = nil
    }

    fileprivate func frame(_ l: CADisplayLink) {
        let now = l.timestamp
        let dt = min(max(now - lastFrame, 1.0 / 240), 1.0 / 20)
        lastFrame = now
        if motion.step(dt: dt) { stopLink() }
        publish()
    }

    /// The display link holds its target strongly.
    @MainActor private final class Proxy: NSObject {
        weak var slide: InspectorSlide?
        init(_ s: InspectorSlide) { slide = s }
        @objc func frame(_ l: CADisplayLink) { slide?.frame(l) }
    }
    #else
    private func startLink() {
        while motion.settling { _ = motion.step(dt: 1.0 / 60) }
        publish()
    }

    private func stopLink() {}
    #endif
}

/// Touch: the inspector's own panel at the window's right edge, one panel whether it is a column
/// beside the plates or slides over them (`InspectorFit`): only the plates make room for a column
/// (`InspectorPaneArea`), and the tab row always ends where it starts (`InspectorTabRowRoom`). It
/// is the sidebar card's glass at the plates' radius, from the detail column's top (its header on
/// the tab row's line) to where the plates end, its Info cards the system's grouped rows, as in the
/// iPhone's sheets. Over the plates it has the deeper shadow and its transient exits: a swipe to
/// the right that follows the finger, Esc and ⌘. with a hardware keyboard, a tap on the plates
/// (`InspectorPaneArea`), and a file opened from it, which it would cover (`WindowState.fileOpened`).
/// The Mac's inspector is the split view's column: nothing here.
struct InspectorPanelOverlay: View {
    let shell: Shell
    let slide: InspectorSlide
    let placement: InspectorPlacement?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        #if os(iOS)
        ZStack(alignment: .topTrailing) {
            if slide.present {
                InspectorPanel(shell: shell, slide: slide, over: placement != .column)
            }
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topTrailing)
        .onChange(of: reduceMotion, initial: true) { _, r in slide.reduceMotion = r }
        .onChange(of: shell.model.window.inspectorVisible, initial: true) { old, v in slide.set(open: v, animated: old != v) }
        #endif
    }
}

#if os(iOS)
private struct InspectorPanel: View {
    let shell: Shell
    let slide: InspectorSlide
    /// Over the plates (sliding over, or coming in from the edge), not a column beside them.
    let over: Bool

    private typealias Layout = DesignTokens.Layout
    private var model: AppModel { shell.model }

    var body: some View {
        let shape = RoundedRectangle(cornerRadius: DesignTokens.Radius.plate, style: .continuous)
        InspectorView(shell: shell)
            .frame(width: Layout.macInspectorIdeal)
            .frame(maxHeight: .infinity)
            .clipShape(shape)
            .background { Color.clear.yahuiSurface(.plate, in: shape).yahuiShadow(over ? .toast : .plate) }
            .padding([.trailing, .bottom], Layout.macSidebarInset)
            .modifier(PanelSlot(slide: slide))
            .modifier(PanelSwipe(slide: slide, opening: false, simultaneous: true, enabled: over) { open in
                if !open { model.window.inspectorVisible = false }
            })
            // Esc and ⌘. (it holds the keyboard while it is open), and VoiceOver's escape gesture.
            .background {
                if over && model.window.inspectorVisible {
                    KeyHolder(title: L10n.t("menu.hideInspector")) { model.window.inspectorVisible = false }
                        .frame(width: 1, height: 1)
                        .allowsHitTesting(false)
                        .accessibilityHidden(true)
                }
            }
            .accessibilityElement(children: .contain)
            .accessibilityAction(.escape) { if over { model.window.inspectorVisible = false } }
            .accessibilityIdentifier(over ? "inspector.slideOver" : "inspector.column")
            .debugFrame("inspector-panel")
    }
}

/// The panel at its place plus the part not yet in (or, with Reduce Motion, faded by that part).
private struct PanelSlot: ViewModifier {
    let slide: InspectorSlide
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    func body(content: Content) -> some View {
        let s = slide.shown
        content
            .offset(x: reduceMotion ? 0 : (1 - s) * InspectorSlide.travel)
            .opacity(reduceMotion ? min(1, s) : 1)
    }
}

/// A horizontal swipe that moves the inspector panel with the finger: to the left from the window's
/// edge (opening), to the right on the panel (closing). Its first movement decides whether it is
/// one (a scroll, or a row dragged out, is not); it can turn back midway, and a release settles by
/// position or speed, `settled` hearing where it went. A swipe the system cancels settles from
/// where it was left.
private struct PanelSwipe: ViewModifier {
    let slide: InspectorSlide
    /// The way that starts it: left (opening) or right (closing).
    let opening: Bool
    /// Alongside the content's own gestures (the panel's lists scroll), else the only one.
    let simultaneous: Bool
    var enabled = true
    let settled: (Bool) -> Void
    @State private var swiping: Bool?
    @GestureState private var held = false

    func body(content: Content) -> some View {
        let swipe = DragGesture(minimumDistance: 10, coordinateSpace: .named(MainWindow.space))
            .updating($held) { _, s, _ in s = true }
            .onChanged { v in
                let dx = v.translation.width
                if swiping == nil {
                    swiping = (opening ? dx < 0 : dx > 0) && abs(dx) > abs(v.translation.height)
                    if swiping == true { slide.begin() }
                }
                if swiping == true { slide.change(dx) }
            }
            .onEnded { v in
                if swiping == true { settled(slide.end(velocity: v.velocity.width)) }
                swiping = nil
            }
        let mask: GestureMask = enabled ? .all : .subviews
        Group {
            if simultaneous { content.simultaneousGesture(swipe, including: mask) } else { content.gesture(swipe, including: mask) }
        }
        .onChange(of: held) { _, h in
            guard !h else { return }
            // Ended normally, `onEnded` has run by the next turn and cleared `swiping`.
            Task { @MainActor in
                guard swiping != nil else { return }
                swiping = nil
                if slide.dragging { settled(slide.end(velocity: 0)) }
            }
        }
    }
}
#endif

/// Touch: the tab row ends where the inspector panel starts and follows it as it comes and goes, so
/// the New Tab button and the last tabs stay in reach while the panel slides over the plates, and
/// the top of the window looks the same with a column.
struct InspectorTabRowRoom: ViewModifier {
    let slide: InspectorSlide

    func body(content: Content) -> some View {
        #if os(iOS)
        content.padding(.trailing, max(0, min(1, slide.shown)) * InspectorSlide.travel)
        #else
        content
        #endif
    }
}

/// Touch: the pane area beside the inspector panel. A column takes its room (the plates get
/// narrower); sliding over, the plates keep their size and a tap on them closes the panel. While
/// it is hidden, a swipe from the window's right edge brings it in with the finger.
struct InspectorPaneArea: ViewModifier {
    let shell: Shell
    let slide: InspectorSlide
    let placement: InspectorPlacement?
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// The strip at the right edge that takes the opening swipe: the plates' outer gap and their
    /// content inset, short of the plate header's controls.
    static let edge: CGFloat = 16

    func body(content: Content) -> some View {
        #if os(iOS)
        let model = shell.model
        let column = placement == .column
        content
            .padding(.trailing, column ? InspectorSlide.travel : 0)
            .animation(reduceMotion ? nil : .spring(response: 0.38, dampingFraction: 0.86), value: column)
            // The spring holds the layout (`LayoutRest`): the plates' size is reported once they are at rest.
            .onChange(of: column) { _, _ in
                if !reduceMotion { LayoutRest.shared.hold(.inspector, for: .seconds(Spring(response: 0.38, dampingRatio: 0.86).settlingDuration)) }
            }
            .overlay {
                if model.window.inspectorVisible && placement == .slideOver {
                    // Not a second Hide Inspector for VoiceOver: the panel has its button and the escape gesture.
                    Color.clear
                        .contentShape(Rectangle())
                        .onTapGesture { model.window.inspectorVisible = false }
                        .accessibilityHidden(true)
                        .debugFrame("inspector-outside")
                }
            }
            .overlay(alignment: .trailing) {
                if !model.window.inspectorVisible {
                    Color.clear
                        .frame(width: Self.edge)
                        .contentShape(Rectangle())
                        .modifier(PanelSwipe(slide: slide, opening: true, simultaneous: false) { open in
                            if open { model.window.inspectorVisible = true }
                        })
                        .accessibilityHidden(true)
                        .debugFrame("inspector-edge")
                }
            }
        #else
        content
        #endif
    }
}

/// Keeps the inspector's placement up to date (touch only; the Mac's inspector is always a column):
/// from the window's width, the sidebar column's width while it shows, and the pane font's cell
/// width (`InspectorFit`). Nil while the inspector is hidden. The current placement counts only while
/// the window is being resized (a slide-over then needs more room to become a column); opening it, the
/// sidebar, a rotation, the font and the end of a resize decide from the fold threshold itself. A file
/// opened in the viewer closes a slide-over (`WindowState.fileOpened`).
struct InspectorPlacementTracker: ViewModifier {
    let shell: Shell
    /// The sidebar column's width when shown.
    let sidebarWidth: Double?
    /// The window is being resized by hand.
    let resizing: Bool
    @Binding var placement: InspectorPlacement?
    /// The window's latest width (read when another input changes; not observed).
    @State private var window = MeasuredWidth()

    private var model: AppModel { shell.model }

    func body(content: Content) -> some View {
        #if os(iOS)
        content
            .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { window.value = Double($0); update() }
            .onChange(of: model.window.inspectorVisible) { _, _ in update() }
            .onChange(of: model.window.sidebarVisible) { _, _ in update() }
            .onChange(of: sidebarWidth) { _, _ in update() }
            .onChange(of: model.terminalSettings.value.fontSize) { _, _ in update() }
            .onChange(of: resizing) { _, _ in update() }
            .onChange(of: model.filePanel.opened) { _, _ in model.window.fileOpened(inspector: placement) }
        #else
        content
        #endif
    }

    private func update() {
        guard model.window.inspectorVisible, let w = window.value else {
            if placement != nil { placement = nil }
            return
        }
        // The panel's room: its width and its inset from the window's edge (`InspectorSlide.travel`).
        let fit = InspectorFit(cellWidth: Double(shell.runtime.cellSize.width), plateInset: PaneGrid.terminalInset,
                               gap: Double(DesignTokens.Layout.macSidebarInset),
                               inspectorWidth: Double(InspectorSlide.travel))
        let sidebar = model.window.sidebarVisible ? (sidebarWidth ?? Double(DesignTokens.Layout.macSidebarIdeal)) : 0
        let p = fit.placement(window: w, sidebar: sidebar, current: resizing ? placement : nil)
        if p != placement { placement = p }
    }
}
