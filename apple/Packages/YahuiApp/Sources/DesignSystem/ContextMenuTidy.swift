#if os(macOS)
import AppKit

/// Keeps a context menu to the items the app put there:
/// AppKit adds its own to menus of text views (Services, AutoFill, Writing
/// Tools), some after `willOpenMenu`. The app's items carry an identifier
/// starting with `yahui.`; `keep` admits others (WebKit's Copy in the chat).
/// Runs when the menu opens and again once it tracks. (In DesignSystem: the
/// one module both the terminal and the chat host use.)
@MainActor public enum ContextMenuTidy {
    /// The titles of the last context menu tidied, as shown (`-` for a separator): for the checks.
    public private(set) static var lastShown: [String] = []

    public static func apply(_ menu: NSMenu, keep: @escaping @MainActor (NSMenuItem) -> Bool = { _ in false }) {
        menu.allowsContextMenuPlugIns = false
        if #available(macOS 15.2, *) { menu.automaticallyInsertsWritingToolsItems = false }
        strip(menu, keep)
        // Again once the menu tracks (the tracking loop runs in the event-tracking mode).
        nonisolated(unsafe) let m = menu
        nonisolated(unsafe) let k = keep
        RunLoop.main.perform(inModes: [.eventTracking, .default]) {
            MainActor.assumeIsolated { strip(m, k) }
        }
    }

    private static func strip(_ menu: NSMenu, _ keep: @MainActor (NSMenuItem) -> Bool) {
        for item in menu.items where !item.isSeparatorItem {
            if item.identifier?.rawValue.hasPrefix("yahui.") == true || keep(item) { continue }
            menu.removeItem(item)
        }
        // No separator first, last or twice.
        var previousWasSeparator = true
        for item in menu.items {
            if item.isSeparatorItem && previousWasSeparator { menu.removeItem(item); continue }
            previousWasSeparator = item.isSeparatorItem
        }
        while let last = menu.items.last, last.isSeparatorItem { menu.removeItem(last) }
        lastShown = menu.items.map { $0.isSeparatorItem ? "-" : $0.title }
    }
}
#endif
