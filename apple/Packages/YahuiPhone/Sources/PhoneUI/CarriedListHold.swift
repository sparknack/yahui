#if os(iOS)
import AppState
import PaneLayout
import SwiftUI
import UIKit

/// The iPad sidebar's list under a carried pane: it moves only where the finger rests near its top or bottom edge,
/// and slowly there (`CarryEdgeScroll`), so rows off screen can be reached and a row the finger rests on elsewhere
/// stays under it while it opens, is marked or dims. Any other move of the list while the pane is carried is undone:
/// the collection view's own scroll of a drag goes by its content insets, and in the sidebar card the list's bottom
/// inset is nearly its whole height, so it scrolled anywhere in the list and on past its end. A second finger on the
/// list still scrolls it. The edges here are the list's frame (its top inset below the navigation bar; it ends above
/// the sidebar's bar). Placed behind the list (`background`); it finds the list's scroll view beside it.
struct CarriedListHold: View {
    let model: AppModel

    var body: some View {
        Hook(carrying: model.window.carriedPane != nil)
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
    }

    private struct Hook: UIViewRepresentable {
        let carrying: Bool

        func makeUIView(context: Context) -> HoldView { HoldView() }
        func updateUIView(_ v: HoldView, context: Context) { v.carrying = carrying }
    }

    final class HoldView: UIView {
        var carrying = false {
            didSet { if carrying != oldValue { carrying ? begin() : end() } }
        }

        private weak var list: UIScrollView?
        /// The list's offset while the pane is carried: only this view moves it.
        private var held: CGFloat = 0
        private var applying = false
        private var watch: NSKeyValueObservation?
        private var link: CADisplayLink?
        private var lastFrame: CFTimeInterval = 0

        override init(frame: CGRect) {
            super.init(frame: frame)
            isUserInteractionEnabled = false
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

        override func didMoveToWindow() {
            super.didMoveToWindow()
            // A sidebar shown again during the carry (a second finger), or taken away.
            if window == nil { end() } else if carrying, watch == nil { begin() }
        }

        private func begin() {
            guard window != nil, let l = list ?? findList() else { return }
            list = l
            held = l.contentOffset.y
            watch = l.observe(\.contentOffset) { [weak self] l, _ in
                MainActor.assumeIsolated { self?.offsetChanged(l) }
            }
            lastFrame = CACurrentMediaTime()
            let link = CADisplayLink(target: Proxy(self), selector: #selector(Proxy.frame(_:)))
            link.add(to: .main, forMode: .common)
            self.link = link
        }

        private func end() {
            watch?.invalidate()
            watch = nil
            link?.invalidate()
            link = nil
        }

        /// The scroll view beside this view: the first in the nearest ancestor that holds one.
        private func findList() -> UIScrollView? {
            var v = superview
            while let s = v {
                var queue = [s]
                while !queue.isEmpty {
                    let x = queue.removeFirst()
                    if let sv = x as? UIScrollView { return sv }
                    queue += x.subviews
                }
                v = s.superview
            }
            return nil
        }

        private func offsetChanged(_ l: UIScrollView) {
            guard !applying else { return }
            if l.isTracking || l.isDecelerating {
                held = l.contentOffset.y
            } else if abs(l.contentOffset.y - held) > 0.01 {
                set(l, held)
            }
        }

        fileprivate func frame(_ link: CADisplayLink) {
            let dt = min(max(link.timestamp - lastFrame, 0), 1.0 / 20)
            lastFrame = link.timestamp
            guard let l = list, let w = l.window, !l.isTracking, !l.isDecelerating,
                  let p = TouchLift.shared.finger, TouchLift.shared.fingerWindow === w else { return }
            let q = l.convert(p, from: w)
            guard q.x >= l.bounds.minX, q.x <= l.bounds.maxX else { return }
            let top = l.bounds.minY + l.adjustedContentInset.top
            let v = CarryEdgeScroll.speed(fromTop: Double(q.y - top), fromBottom: Double(l.bounds.maxY - q.y))
            guard v != 0 else { return }
            // From the content's start to its end (or as far as it already is past the end).
            let start = -l.adjustedContentInset.top, end = max(start, l.contentSize.height - l.bounds.height, held)
            let to = min(max(held + CGFloat(v * dt), start), end)
            if abs(to - l.contentOffset.y) > 0.01 { set(l, to) }
        }

        private func set(_ l: UIScrollView, _ y: CGFloat) {
            applying = true
            l.contentOffset.y = y
            applying = false
            held = y
        }

        /// The display link holds its target strongly.
        @MainActor private final class Proxy: NSObject {
            weak var hold: HoldView?
            init(_ h: HoldView) { hold = h }
            @objc func frame(_ l: CADisplayLink) { hold?.frame(l) }
        }
    }
}
#endif
