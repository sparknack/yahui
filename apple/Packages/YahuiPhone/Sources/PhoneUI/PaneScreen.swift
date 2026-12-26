#if os(iOS)
import AppState
import DesignSystem
import ChatHost
import PhoneState
import SharedUI
import ShellUI
import SwiftUI
import UIKit

/// A workspace's panes, one at a time (design: Workspace window › iPhone
/// 2/2, Tabs › iPhone, Pane plates › iPhone): the top bar with the back
/// circle, the tab capsule (drag sideways: the tab pager; tap or pull down:
/// every tab) and the pane map; under it the pane's chat or terminal, with
/// the neighbouring tabs' panes laid out beside it for the pager. Where the
/// system keeps its bar on a side of the screen, the back circle and the pane
/// map stand in that bar's room (`PaneSideControls`) and the tab capsule has
/// the top row to itself.
struct PaneScreen: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    @State private var pager = TabPager()
    @State private var stage = PopupStage()
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion
    @Environment(\.screenPlaces) private var places
    @Environment(\.inSplitView) private var inSplitView
    /// The safe area's top as the screen gives it (0 where the system's bar on a side holds the status items).
    @State private var safeTop: CGFloat = 0

    var body: some View {
        let model = env.model
        // The system's bar on a side: the two buttons go there.
        let side = PaneSideControls(bar: places.sideBar?.frame, showsBack: !inSplitView)
        // With the panes being created here (shown at once, before the catalog lists them).
        let tabs = model.shownTabs(ref)
        let ws = model.catalog.workspace(ref)
        let tab = model.window.displayedTab(in: tabs, workspace: ws)
        let pane = tab.flatMap { model.window.focusedPane(in: $0) }
        let rm = reduceMotion || PhoneLaunch.reduceMotion
        // The popups' presence: the finger pulling one out drives it while it is down (`PopupPull`), else it
        // springs to 1 (open) or 0. The popup, the dim behind it and the content stepping back follow it together.
        let open = env.nav.popupOpen
        let progress = stage.pull.map { CGFloat($0.progress) } ?? (open ? 1 : 0)
        let motion = PopupMotion.animation(pulling: stage.pull != nil, reduceMotion: rm)
        // The tab list and the pane switcher dim what is behind them a little (the pane menu does not): how much
        // of the dim is drawn, 0…1.
        let dim = (env.nav.tabListOpen && tab != nil) || (env.nav.paneSwitcherOpen && pane != nil) ? progress : 0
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
                TopBar(env: env, ref: ref, tabs: tabs, tab: tab, paneId: pane, pager: pager, stage: stage, buttonsOnSide: side != nil)
                if env.netCapsule.enabled {
                    // Under the tab strip, over the content (nothing moves).
                    NetCapsuleView(store: env.netCapsule, machineId: ref.machineId,
                                   machines: model.connection.machines.filter { $0.id == ref.machineId })
                        .padding(.top, 60)
                }
            }
            // The content steps back a little while a popup is in front (the dim over it is the outside layer's).
            .modifier(Recede(progress: progress, reduceMotion: rm))
            .animation(motion, value: progress)
            // Its spring and a finger dragging a popup hold the layout (`LayoutRest`): a tab picked in the
            // list reports its size once the content is back.
            .onChange(of: open) { _, _ in
                if !rm { LayoutRest.shared.hold(.popup, settling: Spring(duration: 0.38, bounce: 0.18)) }
            }
            .holdsLayout(stage.pull != nil)
            #if DEBUG
            // The UI tests read the pager's counters here, the dim behind a popup (how much of it is drawn), the
            // phase of a finger pulling a popup out (`none` without one), the kind of the last command asked for,
            // and the selection ticks played.
            Text(verbatim: "pager").font(.system(size: 1)).opacity(0.02).frame(width: 2, height: 2)
                .allowsHitTesting(false)
                .accessibilityIdentifier("pane.pagerState")
                .accessibilityValue("commits=\(pager.commits) catches=\(pager.catches) recede=\(String(format: "%.2f", progress)) dim=\(String(format: "%.2f", dim)) pull=\(stage.pull?.phase.rawValue ?? "none") last=\(model.commands.log.last?.kind ?? "") ticks=\(stage.ticker.count)")
            #endif
            if let side, let bar = places.sideBar {
                // In the system's bar, beside the content: they do not step back with it.
                PaneSideButtons(env: env, ref: ref, tab: tab, paneId: pane, stage: stage, at: side, onRight: bar.onRight)
            }
            if open || stage.pull != nil {
                // A tap beside a popup closes it. Behind the tab list and the pane switcher the dim is drawn under
                // it, at the popup's progress (Reduce Motion: they fade together).
                Color.clear.contentShape(Rectangle())
                    .background(theme.color(.nativePopupDim).opacity(dim).animation(motion, value: dim))
                    .ignoresSafeArea()
                    .onTapGesture { withAnimation(.spring(duration: 0.3)) { env.nav.closePopups() } }
                    .transition(.opacity)
                    .accessibilityHidden(true)
                    .accessibilityIdentifier("popup.outside")
            }
            if env.nav.tabListOpen, let tab {
                TabList(env: env, ref: ref, tabs: tabs, current: tab.id, stage: stage, reduceMotion: rm, progress: progress, motion: motion)
            }
            if env.nav.paneSwitcherOpen, let tab, let pane {
                PaneSwitcher(env: env, ref: ref, tab: tab, current: pane, stage: stage, reduceMotion: rm, progress: progress, motion: motion)
            }
            if env.nav.paneMenuOpen, let tab, let pane {
                PaneMenu(env: env, ref: ref, tab: tab, pane: pane, stage: stage, reduceMotion: rm)
            }
        }
        // Where the safe area reaches the screen's top, the top row and what opens under it start lower, clear of
        // the display's rounded corner (`TopBar.cornerRoom`).
        .safeAreaPadding(.top, TopBar.cornerRoom(safeTop: safeTop))
        .onGeometryChange(for: CGFloat.self) { $0.safeAreaInsets.top } action: { safeTop = $0 }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { stage.width = $0 }
        .coordinateSpace(.named(PopupStage.space))
        .background(theme.color(.nativeCanvas).ignoresSafeArea())
        .toolbar(.hidden, for: .navigationBar)
        // The pane has its own bars and the keyboard at the bottom: no tab bar over it (on the way back it comes
        // in with Home: `TabBarAlongsideBack`).
        .toolbar(.hidden, for: .tabBar)
        // Close Tab, Close Pane from the pane menu: the confirmation dialog the iPad asks too.
        .touchCloseConfirmations(model)
        // Rename Tab… / Rename Pane… from the pane menu: the name in an alert's field (the iPad's window asks the same way).
        .modifier(RenameAlert(model: model, machineId: ref.machineId))
        .onAppear {
            model.select(workspace: ref); pager.reduceMotion = rm
            // Its changes (the pane menu shows "Changes…" with their count once known).
            _ = model.changesModel(machineId: ref.machineId, workspaceId: ref.workspaceId)
        }
        .onDisappear {
            env.nav.closePopups()
            if renameAsk != nil { model.cancelRename() }
        }
        // The workspace and pane shown: the pane switcher's recent capsules (kept on this device) and a visit (Recent).
        .onChange(of: env.nav.workspace == ref ? RecentWorkspaces.Visit(workspace: ref, paneId: pane) : nil, initial: true) { _, v in
            if let v, tab != nil {
                env.recents.visit(v.workspace, paneId: v.paneId)
                model.visits.visit(v.workspace)
            }
        }
        // The pane switcher or the pane menu opens: the keyboard goes first. The content recedes behind them, and
        // what held the keyboard as it receded is given the keyboard back as it comes forward again: over the field
        // of the menu's Find in Chat, which takes it meanwhile.
        .onChange(of: env.nav.paneSwitcherOpen || env.nav.paneMenuOpen) { _, open in
            // Not the resign action sent to nil: a terminal performs no action but copy and paste, so it went past
            // the terminal up the responder chain and the keyboard stayed.
            guard open else { return }
            UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows)
                .first { $0.isKeyWindow }?.endEditing(true)
        }
        // A file link in the chat: the viewer in a bottom sheet (FileSheet.swift).
        .modifier(PhoneFileSheetHost(env: env))
        .modifier(SubagentSheetHost(model: env.model))
        // A file link in a sub-agent's chat in the tasks or sub-agent sheet: the file sheet over that sheet.
        .environment(\.chatSheetFiles, ChatSheetFileHost { [env] in AnyView($0.modifier(PhoneFileSheetHost(env: env, active: { true }))) })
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

    /// A tab or pane of this machine waiting for its new name (not while it is sent): what, which, and why
    /// the last one was refused.
    private var renameAsk: String? {
        guard let r = env.model.dialogs.rename, r.machineId == ref.machineId, r.object != .workspace, !r.submitting else { return nil }
        return "\(r.object)/\(r.id)/\(r.takenError ?? "")"
    }
}

/// The popups' shared state on the pane screen: a finger pulling one out
/// from the pane button or down from the tab capsule (`PopupPull`: how far,
/// and over which tile of the pane switcher, row of the tab list, or recent
/// capsule under either), and where the tiles, capsules and rows are, in the
/// screen's coordinate space.
@MainActor @Observable final class PopupStage {
    static let space = "paneScreen"
    /// The tab list's "+" row (a new tab), among its rows.
    static let newTabRow = "+"
    /// The popup a recent capsule is in (`RecentSection`): its key and identifier start with it.
    enum Place: String { case paneSwitcher = "switcher", tabList = "tablist" }
    /// Set while a finger pulls a popup out of the pane button or the tab capsule (the popup follows it).
    private(set) var pull: PopupPull?
    /// The tile, row or recent capsule a release of that finger picks (marked).
    var hover: String?
    @ObservationIgnored var tiles: [String: CGRect] = [:]
    /// The recent capsules of both popups (`capsuleKey`) and the workspace each opens.
    @ObservationIgnored var capsules: [String: (frame: CGRect, workspace: WorkspaceRef)] = [:]
    /// The tab list's rows (tab ids, and `newTabRow`), and the part of the list on screen.
    @ObservationIgnored var rows: [String: CGRect] = [:]
    @ObservationIgnored var list: CGRect = .null
    /// The screen's width (the pane button's `PopupPull.StillZone` takes the status bar's right part from it).
    @ObservationIgnored var width: CGFloat = 0
    /// The pane button's frame while it stands in the system's bar on a side (`PaneSideControls`), and the side.
    @ObservationIgnored var sideButton: (frame: CGRect, onRight: Bool)?

    /// The corner the pane button's popups grow from: the top one on the button's side.
    var buttonCorner: UnitPoint { sideButton?.onRight == false ? .topLeading : .topTrailing }
    var buttonEdge: Alignment { sideButton?.onRight == false ? .leading : .trailing }
    /// How far under the top of a popup at `top` the pane button's middle is, while the button stands in the bar
    /// on a side: the popup grows from that height (0: from its top corner, the button in the top row).
    func buttonDrop(below top: CGFloat) -> CGFloat { sideButton.map { max(0, $0.frame.midY - top) } ?? 0 }
    /// The selection ticks of the screen's switching gestures: the pulls here, the tab capsule's swipes and the
    /// new-tab capsule past the last tab, a tab row carried in the tab list.
    let ticker = SelectionTicker()

    func tile(at p: CGPoint) -> String? { tiles.first { $0.value.contains(p) }?.key }
    /// A capsule's key: its popup's, its column's and its workspace's (one workspace can be in both columns).
    static func capsuleKey(_ place: Place, _ column: String, _ ws: WorkspaceRef) -> String {
        "\(capsulePrefix(place))\(column):\(ws.machineId)/\(ws.workspaceId)"
    }
    static func capsulePrefix(_ place: Place) -> String { "recent:\(place.rawValue):" }
    /// The capsule of `place` under `p`, and the workspace it opens.
    func capsule(at p: CGPoint, in place: Place) -> String? {
        capsules.first { $0.key.hasPrefix(Self.capsulePrefix(place)) && $0.value.frame.contains(p) }?.key
    }
    func recent(at p: CGPoint, in place: Place) -> WorkspaceRef? { capsule(at: p, in: place).flatMap { capsules[$0]?.workspace } }
    /// The capsules of `place` gone (its popup closed): the other popup's stay, as one opens while the other closes.
    func forgetCapsules(in place: Place) { capsules = capsules.filter { !$0.key.hasPrefix(Self.capsulePrefix(place)) } }
    /// The row under `p`, where the list shows it (not a row scrolled out of the list).
    func row(at p: CGPoint) -> String? {
        guard list.contains(p) else { return nil }
        return rows.first { $0.value.contains(p) }?.key
    }

    /// A finger starts pulling a popup out (`direction`: `PopupPull.Direction`); `present` puts it up, in place and
    /// at the pull's progress (no timed transition), so it and the dim behind it follow the finger from the first point.
    func begin(_ direction: PopupPull.Direction, reduceMotion: Bool, present: () -> Void) {
        var t = Transaction()
        t.disablesAnimations = true
        withTransaction(t) {
            pull = PopupPull(direction, reduceMotion: reduceMotion)
            hover = nil
            present()
        }
        ticker.begin()
    }

    /// The pulling finger is `dx`, `dy` from where it came down, over `target` (what a release there would pick): a
    /// selection tick each time the marked target changes to another.
    func move(dx: CGFloat, dy: CGFloat, over target: String?) {
        guard var p = pull else { return }
        p.move(dx: Double(dx), dy: Double(dy), over: target)
        pull = p
        if hover != p.target { hover = p.target }
        ticker.over(p.target)
    }

    /// The pulling finger lifted, or its touch was taken away (`PopupPull.release`): in the start region `close`
    /// closes the popup and nothing else changes; on a target `pick` takes it, a recent capsule opening its
    /// workspace (`open`); elsewhere the popup stays open. The popup and the dim go on from where the finger left them.
    func release(close: () -> Void, pick: (String) -> Void, open: (WorkspaceRef) -> Void) {
        guard let p = pull else { return }
        ticker.end()
        hover = nil
        withAnimation(.spring(duration: 0.35, bounce: 0.15)) {
            pull = nil
            switch p.release {
            case .close: close()
            case .stay: break
            case .pick(let target):
                if let ws = capsules[target]?.workspace { open(ws) } else { pick(target) }
            }
        }
    }
}

/// The popups' motion (`PopupPull`): under the finger the progress is drawn as it is, with nothing timed (Reduce
/// Motion: a fade where the phase changes); once the finger is up, a spring takes it to 1 or 0.
enum PopupMotion {
    static func animation(pulling: Bool, reduceMotion: Bool) -> Animation? {
        if pulling { return reduceMotion ? .easeInOut(duration: 0.2) : nil }
        return .spring(duration: 0.38, bounce: 0.18)
    }
}

// The content stepping back behind a popup (`Recede`) is SharedUI's: the iPad's tab overview uses it too.

/// Launch options of the UI tests (Reduce Motion cannot be switched from a test).
enum PhoneLaunch {
    static let reduceMotion = ProcessInfo.processInfo.arguments.contains("-YahuiReduceMotion")
}

/// The shown tab's pane and up to two tabs' on each side (`TabPagerPages`),
/// each a full page, side by side: the pager moves them with the capsule.
/// The pages are keyed by tab, so the page a drag brings in is the same view
/// when it becomes the shown one, and a page two away is still the one a
/// swipe back brings (its web view or terminal is not made again, and it does
/// not go back to the placeholder). A page that comes in while the pager
/// moves loads once it is at rest, shown or a direct neighbour.
struct PagerPages: View {
    let env: PhoneEnvironment
    let machineId: String
    let tabs: [TabInfo]
    let current: TabInfo
    let pager: TabPager
    let reduceMotion: Bool
    /// Which of the kept pages have loaded.
    @State private var kept = TabPagerPages()
    @Environment(\.theme) private var theme

    var body: some View {
        let shown = kept.pages(current: current.id, in: tabs.map(\.id), atRest: !pager.moving)
        let slots: [PagerSlotItem] = shown.compactMap { p in
            tabs.first { $0.id == p.tabId }.map { PagerSlotItem(tab: $0, slot: p.slot, loaded: p.loaded) }
        }
        let rm = reduceMotion || PhoneLaunch.reduceMotion
        GeometryReader { geo in
            ZStack(alignment: .topLeading) {
                ForEach(slots) { item in
                    PagerPage(loaded: item.loaded) { page(item.tab, slot: item.slot) }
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
        .onChange(of: shown, initial: true) { _, drawn in kept.drew(drawn) }
    }

    /// The page of the tab in `slot`: the shown one is active; a direct neighbour's terminal is drawn while the
    /// pager moves; a page two away stays off screen.
    @ViewBuilder private func page(_ t: TabInfo, slot: Int) -> some View {
        if let p = env.model.window.focusedPane(in: t) {
            PaneBody(env: env, machineId: machineId, tab: t, paneId: p, active: slot == 0, previewing: abs(slot) == 1 && pager.moving,
                     slot: slot)
        } else {
            Color.clear
        }
    }
}

/// Clips the left and right edges only: what is drawn above or below (a shadow) stays.
private struct SidesOnly: Shape {
    func path(in rect: CGRect) -> Path { Path(rect.insetBy(dx: 0, dy: -80)) }
}

/// A tab in one of the pager's slots (-2…2, `TabPagerPages`), and whether its page has loaded.
struct PagerSlotItem: Identifiable {
    let tab: TabInfo
    let slot: Int
    var loaded = true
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
    /// The back circle and the pane button stand in the system's bar on a side (`PaneSideButtons`), not here.
    var buttonsOnSide = false

    /// Back (44) and the bar's spacing: the room the strip leaves at the leading end.
    static let buttonRoom: CGFloat = 52
    /// The row's inset from the screen's sides, and its gap under the safe area's top.
    static let sideInset: CGFloat = 12
    static let topGap: CGFloat = 4

    /// The room added over the safe area's top so that the row keeps at least its side inset from the screen's top
    /// edge, clear of the display's rounded corner, where the safe area reaches that edge (the system's bar on a side
    /// holds the status items). None under a status bar.
    static func cornerRoom(safeTop: CGFloat) -> CGFloat { max(0, sideInset - topGap - safeTop) }

    var body: some View {
        // The capsule strip runs the bar's whole width under the two buttons;
        // the current tab's capsule sits between them with the neighbours'
        // ends showing beside it, next to the buttons. The pane
        // button is always there, so the capsule's length never changes.
        ZStack(alignment: .top) {
            TabCapsule(env: env, ref: ref, tabs: tabs, tab: tab, paneId: paneId, pager: pager, stage: stage,
                       leading: inSplitView || buttonsOnSide ? 0 : Self.buttonRoom, trailing: buttonsOnSide ? 0 : Self.buttonRoom)
            if !buttonsOnSide {
                HStack(spacing: 8) {
                    if !inSplitView { PaneBackButton(env: env) }
                    Spacer(minLength: 0).allowsHitTesting(false)
                    if let tab, let paneId {
                        PaneButton(env: env, ref: ref, tab: tab, current: paneId, stage: stage)
                    }
                }
            }
        }
        // iPadOS's window controls (top leading) in a window narrow enough for this layout: the row
        // starts after them, narrower by as much (none on iPhone and in a window filling the screen).
        .containerCornerOffset(.leading, sizeToFit: true)
        .padding(.horizontal, Self.sideInset)
        .padding(.top, Self.topGap)
    }
}

/// The back circle: the pane screen goes back to the list it came from.
struct PaneBackButton: View {
    let env: PhoneEnvironment
    @Environment(\.theme) private var theme

    var body: some View {
        Button { if !env.nav.path.isEmpty { env.nav.path.removeLast() } } label: {
            GlassCircle { Image(systemName: "chevron.left").font(.system(size: 17, weight: .semibold)).foregroundStyle(theme.color(.text)) }
        }
        .accessibilityLabel(PL10n.t("back"))
        .accessibilityIdentifier("pane.back")
    }
}

/// The back circle and the pane button in the system's bar on a side of the
/// screen (`PaneSideControls`: back where the system stands a pushed screen's
/// back button, the pane button under it), each with the tap and the drag it
/// has in the top row. They are beside the content, outside the safe area.
struct PaneSideButtons: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tab: TabInfo?
    let paneId: String?
    let stage: PopupStage
    /// Their places in the window's coordinates.
    let at: PaneSideControls
    let onRight: Bool

    var body: some View {
        GeometryReader { geo in
            let origin = geo.frame(in: .global).origin
            if let back = at.back {
                PaneBackButton(env: env).position(x: back.x - origin.x, y: back.y - origin.y)
            }
            if let tab, let paneId {
                PaneButton(env: env, ref: ref, tab: tab, current: paneId, stage: stage, sideBarOnRight: onRight)
                    .position(x: at.paneButton.x - origin.x, y: at.paneButton.y - origin.y)
            }
        }
    }
}

/// The tab capsule: the current tab in the middle, the neighbours' capsules
/// beside it with their edges showing (design: Tabs › iPhone). A drag
/// sideways that starts here is the tab pager (the capsules move with the
/// pages); a tap opens every tab; a drag down opens them under the finger
/// and back up closes them again (`PopupPull`), and letting go on one switches
/// to it at once, and on a recent capsule under them opens that workspace
/// (elsewhere: the list stays open; back where it began: it closes), as the
/// pane button does with the panes; VoiceOver: adjustable. On the last tab,
/// where the runtime offers a new tab, a further swipe toward the next tab
/// pulls a new-tab capsule out of the strip's right end (`TabPagerAdd`).
/// A selection tick for each tab change a swipe makes, and as the new-tab
/// capsule is armed and disarmed.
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
    /// A finger is on the capsule (reset when the touch ends or is taken away).
    @GestureState private var touching = false
    /// The pull down opened the tab list (it follows the finger).
    @State private var pulling = false
    /// The new-tab capsule a swipe past the last tab pulls out.
    @State private var add = TabPagerAdd(lastTab: false, canAdd: false)
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    /// How much of each neighbour's capsule shows beside the current one
    /// (next to the buttons), and the gap between capsules.
    static let peek: CGFloat = 14
    static let gap: CGFloat = 8
    /// The new-tab capsule's way under the pane button before it pushes the
    /// strip, and its width: armed (`TabPagerAdd.armAt`), it is all in view.
    static let addHidden: CGFloat = peek + 2
    static let addWidth = CGFloat(TabPagerAdd.armAt) - addHidden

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
        // The pages' range: a drag of a whole page shows the edge of the capsule two away where it rests after the swipe.
        let slots: [PagerSlotItem] = TabPagerPages.slots(current: tab?.id, in: ids).compactMap { id, slot in
            tabs.first { $0.id == id }.map { PagerSlotItem(tab: $0, slot: slot) }
        }
        GeometryReader { geo in
            let f = Self.frame(area: geo.size.width, leading: leading, trailing: trailing)
            let w = max(geo.size.width, 1)
            let rm = reduceMotion || PhoneLaunch.reduceMotion
            // The new-tab capsule comes out from under the pane button, then the strip makes room for it as the
            // finger goes on; Reduce Motion: it takes the current capsule's place, faded in while armed.
            let room = rm ? 0 : max(0, CGFloat(add.pulled) - Self.addHidden)
            ZStack(alignment: .topLeading) {
                if tab == nil {
                    face(nil, current: true).frame(width: f.width, height: 44).offset(x: f.x)
                }
                ForEach(slots) { item in
                    face(item.tab, current: item.slot == 0)
                        .frame(width: f.width, height: 44)
                        .offset(x: f.x - room)
                        .modifier(PagerSlot(pager: pager, slot: item.slot, pitch: f.width + Self.gap, reduceMotion: false))
                        .opacity(item.slot == 0 || !pager.reduceMotion ? 1 : 0)
                        .opacity(item.slot == 0 && rm ? 1 - add.shown : 1)
                }
                if add.shown > 0 {
                    newTabFace(armed: add.armed)
                        .frame(width: rm ? f.width : Self.addWidth, height: 44)
                        .offset(x: rm ? f.x : f.x + f.width + Self.gap + max(0, Self.addHidden - CGFloat(add.pulled)) - room)
                        .modifier(PagerSlot(pager: pager, slot: 0, pitch: f.width + Self.gap, reduceMotion: false))
                        .opacity(add.shown)
                        .transition(.opacity)
                }
            }
            .animation(rm ? .easeInOut(duration: 0.2) : nil, value: add.shown)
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
            // A touch taken away (the system, a lift): the pager settles from where it is (and lets the layout rest);
            // a pull ends as a release where the finger was.
            .onChange(of: touching) { _, t in
                if !t, axis == .horizontal {
                    axis = nil
                    pager.end(velocity: 0) { s in settled(s, ids: ids) }
                    endSwipe(cancelled: true)
                } else if !t, pulling {
                    axis = nil
                    endPull()
                }
            }
        }
        .frame(height: 44)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(faceText(tab, current: true).text.spoken)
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

    /// One gesture for the capsule: a touch during a settle catches it; a
    /// sideways move is the pager; a tap opens the tab list; a drag down
    /// opens it under the finger, back up closes it, and letting go on a row
    /// picks it (on a recent capsule: opens its workspace).
    private func drag(hasPrevious: Bool, hasNext: Bool, ids: [String]) -> some Gesture {
        DragGesture(minimumDistance: 0, coordinateSpace: .named(PopupStage.space))
            .updating($touching) { _, t, _ in t = true }
            .onChanged { v in
                let dx = v.translation.width, dy = v.translation.height
                if axis == nil {
                    if pager.settling {
                        beginSwipe(hasPrevious: hasPrevious, hasNext: hasNext)
                    } else if hypot(dx, dy) >= 10 {
                        if abs(dx) > abs(dy) { beginSwipe(hasPrevious: hasPrevious, hasNext: hasNext) } else { axis = .vertical }
                    }
                }
                switch axis {
                case .horizontal?: swipe(dx)
                case .vertical?: pull(dx: dx, dy: dy, at: v.location)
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
                    endSwipe(cancelled: false)
                case .vertical?:
                    if pulling { endPull() }
                case nil:
                    if hypot(dx, dy) < 10 { open() }
                }
            }
    }

    /// A sideways move, or a touch during a settle: the pager follows the finger (from the shown tab, for the
    /// selection ticks). On the last tab, where the runtime offers a new tab (the "+" row's capability), the
    /// finger past it pulls out the new-tab capsule.
    private func beginSwipe(hasPrevious: Bool, hasNext: Bool) {
        axis = .horizontal
        pager.begin(hasPrevious: hasPrevious, hasNext: hasNext)
        add = TabPagerAdd(lastTab: tab != nil && !hasNext, canAdd: env.model.canNewTab(ref).isEnabled,
                          reduceMotion: reduceMotion || PhoneLaunch.reduceMotion)
        stage.ticker.begin(on: tab?.id)
    }

    /// The swiping finger moved `dx` from where it came down: the pager, and the new-tab capsule past the last
    /// tab (a tick as it is armed, and as it is disarmed).
    private func swipe(_ dx: CGFloat) {
        pager.change(dx)
        var a = add
        a.move(pastLast: Double(pager.pastLast))
        guard a != add else { return }
        add = a
        stage.ticker.over(a.armed ? PopupStage.newTabRow : tab?.id)
    }

    /// The swiping finger lifted, or its touch was taken away (`cancelled`): the new-tab capsule goes back, and
    /// a new tab is asked for only when it was armed and the finger lifted.
    private func endSwipe(cancelled: Bool) {
        let release = add.release(cancelled: cancelled)
        withAnimation(reduceMotion || PhoneLaunch.reduceMotion ? .easeInOut(duration: 0.2) : .spring(duration: 0.35, bounce: 0.15)) {
            add = TabPagerAdd(lastTab: false, canAdd: false)
        }
        stage.ticker.end()
        if release == .newTab { newTab() }
    }

    /// The new-tab flow: the tab list's "+" (the agent choice when Settings asks for one).
    private func newTab() {
        let m = env.model, ws = ref
        Task { await m.newTab(in: ws) }
    }

    /// The finger went down from the capsule: the tab list comes under it and follows it both ways (`PopupPull`;
    /// the row or recent capsule under it marked once the pull is open).
    private func pull(dx: CGFloat, dy: CGFloat, at p: CGPoint) {
        if !pulling {
            guard dy > 0 else { return }
            pulling = true
            stage.begin(.down, reduceMotion: reduceMotion || PhoneLaunch.reduceMotion) {
                env.nav.closePopups()
                env.nav.tabListOpen = true
            }
        }
        stage.move(dx: dx, dy: dy, over: stage.row(at: p) ?? stage.capsule(at: p, in: .tabList))
    }

    /// The pulling finger lifted: back where it began the list closes; on a row its tab (or a new tab), on a
    /// recent capsule its workspace on the pane it showed last; elsewhere the list stays open.
    private func endPull() {
        pulling = false
        stage.release(close: { env.nav.tabListOpen = false }, pick: pick,
                      open: { env.recents.open($0, model: env.model, nav: env.nav) })
    }

    /// A row of the tab list, let go on: its tab, or a new tab (the "+").
    private func pick(_ row: String) {
        env.nav.tabListOpen = false
        if row == PopupStage.newTabRow {
            newTab()
        } else if let t = tabs.first(where: { $0.id == row }) {
            env.model.window.selectTab(t.id, in: t.workspaceId)
        }
    }

    /// The pager committed a swipe: its tab, with a selection tick (none for a swipe that went back).
    private func settled(_ s: TabSwipe.Settle, ids: [String]) {
        let n = TabCarousel.neighbours(of: tab?.id, in: ids)
        guard let ws = tab?.workspaceId, let t = s == .next ? n.next : s == .previous ? n.previous : nil else { return }
        stage.ticker.over(t)
        env.model.window.selectTab(t, in: ws)
    }

    private func open() { withAnimation(.spring(duration: 0.35)) { env.nav.closePopups(); env.nav.tabListOpen = true } }

    /// What a tab's capsule says (`TabCapsuleFace`; VoiceOver and the UI tests read the current one's), and
    /// the facts of the pane it shows. The connection state only on the current tab's, while not healthy.
    private func faceText(_ t: TabInfo?, current: Bool) -> (text: TabCapsuleFace, facts: PaneFacts?) {
        let model = env.model
        let slot = ConnectionSlot.of(phase: model.connection.phase, hubs: model.connection.hubs,
                                     machines: model.connection.machines, settled: model.connection.discoverySettled)
        let facts = t.flatMap { model.window.focusedPane(in: $0) }.map { PaneFacts(model: model, machineId: ref.machineId, paneId: $0) }
        let text = TabCapsuleFace(paneTitle: facts?.title, tabTitle: t?.label ?? model.catalog.workspace(ref)?.label ?? "",
                                  connection: current && slot != .healthy ? slot.text : nil, muted: facts?.muted == true)
        return (text, facts)
    }

    /// A tab's capsule: its pane's agent mark and title (the main line, with the attention dot, or the muted
    /// glyph in its place), and under it the tab's title, or the connection state (the current tab, when not healthy).
    private func face(_ t: TabInfo?, current: Bool) -> some View {
        let (text, facts) = faceText(t, current: current)
        return VStack(spacing: 1) {
            HStack(spacing: 4) {
                if let kind = facts?.agentKind { AgentMark(kind: kind, size: 13) }
                Text(text.main).font(.subheadline.weight(.semibold)).lineLimit(1)
                    .foregroundStyle(theme.color(.text))
                if facts?.attention == true { Circle().fill(theme.color(.attention)).frame(width: 6, height: 6) }
                else if facts?.muted == true { MutedMark() }
            }
            if let second = text.second {
                if text.secondIsConnection {
                    Text(second).font(.caption2).foregroundStyle(theme.color(.attention)).lineLimit(1)
                } else {
                    Text(second).font(.caption2).foregroundStyle(.secondary).lineLimit(1)
                }
            }
        }
        .padding(.horizontal, 14)
        .frame(height: 44)
        .frame(maxWidth: .infinity)
        .glassEffect(.regular.interactive(), in: Capsule())
    }

    /// The new-tab capsule pulled out past the last tab: "+" on the capsules' glass, filled a little once armed.
    private func newTabFace(armed: Bool) -> some View {
        Image(systemName: "plus").font(.system(size: 17, weight: .semibold)).foregroundStyle(theme.color(.link))
            .frame(maxWidth: .infinity, maxHeight: .infinity)
            .background(Capsule().fill(theme.color(.link).opacity(armed ? 0.16 : 0)))
            .glassEffect(.regular, in: Capsule())
            .animation(.spring(duration: 0.2), value: armed)
    }
}

/// The collapsed pane map: the tab's split tree in miniature, the current
/// pane filled; always shown. A tap opens the pane menu; a
/// drag from it shows the pane switcher under the finger and back onto the
/// button, or up above it into the status bar, hides it again (`PopupPull`,
/// its `StillZone`), and letting go on a pane switches to it at once, and on
/// a recent capsule opens that workspace (elsewhere: the switcher stays open;
/// on the button or above it: it closes). In the system's bar on a side of
/// the screen (`PaneSideButtons`) the whole bar is where nothing comes: the
/// switcher follows the finger once it is in the content beside the bar.
struct PaneButton: View {
    let env: PhoneEnvironment
    let ref: WorkspaceRef
    let tab: TabInfo
    let current: String
    let stage: PopupStage
    /// It stands in the system's bar on a side: at the screen's right edge, or its left (nil: in the top row).
    var sideBarOnRight: Bool?
    /// The finger left the tap's radius (a drag, not a tap).
    @State private var dragging = false
    /// The drag left the still zone and put the switcher up (`PopupStage.begin`).
    @State private var pulling = false
    /// The button's frame in the screen's coordinate space (`PopupStage.space`) at rest, for the still zone. Kept
    /// while a drag is under way (the button steps back with the content behind the switcher).
    @State private var rest: CGRect = .zero
    /// A finger is on the button (reset when the touch ends or is taken away).
    @GestureState private var touching = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let rects = PaneMap.rects(tab.layout, paneIds: tab.paneIds, gap: 0.08)
        MiniMap(rects: rects, current: current, attention: Set(tab.paneIds.filter { PaneFacts(model: env.model, machineId: ref.machineId, paneId: $0).attention }))
            .frame(width: 24, height: 24)
            .frame(width: 44, height: 44)
            .glassEffect(.regular.interactive(), in: RoundedRectangle(cornerRadius: 12))
            .contentShape(Rectangle())
            .onGeometryChange(for: CGRect.self) { $0.frame(in: .named(PopupStage.space)) } action: { f in
                if !dragging { rest = f }
                stage.sideButton = sideBarOnRight.map { (f, $0) }
            }
            .gesture(DragGesture(minimumDistance: 0, coordinateSpace: .named(PopupStage.space))
                .updating($touching) { _, t, _ in t = true }
                .onChanged { v in
                    let dx = v.translation.width, dy = v.translation.height
                    // Out of the tap's radius: a drag (shorter, a tap).
                    if !dragging, hypot(dx, dy) > PopupPull.startRadius { dragging = true }
                    guard dragging else { return }
                    let zone = if let sideBarOnRight {
                        PopupPull.StillZone(sideBarButtonMinX: rest.minX, maxX: rest.maxX, onRight: sideBarOnRight, downAt: v.startLocation.x)
                    } else {
                        PopupPull.StillZone(buttonMinX: rest.minX, minY: rest.minY, maxY: rest.maxY, width: stage.width,
                                            downAt: v.startLocation.x, v.startLocation.y)
                    }
                    let direction = PopupPull.Direction.away(zone)
                    // The switcher is put up only once the finger is out of the still zone: on the way up into the
                    // status bar nothing of it comes (the pane menu and the keyboard stay as they are).
                    if !pulling, PopupPull.reach(direction, dx: dx, dy: dy) > PopupPull.startRadius {
                        pulling = true
                        stage.begin(direction, reduceMotion: reduceMotion || PhoneLaunch.reduceMotion) {
                            env.nav.tabListOpen = false
                            env.nav.paneMenuOpen = false
                            env.nav.paneSwitcherOpen = true
                        }
                    }
                    guard pulling else { return }
                    stage.move(dx: dx, dy: dy, over: stage.tile(at: v.location) ?? stage.capsule(at: v.location, in: .paneSwitcher))
                }
                .onEnded { _ in
                    guard dragging else {
                        // A tap: the pane menu (or closes it).
                        withAnimation(.spring(duration: 0.32)) {
                            let was = env.nav.paneMenuOpen
                            env.nav.closePopups()
                            env.nav.paneMenuOpen = !was
                        }
                        return
                    }
                    endDrag()
                })
            // A touch taken away: the drag ends as a release where the finger was.
            .onChange(of: touching) { _, t in if !t, dragging { endDrag() } }
            .accessibilityLabel(PL10n.t("pane.menu"))
            .accessibilityValue(PL10n.count("tab.panes", tab.paneIds.count))
            .accessibilityIdentifier("pane.map")
            .accessibilityAddTraits(.isButton)
            .accessibilityAction { withAnimation { env.nav.closePopups(); env.nav.paneMenuOpen = true } }
    }

    /// The dragging finger lifted: in the still zone the switcher closes (a drag that never left it put up
    /// nothing); on a tile its pane, on a recent capsule its workspace on the pane it showed last; elsewhere the
    /// switcher stays open.
    private func endDrag() {
        dragging = false
        guard pulling else { return }
        pulling = false
        stage.release(close: { env.nav.paneSwitcherOpen = false },
                      pick: { pane in
                          env.model.window.focusPane(pane, in: tab.id)
                          env.nav.paneSwitcherOpen = false
                      },
                      open: { env.recents.open($0, model: env.model, nav: env.nav) })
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
    /// Its slot in the tab pager (`TabPagerPages`; 0: the shown tab's).
    var slot = 0
    @Environment(\.theme) private var theme
    @Environment(\.screenPlaces) private var places

    var body: some View {
        let model = env.model
        let pane = model.catalog.catalog(machineId)?.pane(paneId)
        let sideBar = places.sideBar != nil
        Group {
            if pane == nil, model.pendingPane(machineId, paneId) != nil, model.paneMode(machineId, paneId) != .chat {
                // A shell pane being created here: its terminal, still empty.
                theme.color(.terminalBackground).ignoresSafeArea(edges: .bottom)
                    .accessibilityIdentifier(active ? "pane.newTerminal" : "pane.newTerminal.neighbour")
            } else if case .other(let kind)? = pane?.content {
                Text(PL10n.t("pane.notTerminal", kind)).foregroundStyle(.secondary).padding().frame(maxHeight: .infinity)
            } else if model.chatUnreachable(machineId, paneId) {
                // A conversation never read on a machine no hub reaches: nothing to draw until it is back.
                ContentUnavailableView(L10n.t("plate.unreachable", model.machineName(machineId)), systemImage: "network.slash",
                                       description: Text(L10n.t("plate.unreachableMessage")))
                    .accessibilityIdentifier(active ? "pane.unreachable" : "pane.unreachable.neighbour")
            } else if model.paneMode(machineId, paneId) == .chat, model.chatRenderer(machineId, paneId) == .zerokit {
                // ZeroKit draws the conversation above the native message box, below the top bar as the chat page is:
                // nothing of it is drawn under the status bar or the bar.
                ZeroKitTouchChatPane(model: model, machineId: machineId, paneId: paneId, interactive: active,
                                     automaticallyHideComposer: model.preferences.automaticallyHidesInput(
                                         paneMuted: model.isPaneMuted(machineId, paneId), tabMuted: tab.muted,
                                         multiPaneOnTouch: false, focused: true))
                .modifier(BoxBottomAsSide(on: sideBar))
            } else if model.paneMode(machineId, paneId) == .chat {
                // A bound conversation, or an agent being started (the page draws its launch):
                // the page above, the native message box under it.
                let controller = ChatViewRegistry.shared.controller(machineId: machineId, paneId: paneId, model: model)
                VStack(spacing: 0) {
                    ChatPhoneView(controller: controller,
                                  session: model.chatSession(machineId, paneId),
                                  launchJSON: model.paneLaunch(machineId, paneId)?.json,
                                  metaJSON: ChatMeta.json(model: model, machineId: machineId, paneId: paneId, extra: ["nativeComposer": true]),
                                  themeId: theme.id, interactive: active, terminalId: pane?.terminalId,
                                  automaticallyHideComposer: model.preferences.automaticallyHidesInput(
                                      paneMuted: model.isPaneMuted(machineId, paneId), tabMuted: tab.muted,
                                      multiPaneOnTouch: false, focused: true))
                        .accessibilityIdentifier(active ? "pane.chat" : "pane.chat.neighbour")
                    ComposerBoxView(app: model, link: controller.composerLink, interactive: active)
                }
                .modifier(BoxBottomAsSide(on: sideBar))
            } else {
                TerminalPane(env: env, machineId: machineId, tab: tab, paneId: paneId, active: active, previewing: previewing, slot: slot)
            }
        }
        .id("\(machineId)/\(paneId)")
    }
}

/// A chat's bottom where the system keeps its bar on a side: no home indicator is drawn at the screen's bottom
/// edge there, so the message box's glass keeps the distance from that edge that it keeps from the screen's side
/// (`ComposerMetrics.sideInset`) instead of standing over the bottom safe area. A docked keyboard's inset stays as
/// it is: the box rides on the keyboard. A terminal is not given this: its background already reaches the edge.
struct BoxBottomAsSide: ViewModifier {
    let on: Bool
    /// The docked keyboard's part of the bottom safe area (0 while none is shown).
    @State private var keyboard: CGFloat = 0

    func body(content: Content) -> some View {
        if on {
            content
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    Color.clear.frame(height: max(0, ComposerMetrics.sideInset - ComposerMetrics.bottomInset - keyboard))
                }
                .background { Color.clear.onGeometryChange(for: CGFloat.self) { $0.safeAreaInsets.bottom } action: { keyboard = $0 } }
                .ignoresSafeArea(.container, edges: .bottom)
        } else {
            content
        }
    }
}
#endif
