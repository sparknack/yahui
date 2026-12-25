#if os(iOS)
import AppState
import DesignSystem
import PhoneState
import ShellUI
import SwiftUI

/// A Home row's agents at its end (`HomeRow.coins`, the Mac's stack rule `AgentCoins`), drawn for touch: each agent's
/// disc (`SidebarAgentDisc`), stacked like avatars, the first on top at the trailing edge and each one covering part of
/// the next, a clear gap cut around each disc over the one under it. Working: an arc turning on the disc's edge (Reduce
/// Motion: the arc still); blocked and error: a dot at the disc's top trailing edge in the attention or danger colour;
/// done: the disc alone. No hover and no taps of their own: the row is the target. VoiceOver reads each agent and its
/// state with the row.
struct HomeAgentCoins: View {
    let coins: [AgentCoins.Item]

    static let diameter: CGFloat = 24
    /// From one disc's centre to the next: each covers about a third of the one under it.
    static let step: CGFloat = 17
    /// The clear gap around a disc over the one under it.
    static let gap: CGFloat = 2
    /// The working arc: its width and its distance outside the disc's edge.
    static let arcWidth: CGFloat = 2
    static let arcOffset: CGFloat = 2.5

    /// The stack's width for `n` coins, its arcs included.
    static func width(_ n: Int) -> CGFloat { n == 0 ? 0 : diameter + CGFloat(n - 1) * step + 2 * (arcOffset + arcWidth / 2) }

    var body: some View {
        let outer = Self.diameter + 2 * (Self.arcOffset + Self.arcWidth / 2)
        ZStack(alignment: .trailing) {
            // The last drawn first: the first ends on top.
            ForEach(Array(coins.enumerated()).reversed(), id: \.element.id) { i, c in
                HomeAgentCoin(coin: c, cuts: i < coins.count - 1, covered: i > 0)
                    .frame(width: outer, height: outer)
                    .offset(x: -CGFloat(i) * Self.step)
            }
        }
        .frame(width: Self.width(coins.count), height: outer, alignment: .trailing)
        .compositingGroup()
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(coins.map { "\($0.label), \(SidebarCaption.statusWord($0.look.rawValue))" }.joined(separator: "; "))
        .accessibilityIdentifier("home.coins")
    }
}

/// An agent's row's leading coin (Needs you, `HomeRow.icon` "coin"): its agent's disc at the leading marks' size, the
/// arc turning while it works; what it waits for is said at the row's end, not by a dot.
struct HomeAgentLeadCoin: View {
    let row: HomeRow

    var body: some View {
        HomeAgentCoin(coin: AgentCoins.Item(id: row.id, kind: row.agentKind, look: row.working ? .working : .done, label: row.title),
                      cuts: false)
            .frame(width: HomeAgentCoins.diameter, height: HomeAgentCoins.diameter)
            .accessibilityHidden(true)
    }
}

/// One coin: the gap it cuts into the coins under it (`cuts`), its disc, its arc or its waiting dot. A coin under
/// another (`covered`) shows nothing beside the coin over it, as the Mac's stack where the coin above covers the
/// one below with its ring: its arc shows only on its own open side, up to the gap cut by the coin over it, and its
/// dot, which would sit under the coin over it and show only as a sliver at that coin's edge, is not drawn (waiting
/// agents come first, so the top coin carries one).
private struct HomeAgentCoin: View {
    let coin: AgentCoins.Item
    let cuts: Bool
    var covered = false
    @Environment(\.theme) private var theme
    @Environment(\.accessibilityReduceMotion) private var reduceMotion

    var body: some View {
        let d = HomeAgentCoins.diameter
        ZStack {
            if cuts {
                Circle().frame(width: d + 2 * HomeAgentCoins.gap, height: d + 2 * HomeAgentCoins.gap).blendMode(.destinationOut)
            }
            SidebarAgentDisc(kind: coin.kind, diameter: d)
            if coin.look == .working {
                if covered {
                    // From the leading edge (the stroke's half width past the arc's frame) to where the coin over it
                    // cuts its gap.
                    let size = d + 2 * HomeAgentCoins.arcOffset, past = HomeAgentCoins.arcWidth
                    arc.mask(alignment: .leading) {
                        Rectangle()
                            .frame(width: size / 2 + HomeAgentCoins.step - d / 2 - HomeAgentCoins.gap + past, height: size + 2 * past)
                            .offset(x: -past)
                    }
                } else {
                    arc
                }
            }
            if coin.look.waits, !covered {
                let dot: CGFloat = 9
                ZStack {
                    Circle().frame(width: dot + 3, height: dot + 3).blendMode(.destinationOut)
                    Circle().fill(theme.color(coin.look == .error ? .danger : .attention)).frame(width: dot, height: dot)
                }
                .offset(x: d / 2 - dot / 4, y: -(d / 2 - dot / 4))
            }
        }
    }

    /// A quarter of a circle just outside the disc, turning once a second and a bit; with Reduce Motion it stays.
    @ViewBuilder private var arc: some View {
        let size = HomeAgentCoins.diameter + 2 * HomeAgentCoins.arcOffset
        let shape = Circle().trim(from: 0, to: 0.28)
            .stroke(theme.color(.link), style: StrokeStyle(lineWidth: HomeAgentCoins.arcWidth, lineCap: .round))
            .frame(width: size, height: size)
        if reduceMotion {
            shape.rotationEffect(.degrees(-90))
        } else {
            TimelineView(.animation) { t in
                let turn = t.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 1.2) / 1.2
                shape.rotationEffect(.degrees(-90 + turn * 360))
            }
        }
    }
}
#endif
