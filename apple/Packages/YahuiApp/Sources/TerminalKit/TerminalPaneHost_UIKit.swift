#if os(iOS)
import SwiftUI
import UIKit

/// Hosts one session surface (`HostedSurface`) in a pane on iPhone and iPad:
/// the UIKit counterpart of the Mac's `SurfaceContainerView`. Top-left
/// aligned at the pinned grid's size when it fits (letterbox), else the
/// container's size with Ghostty clipping the right and bottom cells; never
/// rescaled. Reports its own size (the pane area) for the tab size.
public final class SurfaceHostView: UIView {
    private(set) weak var hosted: HostedSurface?
    /// Make the terminal the first responder when it is hosted (the pane
    /// was opened to type in it: "Open terminal").
    var focusOnHost = false
    var onArea: ((CGSize) -> Void)?
    var onKeyBar: ((String?) -> Void)?
    private var lastArea: CGSize = .zero

    override init(frame: CGRect) {
        super.init(frame: frame)
        clipsToBounds = true
        accessibilityIdentifier = "terminal.host"
    }

    required init?(coder: NSCoder) { fatalError("not supported") }

    func host(_ s: HostedSurface?) {
        guard s !== hosted || s?.view.superview !== self else { return }
        if let old = hosted?.view, old.superview === self {
            old.onKeyBarChange = nil
            old.removeFromSuperview()
        }
        hosted = s
        guard let s else { onKeyBar?(nil); return }
        s.host = self
        s.view.removeFromSuperview()
        addSubview(s.view)
        s.view.onKeyBarChange = { [weak self] state in self?.onKeyBar?(state.caption) }
        onKeyBar?(s.view.keyBar.caption)
        setNeedsLayout()
        if focusOnHost {
            DispatchQueue.main.async { [weak s] in _ = s?.view.becomeFirstResponder() }
        }
    }

    public override func layoutSubviews() {
        super.layoutSubviews()
        if bounds.size != lastArea {
            lastArea = bounds.size
            onArea?(bounds.size)
        }
        guard let s = hosted else { return }
        var size = bounds.size
        if let g = s.grid, let p = s.view.points(forCols: g.cols, rows: g.rows) {
            size = CGSize(width: min(p.width, bounds.width), height: min(p.height, bounds.height))
        }
        let r = CGRect(origin: .zero, size: size)
        if s.view.frame != r { s.view.frame = r }
    }
}

/// The terminal of one pane for SwiftUI (iPhone pane screen, iPad detail):
/// a pane's session surface, nil while its view opens.
public struct TerminalPaneHost: UIViewRepresentable {
    let surface: HostedSurface?
    let focusOnShow: Bool
    let onArea: (CGSize) -> Void
    let onKeyBar: (String?) -> Void
    /// False for a pane drawn beside the shown one (the iPhone's tab pager):
    /// hidden from accessibility and not touchable.
    let interactive: Bool

    public init(surface: HostedSurface?, focusOnShow: Bool, interactive: Bool = true,
                onArea: @escaping (CGSize) -> Void, onKeyBar: @escaping (String?) -> Void) {
        self.surface = surface; self.focusOnShow = focusOnShow; self.interactive = interactive
        self.onArea = onArea; self.onKeyBar = onKeyBar
    }

    public func makeUIView(context: Context) -> SurfaceHostView { SurfaceHostView(frame: .zero) }

    public func updateUIView(_ view: SurfaceHostView, context: Context) {
        view.focusOnHost = focusOnShow
        view.onArea = onArea
        view.onKeyBar = onKeyBar
        view.accessibilityElementsHidden = !interactive
        view.isUserInteractionEnabled = interactive
        view.host(surface)
    }

    public static func dismantleUIView(_ view: SurfaceHostView, coordinator: ()) {
        _ = view.hosted?.view.resignFirstResponder()
        view.host(nil)
    }
}
#endif
