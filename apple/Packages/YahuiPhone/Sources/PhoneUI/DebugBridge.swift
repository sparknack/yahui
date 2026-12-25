#if os(iOS) && DEBUG
import AppState
import ChatHost
import Foundation
import PaneLayout
import PhoneState
import SharedUI
import TerminalSession
import UIKit
import UsageWidget

/// The UI tests' window into the shown chat page (debug builds only; the
/// Mac's debug socket does the same for its walkthrough): with
/// `YAHUI_CTL` set to a directory the test shares, a script written to
/// `eval.js` is evaluated in the shown pane's chat page and its result
/// written to `eval.out`. The tests use it to read the page's own state
/// (`yahuiChat.debug()`, the frame monitor) and to put a constructed request
/// on the page, as the Mac's GUI checks do. A script whose first line is
/// `//sheet` runs in the page of the sub-agent a chat sheet shows instead.
@MainActor enum PhoneDebugBridge {
    static func start(env: PhoneEnvironment) {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_CTL"], !dir.isEmpty else { return }
        // With `YAHUI_UITEST_FRAMES` (PadWindowTests): every `debugFrame` (the window's columns and plates), for `geometry`.
        if ProcessInfo.processInfo.environment["YAHUI_UITEST_FRAMES"] != nil { DebugFrames.recordsAll = true }
        Task { @MainActor in
            var mediaAsked = ""
            while true {
                try? await Task.sleep(for: .milliseconds(250))
                if FileManager.default.fileExists(atPath: dir + "/geometry") {
                    try? FileManager.default.removeItem(atPath: dir + "/geometry")
                    write(geometry(env), dir, name: "geometry.out")
                }
                // The viewers' players (`media.req` holds a new word each time): `media.out` with that word.
                if let w = try? String(contentsOfFile: dir + "/media.req", encoding: .utf8), w != mediaAsked {
                    mediaAsked = w
                    var m = ViewerController.mediaDebugAll
                    m["asked"] = w
                    let data = (try? JSONSerialization.data(withJSONObject: m, options: [.sortedKeys])) ?? Data()
                    write(String(decoding: data, as: UTF8.self), dir, name: "media.out")
                }
                // A setting switched while the chat stays open (`pref.set` holds `name=1` or `name=0`).
                if let line = try? String(contentsOfFile: dir + "/pref.set", encoding: .utf8) {
                    try? FileManager.default.removeItem(atPath: dir + "/pref.set")
                    setPreference(line, env.model.preferences)
                }
                // The usage widget's background refresh, run here as the system would (`usage-refresh`): the client
                // ended first, as after a long time in the background; `usage-refresh.out` says whether a newer
                // reading was written, how long it took and what asking for the next wake gave.
                if FileManager.default.fileExists(atPath: dir + "/usage-refresh") {
                    try? FileManager.default.removeItem(atPath: dir + "/usage-refresh")
                    func fileReadAt() -> String {
                        UsageSnapshotFile.url.flatMap(UsageSnapshotFile.read).flatMap(UsageWidgetRefresh.newest).map { "\($0.timeIntervalSince1970)" } ?? "none"
                    }
                    let before = fileReadAt()
                    env.model.stop()
                    let t0 = Date()
                    let written = await env.refreshUsageWidget()
                    let ms = Int(Date().timeIntervalSince(t0) * 1000)
                    write("\(written ? "written" : "none") \(ms) ms; file read_at \(before) -> \(fileReadAt()); schedule: \(env.scheduleUsageRefresh() ?? "asked")",
                          dir, name: "usage-refresh.out")
                }
                let req = dir + "/eval.js"
                guard let js = try? String(contentsOfFile: req, encoding: .utf8) else { continue }
                try? FileManager.default.removeItem(atPath: req)
                guard let c = js.hasPrefix("//sheet") ? sheetChat() : shownChat(env) else { write("error: no chat page shown", dir); continue }
                c.webView.evaluateJavaScript(js) { r, e in
                    let text: String
                    if let e { text = "error: \(e.localizedDescription)" } else if let r { text = "\(r)" } else { text = "null" }
                    write(text, dir)
                }
            }
        }
    }

    /// The switches `pref.set` can name.
    static let preferences: [String: ReferenceWritableKeyPath<AppPreferences, Bool>] = ["showMessageTimes": \.showMessageTimes]

    static func setPreference(_ line: String, _ p: AppPreferences) {
        let kv = line.trimmingCharacters(in: .whitespacesAndNewlines).split(separator: "=", maxSplits: 1).map(String.init)
        guard kv.count == 2, let key = preferences[kv[0]] else { return }
        p[keyPath: key] = kv[1] == "1"
    }

    static func shownChat(_ env: PhoneEnvironment) -> ChatWebController? {
        guard let ref = env.nav.workspace else { return nil }
        let m = env.model
        let tabs = m.shownTabs(ref)
        guard let tab = m.window.displayedTab(in: tabs, workspace: m.catalog.workspace(ref)),
              let pane = m.window.focusedPane(in: tab) else { return nil }
        return ChatViewRegistry.shared.existing(machineId: ref.machineId, paneId: pane)
    }

    /// The page of the sub-agent on top in a chat sheet (the sub-agent sheet, or one pushed in the tasks sheet).
    static func sheetChat() -> ChatWebController? {
        SubagentSheets.shared.stack.last.flatMap { ChatViewRegistry.shared.existing(machineId: $0.machineId, paneId: $0.paneKey) }
    }

    /// The tab bar controller under `vc` (Home's `TabView`).
    static func tabController(in vc: UIViewController?) -> UITabBarController? {
        guard let vc else { return nil }
        if let t = vc as? UITabBarController { return t }
        for c in vc.children { if let t = tabController(in: c) { return t } }
        return vc.presentedViewController.flatMap(tabController(in:))
    }

    /// The navigation controller under `vc` (a tab's stack).
    static func navigation(in vc: UIViewController) -> UINavigationController? {
        if let n = vc as? UINavigationController { return n }
        for c in vc.children { if let n = navigation(in: c) { return n } }
        return nil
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
        // Home's tab bar as the system lays it out (along the bottom, or on the side as a vertical control), and what
        // the shown screen adds to its own safe area.
        if let w = win, let tabs = tabController(in: w.rootViewController) {
            let f = tabs.tabBar.convert(tabs.tabBar.bounds, to: nil)
            out["tab_bar"] = ["frame": [f.minX, f.minY, f.width, f.height], "hidden": tabs.isTabBarHidden || tabs.tabBar.isHidden,
                              "alpha": tabs.tabBar.alpha] as [String: Any]
            if let nav = tabs.selectedViewController.flatMap(navigation(in:)), let top = nav.topViewController {
                let a = top.additionalSafeAreaInsets, i = top.view.safeAreaInsets
                out["screen"] = ["added": [a.top, a.left, a.bottom, a.right], "safe_area": [i.top, i.left, i.bottom, i.right],
                                 "bar_hidden": nav.isNavigationBarHidden, "depth": nav.viewControllers.count] as [String: Any]
            }
        }
        // The system's bar on a side, the fold and the hinge as read last (`ScreenPlaces`).
        let places = ScreenPlacesLog.last
        var duo: [String: Any] = ["changes": ScreenPlacesLog.changes]
        if let b = places.sideBar { duo["side_bar"] = ["frame": [b.frame.minX, b.frame.minY, b.frame.width, b.frame.height], "right": b.onRight] as [String: Any] }
        if let f = places.fold { duo["fold"] = ["frame": [f.frame.minX, f.frame.minY, f.frame.width, f.frame.height], "active": f.active] as [String: Any] }
        if let h = places.hinge { duo["hinge"] = h.rawValue }
        out["duo"] = duo
        // The layout's holds and the size reports waiting for its rest (`LayoutRest`).
        out["layout"] = ["holds": LayoutRest.shared.holdCount, "waiting": LayoutRest.shared.waitingReports]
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
        // The tab views the app keeps: the shown one, the hidden ones and those opening in the background, each as
        // its tab and its own identity (a view shown again is the same one); and how many views it closed.
        if let p = env.terminals.pool {
            let view = { (s: TabTerminalSession) -> [String: Any] in ["tab": s.tabId, "id": "\(ObjectIdentifier(s).hashValue)"] }
            out["views"] = ["shown": p.current.map { view($0) as Any } ?? NSNull(), "hidden": p.hidden.map(view), "warming": p.warming.map(view),
                            "closed": p.closedSessions] as [String: Any]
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
            out["composer"] = ["glass": r(ComposerGeometry.glass), "box": r(ComposerGeometry.box),
                               "model": [ComposerGeometry.capsuleModel.shown, ComposerGeometry.capsuleModel.whole]]
        }
        // The tasks sheet's rows as drawn, by task id (a row's accessibility frame is its list cell's, which a row
        // nested beneath another shares with it).
        if !TaskSheetGeometry.rows.isEmpty {
            out["task_rows"] = TaskSheetGeometry.rows.mapValues { [$0.minX, $0.minY, $0.width, $0.height] }
        }
        // The views' frames by `debugFrame` id, in the window's coordinates.
        out["frames"] = DebugFrames.shared.frames.mapValues { [$0.minX, $0.minY, $0.width, $0.height] }
        // The last events (the shortcuts ShellUI `PadKeyMonitor` ran among them).
        out["events"] = Array(DebugFrames.shared.events.suffix(12))
        let data = (try? JSONSerialization.data(withJSONObject: out, options: [.sortedKeys])) ?? Data()
        return String(decoding: data, as: UTF8.self)
    }
}

#endif
