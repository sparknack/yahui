//! Cell geometry of a tab view: where each pane of a tab's published layout
//! lies inside the view's `cols` x `rows` (architecture §11.3: "cols/rows
//! of a tab view are the whole tab area and each terminal's size follows
//! the layout").
//!
//! The input is the tab's layout **as the catalog publishes it** (the binary
//! split tree with ratios, `PaneLayout`), so a client computes exactly the
//! same rectangles from the catalog alone. The rule, applied recursively
//! from the root with the whole view as the first rectangle:
//!
//! - A split divides its rectangle along its axis (`horizontal`: left |
//!   right, the width is divided; `vertical`: top / bottom, the height is
//!   divided). One cell between the two sides is the divider.
//! - With `n` cells along the axis, `avail = n - 1` (0 when `n` is 0) cells
//!   are shared: `first = round(avail * ratio)` with `f64::round` (halves
//!   away from zero; `avail * ratio` is one IEEE-754 double multiplication),
//!   then clamped to `1 ..= avail - 1` when `avail >= 2`, so each side keeps
//!   at least one cell; `second = avail - first`. The second side starts
//!   `first + 1` cells after the first.
//! - Too small to hold both sides and the divider (`avail < 2`, `n <= 2`):
//!   each side gets one cell and the second starts `avail` cells after the
//!   first (no divider; with `n <= 1` both share the cell). Terminals never
//!   get a zero size. The protocol's minimum view (2 x 2) only reaches
//!   this with more than one split along an axis.
//! - The other axis is passed through unchanged.
//!
//! Leaves are listed depth first, first side before second (the order of
//! the tab's `pane_ids`).

use yahui_protocol::catalog::{Axis, PaneLayout};

/// A pane's cell rectangle inside the view (0-based origin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: u16,
    pub y: u16,
    pub cols: u16,
    pub rows: u16,
}

/// The cells a split of `n` gives its two sides: `(first, second, offset of
/// the second)`.
pub fn split_extent(n: u16, ratio: f64) -> (u16, u16, u16) {
    let avail = n.saturating_sub(1);
    if avail < 2 {
        return (1, 1, avail);
    }
    let raw = (f64::from(avail) * ratio).round();
    let first = if raw.is_finite() {
        raw.clamp(1.0, f64::from(avail - 1)) as u16
    } else {
        avail / 2
    };
    (first, avail - first, first + 1)
}

/// Every leaf of `layout` with its rectangle in a `cols` x `rows` view.
pub fn layout_rects(layout: &PaneLayout, cols: u16, rows: u16) -> Vec<(String, Rect)> {
    let mut out = Vec::new();
    walk(
        layout,
        Rect {
            x: 0,
            y: 0,
            cols: cols.max(1),
            rows: rows.max(1),
        },
        &mut out,
    );
    out
}

fn walk(l: &PaneLayout, r: Rect, out: &mut Vec<(String, Rect)>) {
    match l {
        PaneLayout::Pane { pane_id } => out.push((pane_id.to_string(), r)),
        PaneLayout::Split {
            axis,
            ratio,
            first,
            second,
        } => {
            if *axis == Axis::Vertical {
                let (a, b, off) = split_extent(r.rows, *ratio);
                walk(first, Rect { rows: a, ..r }, out);
                walk(
                    second,
                    Rect {
                        y: r.y.saturating_add(off),
                        rows: b,
                        ..r
                    },
                    out,
                );
            } else {
                // `horizontal`, and any axis this version does not know
                // (the catalog closes the set; treat it as left | right).
                let (a, b, off) = split_extent(r.cols, *ratio);
                walk(first, Rect { cols: a, ..r }, out);
                walk(
                    second,
                    Rect {
                        x: r.x.saturating_add(off),
                        cols: b,
                        ..r
                    },
                    out,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn leaf(id: &str) -> PaneLayout {
        PaneLayout::leaf(id)
    }

    fn h(ratio: f64, a: PaneLayout, b: PaneLayout) -> PaneLayout {
        PaneLayout::split(Axis::Horizontal, ratio, a, b)
    }

    fn v(ratio: f64, a: PaneLayout, b: PaneLayout) -> PaneLayout {
        PaneLayout::split(Axis::Vertical, ratio, a, b)
    }

    fn r(x: u16, y: u16, cols: u16, rows: u16) -> Rect {
        Rect { x, y, cols, rows }
    }

    #[test]
    fn split_extents_table() {
        // (n, ratio) -> (first, second, offset)
        let table: &[(u16, f64, (u16, u16, u16))] = &[
            (80, 0.5, (40, 39, 41)),   // 79 * 0.5 = 39.5 rounds up
            (81, 0.5, (40, 40, 41)),   // 80 * 0.5 = 40
            (100, 0.3, (30, 69, 31)),  // 99 * 0.3 = 29.7
            (100, 0.25, (25, 74, 26)), // 24.75
            (24, 0.5, (12, 11, 13)),   // 11.5 rounds up
            (10, 0.01, (1, 8, 2)),     // 0.09 → clamped to 1
            (10, 0.99, (8, 1, 9)),     // 8.91 → 9, clamped to avail - 1 = 8
            (3, 0.5, (1, 1, 2)),       // avail 2: one cell each, divider between
            (2, 0.5, (1, 1, 1)),       // too small: side by side, no divider
            (1, 0.5, (1, 1, 0)),       // one cell: both sides share it
            (0, 0.5, (1, 1, 0)),
        ];
        for &(n, ratio, want) in table {
            assert_eq!(split_extent(n, ratio), want, "n={n} ratio={ratio}");
        }
    }

    #[test]
    fn single_pane_takes_the_whole_view() {
        assert_eq!(
            layout_rects(&leaf("p"), 80, 24),
            [("p".into(), r(0, 0, 80, 24))]
        );
    }

    #[test]
    fn two_side_by_side_and_stacked() {
        let l = h(0.5, leaf("a"), leaf("b"));
        assert_eq!(
            layout_rects(&l, 80, 24),
            [
                ("a".into(), r(0, 0, 40, 24)),
                ("b".into(), r(41, 0, 39, 24))
            ]
        );
        let l = v(0.5, leaf("a"), leaf("b"));
        assert_eq!(
            layout_rects(&l, 80, 24),
            [
                ("a".into(), r(0, 0, 80, 12)),
                ("b".into(), r(0, 13, 80, 11))
            ]
        );
    }

    #[test]
    fn nested_splits_with_ratios() {
        // a | (b / (c | d)), as `pane.split` right then down then right builds it.
        let l = h(
            0.3,
            leaf("a"),
            v(0.6, leaf("b"), h(0.5, leaf("c"), leaf("d"))),
        );
        let got = layout_rects(&l, 120, 40);
        // Root: avail 119 * 0.3 = 35.7 → 36 | 83 at x 37.
        // Right column: avail 39 * 0.6 = 23.4 → 23 / 16 at y 24.
        // Bottom row: avail 82 * 0.5 = 41 | 41 at x 37 + 42 = 79.
        assert_eq!(
            got,
            [
                ("a".into(), r(0, 0, 36, 40)),
                ("b".into(), r(37, 0, 83, 23)),
                ("c".into(), r(37, 24, 41, 16)),
                ("d".into(), r(79, 24, 41, 16)),
            ]
        );
        // The cells add up: widths + dividers fill each row band.
        assert_eq!(36 + 1 + 83, 120);
        assert_eq!(41 + 1 + 41, 83);
        assert_eq!(23 + 1 + 16, 40);
    }

    #[test]
    fn right_nested_rows_like_the_mapping_produces() {
        // A row of three equal children becomes first | (second | third)
        // with ratios 1/3 and 1/2.
        let l = h(1.0 / 3.0, leaf("a"), h(0.5, leaf("b"), leaf("c")));
        let got = layout_rects(&l, 92, 10);
        // 91 / 3 = 30.33 → 30 | 61 at 31; 60 * 0.5 = 30 | 30 at 31 + 31.
        assert_eq!(
            got,
            [
                ("a".into(), r(0, 0, 30, 10)),
                ("b".into(), r(31, 0, 30, 10)),
                ("c".into(), r(62, 0, 30, 10)),
            ]
        );
    }

    #[test]
    fn tiny_views_never_give_zero_cells() {
        let l = h(0.5, leaf("a"), h(0.5, leaf("b"), leaf("c")));
        let got = layout_rects(&l, 2, 2);
        assert_eq!(
            got,
            [
                ("a".into(), r(0, 0, 1, 2)),
                ("b".into(), r(1, 0, 1, 2)),
                ("c".into(), r(1, 0, 1, 2)),
            ]
        );
        for (_, rect) in layout_rects(&v(0.9, leaf("a"), v(0.1, leaf("b"), leaf("c"))), 3, 3) {
            assert!(rect.cols >= 1 && rect.rows >= 1);
        }
        // Degenerate ratios as a malformed layout could carry.
        assert_eq!(split_extent(10, f64::NAN), (4, 5, 5));
        assert_eq!(split_extent(10, 7.0), (8, 1, 9));
    }
}
