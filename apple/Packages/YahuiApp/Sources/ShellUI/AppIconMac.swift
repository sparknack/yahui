#if os(macOS)
import AppKit
import AppState
import SwiftUI

/// The chosen app icon on the Mac (three icons, default Cursor).
///
/// What can change at run time: the running app's Dock icon, the app's icon
/// in its own windows (About, the pairing and device sheets: they draw
/// `NSApp.applicationIconImage`). What cannot: the icon Finder, Launchpad,
/// the dmg and the Dock show while Yahui is not running. That is the
/// bundle's own icon (Contents/Resources/AppIcon.icns, Cursor), fixed by
/// the signed bundle; it is never modified at run time.
///
/// Dark: the Mac designs have a dark variant. The Dock does not ask a
/// running app for an appearance-specific icon, so the image set here
/// follows the system's appearance (light or dark Dock) and is set again
/// when it changes.
@MainActor public enum AppIconMac {
    /// The choice now shown in the Dock (checks).
    public private(set) static var applied: (choice: AppIconChoice, dark: Bool)?
    private static var observation: NSKeyValueObservation?
    private static var current = AppIconChoice.default

    /// The design's PNG in the bundle (`Contents/Resources/AppIcons`).
    public static func image(_ choice: AppIconChoice, dark: Bool) -> NSImage? {
        let name = choice.fileStem + "-mac" + (dark ? "-dark" : "")
        let url = Bundle.main.url(forResource: name, withExtension: "png", subdirectory: "AppIcons")
            ?? (dark ? Bundle.main.url(forResource: choice.fileStem + "-mac", withExtension: "png", subdirectory: "AppIcons") : nil)
        return url.flatMap(NSImage.init(contentsOf:))
    }

    static var systemIsDark: Bool {
        NSApp.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }

    /// Sets the Dock icon for `choice` (and keeps it in step with the appearance).
    public static func apply(_ choice: AppIconChoice) {
        current = choice
        let dark = systemIsDark
        if let img = image(choice, dark: dark) {
            NSApp.applicationIconImage = img
            applied = (choice, dark)
        } else {
            // A build without the design files (swift run): the bundle's icon.
            NSApp.applicationIconImage = nil
            applied = nil
        }
        if observation == nil {
            observation = NSApp.observe(\.effectiveAppearance, options: [.new]) { _, _ in
                DispatchQueue.main.async { MainActor.assumeIsolated { apply(current) } }
            }
        }
    }
}

/// Settings › Appearance › App Icon: the three icons with their names, the
/// current one marked; a click changes the Dock icon at once.
struct AppIconPicker: View {
    let preference: AppIconPreference
    @Environment(\.theme) private var theme

    var body: some View {
        HStack(spacing: 18) {
            ForEach(AppIconChoice.allCases) { c in
                let on = preference.value == c
                Button {
                    preference.value = c
                    AppIconMac.apply(c)
                } label: {
                    VStack(spacing: 6) {
                        Group {
                            if let img = AppIconMac.image(c, dark: false) {
                                Image(nsImage: img).resizable().interpolation(.high)
                            } else {
                                RoundedRectangle(cornerRadius: 12).fill(theme.color(.nativeHoverFill))
                            }
                        }
                        .frame(width: 64, height: 64)
                        .padding(4)
                        .background(RoundedRectangle(cornerRadius: 16).strokeBorder(theme.color(.link), lineWidth: on ? 2.5 : 0))
                        Text(c.title).font(.system(size: 12, weight: on ? .semibold : .regular))
                            .foregroundStyle(on ? theme.color(.nativeText) : theme.color(.nativeSecondary))
                    }
                }
                .buttonStyle(.plain)
                .accessibilityLabel(c.title)
                .accessibilityAddTraits(on ? .isSelected : [])
                .debugFrame(on ? "app-icon:\(c.rawValue):selected" : "app-icon:\(c.rawValue)")
            }
        }
        .padding(.vertical, 4)
    }
}
#endif
