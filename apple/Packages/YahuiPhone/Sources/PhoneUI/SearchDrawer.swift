#if os(iOS)
import SwiftUI
import UIKit

/// A Home list's search field starts hidden under the navigation bar and is
/// pulled down from the top of the list, as in the system's lists. SwiftUI's
/// `navigationBarDrawer(displayMode: .automatic)` only hides the field once
/// the list scrolls: at rest after launch it showed. So once, when the list
/// first appears at its top with an empty, inactive field, the list's scroll
/// view is moved by the field's height, which is the scroll that hides it;
/// from then on the field is UIKit's (a pull-down shows it, scrolling hides it).
struct SearchDrawerHidden: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Hook { Hook() }
    func updateUIViewController(_ controller: Hook, context: Context) {}

    final class Hook: UIViewController {
        private var done = false

        override func viewDidLayoutSubviews() {
            super.viewDidLayoutSubviews()
            collapse()
        }

        override func viewDidAppear(_ animated: Bool) {
            super.viewDidAppear(animated)
            collapse()
            // SwiftUI may give the navigation item its search field after this view appears.
            Task { @MainActor [weak self] in self?.collapse() }
        }

        private func collapse() {
            guard !done, view.window != nil else { return }
            // The list's controller: the one whose navigation item carries the search field.
            var owner: UIViewController? = parent
            while let o = owner, o.navigationItem.searchController == nil { owner = o.parent }
            guard let owner, let search = owner.navigationItem.searchController,
                  let list = Self.scrollView(in: owner.view) else { return }
            let bar = search.searchBar
            guard bar.window != nil, bar.frame.height > 0 else { return }
            done = true
            guard !search.isActive, (bar.text ?? "").isEmpty,
                  abs(list.contentOffset.y + list.adjustedContentInset.top) < 1 else { return }
            list.setContentOffset(CGPoint(x: list.contentOffset.x, y: list.contentOffset.y + bar.frame.height), animated: false)
        }

        /// The first scroll view under `v`, breadth first (the list's collection view).
        static func scrollView(in v: UIView) -> UIScrollView? {
            var queue = [v]
            while !queue.isEmpty {
                let s = queue.removeFirst()
                if let sv = s as? UIScrollView { return sv }
                queue += s.subviews
            }
            return nil
        }
    }
}
#endif
