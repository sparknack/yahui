import DesignSystem
import PaneLayout
import SwiftUI

/// An agent's round mark: its brand mark on a disc of the canvas colour (an app icon on its own plate: the plate
/// fills the disc, cut by its circle); an agent without one its first letter on the generic agent colour (the tab
/// strip's monogram, round); a terminal without an agent the terminal symbol.
public struct SidebarAgentDisc: View {
    let kind: String?
    let diameter: CGFloat
    @Environment(\.theme) private var theme

    public init(kind: String?, diameter: CGFloat) { self.kind = kind; self.diameter = diameter }

    public var body: some View {
        ZStack {
            if let kind, AgentBrandIcon.isPlate(kind) {
                AgentBrandIcon(kind: kind, size: diameter)
                    .clipShape(Circle())
                    .overlay(Circle().strokeBorder(theme.color(.nativeSeparator), lineWidth: 0.5))
            } else if let kind, AgentBrandIcon.hasMark(kind) {
                plain
                AgentBrandIcon(kind: kind, size: diameter * 0.62)
            } else if let letter = kind.flatMap(AgentMonogram.letter) {
                Circle().fill(theme.color(.agentGeneric))
                    .overlay(Circle().strokeBorder(theme.color(.nativeSeparator), lineWidth: 0.5))
                Text(letter)
                    .font(.system(size: diameter * 0.56, weight: .bold))
                    .foregroundStyle(theme.color(.nativeCanvas))
            } else {
                plain
                Image(systemName: "terminal")
                    .font(.system(size: diameter * 0.5))
                    .foregroundStyle(theme.color(.nativeSecondary))
            }
        }
        .frame(width: diameter, height: diameter)
    }

    private var plain: some View {
        Circle().fill(theme.color(.nativeCanvas))
            .overlay(Circle().strokeBorder(theme.color(.nativeSeparator), lineWidth: 0.5))
    }
}
