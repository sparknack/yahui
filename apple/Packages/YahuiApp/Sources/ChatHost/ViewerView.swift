#if os(macOS)
import AppKit
#else
import UIKit
#endif
import SwiftUI
import WebKit

/// The viewer's web view in SwiftUI: a container that takes the kept web
/// view in (the panel beside the panes, the maximised overlay, the sheet).
#if os(macOS)
public struct ViewerView: NSViewRepresentable {
    let controller: ViewerController
    public init(controller: ViewerController) { self.controller = controller }
    public func makeNSView(context: Context) -> ViewerHostView { ViewerHostView() }
    public func updateNSView(_ view: ViewerHostView, context: Context) { view.host(controller.webView) }
    public static func dismantleNSView(_ view: ViewerHostView, coordinator: ()) { view.host(nil) }
}

public final class ViewerHostView: NSView {
    private weak var hosted: WKWebView?
    func host(_ v: WKWebView?) {
        if hosted === v { return }
        if let h = hosted, h.superview === self { h.removeFromSuperview() }
        hosted = v
        guard let v else { return }
        v.removeFromSuperview()
        v.frame = bounds
        v.autoresizingMask = [.width, .height]
        addSubview(v)
    }
    public override func layout() {
        super.layout()
        if let h = hosted, h.frame != bounds { h.frame = bounds }
    }
}
#else
public struct ViewerView: UIViewRepresentable {
    let controller: ViewerController
    public init(controller: ViewerController) { self.controller = controller }
    public func makeUIView(context: Context) -> ViewerHostView { ViewerHostView() }
    public func updateUIView(_ view: ViewerHostView, context: Context) {
        view.host(controller.webView)
        if controller.platform == "phone" { PageZoom.apply(controller.webView) }
    }
    public static func dismantleUIView(_ view: ViewerHostView, coordinator: ()) { view.host(nil) }
}

public final class ViewerHostView: UIView {
    private weak var hosted: WKWebView?
    func host(_ v: WKWebView?) {
        if hosted === v { return }
        if let h = hosted, h.superview === self { h.removeFromSuperview() }
        hosted = v
        guard let v else { return }
        v.removeFromSuperview()
        v.frame = bounds
        v.autoresizingMask = [.flexibleWidth, .flexibleHeight]
        addSubview(v)
    }
    public override func layoutSubviews() {
        super.layoutSubviews()
        if let h = hosted, h.frame != bounds { h.frame = bounds }
    }
}
#endif
