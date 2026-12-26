#if os(iOS)
import PhoneState
import SwiftUI
import UIKit

/// Home's tab bar and its top (the navigation bar: the title, the search field, "+" and Settings) on the way back from
/// the pane screen (`PaneTabBar`). The pane screen hides both bars
/// (`toolbar(.hidden, for: .tabBar)`); SwiftUI shows it again only once the screen is off the stack, so it
/// appeared at once after the transition, and Home's list came back without the bar's room at its bottom
/// (the room arrived with the bar). Placed in the screens the way back leads to (Home's list, a group's
/// list), filling them:
/// - When one comes on screen in a transition while the bar is hidden, the bar is shown at once, clear, and
///   made opaque in the transition coordinator's alongside animation, which the transition drives: with the
///   back circle it comes in with the pop's animation; with the edge swipe it follows the finger, stops and
///   reverses with it, and when the swipe is let go short it goes back with the pane, hidden again. (The
///   bar's own animated show runs on its own clock, not the finger's.) The navigation bar, which the system puts
///   up whole as the transition begins, comes in the same way in the same animation, so the top and the bottom of
///   the list arrive together; on a push both go as it begins. The leaving screen keeps its bottom
///   inset meanwhile, so the pane's composer does not rise by the bar's height as it slides away.
/// - The list always keeps the bar's room at its bottom: while the bar is hidden (a pane screen over it, a
///   return under way) the room is added to its safe area, so its last row is never under the bar and
///   nothing shifts when the bar arrives. A bar the system stands on the side takes no room at the bottom.
/// The appearing screen's own callbacks are used: the leaving screen's disappearance is not passed to the
/// controllers SwiftUI hosts in it.
struct TabBarAlongsideBack: UIViewControllerRepresentable {
    func makeUIViewController(context: Context) -> Hook { Hook() }
    func updateUIViewController(_ controller: Hook, context: Context) {}

    final class Hook: UIViewController {
        override func viewDidLoad() {
            super.viewDidLoad()
            view.isUserInteractionEnabled = false
        }

        /// The controller of the screen this hook is in (its ancestor right under the navigation controller).
        private var screen: UIViewController? {
            var vc: UIViewController = self
            while let p = vc.parent {
                if p is UINavigationController { return vc }
                vc = p
            }
            return nil
        }

        /// The hook's view fills the screen: its safe area is the screen's.
        override func viewSafeAreaInsetsDidChange() {
            super.viewSafeAreaInsetsDidChange()
            holdRoom()
        }

        /// The bar's room at the screen's bottom, added to what the system gives while the bar does not.
        private func holdRoom() {
            guard let screen, let tabs = screen.tabBarController else { return }
            let frame = tabs.tabBar.convert(tabs.tabBar.bounds, to: tabs.view)
            let bar = PaneTabBar.bottomRoom(barTop: frame.minY, barWidth: frame.width, barHeight: frame.height,
                                            screenHeight: tabs.view.bounds.maxY)
            let added = screen.additionalSafeAreaInsets.bottom
            let need = PaneTabBar.listRoom(bar: bar, system: screen.view.safeAreaInsets.bottom - added)
            if abs(need - added) > 0.5 { screen.additionalSafeAreaInsets.bottom = need }
        }

        override func viewWillAppear(_ animated: Bool) {
            super.viewWillAppear(animated)
            holdRoom()
            guard let screen, let tabs = screen.tabBarController, let coordinator = screen.transitionCoordinator,
                  let leaving = coordinator.viewController(forKey: .from), leaving !== screen else { return }
            #if DEBUG
            ReturnLog.shared.record("back", pane: leaving, nav: screen.navigationController, seconds: 30)
            coordinator.animate(alongsideTransition: nil) { c in
                ReturnLog.shared.record(c.isCancelled ? "cancelled" : "done", pane: leaving, nav: nil, seconds: 0.8)
            }
            #endif
            guard PaneTabBar.revealsAlongside(inTransition: true, barHidden: tabs.isTabBarHidden) else { return }
            let held = leaving.additionalSafeAreaInsets.bottom
            let before = leaving.view.safeAreaInsets.bottom
            let top = screen.navigationController?.navigationBar
            tabs.setTabBarHidden(false, animated: false)
            tabs.tabBar.alpha = 0
            tabs.view.layoutIfNeeded()
            leaving.additionalSafeAreaInsets.bottom = held - PaneTabBar.heldInset(before: before, after: leaving.view.safeAreaInsets.bottom)
            coordinator.animate(alongsideTransition: { _ in
                tabs.tabBar.alpha = 1
                // The navigation bar is put up opaque as the transition begins (an alpha set before that is undone):
                // it is made clear here, in the transition's own animation, and brought in from there.
                if let top {
                    UIView.performWithoutAnimation { top.alpha = 0 }
                    top.alpha = 1
                }
            }, completion: { c in
                if PaneTabBar.hiddenAfter(cancelled: c.isCancelled) { tabs.setTabBarHidden(true, animated: false) }
                tabs.tabBar.alpha = 1
                top?.alpha = 1
                leaving.additionalSafeAreaInsets.bottom = held
            })
        }

        #if DEBUG
        override func viewWillDisappear(_ animated: Bool) {
            super.viewWillDisappear(animated)
            guard let screen, let next = screen.transitionCoordinator?.viewController(forKey: .to), next !== screen else { return }
            ReturnLog.shared.record("push", pane: next, nav: screen.navigationController, seconds: 1.2)
        }
        #endif
    }
}

#if DEBUG
/// UI tests (`YAHUI_UITEST_RETURN_LOG`: a file): a line for every frame of the pane screen's push and of its way
/// back (PaneScreenTests+Return): where the pane is, the tab bar's state and place, Home's list's bottom inset and
/// offset, and Home's top's place and opacity, all as drawn (the layers' presentation).
@MainActor final class ReturnLog: NSObject {
    static let shared = ReturnLog()
    private let file = ProcessInfo.processInfo.environment["YAHUI_UITEST_RETURN_LOG"]
    private let start = Date()
    private var link: CADisplayLink?
    private var until = Date.distantPast
    private var phase = ""
    private weak var pane: UIViewController?
    private weak var nav: UINavigationController?

    func record(_ phase: String, pane: UIViewController, nav: UINavigationController?, seconds: TimeInterval) {
        guard file != nil else { return }
        self.phase = phase
        self.pane = pane
        if let nav { self.nav = nav }
        until = Date().addingTimeInterval(seconds)
        if link == nil {
            let l = CADisplayLink(target: self, selector: #selector(tick))
            l.add(to: .main, forMode: .common)
            link = l
        }
        tick()
    }

    @objc private func tick() {
        guard Date() < until, let file, let tabs = nav?.tabBarController, let window = tabs.view.window else {
            link?.invalidate()
            link = nil
            return
        }
        let w = window.layer.presentation() ?? window.layer
        func drawn(_ v: UIView?) -> CGRect {
            guard let v, v.window != nil else { return .null }
            let l = v.layer.presentation() ?? v.layer
            return l.convert(l.bounds, to: w)
        }
        let shown = drawn(pane?.view)
        let bar = drawn(tabs.tabBar)
        let root = nav?.viewControllers.first?.view
        let list = root.flatMap(Self.scrollView)
        let opacity = (tabs.tabBar.layer.presentation() ?? tabs.tabBar.layer).opacity
        // Home's top (the navigation bar: the title, the search field, the buttons): where it is drawn and how opaque.
        let top = drawn(nav?.navigationBar)
        var line = String(format: "t=%.3f phase=%@ pane=%.1f tbHidden=%d barHidden=%d alpha=%.2f bar=%.1f,%.1f,%.1f,%.1f inset=%.1f offset=%.1f content=%.1f height=%.1f safe=%.1f rootIn=%d",
                          Date().timeIntervalSince(start), phase, shown.isNull ? -1 : shown.minX, tabs.isTabBarHidden ? 1 : 0,
                          tabs.tabBar.isHidden ? 1 : 0, opacity * Float(tabs.tabBar.alpha),
                          bar.isNull ? -1 : bar.minX, bar.isNull ? -1 : bar.minY, bar.isNull ? 0 : bar.width, bar.isNull ? 0 : bar.height,
                          list?.adjustedContentInset.bottom ?? -1, list?.contentOffset.y ?? -1, list?.contentSize.height ?? -1,
                          list?.bounds.height ?? -1, root?.safeAreaInsets.bottom ?? -1, root?.window != nil ? 1 : 0)
        line += String(format: " top=%.1f,%.1f,%.1f,%.1f topAlpha=%.2f\n",
                       top.isNull ? -1 : top.minX, top.isNull ? -1 : top.minY, top.isNull ? 0 : top.width, top.isNull ? 0 : top.height,
                       Self.drawnOpacity(nav?.navigationBar))
        if let h = FileHandle(forWritingAtPath: file) {
            h.seekToEndOfFile()
            h.write(Data(line.utf8))
            try? h.close()
        } else {
            FileManager.default.createFile(atPath: file, contents: Data(line.utf8))
        }
    }

    /// How opaque `v` is drawn: its and its ancestors' opacity as drawn (0: it or one of them hidden, or not in a window).
    private static func drawnOpacity(_ v: UIView?) -> Float {
        guard let v, v.window != nil else { return 0 }
        var o: Float = 1
        var c: UIView? = v
        while let x = c {
            if x.isHidden { return 0 }
            o *= (x.layer.presentation() ?? x.layer).opacity
            c = x.superview
        }
        return o
    }

    private static func scrollView(in v: UIView) -> UIScrollView? {
        if let s = v as? UIScrollView { return s }
        for s in v.subviews { if let f = scrollView(in: s) { return f } }
        return nil
    }
}
#endif
#endif
