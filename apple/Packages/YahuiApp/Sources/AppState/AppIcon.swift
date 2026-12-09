import Foundation
import Observation

/// The app's icon, one of three designs (design/app-icons):
/// 雅 Y (`monogram`), 光标 y (`cursor`, the default and the bundle's own
/// icon), 璧 (`bi`). Settings › Appearance › App Icon on the Mac, Settings
/// on the iPhone/iPad.
public enum AppIconChoice: String, CaseIterable, Codable, Sendable, Identifiable {
    case monogram, cursor, bi

    public static let `default` = AppIconChoice.cursor
    public var id: String { rawValue }

    /// The design's name: shown under each icon.
    public var title: String {
        switch self {
        case .monogram: "雅 Y"
        case .cursor: "光标 y"
        case .bi: "璧"
        }
    }

    /// The design files' stem: `design/app-icons/yahui-<stem>-{mac,mac-dark,ios-light,…}.png`.
    public var fileStem: String { "yahui-\(rawValue)" }

    /// The iPhone/iPad alternate icon (nil: the primary icon, Cursor).
    public var alternateIconName: String? { self == .cursor ? nil : "AppIcon-\(rawValue)" }

    /// The image set drawn inside the app (the Settings picker, sheets).
    public var previewImageName: String { "AppIconPreview-\(rawValue)" }

    public init(alternateIconName: String?) {
        self = AppIconChoice.allCases.first { $0.alternateIconName == alternateIconName } ?? .cursor
    }
}

/// The chosen icon, kept with the other preferences.
@MainActor @Observable public final class AppIconPreference {
    public var value: AppIconChoice { didSet { if value != oldValue { storage.save(value, forKey: PreferenceKey.appIcon) } } }
    @ObservationIgnored private let storage: PreferenceStorage

    public init(storage: PreferenceStorage) {
        self.storage = storage
        value = storage.load(AppIconChoice.self, forKey: PreferenceKey.appIcon) ?? .default
    }
}
