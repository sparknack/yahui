import SwiftUI
#if canImport(AppKit)
import AppKit
#elseif canImport(UIKit)
import UIKit
#endif

/// Platform semantic colors a theme token may map to (`system:<name>` in tokens.json).
public enum SystemColor: String, Sendable {
    case label, secondaryLabel, tertiaryLabel, quaternaryLabel, separator, accent
    case textBackground, windowBackground, controlBackground, orange

    var color: Color {
        #if canImport(AppKit)
        switch self {
        case .label: Color(nsColor: .labelColor)
        case .secondaryLabel: Color(nsColor: .secondaryLabelColor)
        case .tertiaryLabel: Color(nsColor: .tertiaryLabelColor)
        case .quaternaryLabel: Color(nsColor: .quaternaryLabelColor)
        case .separator: Color(nsColor: .separatorColor)
        case .accent: .accentColor
        case .textBackground: Color(nsColor: .textBackgroundColor)
        case .windowBackground: Color(nsColor: .windowBackgroundColor)
        case .controlBackground: Color(nsColor: .controlBackgroundColor)
        case .orange: Color(nsColor: .systemOrange)
        }
        #else
        switch self {
        case .label: Color(uiColor: .label)
        case .secondaryLabel: Color(uiColor: .secondaryLabel)
        case .tertiaryLabel: Color(uiColor: .tertiaryLabel)
        case .quaternaryLabel: Color(uiColor: .quaternaryLabel)
        case .separator: Color(uiColor: .separator)
        case .accent: .accentColor
        case .textBackground, .windowBackground: Color(uiColor: .systemBackground)
        case .controlBackground: Color(uiColor: .secondarySystemBackground)
        case .orange: Color(uiColor: .systemOrange)
        }
        #endif
    }
}

/// One resolved color token value: an sRGB hex color or a platform semantic color.
public enum ColorValue: Hashable, Sendable {
    /// 0xRRGGBBAA.
    case hex(UInt32)
    case system(SystemColor, opacity: Double = 1)

    public var color: Color {
        switch self {
        case .hex(let rgba):
            Color(.sRGB, red: Double(rgba >> 24 & 0xFF) / 255, green: Double(rgba >> 16 & 0xFF) / 255,
                  blue: Double(rgba >> 8 & 0xFF) / 255, opacity: Double(rgba & 0xFF) / 255)
        case .system(let system, let opacity):
            opacity == 1 ? system.color : system.color.opacity(opacity)
        }
    }

    /// `#rrggbb`, or `#rrggbbaa` when translucent; nil for semantic colors,
    /// which exist only natively.
    public var cssHex: String? {
        guard case .hex(let rgba) = self else { return nil }
        let hex = String(format: "%08x", rgba)
        return "#" + (rgba & 0xFF == 0xFF ? String(hex.prefix(6)) : hex)
    }
}
