#if os(iOS)
import PhoneState
import SwiftUI
import UIKit

/// Home's tab bar on the way back from the pane screen (`PaneTabBar`). The screen hides the bar
/// (`toolbar(.hidden, for: .tabBar)`); SwiftUI shows it again only once the screen is off the stack,
/// so it appeared at once after the transition. Placed in the pane screen: when its controller starts
/// to leave the navigation stack, the bar is shown in the transition coordinator's alongside animation.
/// The coordinator runs it with the transition: with the back circle it moves with the pop's animation;
/// with the edge swipe it follows the finger, stops and reverses with it, finishes with the release, and
/// when the swipe is let go short it goes back with the pane, hidden again. The leaving screen keeps its
/// bottom inset meanwhile, so the pane's composer does not rise by the bar's height as it slides away.
struct TabBarAlongsideBack: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Hook { Hook() }
    func updateUIViewController(_ controller: Hook, context: Context) {}

    final class Hook: UIViewController {
        /// The controller the navigation stack pushed for the pane screen (this hook's ancestor right
        /// under the navigation controller).
        private var screen: UIViewController? {
            var vc: UIViewController = self
            while let p = vc.parent {
                if p is UINavigationController { return vc }
                vc = p
            }
            return nil
        }

        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            guard let screen, let tabs = screen.tabBarController,
                  PaneTabBar.revealsAlongside(leavingStack: screen.isMovingFromParent, barHidden: tabs.isTabBarHidden)
            else { return }
            let held = screen.additionalSafeAreaInsets.bottom
            let settle = { (cancelled: Bool) in
                if PaneTabBar.hiddenAfter(cancelled: cancelled) { tabs.setTabBarHidden(true, animated: false) }
                screen.additionalSafeAreaInsets.bottom = held
            }
            let shown = screen.transitionCoordinator?.animate(alongsideTransition: { _ in
                let before = screen.view.safeAreaInsets.bottom
                tabs.setTabBarHidden(false, animated: true)
                tabs.view.layoutIfNeeded()
                let after = screen.view.safeAreaInsets.bottom
                screen.additionalSafeAreaInsets.bottom = held - PaneTabBar.heldInset(before: before, after: after)
                screen.view.layoutIfNeeded()
            }, completion: { settle($0.isCancelled) }) ?? false
            // A pop without a transition (the stack reset): the bar is there with Home.
            if !shown {
                tabs.setTabBarHidden(false, animated: false)
                settle(false)
            }
        }
    }
}
#endif
