import Foundation

/// Moving panes and tabs by touch (iPad, a foldable iPhone laid flat): what a
/// carried pane or tab would do where the finger is, the layout that shows the
/// result while it is held, the split preview, the tab capsule's swipe and the
/// tab overview's grid. Which targets are offered comes from the source's
/// capability entries and this device's settings (`PaneDropOffer`), whether
/// they can run now from the commands' `Availability` (`pane.swap`,
/// `pane.move`, `tab.move`), never from the backend. Herdr is written once, on
/// release.
public enum TouchDrop {
    /// What letting go here would do.
    public enum Outcome: Equatable, Sendable {
        /// Back on its own place (its hole, its own tab): nothing, it springs home.
        case home
        /// `pane.swap` with a pane (of its own tab, or of another where the runtime swaps across tabs).
        case swap(String)
        /// `pane.move` beside a pane (of its own tab or another).
        case beside(tabId: String, paneId: String, direction: PaneDirection)
        /// `pane.move` into a tab (Herdr places it).
        case tab(String)
        /// `pane.move` into a new tab of the pane's own workspace.
        case newTab
        /// `pane.move` into a new tab of another workspace (`pane.move:other_workspace`): its row in the
        /// sidebar, or ＋ while that workspace is shown.
        case newTabIn(String)
        /// `tab.move`: the carried tab goes before `before` (nil: the end).
        case reorder(tabId: String, before: String?)
        /// Not a target: the capsule at the finger says why.
        case refused(String)

        /// Letting go here does something (or springs home on purpose).
        public var accepted: Bool {
            if case .refused = self { return false }
            return true
        }

        public var reason: String? {
            if case .refused(let r) = self { return r }
            return nil
        }

        /// The words on the target under the finger: what letting go does,
        /// or why it is refused. Nil where nothing is said (home, a tab
        /// taking another's place, which shows as the tabs making room).
        public var label: String? {
            switch self {
            case .swap: L10n.t("drop.swap")
            case .beside, .tab: L10n.t("drop.moveHere")
            case .newTab, .newTabIn: L10n.t("drop.newTab")
            case .refused(let r): r
            case .home, .reorder: nil
            }
        }
    }

    /// What is carried by touch: a pane, with what its runtime offers for it,
    /// or a tab.
    public enum Carried: Equatable, Sendable {
        case pane(Pane)
        case tab(machineId: String, tabId: String)

        public var pane: Pane? {
            if case .pane(let p) = self { return p }
            return nil
        }
    }

    /// The one Herdr command a release runs.
    public enum Command: Equatable, Sendable {
        case swap(machineId: String, paneId: String, with: String)
        case move(machineId: String, paneId: String, to: AppModel.PaneDestination)
        case moveTab(machineId: String, tabId: String, before: String?)
    }

    /// The command letting `carried` go with `outcome` runs; nil for home, a
    /// refusal, or an outcome that does not fit what is carried.
    public static func command(_ carried: Carried, _ outcome: Outcome) -> Command? {
        switch (carried, outcome) {
        case let (.pane(p), .swap(other)):
            return .swap(machineId: p.machineId, paneId: p.paneId, with: other)
        case let (.pane(p), .beside(tab, other, d)):
            return .move(machineId: p.machineId, paneId: p.paneId, to: .beside(tabId: tab, paneId: other, direction: d))
        case let (.pane(p), .tab(tab)):
            return .move(machineId: p.machineId, paneId: p.paneId, to: .tab(tab))
        case let (.pane(p), .newTab):
            return .move(machineId: p.machineId, paneId: p.paneId, to: .newTab)
        case let (.pane(p), .newTabIn(w)):
            return .move(machineId: p.machineId, paneId: p.paneId, to: .newTabIn(w))
        case let (.tab(machine, _), .reorder(tab, before)):
            return .moveTab(machineId: machine, tabId: tab, before: before)
        default:
            return nil
        }
    }

    /// The pane being carried, with what its runtime offers for it now.
    public struct Pane: Equatable, Sendable {
        public var machineId: String
        public var paneId: String
        public var tabId: String
        /// `pane.move` for this pane (AppModel.canMovePane: refused out of a zoomed tab).
        public var move: Availability
        /// The pane's own workspace (nil: not known to the caller; every workspace shown is then its own).
        public var workspaceId: String?

        public init(machineId: String, paneId: String, tabId: String, move: Availability, workspaceId: String? = nil) {
            self.machineId = machineId; self.paneId = paneId; self.tabId = tabId; self.move = move
            self.workspaceId = workspaceId
        }
    }

    /// Over the plate `plate` of `tab` (its layout `layout`, on `machineId`), at `x`, `y`
    /// relative to the plate (0…1): the zone of what `target` offers there
    /// (`PaneDrop.zone`, `AppModel.paneDropTarget`), refused with its reason
    /// when that command cannot run now, or a docked pane would leave a half
    /// under the fold threshold (`fits`). Its own plate, and a side of a plate
    /// of its tab it already sits on as that plate's sibling, are home. Nil
    /// where nothing is offered: not a target, nothing is shown.
    public static func overPlate(_ p: Pane, plate: String, tab: String, layout: LayoutTree?, machineId: String,
                                 x: Double, y: Double, target: PaneDropTarget, fits: (PaneDirection) -> Bool) -> Outcome? {
        guard machineId == p.machineId else { return .refused(L10n.t("drop.otherMachine")) }
        if tab == p.tabId, plate == p.paneId { return .home }
        switch PaneDrop.zone(x: x, y: y, plate: plate, offer: target.offer) {
        case nil, .tab?:
            return nil
        case .swap?:
            return target.swap.isEnabled ? .swap(plate) : .refused(target.swap.reason ?? L10n.t("drop.cannotSwap"))
        case let .beside(_, d)?:
            if tab == p.tabId, let layout, PaneDrop.isHome(layout, pane: p.paneId, beside: plate, d) { return .home }
            if !target.move.isEnabled { return .refused(target.move.reason ?? L10n.t("drop.cannotMove")) }
            return fits(d) ? .beside(tabId: tab, paneId: plate, direction: d) : .refused(L10n.t("drop.tooSmall"))
        }
    }

    /// Over a tab (a capsule tab, an overview card): its own tab is home;
    /// another takes the pane when `moveTo` allows.
    public static func overTab(_ p: Pane, tab: String, machineId: String, moveTo: Availability) -> Outcome {
        guard machineId == p.machineId else { return .refused(L10n.t("drop.otherMachine")) }
        if tab == p.tabId { return .home }
        return moveTo.isEnabled ? .tab(tab) : .refused(moveTo.reason ?? L10n.t("drop.cannotMove"))
    }

    /// Over ＋ (New Tab) of the workspace shown (`workspace`, nil: the pane's own): a new tab of it holding
    /// the pane. Of another workspace (shown after a rest on its row) as far as `toWorkspace`
    /// (`AppModel.canMovePane(_:_:toWorkspace:)`) allows.
    public static func overNewTab(_ p: Pane, machineId: String, workspace: String? = nil,
                                  toWorkspace: Availability = .hidden) -> Outcome {
        guard machineId == p.machineId else { return .refused(L10n.t("drop.otherMachine")) }
        if let workspace, let own = p.workspaceId, workspace != own {
            return toWorkspace.isEnabled ? .newTabIn(workspace) : .refused(toWorkspace.reason ?? L10n.t("drop.cannotMove"))
        }
        return p.move.isEnabled ? .newTab : .refused(p.move.reason ?? L10n.t("drop.cannotMove"))
    }

    /// Over the sidebar's row of `workspace` (on `machineId`): the pane's own workspace is home; another
    /// takes the pane into a new tab as far as `toWorkspace` (`AppModel.canMovePane(_:_:toWorkspace:)`)
    /// allows. Nil where it is not a target (another machine or runtime, no capability: the row is dimmed,
    /// takes no drop and does not open on a rest).
    public static func overWorkspace(_ p: Pane, workspace: String, machineId: String, toWorkspace: Availability) -> Outcome? {
        guard machineId == p.machineId else { return nil }
        if workspace == p.workspaceId { return .home }
        if toWorkspace.isHidden { return nil }
        return toWorkspace.isEnabled ? .newTabIn(workspace) : .refused(toWorkspace.reason ?? L10n.t("drop.cannotMove"))
    }

    /// A tab carried over another tab of the same row (`ids` in order): it
    /// takes that tab's place, the tabs between making room. Over itself: home.
    public static func overTab(carrying tab: String, onto other: String, ids: [String], move: Availability) -> Outcome {
        guard tab != other, let from = ids.firstIndex(of: tab), let to = ids.firstIndex(of: other) else { return .home }
        guard move.isEnabled else { return .refused(move.reason ?? L10n.t("drop.cannotMove")) }
        var out = ids
        out.insert(out.remove(at: from), at: to)
        return .reorder(tabId: tab, before: to + 1 < out.count ? out[to + 1] : nil)
    }

    /// Both halves of a plate split for a pane docked on side `d` keep at least
    /// `threshold` cells: the plate (`width` × `height` points) less one `gap`,
    /// halved along the split, each half less its header and insets (`side`
    /// at each side, `inset` at the bottom: `TouchLayout.cells`).
    public static func fits(width: Double, height: Double, direction d: PaneDirection, gap: Double, header: Double,
                            inset: Double, side: Double? = nil, cellWidth: Double, cellHeight: Double,
                            threshold: TouchLayout.FoldThreshold = .touch) -> Bool {
        let half: PaneGeometry.Rect = switch d {
        case .left, .right: PaneGeometry.Rect(x: 0, y: 0, width: (width - gap) / 2, height: height)
        case .up, .down: PaneGeometry.Rect(x: 0, y: 0, width: width, height: (height - gap) / 2)
        }
        let c = TouchLayout.cells(plate: half, header: header, inset: inset, side: side, cellWidth: cellWidth, cellHeight: cellHeight)
        return c.cols >= threshold.cols && c.rows >= threshold.rows
    }

    /// The layout of the tab shown (`tabId`, `layout`) as it would be after
    /// `outcome`, for the pane `paneId` carried; nil when it does not change
    /// (home, refused, a reorder).
    public static func preview(_ layout: LayoutTree, tabId: String, carrying paneId: String, sourceTab: String,
                               outcome: Outcome) -> LayoutTree? {
        switch outcome {
        case .swap(let other):
            // Across tabs each pane takes the other's place in its tab.
            let ids = layout.paneIds
            return ids.contains(paneId) || ids.contains(other) ? layout.swapping(paneId, other) : nil
        case let .beside(t, other, d):
            guard t == tabId else { return nil }
            return (layout.removing(paneId) ?? layout).inserting(paneId, beside: other, d)
        case .tab(let t):
            // The shown tab is the source: the pane leaves it. (Shown, the destination keeps Herdr's placement.)
            return tabId == sourceTab && t != tabId ? layout.removing(paneId) : nil
        case .newTab, .newTabIn:
            return tabId == sourceTab ? layout.removing(paneId) : nil
        case .home, .reorder, .refused:
            return nil
        }
    }

    /// Where the plates of the shown tab (`tabId`, `layout`, `plates` now, by
    /// pane id, in an area `width` × `height` with `gap` between plates) go
    /// when `outcome` lands for the pane `paneId` of `sourceTab`: a swap
    /// exchanges the two plates' places (across tabs the carried plate takes
    /// the other's), a pane leaving the shown tab gives its room to the
    /// others, a pane docked beside a plate takes half of it (in its own tab
    /// the others take its room first). Nil when nothing in the shown tab moves.
    public static func landing(_ layout: LayoutTree, tabId: String, plates: [String: PaneGeometry.Rect], carrying paneId: String,
                               sourceTab: String, outcome: Outcome, width: Double, height: Double,
                               gap: Double) -> [String: PaneGeometry.Rect]? {
        if case .swap(let other) = outcome, let a = plates[paneId], let b = plates[other] {
            var out = plates
            out[paneId] = b
            out[other] = a
            return out
        }
        guard let tree = preview(layout, tabId: tabId, carrying: paneId, sourceTab: sourceTab, outcome: outcome) else { return nil }
        let placed = PaneGeometry.layout(tree, width: width, height: height, gap: gap).panes
        return Dictionary(placed.map { ($0.id, $0.rect) }, uniquingKeysWith: { a, _ in a })
    }

    /// Whether letting `carried` go with `outcome` (nil: over no target) changes anything: only then does its
    /// picture travel to where it lands. A release that changes nothing (its own place, a refusal, no target) ends
    /// the picture where it was let go, and the plate shows at its place at once: no second motion.
    public static func changes(_ carried: Carried, _ outcome: Outcome?) -> Bool {
        outcome.flatMap { command(carried, $0) } != nil
    }

    /// The one scale at which a plate's picture of `size` covers a place of `place` (its top leading corner on the
    /// place's, the rest clipped): a picture is never squashed into a place of another shape.
    public static func pictureScale(_ size: CGSize, covering place: CGSize) -> CGFloat {
        guard size.width > 0, size.height > 0 else { return 1 }
        return max(place.width / size.width, place.height / size.height)
    }

    /// The id the split preview gives the pane a split would make.
    public static let newPaneId = "touch-drop-new-pane"

    /// Split Right / Split Down of `paneId` as it will look: the pane at half,
    /// the new pane (`newPaneId`) after it.
    public static func splitPreview(_ layout: LayoutTree, paneId: String, down: Bool) -> LayoutTree {
        layout.inserting(newPaneId, beside: paneId, down ? .down : .right)
    }
}

/// A pane or tab carried by touch, from its lift until its drag session
/// ends (dropped, let go over nothing, cancelled): what is carried, the
/// target under the finger and what letting go there does, and the feedback
/// each step gives. The drag session's own callbacks drive it, so it is idle
/// again whenever no drag is under way, and the next lift starts from
/// nothing.
public struct TouchCarry: Equatable, Sendable {
    /// The target under the finger: who draws it (`grid`, `tab:<id>`,
    /// `new-tab`, `card:<id>`), what letting go does, and where the finger is
    /// in that target's space.
    public struct Hover: Equatable, Sendable {
        public var owner: String
        public var outcome: TouchDrop.Outcome
        public var at: CGPoint

        public init(owner: String, outcome: TouchDrop.Outcome, at: CGPoint) {
            self.owner = owner; self.outcome = outcome; self.at = at
        }
    }

    /// The haptic a step plays.
    public enum Feedback: Equatable, Sendable {
        /// A selection tick: the finger entered a target that takes what is carried.
        case selection
        /// A medium tick: dropped, the command runs.
        case drop
        /// The error pattern: let go over a target that refuses it.
        case refused
    }

    /// How soon after the finger leaves a target the session must end for
    /// the release to count as made over it (the system reports the exit of a
    /// refusing target and then the end).
    public static let releaseWindow = 0.15

    public private(set) var carried: TouchDrop.Carried?
    public private(set) var hover: Hover?
    /// The drag session itself was seen (its source began it, or a target
    /// saw it). A lift that never became a drag is not.
    public private(set) var confirmed = false
    /// Dropped on a target that took it (its command ran, or it went home).
    public private(set) var dropped = false
    /// A drop ran its command. Without one the drag took nothing: a tab it
    /// sprang open closes again (`WindowState.endSpringOpen`).
    public private(set) var taken = false
    /// The last target the finger left, and when.
    private var left: (hover: Hover, at: Double)?

    /// The pane carried once its drag is under way (`confirmed`): while it is set the sidebar dims the rows
    /// the pane cannot go to (`WindowState.carriedPane`), as for a pointer's drag. A lift that never became a
    /// drag (the long press brought a menu) dims nothing.
    public var carriedPane: WindowState.CarriedPane? {
        guard confirmed, let p = carried?.pane else { return nil }
        return WindowState.CarriedPane(machineId: p.machineId, paneId: p.paneId)
    }

    public init() {}

    public static func == (a: TouchCarry, b: TouchCarry) -> Bool {
        a.carried == b.carried && a.hover == b.hover && a.confirmed == b.confirmed && a.dropped == b.dropped
            && a.taken == b.taken && a.left?.hover == b.left?.hover && a.left?.at == b.left?.at
    }

    /// A pane or tab lifted; `confirmed` when the drag session itself says
    /// so (not when only its item was asked for). Whatever an earlier carry
    /// left is gone.
    public mutating func lift(_ c: TouchDrop.Carried, confirmed: Bool) {
        self = TouchCarry()
        carried = c
        self.confirmed = confirmed
    }

    /// The drag session began or a target saw it.
    public mutating func confirm() {
        if carried != nil { confirmed = true }
    }

    /// The finger is over `owner` at `at`; `outcome` nil: not a target for
    /// what is carried. A selection tick on entering a target that takes it.
    public mutating func over(_ owner: String, at: CGPoint, outcome: TouchDrop.Outcome?) -> Feedback? {
        guard carried != nil else { return nil }
        confirmed = true
        guard let outcome else {
            if hover?.owner == owner { hover = nil }
            return nil
        }
        let entering = hover?.owner != owner || hover?.outcome != outcome
        hover = Hover(owner: owner, outcome: outcome, at: at)
        left = nil
        return entering && outcome.accepted && outcome != .home ? .selection : nil
    }

    /// The finger left `owner` (at time `now`, in seconds).
    public mutating func leave(_ owner: String, now: Double) {
        guard let h = hover, h.owner == owner else { return }
        left = (h, now)
        hover = nil
    }

    /// Let go over `owner` with `outcome`: the command to run (once) and its
    /// haptic. What is carried stays until the session ends (its landing).
    public mutating func drop(_ owner: String, outcome: TouchDrop.Outcome?) -> (command: TouchDrop.Command?, feedback: Feedback?) {
        guard let carried, !dropped else { return (nil, nil) }
        hover = nil
        left = nil
        guard let outcome, outcome.accepted else { return (nil, outcome == nil ? nil : .refused) }
        dropped = true
        let command = TouchDrop.command(carried, outcome)
        taken = command != nil
        return (command, command == nil ? nil : .drop)
    }

    /// The drag session ended, however it ended (at time `now`): nothing is
    /// carried any more. The error pattern when it was let go over a target
    /// that refuses it.
    public mutating func end(now: Double) -> Feedback? {
        let refused = !dropped && carried != nil
            && (hover?.outcome.accepted == false
                || (left.map { !$0.hover.outcome.accepted && now - $0.at <= Self.releaseWindow } ?? false))
        self = TouchCarry()
        return refused ? .refused : nil
    }

    /// Whether a drop target over views with drops of their own (the chat
    /// page, a terminal) takes a hit-test: a drag's while something is
    /// carried, so it reaches Yahui's own targets; never a touch's. A touch
    /// ends a lift no session has reached (the long press opened the menu
    /// and no drag followed); a drag under way stays.
    public mutating func takesHitTest(touch: Bool) -> Bool {
        guard carried != nil else { return false }
        if touch {
            if !confirmed { self = TouchCarry() }
            return false
        }
        return true
    }
}

extension LayoutTree {
    /// The tree with panes `a` and `b` in each other's places.
    public func swapping(_ a: String, _ b: String) -> LayoutTree {
        switch self {
        case .pane(let id): return .pane(id == a ? b : id == b ? a : id)
        case let .split(axis, r, first, second): return .split(axis, ratio: r, first: first.swapping(a, b), second: second.swapping(a, b))
        }
    }

    /// The tree without pane `id`: its sibling takes the split's place. Nil when nothing is left.
    public func removing(_ id: String) -> LayoutTree? {
        switch self {
        case .pane(let p):
            return p == id ? nil : self
        case let .split(axis, r, first, second):
            let a = first.removing(id), b = second.removing(id)
            switch (a, b) {
            case let (a?, b?): return .split(axis, ratio: r, first: a, second: b)
            case let (a?, nil): return a
            case let (nil, b?): return b
            case (nil, nil): return nil
            }
        }
    }

    /// The tree with pane `id` beside `target` on side `d`, the two at half and half.
    public func inserting(_ id: String, beside target: String, _ d: PaneDirection) -> LayoutTree {
        switch self {
        case .pane(let p):
            guard p == target else { return self }
            let axis: SplitAxis = d == .left || d == .right ? .horizontal : .vertical
            let before = d == .left || d == .up
            return .split(axis, ratio: 0.5, first: before ? .pane(id) : self, second: before ? self : .pane(id))
        case let .split(axis, r, first, second):
            return .split(axis, ratio: r, first: first.inserting(id, beside: target, d), second: second.inserting(id, beside: target, d))
        }
    }
}

/// A list under a carried pane (the touch sidebar's) scrolls by itself only where the finger rests near its top or
/// bottom edge, and slowly there, so rows off screen can be reached and a row the finger rests on elsewhere stays
/// under it: no speed farther than `band` points inside both edges (or outside the list), then faster the nearer
/// the edge, up to `fastest` points a second at it.
public enum CarryEdgeScroll {
    public static let band = 64.0
    public static let fastest = 320.0

    /// Points a second, negative toward the list's start, for a finger `fromTop` points below the list's shown top
    /// and `fromBottom` points above its shown bottom.
    public static func speed(fromTop: Double, fromBottom: Double) -> Double {
        func pull(_ d: Double) -> Double {
            guard d >= 0, d < band else { return 0 }
            let f = (band - d) / band
            return fastest * f * f
        }
        return fromTop <= fromBottom ? -pull(fromTop) : pull(fromBottom)
    }
}

/// The tab capsule worked by touch: a sideways drag on the selected tab
/// moves it along the strip (`TabSlide`), elsewhere it scrolls the strip; a
/// pull down opens the tab overview (`PullMotion`) and a push up closes it; a
/// finger that rests brings the tab menu, and nothing it does after that moves.
public enum CapsuleSwipe {
    public enum Lock: Equatable, Sendable {
        case sideways, vertical
        /// The finger rested until the long press brought the tab menu: no drag.
        case menu
    }

    /// How far a finger moves before its drag is one or the other (the iPhone's capsule too).
    public static let lockDistance = 10.0
    /// How long a finger may rest before its first move and still drag: by then the long press brought the tab menu.
    public static let menuDelay = 0.5

    /// Which of the two a drag of `dx`, `dy` points is, `after` seconds from the touch down; nil while
    /// it is shorter than `lockDistance`.
    public static func lock(dx: Double, dy: Double, after: Double = 0) -> Lock? {
        if after >= menuDelay { return .menu }
        guard hypot(dx, dy) >= lockDistance else { return nil }
        return abs(dx) > abs(dy) ? .sideways : .vertical
    }
}

/// A panel pulled open by a drag and pushed shut the same way (the iPad's
/// tab overview, pulled down from the tab capsule; design: Touch › Tabs). It
/// follows the finger from the first movement; on release it settles open
/// past half its travel (counting the release's velocity projected as
/// `TabSwipe` does) or on a flick that way, and shut otherwise; a touch
/// during the settle catches it where it is. A pull that may pick
/// (`begin(picks:)`) stays fully open once it got there; when the finger
/// then moves on (`armDistance`), a release picks what is under it. The
/// spring is `TabSwipe.spring`. Offsets in points along the pull (down).
public struct PullMotion: Equatable, Sendable {
    /// What a release does.
    public enum Release: Equatable, Sendable {
        case open, close
        /// What is under the finger (nothing there: it stays open).
        case pick
    }

    /// How far open: 0 shut … `travel` open.
    public private(set) var offset = 0.0
    /// Open, or settling open.
    public private(set) var isOpen = false
    /// A finger moves it, or the spring runs.
    public private(set) var moving = false
    /// The spring runs (a touch catches it).
    public private(set) var settling = false
    /// A release now picks what is under the finger.
    public private(set) var armed = false
    /// The pull that opens it fully.
    public var travel: Double
    /// Reduce Motion: it still follows the finger (the view fades it); a release or `set(open:)` jumps.
    public var reduceMotion = false
    /// Releases and `set(open:)` that opened it, and touches that caught the spring (diagnostics).
    public private(set) var opens = 0
    public private(set) var catches = 0

    /// How far the finger moves on after the pull opened it fully before a release picks.
    public static let armDistance = 24.0

    private var base = 0.0
    private var raw = 0.0
    private var velocity = 0.0
    private var picks = false
    /// Where the finger was (from where it came down) when the pull reached `travel`.
    private var full: Point?

    private struct Point: Equatable, Sendable { var x, y: Double }

    public init(travel: Double = 110) { self.travel = travel }

    /// 0 shut … 1 open.
    public var progress: Double { travel > 0 ? min(max(offset / travel, 0), 1) : 0 }
    /// Drawn at all: open, on its way, or under a finger.
    public var shown: Bool { offset > 0.5 || isOpen || moving }

    /// A finger came down on it (or its drag was recognised). `picks`: a
    /// release may pick what is under the finger. A running spring stops where it is.
    public mutating func begin(picks: Bool = false) {
        if settling { catches += 1 }
        settling = false
        velocity = 0
        self.picks = picks
        armed = false
        full = nil
        base = offset
        raw = offset
        moving = true
    }

    /// The finger moved `dx`, `dy` (down) from where it came down.
    public mutating func change(dx: Double = 0, dy: Double) {
        raw = base + dy
        // Where the finger crossed the full pull (a fast move can jump past it).
        if picks, full == nil, raw >= travel { full = Point(x: dx, y: min(dy, travel - base)) }
        if let f = full {
            offset = travel
            if !armed, hypot(dx - f.x, dy - f.y) >= Self.armDistance { armed = true }
        } else {
            offset = min(max(raw, 0), travel)
        }
    }

    /// The finger lifted at `velocity` (points per second, down positive).
    /// It settles open for `.open` and `.pick` (the caller closes it when it
    /// picks something), shut for `.close`.
    public mutating func end(velocity v: Double) -> Release {
        let release: Release
        if armed, abs(v) < TabSwipe.flick {
            release = .pick
        } else if full != nil {
            release = .open
        } else {
            let moved = raw - base
            if v > TabSwipe.flick, moved > 4 {
                release = .open
            } else if v < -TabSwipe.flick, moved < -4 {
                release = .close
            } else {
                release = offset + v * TabSwipe.projection > travel / 2 ? .open : .close
            }
        }
        let fromInside = full == nil && raw > 0 && raw < travel
        armed = false
        picks = false
        full = nil
        // A pick is not an open (the caller closes it): its selection tick is the pick's.
        settle(open: release != .close, velocity: fromInside ? v : 0, counts: release != .pick)
        return release
    }

    /// Opens or shuts it with the spring (a tap, a key, a pick); with Reduce Motion at once.
    public mutating func set(open: Bool) {
        armed = false
        picks = false
        full = nil
        settle(open: open, velocity: 0)
    }

    private mutating func settle(open: Bool, velocity v: Double, counts: Bool = true) {
        if open && !isOpen && counts { opens += 1 }
        isOpen = open
        let target = open ? travel : 0
        if reduceMotion || (offset == target && abs(v) < 1) {
            offset = target
            velocity = 0
            settling = false
            moving = false
            return
        }
        velocity = v
        settling = true
        moving = true
    }

    /// One frame of the spring, `dt` seconds on; true when it arrived (at rest).
    public mutating func step(dt: Double) -> Bool {
        guard settling else { return false }
        let target = isOpen ? travel : 0
        let r = TabSwipe.spring(x: offset, v: velocity, target: target, dt: dt)
        if TabSwipe.arrived(x: r.x, v: r.v, target: target) {
            offset = target
            velocity = 0
            settling = false
            moving = false
            return true
        }
        offset = r.x
        velocity = r.v
        return false
    }
}

/// A bounded store of recent values by key (the tab overview's pane
/// thumbnails): the oldest used goes first past `limit`; keys no longer
/// wanted are dropped together (`keep`).
public struct RecentStore<Value> {
    public private(set) var values: [String: Value] = [:]
    /// Least recently put or read first.
    public private(set) var order: [String] = []
    public var limit: Int

    public init(limit: Int) { self.limit = limit }

    public mutating func put(_ key: String, _ value: Value) {
        values[key] = value
        touch(key)
        while order.count > max(limit, 0) { values[order.removeFirst()] = nil }
    }

    /// The value, marked as just used.
    public mutating func take(_ key: String) -> Value? {
        guard let v = values[key] else { return nil }
        touch(key)
        return v
    }

    public subscript(key: String) -> Value? { values[key] }

    /// Drops every key `keep` says no to.
    public mutating func keep(where keep: (String) -> Bool) {
        let gone = order.filter { !keep($0) }
        guard !gone.isEmpty else { return }
        for k in gone { values[k] = nil }
        order.removeAll { values[$0] == nil }
    }

    private mutating func touch(_ key: String) {
        order.removeAll { $0 == key }
        order.append(key)
    }
}

/// The tab overview's grid: cards as wide as fits `minCard`, as many columns
/// as fit, each card the pane area's shape.
public enum TabOverviewGrid {
    /// What a tap, or a release after the pull, picks in the overview.
    public enum Target: Hashable, Sendable {
        /// A pane's tile: its tab, focused on it.
        case tile(tab: String, pane: String)
        /// A card outside its tiles: its tab.
        case card(String)
        /// ＋ New Tab.
        case newTab
    }

    /// What is at `x`, `y` among the `frames` (one space): a pane's tile
    /// before the card it is on; nothing between cards.
    public static func target(at x: Double, _ y: Double, in frames: [Target: PaneGeometry.Rect]) -> Target? {
        func inside(_ r: PaneGeometry.Rect) -> Bool { x >= r.x && x < r.maxX && y >= r.y && y < r.maxY }
        let hits = frames.filter { inside($0.value) }.map(\.key)
        return hits.first { if case .tile = $0 { true } else { false } } ?? hits.first
    }

    public static func columns(width: Double, minCard: Double, spacing: Double, cards: Int) -> Int {
        guard width > 0, minCard > 0 else { return 1 }
        let n = Int((width + spacing) / (minCard + spacing))
        return max(1, min(n, max(cards, 1)))
    }

    /// The card's size for `columns` in `width`, the shape of an `area`
    /// (the pane area), its height clamped to `maxAspect` × its width.
    public static func card(width: Double, columns: Int, spacing: Double, area: (width: Double, height: Double),
                            maxAspect: Double = 1.0) -> (width: Double, height: Double) {
        let c = Double(max(columns, 1))
        let w = max(0, (width - spacing * (c - 1)) / c)
        let aspect = area.width > 0 ? min(maxAspect, area.height / area.width) : 0.62
        return (w, w * aspect)
    }
}

extension WindowState {
    /// The tab overview's pick of a pane (a tap on its tile, a release over
    /// it after the pull): its tab is selected and the pane focused, nothing
    /// more. A folded pane opens (`focusPane`), so it is seen; this window's
    /// maximize of another pane of the tab ends for the same reason (it does
    /// not move to the picked pane; a picked pane that is maximized stays so).
    /// The split's ratios and Herdr's zoom are not touched.
    public func pick(pane paneId: String, in tab: TabInfo) {
        guard tab.paneIds.contains(paneId) else { return }
        selectTab(tab.id, in: tab.workspaceId)
        if let m = maximizedPane(in: tab), m != paneId { setMaximized(nil, in: tab.id) }
        focusPane(paneId, in: tab.id)
    }
}
