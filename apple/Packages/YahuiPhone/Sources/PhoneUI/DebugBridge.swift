#if os(iOS) && DEBUG
import AppState
import ChatHost
import Foundation
import PhoneState
import UIKit

/// The UI tests' window into the shown chat page (debug builds only; the
/// Mac's debug socket does the same for its walkthrough): with
/// `YAHUI_CTL` set to a directory the test shares, a script written to
/// `eval.js` is evaluated in the shown pane's chat page and its result
/// written to `eval.out`. The tests use it to read the page's own state
/// (`yahuiChat.debug()`, the frame monitor) and to put a constructed request
/// on the page, as the Mac's GUI checks do.
@MainActor enum PhoneDebugBridge {
    static func start(env: PhoneEnvironment) {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_CTL"], !dir.isEmpty else { return }
        Task { @MainActor in
            while true {
                try? await Task.sleep(for: .milliseconds(250))
                if FileManager.default.fileExists(atPath: dir + "/geometry") {
                    try? FileManager.default.removeItem(atPath: dir + "/geometry")
                    write(geometry(env), dir, name: "geometry.out")
                }
                let req = dir + "/eval.js"
                guard let js = try? String(contentsOfFile: req, encoding: .utf8) else { continue }
                try? FileManager.default.removeItem(atPath: req)
                guard let c = shownChat(env) else { write("error: no chat page shown", dir); continue }
                c.webView.evaluateJavaScript(js) { r, e in
                    let text: String
                    if let e { text = "error: \(e.localizedDescription)" } else if let r { text = "\(r)" } else { text = "null" }
                    write(text, dir)
                }
            }
        }
    }

    static func shownChat(_ env: PhoneEnvironment) -> ChatWebController? {
        guard let ref = env.nav.workspace else { return nil }
        let m = env.model
        let tabs = m.shownTabs(ref)
        guard let tab = m.window.displayedTab(in: tabs, workspace: m.catalog.workspace(ref)),
              let pane = m.window.focusedPane(in: tab) else { return nil }
        return ChatViewRegistry.shared.existing(machineId: ref.machineId, paneId: pane)
    }

    nonisolated static func write(_ text: String, _ dir: String, name: String = "eval.out") {
        let part = dir + "/" + name + ".part"
        try? text.write(toFile: part, atomically: false, encoding: .utf8)
        try? FileManager.default.removeItem(atPath: dir + "/" + name)
        try? FileManager.default.moveItem(atPath: part, toPath: dir + "/" + name)
    }

    /// The layout of the screen and the shown terminal, in points (to
    /// find where empty space comes from).
    static func geometry(_ env: PhoneEnvironment) -> String {
        var out: [String: Any] = [:]
        let win = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }.flatMap(\.windows).first { $0.isKeyWindow }
        if let w = win {
            out["window"] = [w.bounds.width, w.bounds.height]
            let i = w.safeAreaInsets
            out["safe_area"] = [i.top, i.left, i.bottom, i.right]
            out["size_class"] = [w.traitCollection.horizontalSizeClass == .compact ? "compact" : "regular",
                                 w.traitCollection.verticalSizeClass == .compact ? "compact" : "regular"]
        }
        if let r = env.terminals.lastReport {
            out["reported"] = ["area": [r.area.width, r.area.height], "cell": [r.cell.width, r.cell.height], "cols": r.cols, "rows": r.rows]
        }
        if let s = env.terminals.pool?.current {
            out["session"] = ["phase": "\(s.phase)", "tab": s.tabId]
            var surf: [[String: Any]] = []
            for id in s.surfaceIds {
                guard let h = env.terminals.surface(id) else { continue }
                var d: [String: Any] = ["terminal": id, "view_frame": [h.view.frame.minX, h.view.frame.minY, h.view.frame.width, h.view.frame.height]]
                if let g = h.grid { d["pinned"] = [g.cols, g.rows] }
                if let z = h.view.viewSize() { d["view_grid"] = [z.cols, z.rows]; d["cell_px"] = [z.cellWidthPx, z.cellHeightPx] }
                if let host = h.view.superview { d["host"] = [host.bounds.width, host.bounds.height]
                    let f = host.convert(host.bounds, to: nil); d["host_in_window"] = [f.minX, f.minY, f.width, f.height] }
                d["scale"] = h.view.window?.screen.scale ?? 0
                surf.append(d)
            }
            out["surfaces"] = surf
        }
        // The shown chat page's web view (to find where the chat's empty space comes from).
        if let c = shownChat(env) {
            let w = c.webView
            var d: [String: Any] = ["frame": [w.frame.minX, w.frame.minY, w.frame.width, w.frame.height], "page_zoom": w.pageZoom,
                                    "zoom_scale": w.scrollView.zoomScale, "content_size": [w.scrollView.contentSize.width, w.scrollView.contentSize.height]]
            let f = w.convert(w.bounds, to: nil)
            d["in_window"] = [f.minX, f.minY, f.width, f.height]
            if let s = w.superview { d["host"] = [s.bounds.width, s.bounds.height] }
            let i = w.scrollView.adjustedContentInset
            d["insets"] = [i.top, i.left, i.bottom, i.right]
            out["chat"] = d
        }
        // The shown chat's message box as laid out (its accessibility frame is the union of its controls'):
        // the glass, and the box with the space kept around the glass.
        if shownChat(env) != nil, !ComposerGeometry.box.isNull {
            let r = { (f: CGRect) in [f.minX, f.minY, f.width, f.height] }
            out["composer"] = ["glass": r(ComposerGeometry.glass), "box": r(ComposerGeometry.box)]
        }
        let data = (try? JSONSerialization.data(withJSONObject: out, options: [.sortedKeys])) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }
}

/// Where the shown chat's message box was last laid out, in window points (`PhoneDebugBridge.geometry`).
@MainActor enum ComposerGeometry {
    static var glass = CGRect.null
    static var box = CGRect.null
}
#endif
