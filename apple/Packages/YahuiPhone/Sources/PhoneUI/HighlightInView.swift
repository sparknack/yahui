#if os(iOS)
import SwiftUI
import UIKit

/// The keyboard's highlighted hit in the iPad sidebar's list kept in view: when the highlight moves to a hit that is
/// not wholly in the list's visible part (its frame less its top inset), the list moves by the least that shows it; a
/// hit already in view moves nothing (`ScrollViewProxy.scrollTo` moves it too). The same when the list's visible part
/// changes under a resting highlight (the keyboard comes up, the window turns or is resized). The hits are the list's
/// last section of their count (a search lists nothing after them). Placed behind the list; it finds the list beside it.
struct HighlightInView: View {
    /// The highlighted hit (a new one is shown), its place among the hits, and their count.
    let id: String?
    let row: Int?
    let count: Int

    var body: some View {
        Hook(id: id, row: row, count: count)
            .frame(width: 0, height: 0)
            .accessibilityHidden(true)
    }

    private struct Hook: UIViewRepresentable {
        let id: String?
        let row: Int?
        let count: Int

        func makeUIView(context: Context) -> HookView { HookView() }
        func updateUIView(_ v: HookView, context: Context) {
            v.row = row
            v.count = count
            guard id != v.shown else { return }
            v.shown = id
            guard row != nil else { return }
            // After the list has laid out the hits.
            DispatchQueue.main.async { v.showHighlight() }
        }
    }

    final class HookView: UIView {
        var shown: String?
        /// The highlighted hit's place among the hits and their count, as last drawn.
        var row: Int?
        var count = 0
        private weak var list: UICollectionView?
        /// The watch on the list's bounds, the list it is on, and the height last seen.
        private var sizeWatch: NSKeyValueObservation?
        private weak var watched: UICollectionView?
        private var height: CGFloat = 0

        override init(frame: CGRect) {
            super.init(frame: frame)
            isUserInteractionEnabled = false
            // The card is shorter over the keyboard; the list's bounds do not report every such change to a watch.
            NotificationCenter.default.addObserver(self, selector: #selector(keyboardMoved), name: UIResponder.keyboardDidChangeFrameNotification, object: nil)
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

        func showHighlight() {
            if let row { show(row, of: count) }
        }

        /// The keyboard came, went or changed its height: the resting highlight is shown again, after the list has laid
        /// out. A hit already in view moves nothing.
        @objc private func keyboardMoved() {
            DispatchQueue.main.async { [weak self] in self?.showHighlight() }
        }

        /// The list's height changed (the window turned or was resized): the same.
        private func boundsChanged() {
            guard let l = list, l.bounds.height != height else { return }
            height = l.bounds.height
            DispatchQueue.main.async { [weak self] in self?.showHighlight() }
        }

        private func watch(_ l: UICollectionView) {
            guard watched !== l else { return }
            watched = l
            height = l.bounds.height
            sizeWatch = l.observe(\.bounds) { [weak self] _, _ in
                MainActor.assumeIsolated { self?.boundsChanged() }
            }
        }

        func show(_ row: Int, of count: Int) {
            guard window != nil, let l = list ?? findList(), !l.isTracking, !l.isDecelerating else { return }
            list = l
            watch(l)
            guard let section = (0..<l.numberOfSections).last(where: { l.numberOfItems(inSection: $0) == count }),
                  row < count, let frame = l.layoutAttributesForItem(at: IndexPath(item: row, section: section))?.frame else { return }
            // The list's room: its frame (under the chips, above the foot and the keyboard) less its top inset.
            let top = l.bounds.minY + l.adjustedContentInset.top, bottom = l.bounds.maxY
            let dy = frame.minY < top ? frame.minY - top : frame.maxY > bottom ? min(frame.maxY - bottom, frame.minY - top) : 0
            guard dy != 0 else { return }
            l.setContentOffset(CGPoint(x: l.contentOffset.x, y: max(l.contentOffset.y + dy, -l.adjustedContentInset.top)), animated: true)
        }

        /// The list beside this view: the first collection view in the nearest ancestor that holds one (not the chips
        /// row's scroll view above the list).
        private func findList() -> UICollectionView? {
            var v = superview
            while let s = v {
                var queue = [s]
                while !queue.isEmpty {
                    let x = queue.removeFirst()
                    if let l = x as? UICollectionView { return l }
                    queue += x.subviews
                }
                v = s.superview
            }
            return nil
        }
    }
}
#endif
