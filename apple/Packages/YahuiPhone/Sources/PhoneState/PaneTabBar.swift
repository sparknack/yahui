import Foundation

/// Home's tab bar on the way back from the pane screen, which hides it. SwiftUI shows the bar again only
/// once the pane is off the stack, at the end of the transition; the list the way back leads to shows it
/// alongside the transition instead, so it comes in with Home (following the edge swipe's finger, stopping and
/// reversing with it) and, when the swipe is let go short, goes back under the pane with it.
public enum PaneTabBar {
    /// Show the bar alongside the transition a list comes back in (the back circle, the edge swipe): only
    /// in a transition, and when the bar is hidden. A list shown without one (another tab, the stack reset,
    /// a start) leaves the bar to SwiftUI.
    public static func revealsAlongside(inTransition: Bool, barHidden: Bool) -> Bool {
        inTransition && barHidden
    }

    /// The bar once the transition ends: hidden again when it was cancelled (the screen stays).
    public static func hiddenAfter(cancelled: Bool) -> Bool { cancelled }

    /// What a list adds to its bottom safe area so it always has the bar's room (`bar`: from the bar's top to
    /// the screen's bottom) over what the system gives it (`system`): the bar's share while the bar is hidden,
    /// nothing while it is shown.
    public static func listRoom(bar: Double, system: Double) -> Double { max(0, bar - system) }

    /// What the leaving screen takes off its bottom safe area while the bar comes in, so the pane's
    /// composer and keyboard edge do not rise by the bar's height as it slides away.
    public static func heldInset(before: Double, after: Double) -> Double { max(0, after - before) }
}
