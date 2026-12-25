#if os(macOS)
import AppKit
#else
import UIKit
#endif
import AppState
import GhosttyKit

/// The one `ghostty_app_t` of the process and its config
/// (apple/ghostty/EMBEDDING.md, "Start-up and one surface").
///
/// Made once and kept for the life of the process: the Mac app's, and on iOS
/// `PhoneEnvironment`'s (the iPhone's screens and the iPad's window share it,
/// through every size-class change). It is never freed: Ghostty's callbacks
/// hold it unretained.
///
/// Main thread only. The config is Yahui's own text with the entries written
/// in Settings › Terminal, never the user's Ghostty config files or
/// command-line arguments.
public final class GhosttyRuntime {
    public private(set) var app: ghostty_app_t!
    public private(set) var config: ghostty_config_t
    /// The text of `config`: every screen sharing the runtime applies its theme, and the same
    /// text again changes nothing.
    public private(set) var configText: String
    private var configDiagnostics: [String]
    /// Every config this runtime made (Ghostty may keep references; theme changes are rare).
    private var configs: [ghostty_config_t] = []
    /// Surfaces of this runtime, for config updates.
    private let surfaces = NSHashTable<TerminalSurfaceView>.weakObjects()
    /// Config diagnostics (empty when the config parsed cleanly).
    public let diagnostics: [String]
    /// Option as Alt/Meta (`macos-option-as-alt` in the config text, on unless
    /// it says false): the Mac's surfaces get it from Ghostty; the iPad's
    /// hardware keys read it here.
    public private(set) var optionAsAlt: Bool
    /// Called for every action Ghostty sends (main thread); return true if handled.
    public var onAction: ((ghostty_target_s, ghostty_action_s) -> Bool)?

    /// Yahui's Ghostty config: transparent default background over the pane's
    /// material, no padding so the view size maps to cells exactly, no
    /// close confirmation, only the app shell's few terminal shortcuts, and
    /// links found in the text and OSC 8 hyperlinks, the one under the
    /// pointer always reported (Yahui shows its target and opens it itself).
    public static let defaultConfig = """
        background-opacity = 0
        background-blur = false
        window-padding-x = 0
        window-padding-y = 0
        window-padding-balance = false
        window-padding-color = background
        confirm-close-surface = false
        title-report = false
        cursor-style-blink = false
        font-size = 13
        copy-on-select = none
        clipboard-read = deny
        clipboard-write = allow
        link-url = true
        link-osc8 = true
        link-previews = true
        keybind = clear
        keybind = super+c=copy_to_clipboard
        keybind = super+v=paste_from_clipboard
        keybind = super+a=select_all
        """

    private static var initialized = false

    /// Ghostty's process init, once.
    static func initializeOnce() throws {
        guard !initialized else { return }
        // argc 1: our own arguments are not Ghostty CLI actions or config.
        guard ghostty_init(1, CommandLine.unsafeArgv) == GHOSTTY_SUCCESS else {
            throw RuntimeError.initFailed
        }
        initialized = true
    }

    public init(configText: String = GhosttyRuntime.defaultConfig) throws {
        try Self.initializeOnce()

        let (cfg, diags) = try Self.makeConfig(configText)
        self.optionAsAlt = Self.optionAsAlt(in: configText)
        self.diagnostics = diags
        self.config = cfg
        self.configText = configText
        self.configDiagnostics = diags
        self.configs = [cfg]

        // The callbacks are C function pointers: no captures, `self` comes
        // back through the userdata pointer (ghostty_app_new keeps it; self
        // outlives the app).
        var rt = ghostty_runtime_config_s(
            userdata: Unmanaged.passUnretained(self).toOpaque(),
            supports_selection_clipboard: false,
            wakeup_cb: { ud in
                guard let ud else { return }
                let me = Unmanaged<GhosttyRuntime>.fromOpaque(ud).takeUnretainedValue()
                DispatchQueue.main.async { me.tick() }
            },
            action_cb: { app, target, action in
                guard let ud = ghostty_app_userdata(app) else { return false }
                let me = Unmanaged<GhosttyRuntime>.fromOpaque(ud).takeUnretainedValue()
                if let handled = me.linkAction(target, action) { return handled }
                return me.onAction?(target, action) ?? false
            },
            read_clipboard_cb: { _, _, _, _, _, _ in GHOSTTY_CLIPBOARD_READ_UNAVAILABLE },
            confirm_read_clipboard_cb: { _, _, _, _ in },
            write_clipboard_cb: { ud, location, content, len, _ in
                // The system clipboard only: Ghostty's selection clipboard
                // (copy-on-select's `primary`) has no place on the Mac or the
                // iPhone, and putting it in the general pasteboard made every
                // selection a copy.
                guard location == GHOSTTY_CLIPBOARD_STANDARD else { return }
                // Plain text only (the first text/plain item).
                for i in 0..<len {
                    let item = content[i]
                    guard String(cString: item.mime) == "text/plain" else { continue }
                    let bytes = UnsafeRawBufferPointer(start: item.data, count: item.len)
                    let text = String(decoding: bytes, as: UTF8.self)
                    // The surface's userdata is its view. The user's copy of a selection comes while Ghostty handles
                    // the user's input on it (`GhosttySurfaceCore.userInput`); a program's write, in the app tick.
                    let core = ud.map { Unmanaged<TerminalSurfaceView>.fromOpaque($0).takeUnretainedValue().core }
                    let user = core?.writesForTheUser == true
                    DispatchQueue.main.async { [weak core] in
                        MainActor.assumeIsolated { YahuiPasteboard.copy(text) }
                        if user { core?.noteUserCopy(text) }
                    }
                    return
                }
            },
            close_surface_cb: { _, _ in }
        )
        guard let app = ghostty_app_new(&rt, cfg) else { throw RuntimeError.appFailed }
        self.app = app
        #if os(macOS)
        ghostty_app_set_focus(app, NSApp?.isActive ?? true)
        #else
        ghostty_app_set_focus(app, true)
        #endif
    }

    static func makeConfig(_ text: String) throws -> (ghostty_config_t, [String]) {
        let (cfg, _) = try load(text)
        var diags: [String] = []
        for i in 0..<ghostty_config_diagnostics_count(cfg) {
            let d = ghostty_config_get_diagnostic(cfg, i)
            diags.append(String(cString: d.message))
        }
        return (cfg, diags)
    }

    /// A finalized config from `text`, and the path of the file it was read
    /// from (gone by now; Ghostty's diagnostics start with it).
    private static func load(_ text: String) throws -> (ghostty_config_t, String) {
        guard let cfg = ghostty_config_new() else { throw RuntimeError.configFailed }
        let path = NSTemporaryDirectory() + "yahui-ghostty-\(getpid())-\(UUID().uuidString).conf"
        do { try text.write(toFile: path, atomically: true, encoding: .utf8) } catch {
            ghostty_config_free(cfg)
            throw error
        }
        ghostty_config_load_file(cfg, path)
        ghostty_config_finalize(cfg)
        try? FileManager.default.removeItem(atPath: path)
        return (cfg, path)
    }

    /// The settings Ghostty loaded that differ from this platform's defaults.
    public static func configChanges(in text: String) -> String? {
        guard (try? initializeOnce()) != nil, let (cfg, _) = try? load(text) else { return nil }
        defer { ghostty_config_free(cfg) }
        let changes = ghostty_config_format_changes(cfg)
        defer { ghostty_string_free(changes) }
        guard let bytes = changes.ptr else { return nil }
        return String(decoding: UnsafeRawBufferPointer(start: bytes, count: Int(changes.len)), as: UTF8.self)
    }

    /// Ghostty's own check of a config text (Settings › Terminal › Ghostty
    /// config): its message for each line it rejects (an unknown key, a
    /// value it cannot read), by line number. Ghostty writes a file's
    /// diagnostics as `<path>:<line>:<key>: <message>`.
    public static func rejectedLines(in text: String) -> [Int: String] {
        guard (try? initializeOnce()) != nil, let loaded = try? load(text) else { return [:] }
        let (cfg, path) = loaded
        defer { ghostty_config_free(cfg) }
        var out: [Int: String] = [:]
        for i in 0..<ghostty_config_diagnostics_count(cfg) {
            let m = String(cString: ghostty_config_get_diagnostic(cfg, i).message)
            guard m.hasPrefix(path + ":") else { continue }
            let rest = m.dropFirst(path.count + 1)
            guard let colon = rest.firstIndex(of: ":"), let line = Int(rest[..<colon]) else { continue }
            let tail = rest[rest.index(after: colon)...]
            let message = tail.hasPrefix(" ") ? tail.dropFirst() : tail.range(of: ": ").map { tail[$0.upperBound...] } ?? tail
            if out[line] == nil { out[line] = String(message) }
        }
        return out
    }

    /// Yahui's config with terminal colours (`#rrggbb`; `palette` 16 entries).
    /// `extra`: lines appended last (Settings › Terminal: font family,
    /// Option as Alt, colour overrides); later lines win in Ghostty's config.
    public static func configText(foreground: String, background: String, cursor: String?, palette: [String],
                                  fontSize: Double = 13, extra: [String] = []) -> String {
        var lines = defaultConfig.split(separator: "\n").map(String.init).filter { !$0.hasPrefix("font-size") }
        lines.append("font-size = \(fontSize)")
        lines.append("foreground = \(foreground)")
        lines.append("background = \(background)")
        if let cursor { lines.append("cursor-color = \(cursor)") }
        for (i, c) in palette.prefix(16).enumerated() { lines.append("palette = \(i)=\(c)") }
        lines += extra
        return lines.joined(separator: "\n") + "\n"
    }

    /// Replaces the config (theme colours) for the app and every surface. The text in use
    /// already: nothing changes (no new config is made).
    @discardableResult
    public func updateConfig(_ text: String) -> [String] {
        guard text != configText else { return configDiagnostics }
        guard let (cfg, diags) = try? Self.makeConfig(text) else { return ["config failed"] }
        optionAsAlt = Self.optionAsAlt(in: text)
        configs.append(cfg)
        config = cfg
        configText = text
        configDiagnostics = diags
        // A font change changes the cell: measure again on the next use.
        measuredCell = nil
        ghostty_app_update_config(app, cfg)
        for s in surfaces.allObjects { s.applyConfig(cfg) }
        return diags
    }

    /// The last `macos-option-as-alt` line of a config text: anything but `false` is on (left, right, true).
    public static func optionAsAlt(in text: String) -> Bool {
        let v = text.split(separator: "\n").compactMap { line -> Substring? in
            let parts = line.split(separator: "=", maxSplits: 1)
            guard parts.count == 2, parts[0].trimmingCharacters(in: .whitespaces) == "macos-option-as-alt" else { return nil }
            return parts[1].drop(while: { $0 == " " })
        }.last
        return v.map { $0.trimmingCharacters(in: .whitespaces) != "false" } ?? false
    }

    func register(_ surface: TerminalSurfaceView) {
        surfaces.add(surface)
        if configs.count > 1 { surface.applyConfig(config) }
    }

    /// Ghostty's link actions, on both platforms: Yahui opens links by its
    /// own rules, so OPEN_URL (a ⌘-click on a link) is taken and opens
    /// nothing; the hovered link and the pointer shape go to the surface's
    /// core. nil: not a link action.
    func linkAction(_ target: ghostty_target_s, _ action: ghostty_action_s) -> Bool? {
        switch action.tag {
        case GHOSTTY_ACTION_OPEN_URL:
            return true
        case GHOSTTY_ACTION_MOUSE_OVER_LINK:
            let l = action.action.mouse_over_link
            // len 0: the mouse left the link (the pointer is not read).
            let url = l.len > 0 ? String(decoding: UnsafeRawBufferPointer(start: l.url, count: Int(l.len)), as: UTF8.self) : ""
            // After Ghostty's call returns: the handler may call back into the surface.
            let hovered = self.core(of: target)
            DispatchQueue.main.async { [weak hovered] in hovered?.onLinkHover?(url.isEmpty ? nil : url) }
            return true
        case GHOSTTY_ACTION_MOUSE_SHAPE:
            core(of: target)?.linkPointer = action.action.mouse_shape == GHOSTTY_MOUSE_SHAPE_POINTER
            return true
        default:
            return nil
        }
    }

    /// The core of the registered surface an action targets.
    private func core(of target: ghostty_target_s) -> GhosttySurfaceCore? {
        guard target.tag == GHOSTTY_TARGET_SURFACE, let s = target.target.surface else { return nil }
        return surfaces.allObjects.first { $0.surface == s }?.core
    }

    /// The size of one cell in points (from a probe surface at the main screen's scale).
    public var cellSize: CGSize {
        if let c = measuredCell { return c }
        let probe = TerminalSurfaceView(runtime: self, frame: CGRect(x: 0, y: 0, width: 800, height: 600), label: "probe")
        defer { probe.close() }
        let scale = Self.screenScale
        guard let z = probe.viewSize(), z.cellWidthPx > 0, z.cellHeightPx > 0 else { return CGSize(width: 8, height: 17) }
        let c = CGSize(width: CGFloat(z.cellWidthPx) / scale, height: CGFloat(z.cellHeightPx) / scale)
        measuredCell = c
        return c
    }
    private var measuredCell: CGSize?

    /// The main screen's scale (pixels per point).
    static var screenScale: CGFloat {
        #if os(macOS)
        NSScreen.main?.backingScaleFactor ?? 2
        #else
        UITraitCollection.current.displayScale > 0 ? UITraitCollection.current.displayScale : 3
        #endif
    }

    public func tick() { ghostty_app_tick(app) }

    public func setAppFocus(_ focused: Bool) { ghostty_app_set_focus(app, focused) }

    /// A config value by key, for checks (`background-opacity` is a double).
    public func configDouble(_ key: String) -> Double? {
        var v: Double = 0
        return ghostty_config_get(config, &v, key, UInt(key.utf8.count)) ? v : nil
    }

    public enum RuntimeError: Error { case initFailed, configFailed, appFailed }
}
