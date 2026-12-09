import SwiftUI

/// A native surface token: Liquid Glass or a system material.
public enum SurfaceStyle: Equatable, Sendable {
    public enum GlassVariant: Sendable { case regular, clear }
    public enum MaterialVariant: Sendable { case ultraThin, thin, regular, thick, ultraThick, bar }

    /// `fill` is drawn inside the glass shape, over the glass and under the content.
    case glass(GlassVariant, tint: ColorToken?, fill: ColorToken?, interactive: Bool)
    case material(MaterialVariant)
}

extension SurfaceStyle.MaterialVariant {
    var material: Material {
        switch self {
        case .ultraThin: .ultraThinMaterial
        case .thin: .thinMaterial
        case .regular: .regularMaterial
        case .thick: .thickMaterial
        case .ultraThick: .ultraThickMaterial
        case .bar: .bar
        }
    }
}

private struct ThemedSurface<S: Shape>: ViewModifier {
    let token: SurfaceToken
    let shape: S
    @Environment(\.theme) private var theme
    @Environment(\.glassAppearance) private var glassAppearance

    @ViewBuilder func body(content: Content) -> some View {
        switch token.style(glassAppearance) {
        case .glass(let variant, let tint, let fill, let interactive):
            content
                .background { if let fill { shape.fill(theme.color(fill)) } }
                .glassEffect(glass(variant, tint: tint).interactive(interactive), in: shape)
        case .material(let variant):
            content.background(variant.material, in: shape)
        }
    }

    private func glass(_ variant: SurfaceStyle.GlassVariant, tint: ColorToken?) -> Glass {
        let glass: Glass = variant == .clear ? .clear : .regular
        return tint.map { glass.tint(theme.color($0)) } ?? glass
    }
}

extension View {
    /// `.yahuiSurface(.tabCapsule, in: Capsule())`: glass via `glassEffect`,
    /// materials as a background in the shape, at the environment's theme and
    /// glass appearance level. Never stack glass on glass.
    public func yahuiSurface(_ token: SurfaceToken, in shape: some Shape) -> some View {
        modifier(ThemedSurface(token: token, shape: shape))
    }
}
