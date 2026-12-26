#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import ShellUI
import SwiftUI
import UIKit

/// A Home row's agents at its end (`HomeRow.coins`, the Mac's stack rule `AgentCoins`), drawn for touch: each agent's
/// disc (`SidebarAgentDisc`), stacked like avatars, the first on top at the trailing edge and each one lying directly
/// on the next and covering part of it, its ring included. Working: the Mac sidebar's ring on the disc's edge
/// (`AgentWorkingRing`; Reduce Motion: the full ring pulsing); blocked and error: a dot at the disc's top trailing edge
/// in the attention or danger colour; done: the disc alone. The row draws its stack (`HomeCoinsSlot`); in a list a clear
/// target of its own lies over it (`HomeCoinsTarget`); elsewhere (a list being reordered, under a carried pane) the row
/// is the target.
struct HomeAgentCoins: View {
    let coins: [AgentCoins.Item]

    /// What VoiceOver says for the stack: each agent and its state.
    static func spoken(_ coins: [AgentCoins.Item]) -> String {
        coins.map { "\($0.label), \(SidebarCaption.statusWord($0.look.rawValue))" }.joined(separator: "; ")
    }

    static let diameter: CGFloat = 24
    /// From one disc's centre to the next: each covers about a third of the one under it.
    static let step: CGFloat = 17
    /// The working ring's width, its stroke centred on the disc's edge: the Mac's 1.5 at its 16 pt disc, scaled to 24.
    static let ringWidth: CGFloat = 2.25
    /// A coin with its ring: the ring adds its own width and nothing else.
    static let outer: CGFloat = diameter + ringWidth

    /// The stack's width for `n` coins, its rings included.
    static func width(_ n: Int) -> CGFloat { n == 0 ? 0 : outer + CGFloat(n - 1) * step }

    var body: some View {
        ZStack(alignment: .trailing) {
            // The last drawn first: the first ends on top.
            ForEach(Array(coins.enumerated()).reversed(), id: \.element.id) { i, c in
                HomeAgentCoin(coin: c, covered: i > 0)
                    .offset(x: -CGFloat(i) * Self.step)
            }
        }
        .frame(width: Self.width(coins.count), height: Self.outer, alignment: .trailing)
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Self.spoken(coins))
        .accessibilityIdentifier("home.coins")
    }
}

/// Where a row draws its coins (`HomeCoinsSlot`), for the target laid over them (`HomeCoinsTarget`).
struct HomeCoinsPlace: SwiftUI.PreferenceKey {
    static var defaultValue: Anchor<CGRect>? { nil }
    static func reduce(value: inout Anchor<CGRect>?, nextValue: () -> Anchor<CGRect>?) { value = value ?? nextValue() }
}

extension EnvironmentValues {
    /// A target lies over the row's coins (`HomeCoinsTarget`): it is what VoiceOver reads for them.
    @Entry var homeCoinsTarget = false
}

/// A row's coins in its line: the stack, drawn by the row itself always, and its place for a target laid over it
/// (`HomeCoinsTarget`, which then speaks for it).
struct HomeCoinsSlot: View {
    let coins: [AgentCoins.Item]
    @Environment(\.homeCoinsTarget) private var target

    var body: some View {
        HomeAgentCoins(coins: coins)
            .anchorPreference(key: HomeCoinsPlace.self, value: .bounds) { $0 }
            .accessibilityHidden(target)
    }
}

/// A row's coins as a touch target of their own, over the row (`row` as it shows: an open parent has no coins and so
/// no target): a tap puts up the system's menu of their agents (`HomeAgentMenuItems`), one item for one agent. The
/// target is the stack's width but at least 44 points, the row's whole height (`reach`: how far the row reaches above
/// and below its line), at the stack's place. It is clear: the stack stays the row's own drawing, so nothing of it is
/// lifted out of the list while the menu is open, and it has no pressed look. None while a pane is carried: the row
/// takes the drop. VoiceOver: one button named by the agents and their states.
struct HomeCoinsTarget: ViewModifier {
    let env: PhoneEnvironment
    let row: HomeRow
    var reach: CGFloat = 0

    func body(content: Content) -> some View {
        if !row.coins.isEmpty, env.model.window.carriedPane == nil {
            content
                .environment(\.homeCoinsTarget, true)
                .overlayPreferenceValue(HomeCoinsPlace.self) { place in
                    GeometryReader { g in
                        if let place {
                            let r = g[place]
                            let w = max(r.width, DesignTokens.Layout.touchTarget)
                            Menu { HomeAgentMenuItems(env: env, row: row) } label: {
                                Color.clear.contentShape(Rectangle())
                            }
                            .menuStyle(.button)
                            .buttonStyle(.plain)
                            .accessibilityLabel(HomeAgentCoins.spoken(row.coins))
                            .accessibilityIdentifier("home.coins")
                            .frame(width: w, height: g.size.height + 2 * reach)
                            .position(x: r.maxX - w / 2, y: g.size.height / 2)
                        }
                    }
                }
        } else {
            content
        }
    }
}

/// A row's agents as menu items (`HomeAgentChoices`: those that ask for the user first): each its mark, its name and
/// under it its state in the lists' words; a pick goes to the agent's pane (`PhoneEnvironment.openAgent`). The coins'
/// menu and the first section of the row's long-press menu.
struct HomeAgentMenuItems: View {
    let env: PhoneEnvironment
    let row: HomeRow
    @Environment(\.homeSidebarPick) private var pick
    @Environment(\.theme) private var theme
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.displayScale) private var displayScale

    var body: some View {
        ForEach(HomeAgentChoices.of(row, model: env.model)) { c in
            Button { env.openAgent(c.agent, pick: pick) } label: {
                Label {
                    Text(c.name)
                } icon: {
                    Image(uiImage: HomeAgentMark.image(c.kind, theme: theme, dark: colorScheme == .dark, scale: displayScale))
                        .renderingMode(.original)
                }
                if let w = c.words { Text(w) }
            }
            .accessibilityIdentifier("home.agent.\(c.name)")
        }
    }
}

/// An agent's mark as a menu item's image: its disc (`SidebarAgentDisc`) drawn into a picture kept in its own colours (a
/// menu draws a template image in its text colour, which would leave every disc the same grey circle).
enum HomeAgentMark {
    static let diameter: CGFloat = 24

    @MainActor static func image(_ kind: String?, theme: Theme, dark: Bool, scale: CGFloat) -> UIImage {
        let key = "\(kind ?? "-")|\(theme.id)|\(dark)|\(scale)"
        if let image = images[key] { return image }
        let r = ImageRenderer(content: SidebarAgentDisc(kind: kind, diameter: diameter)
            .environment(\.theme, theme)
            .environment(\.colorScheme, dark ? .dark : .light))
        r.scale = max(scale, 1)
        let image = (r.uiImage ?? UIImage()).withRenderingMode(.alwaysOriginal)
        images[key] = image
        return image
    }

    @MainActor private static var images: [String: UIImage] = [:]
}

/// An agent's row's leading coin (Needs you, `HomeRow.icon` "coin"): its agent's disc at the leading marks' size, the
/// ring on its edge while it works; what it waits for is said at the row's end, not by a dot.
struct HomeAgentLeadCoin: View {
    let row: HomeRow

    var body: some View {
        HomeAgentCoin(coin: AgentCoins.Item(id: row.id, kind: row.agentKind, look: row.working ? .working : .done, label: row.title))
            .frame(width: HomeAgentCoins.diameter, height: HomeAgentCoins.diameter)
            .accessibilityHidden(true)
    }
}

/// One coin: its disc, its working ring or its waiting dot. A coin under another (`covered`) is covered by it, ring
/// and all; its dot, which would sit under the coin over it and show only as a sliver at that coin's edge, is not
/// drawn (waiting agents come first, so the top coin carries one).
private struct HomeAgentCoin: View {
    let coin: AgentCoins.Item
    var covered = false
    @Environment(\.theme) private var theme
    @Environment(\.colorScheme) private var colorScheme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let d = HomeAgentCoins.diameter
        ZStack {
            ZStack {
                SidebarAgentDisc(kind: coin.kind, diameter: d)
                if coin.look.waits, !covered {
                    let dot: CGFloat = 9
                    ZStack {
                        // The dot's own gap, cut into its disc.
                        Circle().frame(width: dot + 3, height: dot + 3).blendMode(.destinationOut)
                        Circle().fill(theme.color(coin.look == .error ? .danger : .attention)).frame(width: dot, height: dot)
                    }
                    .offset(x: d / 2 - dot / 4, y: -(d / 2 - dot / 4))
                }
            }
            .compositingGroup()
            if coin.look == .working {
                HomeAgentRing(color: theme.color(.nativeAccent), dark: colorScheme == .dark, reduceMotion: reduceMotion)
            }
        }
        .frame(width: HomeAgentCoins.outer, height: HomeAgentCoins.outer)
    }
}

/// A working coin's ring, drawn by its own layer (`HomeAgentRingView`). `dark`: the appearance the colour is resolved
/// for (a change of it draws the ring again).
private struct HomeAgentRing: UIViewRepresentable {
    let color: Color
    let dark: Bool
    let reduceMotion: Bool

    func makeUIView(context: Context) -> HomeAgentRingView { HomeAgentRingView() }

    func updateUIView(_ view: HomeAgentRingView, context: Context) {
        view.update(color: color.resolve(in: context.environment).cgColor, reduceMotion: reduceMotion)
    }
}

/// The ring of a working coin: a shape layer on the disc's edge running `AgentWorkingRing`'s key frames in the render
/// server. It runs while the view is in a window whose scene is not in the background; iOS takes a layer's animations
/// away when its view leaves its window and when the app goes to the background, so it starts again on the way back
/// (a row reused, the app returning), in step with the others.
final class HomeAgentRingView: UIView {
    private let ring = CAShapeLayer()
    private var reduceMotion = false
    /// The window's scene is in the background.
    private var background = false

    init() {
        super.init(frame: .zero)
        isUserInteractionEnabled = false
        isAccessibilityElement = false
        ring.fillColor = nil
        ring.lineCap = .round
        ring.lineWidth = HomeAgentCoins.ringWidth
        ring.strokeEnd = AgentWorkingRing.stillEnd
        // No implicit animation: the ring moves only by its key frames.
        ring.actions = ["position": NSNull(), "bounds": NSNull(), "path": NSNull(), "strokeColor": NSNull(),
                        "strokeEnd": NSNull(), "opacity": NSNull()]
        layer.addSublayer(ring)
        let center = NotificationCenter.default
        center.addObserver(self, selector: #selector(sceneChanged(_:)), name: UIScene.didEnterBackgroundNotification, object: nil)
        center.addObserver(self, selector: #selector(sceneChanged(_:)), name: UIScene.willEnterForegroundNotification, object: nil)
    }

    required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

    func update(color: CGColor, reduceMotion: Bool) {
        ring.strokeColor = color
        ring.strokeEnd = reduceMotion ? 1 : AgentWorkingRing.stillEnd
        guard reduceMotion != self.reduceMotion else { return }
        self.reduceMotion = reduceMotion
        refreshMotion()
    }

    override func layoutSubviews() {
        super.layoutSubviews()
        ring.frame = bounds
        ring.path = AgentWorkingRing.path(centre: CGPoint(x: bounds.midX, y: bounds.midY), radius: HomeAgentCoins.diameter / 2,
                                          yUp: false)
    }

    override func didMoveToWindow() {
        super.didMoveToWindow()
        background = window?.windowScene?.activationState == .background
        refreshMotion()
    }

    @objc private func sceneChanged(_ note: Notification) {
        guard let scene = note.object as? UIScene, scene === window?.windowScene else { return }
        background = note.name == UIScene.didEnterBackgroundNotification
        refreshMotion()
    }

    private func refreshMotion() {
        AgentWorkingRing.run(ring, window != nil && !background, reduceMotion: reduceMotion)
    }
}
#endif
