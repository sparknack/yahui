#if os(iOS)
import SwiftUI
import UIKit

/// The keyboard's highlighted hit in the iPad sidebar's list kept in view: when the highlight moves to a hit that is
/// not wholly in the list's visible part (below the navigation bar and its search field, above the list's end), the
/// list moves by the least that shows it; a hit already in view moves nothing. `ScrollViewProxy.scrollTo` went by the
/// content insets the sidebar card gives the collection view and put hits that were in view under the search field.
/// The hits are the list's last section of their count (a search lists nothing after them). Placed behind the list;
/// it finds the list's scroll view beside it.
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
            guard id != v.shown else { return }
            v.shown = id
            guard let row else { return }
            // After the list has laid out the hits.
            DispatchQueue.main.async { v.show(row, of: count) }
        }
    }

    final class HookView: UIView {
        var shown: String?
        private weak var list: UICollectionView?

        override init(frame: CGRect) {
            super.init(frame: frame)
            isUserInteractionEnabled = false
        }

        required init?(coder: NSCoder) { fatalError("init(coder:) is not used") }

        func show(_ row: Int, of count: Int) {
            guard window != nil, let l = list ?? findList(), !l.isTracking, !l.isDecelerating else { return }
            list = l
            guard let section = (0..<l.numberOfSections).last(where: { l.numberOfItems(inSection: $0) == count }),
                  row < count, let frame = l.layoutAttributesForItem(at: IndexPath(item: row, section: section))?.frame else { return }
            // The list's frame ends above the sidebar's bar; its top inset is the navigation bar with the field.
            let top = l.bounds.minY + l.adjustedContentInset.top, bottom = l.bounds.maxY
            let dy = frame.minY < top ? frame.minY - top : frame.maxY > bottom ? min(frame.maxY - bottom, frame.minY - top) : 0
            guard dy != 0 else { return }
            l.setContentOffset(CGPoint(x: l.contentOffset.x, y: max(l.contentOffset.y + dy, -l.adjustedContentInset.top)), animated: true)
        }

        /// The scroll view beside this view: the first in the nearest ancestor that holds one.
        private func findList() -> UICollectionView? {
            var v = superview
            while let s = v {
                var queue = [s]
                while !queue.isEmpty {
                    let x = queue.removeFirst()
                    if let sv = x as? UIScrollView { return sv as? UICollectionView }
                    queue += x.subviews
                }
                v = s.superview
            }
            return nil
        }
    }
}
#endif
