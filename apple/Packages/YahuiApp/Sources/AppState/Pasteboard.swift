// The pasteboard Yahui copies to and pastes from. In the walkthrough (debug, the app started with
// its control socket) it is a private named pasteboard, so the tests never read the general one:
// reading it can pull in another device's clipboard (Universal Clipboard) and macOS then shows a
// "Pasting from …" banner over the window being photographed, and the user's own clipboard stays untouched.
#if os(macOS)
import AppKit

public enum YahuiPasteboard {
    /// The private pasteboard's name in the debug test mode; nil: the general pasteboard.
    nonisolated(unsafe) public static var testName: String?
    /// A private pasteboard's name for the work of one task and the tasks it starts (`$scoped.withValue`), before
    /// `testName`: tests that run side by side in one process each copy to their own.
    @TaskLocal public static var scoped: String?
}

public extension NSPasteboard {
    /// The general pasteboard, or the test one (`YahuiPasteboard.scoped`, else `YahuiPasteboard.testName`).
    static var yahui: NSPasteboard {
        (YahuiPasteboard.scoped ?? YahuiPasteboard.testName).map { NSPasteboard(name: .init($0)) } ?? .general
    }
}
#endif
