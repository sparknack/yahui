import Foundation

/// Home's tab bar on the way back from the pane screen, which hides it. SwiftUI shows the bar again only
/// once the pane is off the stack, at the end of the transition; the screen shows it alongside the
/// transition instead, so it comes in with Home (following the edge swipe's finger, stopping and
/// reversing with it) and, when the swipe is let go short, goes back under the pane with it.
public enum PaneTabBar {
    /// Show the bar alongside the screen's transition as it starts: only when the screen leaves its stack
    /// (the back circle, the edge swipe) and the bar is hidden. Another tab or a cover over the screen
    /// leaves the bar to SwiftUI.
    public static func revealsAlongside(leavingStack: Bool, barHidden: Bool) -> Bool {
        leavingStack && barHidden
    }

    /// The bar once the transition ends: hidden again when it was cancelled (the screen stays).
    public static func hiddenAfter(cancelled: Bool) -> Bool { cancelled }

    /// What the leaving screen takes off its bottom safe area while the bar comes in, so the pane's
    /// composer and keyboard edge do not rise by the bar's height as it slides away.
    public static func heldInset(before: Double, after: Double) -> Double { max(0, after - before) }
}
