#if os(iOS)
import ObjectiveC
import SwiftUI
import UIKit

/// The system's back swipe from the screen's left edge (the navigation
/// controller's interactive pop) for the navigation stack this is placed
/// in, also on screens that hide the navigation bar: the pane screen draws
/// its own top bar, and with the bar hidden UIKit's own delegate of the
/// gesture refuses it. The swipe stays UIKit's (it follows the finger and
/// stops or reverses with it); only when it may begin is decided here.
struct InteractivePop: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Hook { Hook() }
    func updateUIViewController(_ controller: Hook, context: Context) {}

    /// Finds the navigation controller once it is in one, and gives its pop gesture the delegate.
    final class Hook: UIViewController {
        override func didMove(toParent parent: UIViewController?) {
            super.didMove(toParent: parent)
            install()
        }

        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            install()
        }

        private func install() {
            guard let nav = navigationController, let pop = nav.interactivePopGestureRecognizer,
                  !(pop.delegate is PopGestureDelegate) else { return }
            let d = PopGestureDelegate(nav)
            // The gesture holds its delegate weakly: the navigation controller keeps it.
            objc_setAssociatedObject(nav, PopGestureDelegate.key, d, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
            pop.delegate = d
        }
    }
}

/// The edge swipe begins whenever there is a screen to go back to and no
/// transition runs. A touch at the edge is the swipe's first: the gestures
/// of the page under it (the terminal's pan, the chat page's) wait for the
/// swipe to fail; touches elsewhere are not delayed.
@MainActor final class PopGestureDelegate: NSObject, UIGestureRecognizerDelegate {
    nonisolated(unsafe) static let key = UnsafeMutableRawPointer.allocate(byteCount: 1, alignment: 1)
    /// How far from the edge a touch counts as the swipe's.
    static let edgeWidth: CGFloat = 44
    private weak var nav: UINavigationController?

    init(_ nav: UINavigationController) { self.nav = nav }

    func gestureRecognizerShouldBegin(_ gestureRecognizer: UIGestureRecognizer) -> Bool {
        guard let nav else { return false }
        return nav.viewControllers.count > 1 && nav.transitionCoordinator == nil
    }

    func gestureRecognizer(_ gestureRecognizer: UIGestureRecognizer,
                           shouldBeRequiredToFailBy otherGestureRecognizer: UIGestureRecognizer) -> Bool {
        guard let view = gestureRecognizer.view, gestureRecognizer.numberOfTouches > 0 else { return false }
        let x = gestureRecognizer.location(in: view).x
        let right = (gestureRecognizer as? UIScreenEdgePanGestureRecognizer)?.edges.contains(.right) == true
        return right ? x > view.bounds.width - Self.edgeWidth : x < Self.edgeWidth
    }
}
#endif
