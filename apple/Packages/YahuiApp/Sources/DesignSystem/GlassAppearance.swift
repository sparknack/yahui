import SwiftUI

extension GlassAppearance {
    /// The `@AppStorage` key of the Glass appearance setting (a raw value).
    public static let storageKey = "glassAppearance"
}

private struct GlassAppearanceKey: EnvironmentKey {
    static let defaultValue = GlassAppearance.default
}

extension EnvironmentValues {
    /// The level per-level surface tokens resolve with; injected at window roots by `yahuiThemeRoot()`.
    public var glassAppearance: GlassAppearance {
        get { self[GlassAppearanceKey.self] }
        set { self[GlassAppearanceKey.self] = newValue }
    }
}
