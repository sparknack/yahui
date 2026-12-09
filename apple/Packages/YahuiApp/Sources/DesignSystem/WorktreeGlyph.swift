import SwiftUI

/// The linked-worktree glyph of the design's sidebar (its `.mac-ico.branch` icon,
/// a 24-unit drawing): two open circles stacked on the left joined by a line, a third at the upper
/// right joined to the lower line by a curve. Our own vector of the design's drawing, stroked.
public struct WorktreeGlyph: Shape {
    public init() {}

    public func path(in rect: CGRect) -> Path {
        let s = min(rect.width, rect.height) / 24
        let o = CGPoint(x: rect.midX - 12 * s, y: rect.midY - 12 * s)
        func p(_ x: CGFloat, _ y: CGFloat) -> CGPoint { CGPoint(x: o.x + x * s, y: o.y + y * s) }
        var path = Path()
        let centers: [(CGFloat, CGFloat)] = [(6, 5), (6, 19), (18, 7)]
        for (x, y) in centers {
            path.addEllipse(in: CGRect(x: o.x + (x - 2) * s, y: o.y + (y - 2) * s, width: 4 * s, height: 4 * s))
        }
        path.move(to: p(6, 7)); path.addLine(to: p(6, 17))
        // M18 9 c0 5 -12 3 -12 8
        path.move(to: p(18, 9))
        path.addCurve(to: p(6, 17), control1: p(18, 14), control2: p(6, 12))
        return path
    }
}

/// The glyph at a row icon's size, stroked like the design (1.7 of 24 units, round caps).
public struct WorktreeIcon: View {
    let size: CGFloat
    let color: Color

    public init(size: CGFloat = 16, color: Color) { self.size = size; self.color = color }

    public var body: some View {
        WorktreeGlyph()
            .stroke(color, style: StrokeStyle(lineWidth: max(1.2, 1.7 * size / 24 * 1.15), lineCap: .round, lineJoin: .round))
            .frame(width: size, height: size)
            .accessibilityHidden(true)
    }
}
