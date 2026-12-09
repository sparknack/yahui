import Foundation

/// What the walkthrough replaces (debug control channel only; nil in use):
/// the browser a forwarded link opens in, the file picker and the save
/// panel. The checks observe what the app would have done without leaving
/// the test or showing a system dialog.
@MainActor public enum ChatTestHooks {
    /// URLs the app would have opened in the default browser.
    public static var openURL: ((URL) -> Void)?
    /// The files the next "+" picks (instead of the system's file picker).
    public static var pickPaths: [String]?
    /// Where Save As… writes (instead of the save panel).
    public static var savePath: String?

    /// Opens `u` in the default browser, or hands it to the hook.
    public static func open(_ u: URL) -> Bool {
        if let h = openURL { h(u); return true }
        return false
    }
}
