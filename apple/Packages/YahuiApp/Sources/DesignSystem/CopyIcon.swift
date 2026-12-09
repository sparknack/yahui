import SwiftUI

/// The copy glyph of every native copy button: the chat page's
/// GitHub-style copy icon: two overlapped rounded squares
/// in a 16×16 box, stroke 1.4 with round caps and joins, no fill; a check
/// mark (stroke 1.6) for `DesignTokens.Motion.copyFeedback` (2 s) after
/// copying. 15 pt in a 24 pt button.
public enum CopyIcon {
    /// The SF Symbol closest to it, for menus (which take a symbol, not a drawing).
    public static let symbol = "square.on.square"
    public static let copied = "checkmark"
    /// The icon's size in its button.
    public static let size: CGFloat = 15
}

public struct CopyGlyph: View {
    let copied: Bool

    public init(copied: Bool) { self.copied = copied }

    public var body: some View {
        GeometryReader { g in
            let k = min(g.size.width, g.size.height) / 16
            if copied {
                CopyCheckShape().stroke(style: StrokeStyle(lineWidth: 1.6 * k, lineCap: .round, lineJoin: .round))
            } else {
                ZStack {
                    CopyBackShape().stroke(style: StrokeStyle(lineWidth: 1.4 * k, lineCap: .round, lineJoin: .round))
                    CopyFrontShape().stroke(style: StrokeStyle(lineWidth: 1.4 * k, lineCap: .round, lineJoin: .round))
                }
            }
        }
        .aspectRatio(1, contentMode: .fit)
        .frame(width: CopyIcon.size, height: CopyIcon.size)
    }
}

/// The 16×16 drawing scaled into `rect`.
private func scaled(_ rect: CGRect, _ build: (inout Path, (CGFloat, CGFloat) -> CGPoint) -> Void) -> Path {
    let k = min(rect.width, rect.height) / 16
    let p = { (x: CGFloat, y: CGFloat) in CGPoint(x: rect.minX + x * k, y: rect.minY + y * k) }
    var path = Path()
    build(&path, p)
    return path
}

/// `M3.5 10.5h-.5A1.5 1.5 0 0 1 1.5 9V3A1.5 1.5 0 0 1 3 1.5h6A1.5 1.5 0 0 1 10.5 3v.5`
struct CopyBackShape: Shape {
    func path(in rect: CGRect) -> Path {
        let k = min(rect.width, rect.height) / 16
        return scaled(rect) { path, p in
            path.move(to: p(3.5, 10.5))
            path.addLine(to: p(3, 10.5))
            path.addArc(tangent1End: p(1.5, 10.5), tangent2End: p(1.5, 9), radius: 1.5 * k)
            path.addLine(to: p(1.5, 3))
            path.addArc(tangent1End: p(1.5, 1.5), tangent2End: p(3, 1.5), radius: 1.5 * k)
            path.addLine(to: p(9, 1.5))
            path.addArc(tangent1End: p(10.5, 1.5), tangent2End: p(10.5, 3), radius: 1.5 * k)
            path.addLine(to: p(10.5, 3.5))
        }
    }
}

/// `rect x=5.5 y=5.5 width=9 height=9 rx=1.5`
struct CopyFrontShape: Shape {
    func path(in rect: CGRect) -> Path {
        let k = min(rect.width, rect.height) / 16
        return Path(roundedRect: CGRect(x: rect.minX + 5.5 * k, y: rect.minY + 5.5 * k, width: 9 * k, height: 9 * k),
                    cornerRadius: 1.5 * k)
    }
}

/// `M3 8.5l3.2 3.2L13 4.8`
struct CopyCheckShape: Shape {
    func path(in rect: CGRect) -> Path {
        scaled(rect) { path, p in
            path.move(to: p(3, 8.5))
            path.addLine(to: p(6.2, 11.7))
            path.addLine(to: p(13, 4.8))
        }
    }
}
