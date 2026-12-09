#if os(iOS)
import AppState
import DesignSystem
import ChatHost
import PhoneState
import ShellUI
import SwiftUI
import UIKit

/// What the pane screen shows of a pane (title, agent, status line).
@MainActor struct PaneFacts {
    let paneId: String
    let title: String
    let agentKind: String?
    /// "Pi · waiting", "Claude · working", "Shell".
    let status: String
    let attention: Bool

    init(model: AppModel, machineId: String, paneId: String) {
        self.paneId = paneId
        let c = model.catalog.catalog(machineId)
        let pane = c?.pane(paneId)
        let t = pane?.terminalId.flatMap { c?.terminal($0) }.map { model.withRequests($0, machineId: machineId) }
        // An agent being started (in a pending pane too): its launcher's mark and name until the agent is known.
        let launch = t?.agentKind == nil ? model.paneLaunch(machineId, paneId) : nil
        agentKind = t?.agentKind ?? launch?.agent
        let name = t?.agentName ?? t?.agentKind.map(ChatSession.displayName) ?? launch?.name
        let pending = pane == nil ? model.pendingPane(machineId, paneId)?.name : nil
        let titles = launch != nil ? [pane?.title, launch?.name] : [pane?.title, t?.title, t?.label, pending]
        title = titles.compactMap { $0 }.first { !$0.isEmpty } ?? name ?? L10n.t("common.untitled")
        attention = t?.needsAttention ?? false
        var words: [String] = []
        words.append(name ?? PL10n.t("home.shell"))
        if let need = t?.request { words.append(need.caption) }
        else if let s = t?.status, t?.agentKind != nil { words.append(HomeModel.statusWord(s)) }
        status = words.joined(separator: " · ")
    }
}

/// A workspace's panes, one at a time (design: Workspace window › iPhone
/// 2/2, Tabs › iPhone, Pane plates › iPhone): the top bar with the back
/// circle, the tab capsule (drag sideways: the tab pager; tap or pull down:
/// every tab) and the pane map; under it the pane's chat or terminal, with
/// the neighbouring tabs' panes laid out beside it for the pager.
struct PaneScreen: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    @State private var pager = TabPager()
    @State private var stage = PopupStage()
    @State private var renaming = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let model = env.model
        // With the panes being created here (shown at once, before the catalog lists them).
        let tabs = model.shownTabs(ref)
        let ws = model.catalog.workspace(ref)
        let tab = model.window.displayedTab(in: tabs, workspace: ws)
        let pane = tab.flatMap { model.window.focusedPane(in: $0) }
        let rm = reduceMotion || PhoneLaunch.reduceMotion
        // The popups' presence: the drag from the pane button drives it while
        // the finger is down, else it springs to 1 (open) or 0.
        let open = env.nav.popupOpen
        let progress = stage.dragProgress ?? (open ? 1 : 0)
        ZStack(alignment: .top) {
            ZStack(alignment: .top) {
                Group {
                    if let tab {
                        PagerPages(env: env, machineId: ref.machineId, tabs: tabs, current: tab, pager: pager, reduceMotion: reduceMotion)
                    } else {
                        VStack { Spacer(); Text(ws == nil ? (model.catalog.catalog(ref.machineId) == nil ? PL10n.t("pane.loading") : PL10n.t("pane.gone")) : PL10n.t("pane.noTab")).foregroundStyle(.secondary); Spacer() }
                            .frame(maxWidth: .infinity)
                    }
                }
                .safeAreaInset(edge: .top, spacing: 0) { Color.clear.frame(height: 56) }
                TopBar(env: env, ref: ref, tabs: tabs, tab: tab, paneId: pane, pager: pager, stage: stage)
                if env.netCapsule.enabled {
                    // Under the tab strip, over the content (nothing moves).
                    NetCapsuleView(store: env.netCapsule, machineId: ref.machineId,
                                   machines: model.connection.machines.filter { $0.id == ref.machineId })
                        .padding(.top, 60)
                }
            }
            // The content steps back a little while a popup is in front (no dim).
            .modifier(Recede(progress: progress, reduceMotion: rm))
            .animation(stage.dragProgress == nil ? .spring(duration: 0.38, bounce: 0.18) : .interactiveSpring(duration: 0.18), value: progress)
            #if DEBUG
            // The UI tests read the pager's counters here, and the kind of the last command asked for.
            Text(verbatim: "pager").font(.system(size: 1)).opacity(0.02).frame(width: 2, height: 2)
                .allowsHitTesting(false)
                .accessibilityIdentifier("pane.pagerState")
                .accessibilityValue("commits=\(pager.commits) catches=\(pager.catches) recede=\(String(format: "%.2f", progress)) last=\(model.commands.log.last?.kind ?? "")")
            #endif
            if open || stage.dragProgress != nil {
                // A tap beside a popup closes it; nothing is drawn here.
                Color.clear.contentShape(Rectangle()).ignoresSafeArea()
                    .onTapGesture { withAnimation(.spring(duration: 0.3)) { env.nav.closePopups() } }
                    .accessibilityHidden(true)
                    .accessibilityIdentifier("popup.outside")
            }
            if env.nav.tabListOpen, let tab {
                TabList(env: env, ref: ref, tabs: tabs, current: tab.id, stage: stage, reduceMotion: rm)
            }
            if env.nav.paneSwitcherOpen, let tab, let pane {
                PaneSwitcher(env: env, ref: ref, tab: tab, current: pane, stage: stage, reduceMotion: rm)
            }
            if env.nav.paneMenuOpen, let tab, let pane {
                PaneMenu(env: env, ref: ref, tab: tab, pane: pane, reduceMotion: rm)
            }
        }
        .coordinateSpace(.named(PopupStage.space))
        .background(theme.color(.nativeCanvas).ignoresSafeArea())
        .toolbar(.hidden, for: .navigationBar)
        // The pane has its own bars and the keyboard at the bottom: no tab bar over it.
        .toolbar(.hidden, for: .tabBar)
        // On the way back the bar comes in with Home, not after it.
        .background(TabBarAlongsideBack().frame(width: 0, height: 0).accessibilityHidden(true))
        .alert(alertTitle, isPresented: Binding(get: { model.dialogs.confirm != nil && alert != nil },
                                                set: { if !$0 { model.cancelAlert() } }),
               presenting: model.dialogs.confirm) { conf in
            if let keep = alert?.keep {
                Button(keep) { Task { await model.confirmAlert(conf, keep: true) } }
            }
            Button(alert?.primary ?? "", role: .destructive) { Task { await model.confirmAlert(conf) } }
            Button(PL10n.t("pane.close.cancel"), role: .cancel) { model.cancelAlert() }
        } message: { _ in
            if let m = alert?.message, !m.isEmpty { Text(m) }
        }
        // Rename Tab… / Rename Pane… from the pane menu: the name in an alert's field.
        .alert(renameTitle, isPresented: $renaming) {
            TextField(renamePlaceholder, text: Binding(get: { model.dialogs.rename?.draft ?? "" }, set: { model.editRename($0) }))
                .accessibilityIdentifier("rename.field")
            Button(PL10n.t("rename.save")) { Task { await model.commitRename() } }
            Button(PL10n.t("pane.close.cancel"), role: .cancel) { model.cancelRename() }
        } message: {
            if let e = model.dialogs.rename?.takenError { Text(e) }
        }
        // Shown while a tab or pane rename waits for its name (again with the reason when the name is taken).
        .onChange(of: renameAsk, initial: true) { _, ask in renaming = ask != nil }
        .onAppear {
            model.select(workspace: ref); pager.reduceMotion = rm
            // Its changes (the pane menu shows "Changes…" with their count once known).
            _ = model.changesModel(machineId: ref.machineId, workspaceId: ref.workspaceId)
        }
        .onDisappear {
            env.nav.closePopups()
            if renameAsk != nil { model.cancelRename() }
        }
        // The workspace and pane shown: the pane switcher's recent capsules (kept on this device).
        .onChange(of: env.nav.workspace == ref ? RecentWorkspaces.Visit(workspace: ref, paneId: pane) : nil, initial: true) { _, v in
            if let v, tab != nil { env.recents.visit(v.workspace, paneId: v.paneId) }
        }
        // The pane switcher opens (from the pane menu or a drag from the pane button): the keyboard goes first.
        .onChange(of: env.nav.paneSwitcherOpen) { _, open in
            if open { UIApplication.shared.sendAction(#selector(UIResponder.resignFirstResponder), to: nil, from: nil, for: nil) }
        }
        // A file link in the chat: the viewer in a bottom sheet (FileSheet.swift).
        .modifier(PhoneFileSheetHost(env: env))
        .modifier(SubagentSheetHost(env: env))
        // The pane menu's Changes…: the workspace's changed files and their diffs (ChangesSheet.swift).
        .modifier(PhoneChangesSheetHost(env: env))
        // A localhost link of the agent's machine: the forwarded page in the app (ForwardWebSheet).
        .sheet(item: Binding(get: { env.model.forwards.webSheet }, set: { env.model.forwards.webSheet = $0 })) { s in
            ForwardWebSheet(model: env.model, sheet: s)
        }
        // New Tab, Split Right / Down, Start Agent…: the agent choice when Settings asks for one.
        // Presented by the shown pane screen only (another Home tab's stack may keep one too).
        .sheet(item: Binding(get: { env.nav.workspace == ref ? model.dialogs.agentPick : nil },
                             set: { if $0 == nil { model.cancelAgentPick() } })) { f in
            AgentPickTouchSheet(model: model, form: f, wide: false)
                .presentationDetents([.medium])
                .yahuiThemeRoot()
        }
        .onChange(of: reduceMotion) { _, r in pager.reduceMotion = r || PhoneLaunch.reduceMotion }
    }

    /// A close that needs a confirmation (Close Tab, Close Pane from the pane menu): the Mac's text.
    private var alert: ConfirmContent? { env.model.dialogs.confirm.flatMap { env.model.content(of: $0) } }
    private var alertTitle: String { alert?.title ?? "" }

    /// A tab or pane of this machine waiting for its new name (not while it is sent): what, which, and why
    /// the last one was refused.
    private var renameAsk: String? {
        guard let r = env.model.dialogs.rename, r.machineId == ref.machineId, r.object != .workspace, !r.submitting else { return nil }
        return "\(r.object)/\(r.id)/\(r.takenError ?? "")"
    }
    private var renameTitle: String { env.model.dialogs.rename?.object == .pane ? L10n.t("command.renamePane") : L10n.t("command.renameTab") }
    private var renamePlaceholder: String {
        env.model.dialogs.rename?.object == .pane ? L10n.t("rename.placeholder.pane") : L10n.t("rename.placeholder.tab")
    }
}

/// The popups' shared state on the pane screen: a drag from the pane button
/// or down from the tab capsule (how far: 0…1, and over which tile of the
/// pane switcher, recent capsule under it, or row of the tab list), and where
/// the tiles, capsules and rows are, in the screen's coordinate space.
@MainActor @Observable final class PopupStage {
    static let space = "paneScreen"
    /// The tab list's "+" row (a new tab), among its rows.
    static let newTabRow = "+"
    /// Set while a finger drags from the pane button or the tab capsule (the popup follows it).
    var dragProgress: CGFloat?
    /// The tile or row under the finger during that drag.
    var hover: String?
    @ObservationIgnored var tiles: [String: CGRect] = [:]
    /// The pane switcher's recent capsules (`capsuleKey`) and the workspace each opens.
    @ObservationIgnored var capsules: [String: (frame: CGRect, workspace: WorkspaceRef)] = [:]
    /// The tab list's rows (tab ids, and `newTabRow`), and the part of the list on screen.
    @ObservationIgnored var rows: [String: CGRect] = [:]
    @ObservationIgnored var list: CGRect = .null

    func tile(at p: CGPoint) -> String? { tiles.first { $0.value.contains(p) }?.key }
    /// A capsule's key: its column's and its workspace's (one workspace can be in both columns).
    static func capsuleKey(_ column: String, _ ws: WorkspaceRef) -> String { "recent:\(column):\(ws.machineId)/\(ws.workspaceId)" }
    func capsule(at p: CGPoint) -> String? { capsules.first { $0.value.frame.contains(p) }?.key }
    /// The row under `p`, where the list shows it (not a row scrolled out of the list).
    func row(at p: CGPoint) -> String? {
        guard list.contains(p) else { return nil }
        return rows.first { $0.value.contains(p) }?.key
    }
}

/// The main content stepping back while a popup is in front: a
/// little smaller and tilted away at the top, much subtler than a card
/// carousel; Reduce Motion: no 3D, a slight fade only.
struct Recede: ViewModifier {
    let progress: CGFloat
    let reduceMotion: Bool

    func body(content: Content) -> some View {
        let p = Double(max(0, min(1, progress)))
        if reduceMotion {
            content.opacity(1.0 - 0.12 * p)
        } else {
            // (No clip or mask: a mask at rest would draw the live terminal and page offscreen.)
            content
                .scaleEffect(CGFloat(1.0 - 0.045 * p), anchor: .center)
                .rotation3DEffect(.degrees(4 * p), axis: (x: 1, y: 0, z: 0), anchor: .bottom, perspective: 0.5)
                .opacity(1 - 0.06 * p)
        }
    }
}

/// Launch options of the UI tests (Reduce Motion cannot be switched from a test).
enum PhoneLaunch {
    static let reduceMotion = ProcessInfo.processInfo.arguments.contains("-YahuiReduceMotion")
}

/// The shown tab's pane and its neighbours' (previous, next), each a full
/// page, side by side: the pager moves them with the capsule. The pages
/// are keyed by tab, so the page a drag brings in is the same view when it
/// becomes the shown one (its web view or terminal is not made again). A
/// page that comes in while the pager moves loads once it is at rest.
struct PagerPages: View {
    let env: PhoneEnvironment
    let machineId: String
    let tabs: [TabInfo]
    let current: TabInfo
    let pager: TabPager
    let reduceMotion: Bool
    @Environment(\.theme) private var theme

    var body: some View {
        let n = TabCarousel.neighbours(of: current.id, in: tabs.map(\.id))
        let slots: [PagerSlotItem] = [(n.previous, -1), (current.id, 0), (n.next, 1)].compactMap { id, slot in
            id.flatMap { i in tabs.first { $0.id == i } }.map { PagerSlotItem(tab: $0, slot: slot) }
        }
        let rm = reduceMotion || PhoneLaunch.reduceMotion
        GeometryReader { geo in
            ZStack(alignment: .topLeading) {
                ForEach(slots) { item in
                    PagerPage(atRest: !pager.moving) { page(item.tab, active: item.slot == 0) }
                        .frame(width: geo.size.width, height: geo.size.height)
                        // The divider between two pages (design: the swipe frame).
                        .overlay(alignment: .leading) {
                            // Only while it moves: at rest the next page's edge is the screen's.
                            if pager.moving && !rm {
                                Rectangle().fill(theme.color(.neutralBorder)).frame(width: 1).offset(x: -1)
                            }
                        }
                        .modifier(PagerSlot(pager: pager, slot: item.slot, pitch: geo.size.width, reduceMotion: rm))
                        .zIndex(item.slot == 0 ? 1 : 0)
                        .allowsHitTesting(item.slot == 0)
                        .accessibilityHidden(item.slot != 0)
                }
            }
            .onAppear { pager.width = geo.size.width }
            .onChange(of: geo.size.width) { _, w in pager.width = w }
        }
        // The neighbour pages' sides only: the message box's glass shadow fades out past the pane's
        // bottom instead of being cut there in a straight line.
        .clipShape(SidesOnly())
    }

    @ViewBuilder private func page(_ t: TabInfo, active: Bool) -> some View {
        if let p = env.model.window.focusedPane(in: t) {
            PaneBody(env: env, machineId: machineId, tab: t, paneId: p, active: active, previewing: !active && pager.moving)
        } else {
            Color.clear
        }
    }
}

/// Clips the left and right edges only: what is drawn above or below (a shadow) stays.
private struct SidesOnly: Shape {
    func path(in rect: CGRect) -> Path { Path(rect.insetBy(dx: 0, dy: -80)) }
}

/// A tab in one of the pager's three slots (-1, 0, 1).
struct PagerSlotItem: Identifiable {
    let tab: TabInfo
    let slot: Int
    var id: String { tab.id }
}

/// The top bar: back, [Chat while a chat pane shows its terminal], the tab capsule, the pane map.
struct TopBar: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tabs: [TabInfo]
    let tab: TabInfo?
    let paneId: String?
    let pager: TabPager
    @Environment(\.theme) private var theme
    @Environment(\.inSplitView) private var inSplitView

    let stage: PopupStage

    /// Back (44) and the bar's spacing: the room the strip leaves at the leading end.
    static let buttonRoom: CGFloat = 52

    var body: some View {
        // The capsule strip runs the bar's whole width under the two buttons;
        // the current tab's capsule sits between them with the neighbours'
        // ends showing beside it, next to the buttons. The pane
        // button is always there, so the capsule's length never changes.
        ZStack(alignment: .top) {
            TabCapsule(env: env, ref: ref, tabs: tabs, tab: tab, paneId: paneId, pager: pager, stage: stage,
                       leading: inSplitView ? 0 : Self.buttonRoom, trailing: Self.buttonRoom)
            HStack(spacing: 8) {
                if !inSplitView {
                    Button { if !env.nav.path.isEmpty { env.nav.path.removeLast() } } label: {
                        GlassCircle { Image(systemName: "chevron.left").font(.system(size: 17, weight: .semibold)).foregroundStyle(theme.color(.text)) }
                    }
                    .accessibilityLabel(PL10n.t("back"))
                    .accessibilityIdentifier("pane.back")
                }
                Spacer(minLength: 0).allowsHitTesting(false)
                if let tab, let paneId {
                    PaneButton(env: env, ref: ref, tab: tab, current: paneId, stage: stage)
                }
            }
        }
        .padding(.horizontal, 12)
        .padding(.top, 4)
    }
}

/// The tab capsule: the current tab in the middle, the neighbours' capsules
/// beside it with their edges showing (design: Tabs › iPhone). A drag
/// sideways that starts here is the tab pager (the capsules move with the
/// pages); a tap opens every tab; a drag down opens them under the finger,
/// and letting go on one switches to it at once (elsewhere: the list stays
/// open), as the pane button does with the panes; VoiceOver: adjustable.
struct TabCapsule: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tabs: [TabInfo]
    let tab: TabInfo?
    let paneId: String?
    let pager: TabPager
    let stage: PopupStage
    /// The room the buttons over the strip take at each end (back; the pane button).
    var leading: CGFloat = 0
    var trailing: CGFloat = 0
    /// What this touch is: undecided, the pager, a pull down.
    @State private var axis: Axis?
    /// The pull down opened the tab list (it follows the finger).
    @State private var pulling = false
    @Environment(\.theme) private var theme

    /// How much of each neighbour's capsule shows beside the current one
    /// (next to the buttons), and the gap between capsules.
    static let peek: CGFloat = 14
    static let gap: CGFloat = 8

    /// The current capsule's frame in the strip: between the buttons' room,
    /// less a peek and a gap at each end. The same for every tab.
    static func frame(area: CGFloat, leading: CGFloat, trailing: CGFloat) -> (x: CGFloat, width: CGFloat) {
        let x = leading + peek + gap
        return (x, max(0, area - x - trailing - peek - gap))
    }

    var body: some View {
        let model = env.model
        let ids = tabs.map(\.id)
        let n = TabCarousel.neighbours(of: tab?.id, in: ids)
        let slots: [PagerSlotItem] = [(n.previous, -1), (tab?.id, 0), (n.next, 1)].compactMap { id, slot in
            id.flatMap { i in tabs.first { $0.id == i } }.map { PagerSlotItem(tab: $0, slot: slot) }
        }
        GeometryReader { geo in
            let f = Self.frame(area: geo.size.width, leading: leading, trailing: trailing)
            let w = max(geo.size.width, 1)
            ZStack(alignment: .topLeading) {
                if tab == nil {
                    face(nil, current: true).frame(width: f.width, height: 44).offset(x: f.x)
                }
                ForEach(slots) { item in
                    face(item.tab, current: item.slot == 0)
                        .frame(width: f.width, height: 44)
                        .offset(x: f.x)
                        .modifier(PagerSlot(pager: pager, slot: item.slot, pitch: f.width + Self.gap, reduceMotion: false))
                        .opacity(item.slot == 0 || !pager.reduceMotion ? 1 : 0)
                }
            }
            .frame(width: geo.size.width, height: 44, alignment: .topLeading)
            // Shown only between the buttons (a capsule that slides past one
            // goes under it), softened over the last few points.
            .mask(LinearGradient(stops: [.init(color: .clear, location: 0),
                                         .init(color: .clear, location: max(0, leading - 2) / w),
                                         .init(color: .black, location: (leading + 6) / w),
                                         .init(color: .black, location: (w - trailing - 6) / w),
                                         .init(color: .clear, location: min(w, w - trailing + 2) / w),
                                         .init(color: .clear, location: 1)],
                                 startPoint: .leading, endPoint: .trailing))
            .contentShape(Rectangle())
            .gesture(drag(hasPrevious: n.previous != nil, hasNext: n.next != nil, ids: ids))
        }
        .frame(height: 44)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(capsuleLabel(model: model))
        .accessibilityIdentifier("pane.tabCapsule")
        .accessibilityValue(tab?.label ?? "")
        .accessibilityAddTraits(.isButton)
        .accessibilityHint(PL10n.t("tab.list"))
        .accessibilityAction { open() }
        .accessibilityAdjustableAction { dir in
            let t: String? = dir == .increment ? n.next : n.previous
            if let t, let ws = tab?.workspaceId { model.window.selectTab(t, in: ws) }
        }
    }

    /// What VoiceOver reads (and the UI tests see): the tab, and the
    /// connection state while it is not healthy.
    private func capsuleLabel(model: AppModel) -> String {
        let slot = ConnectionSlot.of(phase: model.connection.phase, hubs: model.connection.hubs,
                                     machines: model.connection.machines, settled: model.connection.discoverySettled)
        let words = [tab?.label ?? model.catalog.workspace(ref)?.label ?? "", slot != .healthy ? (slot.text ?? "") : ""]
        return words.filter { !$0.isEmpty }.joined(separator: ", ")
    }

    /// How far down the finger travels for the list to be fully in front.
    static let pullTravel: CGFloat = 110

    /// One gesture for the capsule: a touch during a settle catches it; a
    /// sideways move is the pager; a tap opens the tab list; a drag down
    /// opens it under the finger, and letting go on a row picks it.
    private func drag(hasPrevious: Bool, hasNext: Bool, ids: [String]) -> some Gesture {
        DragGesture(minimumDistance: 0, coordinateSpace: .named(PopupStage.space))
            .onChanged { v in
                let dx = v.translation.width, dy = v.translation.height
                if axis == nil {
                    if pager.settling {
                        axis = .horizontal
                        pager.begin(hasPrevious: hasPrevious, hasNext: hasNext)
                    } else if hypot(dx, dy) >= 10 {
                        axis = abs(dx) > abs(dy) ? .horizontal : .vertical
                        if axis == .horizontal { pager.begin(hasPrevious: hasPrevious, hasNext: hasNext) }
                    }
                }
                switch axis {
                case .horizontal?: pager.change(dx)
                case .vertical?: pull(dy: dy, at: v.location)
                case nil: break
                }
            }
            .onEnded { v in
                let dx = v.translation.width, dy = v.translation.height
                let was = axis
                axis = nil
                switch was {
                case .horizontal?:
                    pager.end(velocity: v.velocity.width) { s in settled(s, ids: ids) }
                case .vertical?:
                    guard pulling else { return }
                    pulling = false
                    let target = stage.row(at: v.location)
                    stage.hover = nil
                    withAnimation(.spring(duration: 0.35, bounce: 0.15)) {
                        stage.dragProgress = nil
                        if let target { pick(target) }
                    }
                case nil:
                    if hypot(dx, dy) < 10 { open() }
                }
            }
    }

    /// The finger went down from the capsule: the tab list opens and follows it (the row under it marked).
    private func pull(dy: CGFloat, at p: CGPoint) {
        if !pulling {
            guard dy > 0 else { return }
            pulling = true
            stage.dragProgress = 0
            open()
        }
        stage.dragProgress = min(1, max(0, dy) / Self.pullTravel)
        stage.hover = stage.row(at: p)
    }

    /// A row of the tab list, let go on: its tab, or a new tab (the "+").
    private func pick(_ row: String) {
        env.nav.tabListOpen = false
        if row == PopupStage.newTabRow {
            let m = env.model, ws = ref
            Task { await m.newTab(in: ws) }
        } else if let t = tabs.first(where: { $0.id == row }) {
            env.model.window.selectTab(t.id, in: t.workspaceId)
        }
    }

    private func settled(_ s: TabSwipe.Settle, ids: [String]) {
        let n = TabCarousel.neighbours(of: tab?.id, in: ids)
        guard let ws = tab?.workspaceId, let t = s == .next ? n.next : s == .previous ? n.previous : nil else { return }
        env.model.window.selectTab(t, in: ws)
    }

    private func open() { withAnimation(.spring(duration: 0.35)) { env.nav.closePopups(); env.nav.tabListOpen = true } }

    /// A tab's capsule: its title, and under it the connection state (the
    /// current tab, when not healthy) or its pane's agent and title.
    private func face(_ t: TabInfo?, current: Bool) -> some View {
        let model = env.model
        let slot = ConnectionSlot.of(phase: model.connection.phase, hubs: model.connection.hubs,
                                     machines: model.connection.machines, settled: model.connection.discoverySettled)
        let pane = t.flatMap { model.window.focusedPane(in: $0) }
        let facts = pane.map { PaneFacts(model: model, machineId: ref.machineId, paneId: $0) }
        return VStack(spacing: 1) {
            Text(t?.label ?? model.catalog.workspace(ref)?.label ?? "").font(.subheadline.weight(.semibold)).lineLimit(1)
                .foregroundStyle(theme.color(.text))
            if current, let text = slot.text, slot != .healthy {
                Text(text).font(.caption2).foregroundStyle(theme.color(.attention)).lineLimit(1)
            } else if let facts {
                HStack(spacing: 4) {
                    if facts.agentKind != nil { AgentMark(kind: facts.agentKind, size: 11) }
                    Text(facts.title).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                    if facts.attention { Circle().fill(theme.color(.attention)).frame(width: 6, height: 6) }
                }
            }
        }
        .padding(.horizontal, 14)
        .frame(height: 44)
        .frame(maxWidth: .infinity)
        .glassEffect(.regular.interactive(), in: Capsule())
    }
}

/// The collapsed pane map: the tab's split tree in miniature, the current
/// pane filled; always shown. A tap opens the pane menu; a
/// drag from it shows the pane switcher under the finger, and letting go on
/// a pane switches to it at once, and on a recent capsule opens that workspace
/// (elsewhere: the switcher stays open).
struct PaneButton: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tab: TabInfo
    let current: String
    let stage: PopupStage
    @State private var dragging = false
    @Environment(\.theme) private var theme

    /// How far the finger travels for the popup to be fully in front.
    static let travel: CGFloat = 110

    var body: some View {
        let rects = PaneMap.rects(tab.layout, paneIds: tab.paneIds, gap: 0.08)
        MiniMap(rects: rects, current: current, attention: Set(tab.paneIds.filter { PaneFacts(model: env.model, machineId: ref.machineId, paneId: $0).attention }))
            .frame(width: 24, height: 24)
            .frame(width: 44, height: 44)
            .glassEffect(.regular.interactive(), in: RoundedRectangle(cornerRadius: 12))
            .contentShape(Rectangle())
            .gesture(DragGesture(minimumDistance: 0, coordinateSpace: .named(PopupStage.space))
                .onChanged { v in
                    let d = hypot(v.translation.width, v.translation.height)
                    if !dragging, d > 12 {
                        dragging = true
                        stage.dragProgress = 0
                        withAnimation(.spring(duration: 0.3)) {
                            env.nav.tabListOpen = false
                            env.nav.paneMenuOpen = false
                            env.nav.paneSwitcherOpen = true
                        }
                    }
                    guard dragging else { return }
                    stage.dragProgress = min(1, d / Self.travel)
                    stage.hover = stage.tile(at: v.location) ?? stage.capsule(at: v.location)
                }
                .onEnded { v in
                    guard dragging else {
                        // A tap: the pane menu (or closes it).
                        withAnimation(.spring(duration: 0.32)) {
                            let was = env.nav.paneMenuOpen
                            env.nav.closePopups()
                            env.nav.paneMenuOpen = !was
                        }
                        return
                    }
                    dragging = false
                    let target = stage.tile(at: v.location)
                    let recent = target == nil ? stage.capsule(at: v.location).flatMap { stage.capsules[$0]?.workspace } : nil
                    stage.hover = nil
                    withAnimation(.spring(duration: 0.35, bounce: 0.15)) {
                        stage.dragProgress = nil
                        if let target {
                            env.model.window.focusPane(target, in: tab.id)
                            env.nav.paneSwitcherOpen = false
                        } else if let recent {
                            // A recent capsule: its workspace on the pane it showed last.
                            env.recents.open(recent, model: env.model, nav: env.nav)
                        }
                    }
                })
            .accessibilityLabel(PL10n.t("pane.menu"))
            .accessibilityValue(PL10n.count("tab.panes", tab.paneIds.count))
            .accessibilityIdentifier("pane.map")
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { withAnimation { env.nav.closePopups(); env.nav.paneMenuOpen = true } }
    }
}

struct MiniMap: View {
    let rects: [(String, UnitRect)]
    let current: String
    var attention: Set<String> = []
    @Environment(\.theme) private var theme

    var body: some View {
        GeometryReader { g in
            ForEach(rects, id: \.0) { id, r in
                RoundedRectangle(cornerRadius: 2.5)
                    .fill(id == current ? theme.color(.link) : theme.color(.text).opacity(0.22))
                    .frame(width: r.w * g.size.width, height: r.h * g.size.height)
                    .position(x: r.midX * g.size.width, y: r.midY * g.size.height)
            }
        }
    }
}

/// The focused pane: its chat page, its terminal, or why neither.
struct PaneBody: View {
    let env: PhoneEnvironment
    let machineId: String
    let tab: TabInfo
    let paneId: String
    /// The shown tab's pane (false: a neighbour in the tab pager).
    var active = true
    /// The pager is moving (a neighbour's terminal is drawn).
    var previewing = false
    @Environment(\.theme) private var theme

    var body: some View {
        let model = env.model
        let pane = model.catalog.catalog(machineId)?.pane(paneId)
        Group {
            if pane == nil, model.pendingPane(machineId, paneId) != nil, model.paneMode(machineId, paneId) != .chat {
                // A shell pane being created here: its terminal, still empty.
                theme.color(.terminalBackground).ignoresSafeArea(edges: .bottom)
                    .accessibilityIdentifier(active ? "pane.newTerminal" : "pane.newTerminal.neighbour")
            } else if case .other(let kind)? = pane?.content {
                Text(PL10n.t("pane.notTerminal", kind)).foregroundStyle(.secondary).padding().frame(maxHeight: .infinity)
            } else if model.paneMode(machineId, paneId) == .chat {
                // A bound conversation, or an agent being started (the page draws its launch):
                // the page above, the native message box under it.
                let controller = ChatViewRegistry.shared.controller(machineId: machineId, paneId: paneId, model: model)
                VStack(spacing: 0) {
                    ChatPhoneView(controller: controller,
                                  session: model.chatSession(machineId, paneId),
                                  launchJSON: model.paneLaunch(machineId, paneId)?.json,
                                  metaJSON: ChatMeta.json(model: model, machineId: machineId, paneId: paneId, extra: ["nativeComposer": true]),
                                  themeId: theme.id, interactive: active, terminalId: pane?.terminalId)
                        .accessibilityIdentifier(active ? "pane.chat" : "pane.chat.neighbour")
                    ComposerBoxView(env: env, link: controller.composerLink, interactive: active)
                }
            } else {
                TerminalPane(env: env, machineId: machineId, tab: tab, paneId: paneId, active: active, previewing: previewing)
            }
        }
        .id("\(machineId)/\(paneId)")
    }
}
#endif
