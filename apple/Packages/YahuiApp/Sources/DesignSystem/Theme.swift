import SwiftUI

public enum ThemeAppearance: String, Sendable {
    case light, dark

    public var colorScheme: ColorScheme { self == .dark ? .dark : .light }
}

/// A complete, resolved theme from tokens.json. Views read it from the
/// environment (`@Environment(\.theme)`) and never branch on light/dark.
public struct Theme: Identifiable, Equatable, Sendable {
    public let id: String
    public let name: String
    public let appearance: ThemeAppearance
    private let colors: [ColorToken: ColorValue]

    init(id: String, name: String, appearance: ThemeAppearance, colors: [ColorToken: ColorValue]) {
        self.id = id; self.name = name; self.appearance = appearance; self.colors = colors
    }

    public func value(_ token: ColorToken) -> ColorValue {
        // The generator fails unless every theme defines every token.
        guard let value = colors[token] else { preconditionFailure("theme \(id) lacks \(token.rawValue)") }
        return value
    }

    public func color(_ token: ColorToken) -> Color { value(token).color }

    public static func named(_ id: String) -> Theme? { all.first { $0.id == id } }

    /// The theme the System preference uses for a color scheme.
    public static func system(for colorScheme: ColorScheme) -> Theme {
        guard let theme = named(colorScheme == .dark ? systemDarkID : systemLightID) else {
            preconditionFailure("tokens.json defaults name a missing theme")
        }
        return theme
    }
}

private struct ThemeKey: EnvironmentKey {
    static let defaultValue = Theme.system(for: .light)
}

extension EnvironmentValues {
    /// The app's resolved theme; injected at window roots by `yahuiThemeRoot()`.
    public var theme: Theme {
        get { self[ThemeKey.self] }
        set { self[ThemeKey.self] = newValue }
    }
}
