import SwiftUI

/// A native shadow token; its color is a theme color token.
public struct ShadowStyle: Equatable, Sendable {
    public let color: ColorToken
    public let radius: CGFloat
    public let x: CGFloat
    public let y: CGFloat
}

private struct ThemedShadow: ViewModifier {
    let token: ShadowToken
    @Environment(\.theme) private var theme

    func body(content: Content) -> some View {
        let style = token.style
        content.shadow(color: theme.color(style.color), radius: style.radius, x: style.x, y: style.y)
    }
}

extension View {
    /// `.yahuiShadow(.toast)`
    public func yahuiShadow(_ token: ShadowToken) -> some View { modifier(ThemedShadow(token: token)) }
}
