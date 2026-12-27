#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import Foundation
import ImageIO
import SwiftUI
import WebKit

extension ZeroKitRasterAsset {
    public var nsImage: NSImage {
        NSImage(cgImage: cgImage, size: pointSize)
    }
}

/// Bridge controller for zoom buttons shared between SwiftUI bar and active AppKit/WKWebView stage.
@MainActor final class ZeroKitMediaStageCommands {
    var zoomBy: ((CGFloat) -> Void)?
    var resetZoom: (() -> Void)?
    var fitToViewport: (() -> Void)?
    var onZoomPercent: ((Int) -> Void)?
    var onKeyAction: ((String) -> Void)?
}

/// In-pane modal overlay for inspecting images and interactive Mermaid diagrams with ← / → paging.
@MainActor public struct ZeroKitPaneMediaModal: View {
    let items: [ZeroKitMediaModalItem]
    @Binding var selectedIndex: Int
    let isLocalOnThisMac: Bool
    let onClose: () -> Void

    @State private var zoomPercent: Int = 100
    @State private var copiedFeedback = false
    @State private var commands = ZeroKitMediaStageCommands()
    @State private var hostWindowBox = WeakWindowBox()
    @State private var keyMonitor: Any?
    /// The toolbar's pieces measured as drawn (`toolbarMeasuring`), and its width inside its insets.
    @State private var toolbarWidths: [String: CGFloat] = [:]
    @State private var toolbarAvailable: CGFloat = 0
    @State private var paneWidth: CGFloat = .infinity
    @Environment(\.theme) private var theme

    public init(
        items: [ZeroKitMediaModalItem],
        selectedIndex: Binding<Int>,
        isLocalOnThisMac: Bool,
        onClose: @escaping () -> Void
    ) {
        self.items = items
        self._selectedIndex = selectedIndex
        self.isLocalOnThisMac = isLocalOnThisMac
        self.onClose = onClose
    }

    private var safeIndex: Int {
        guard !items.isEmpty else { return 0 }
        return max(0, min(items.count - 1, selectedIndex))
    }

    private var currentItem: ZeroKitMediaModalItem? {
        guard !items.isEmpty else { return nil }
        return items[safeIndex]
    }

    private var canGoPrev: Bool { safeIndex > 0 }
    private var canGoNext: Bool { safeIndex + 1 < items.count }

    public var body: some View {
        ZStack {
            Rectangle()
                .fill(Color.black.opacity(0.62))
                .contentShape(Rectangle())
                .onTapGesture { onClose() }

            if let item = currentItem {
                VStack(spacing: 0) {
                    toolbar(for: item)
                    Divider().opacity(0.35)
                    ZStack {
                        stageView(for: item)
                            .id(item.id)
                        if items.count > 1 {
                            edgeNavigationArrows
                        }
                    }
                    .frame(maxWidth: .infinity, maxHeight: .infinity)
                    .clipped()

                    footerHint(for: item)
                }
                .background(
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .fill(theme.appearance == .light
                              ? Color(white: 0.96, opacity: 0.96)
                              : Color(white: 0.11, opacity: 0.95))
                )
                .overlay(
                    RoundedRectangle(cornerRadius: 14, style: .continuous)
                        .strokeBorder(theme.color(.line), lineWidth: 1)
                )
                .shadow(color: .black.opacity(0.38), radius: 22, y: 10)
                // A narrow pane gives its margins to the toolbar.
                .padding(paneWidth < Self.narrowPane ? 8 : 18)
            }
        }
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { paneWidth = $0 }
        .background(ModalWindowReader(box: hostWindowBox).allowsHitTesting(false))
        .onAppear {
            wireStageCallbacks()
            installKeyMonitor()
        }
        .onDisappear {
            removeKeyMonitor()
        }
    }

    /// The toolbar: counter, name, the zoom controls with the readout, the actions, Close. Fitted to its width by
    /// `ZeroKitMediaToolbarFit` from the pieces' widths measured hidden, so every control is whole on one line.
    @ViewBuilder
    private func toolbar(for item: ZeroKitMediaModalItem) -> some View {
        let zoom = zoomControls
        let actions = actionControls(for: item)
        let fit = toolbarFit(item: item, zoom: zoom, actions: actions)
        HStack(spacing: Self.toolbarSpacing) {
            if fit.counter { counterLook }
            if fit.name > 0 {
                let name = nameLook(item.title)
                if fit.name < (toolbarWidths["name"] ?? 0) {
                    name.frame(width: fit.name, alignment: .leading)
                } else {
                    name.fixedSize()
                }
            }

            Spacer(minLength: Self.toolbarGap)

            ForEach(zoom.filter { fit.shown.contains($0.id) }) { c in
                controlButton(c, icon: fit.icons)
                if c.id == "zoom-out", fit.readout { readoutLook }
            }

            if (fit.readout || zoom.contains { fit.shown.contains($0.id) }), actions.contains(where: { fit.shown.contains($0.id) }) {
                Divider().frame(height: 14)
            }

            ForEach(actions.filter { fit.shown.contains($0.id) }) { c in
                controlButton(c, icon: fit.icons)
            }

            if fit.more {
                let left = (zoom + actions).filter { fit.left.contains($0.id) }
                Menu {
                    ForEach(left) { c in
                        Button(c.label, action: c.action)
                    }
                } label: {
                    moreLook
                }
                .menuStyle(.borderlessButton)
                .menuIndicator(.hidden)
                .fixedSize()
                .help("More")
                .accessibilityLabel("More")
            }

            Button {
                onClose()
            } label: {
                closeLook
            }
            .buttonStyle(.plain)
            .help("Close (Esc)")
        }
        .frame(maxWidth: .infinity, alignment: .leading)
        .onGeometryChange(for: CGFloat.self) { $0.size.width } action: { toolbarAvailable = $0 }
        .background(alignment: .leading) { toolbarMeasuring(item: item, controls: zoom + actions).hidden() }
        .padding(.horizontal, paneWidth < Self.narrowPane ? 10 : 14)
        .padding(.vertical, 10)
    }

    private static let toolbarSpacing: CGFloat = 8
    private static let narrowPane: CGFloat = 320
    /// The least room the spacer keeps between the name and the controls (beside the spacing on each side of it).
    private static let toolbarGap: CGFloat = 0
    /// The controls that go into "…" first: the readout has left by then.
    private static let leaveOrder = ["finder", "actual-size", "fit", "zoom-out", "zoom-in", "save", "copy-png", "copy"]

    private func toolbarFit(item: ZeroKitMediaModalItem, zoom: [ToolbarControl], actions: [ToolbarControl]) -> ZeroKitMediaToolbarFit.Fit {
        let w = toolbarWidths
        func control(_ c: ToolbarControl) -> ZeroKitMediaToolbarFit.Control {
            let icon = w["icon:" + c.id] ?? 0
            return .init(id: c.id, text: c.text == nil ? icon : (w["text:" + c.id] ?? 0), icon: icon)
        }
        let name = w["name"] ?? 0
        let pieces = ZeroKitMediaToolbarFit.Pieces(
            name: name, nameMinimum: ZeroKitMediaToolbarFit.minimumName(item.title) == nil ? name : min(name, w["name-min"] ?? name),
            counter: items.count > 1 ? (w["counter"] ?? 0) : 0, readout: w["readout"] ?? 0, close: w["close"] ?? 0,
            more: w["more"] ?? 0, divider: 1, gap: Self.toolbarGap, spacing: Self.toolbarSpacing)
        return ZeroKitMediaToolbarFit.fit(zoom: zoom.map(control), actions: actions.map(control), leaveOrder: Self.leaveOrder,
                                          pieces: pieces, available: toolbarAvailable)
    }

    /// Every piece's look, measured once each, so what is shown depends only on the widths.
    private func toolbarMeasuring(item: ZeroKitMediaModalItem, controls: [ToolbarControl]) -> some View {
        ZStack {
            measured("name") { nameLook(item.title) }
            if let short = ZeroKitMediaToolbarFit.minimumName(item.title) {
                measured("name-min") { nameLook(short) }
            }
            measured("counter") { counterLook }
            measured("readout") { readoutLook }
            measured("more") { moreLook }
            measured("close") { closeLook }
            ForEach(controls) { c in
                measured("icon:" + c.id) { iconLook(c) }
                if let text = c.text {
                    measured("text:" + c.id) { textLook(text, c) }
                }
            }
        }
        .accessibilityHidden(true)
    }

    private func measured(_ key: String, @ViewBuilder _ look: () -> some View) -> some View {
        look()
            .fixedSize()
            .onGeometryChange(for: CGFloat.self) { ceil($0.size.width) } action: { toolbarWidths[key] = $0 }
    }

    private func nameLook(_ text: String) -> some View {
        Text(text)
            .font(.callout.weight(.semibold))
            .foregroundStyle(theme.color(.text))
            .lineLimit(1)
            .truncationMode(.middle)
    }

    private var counterLook: some View {
        Text("\(safeIndex + 1) / \(items.count)")
            .font(.caption.monospacedDigit().weight(.medium))
            .foregroundStyle(theme.color(.secondary))
            .lineLimit(1)
            .padding(.horizontal, 7)
            .padding(.vertical, 3)
            .background(Capsule().fill(theme.color(.code)))
    }

    private var readoutLook: some View {
        Text("\(zoomPercent)%")
            .font(.caption.monospacedDigit())
            .foregroundStyle(theme.color(.secondary))
            .lineLimit(1)
            .frame(minWidth: 38, alignment: .center)
    }

    private var moreLook: some View {
        Image(systemName: "ellipsis")
            .font(.system(size: 13))
            .foregroundStyle(theme.color(.secondary))
            .frame(width: 20, height: 20)
            .contentShape(Rectangle())
    }

    private var closeLook: some View {
        Image(systemName: "xmark.circle.fill")
            .font(.system(size: 16))
            .foregroundStyle(theme.color(.secondary))
    }

    /// A toolbar control: its text, or its icon when the toolbar is narrow; its label is the help tag and the
    /// accessibility label either way.
    private func controlButton(_ c: ToolbarControl, icon: Bool) -> some View {
        Button(action: c.action) {
            if icon || c.text == nil {
                iconLook(c)
            } else {
                textLook(c.shownText ?? c.text ?? c.label, c)
            }
        }
        .buttonStyle(.plain)
        .help(c.label)
        .accessibilityLabel(c.shownText ?? c.label)
    }

    private func textLook(_ text: String, _ c: ToolbarControl) -> some View {
        Text(text)
            .font(.caption.weight(.medium))
            .foregroundStyle(c.ink)
            .lineLimit(1)
            .fixedSize()
    }

    private func iconLook(_ c: ToolbarControl) -> some View {
        Image(systemName: c.shownIcon ?? c.icon)
            .foregroundStyle(c.ink)
            .frame(minWidth: 16)
    }

    private var zoomControls: [ToolbarControl] {
        let ink = theme.color(.secondary)
        return [
            ToolbarControl(id: "zoom-out", label: "Zoom out", text: nil, icon: "minus.magnifyingglass", ink: ink) { commands.zoomBy?(1.0 / 1.25) },
            ToolbarControl(id: "zoom-in", label: "Zoom in", text: nil, icon: "plus.magnifyingglass", ink: ink) { commands.zoomBy?(1.25) },
            ToolbarControl(id: "fit", label: "Fit", text: "Fit", icon: "arrow.up.left.and.down.right.magnifyingglass", ink: ink) { commands.fitToViewport?() },
            ToolbarControl(id: "actual-size", label: "100%", text: "100%", icon: "1.magnifyingglass", ink: ink) { commands.resetZoom?() },
        ]
    }

    private func actionControls(for item: ZeroKitMediaModalItem) -> [ToolbarControl] {
        let text = theme.color(.text)
        let copyInk = copiedFeedback ? theme.color(.success) : text
        let copied: (text: String?, icon: String?) = copiedFeedback ? ("Copied", "checkmark") : (nil, nil)
        switch item {
        case .image(_, let asset, _):
            var out = [
                ToolbarControl(id: "copy", label: "Copy Image", text: "Copy Image", icon: "doc.on.doc", ink: copyInk,
                               shownText: copied.text, shownIcon: copied.icon) {
                    NSPasteboard.yahui.clearContents()
                    NSPasteboard.yahui.writeObjects([asset.nsImage])
                    flashCopied()
                },
                ToolbarControl(id: "save", label: "Save As…", text: "Save As…", icon: "square.and.arrow.down", ink: text) {
                    saveAsset(asset)
                },
            ]
            if isLocalOnThisMac, let p = asset.localPath, p.hasPrefix("/") {
                out.append(ToolbarControl(id: "finder", label: "Finder", text: "Finder", icon: "folder", ink: theme.color(.link)) {
                    NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: p)])
                })
            }
            return out
        case .mermaid(_, let source, let previewAsset, _, _):
            var out = [
                ToolbarControl(id: "copy", label: "Copy Source", text: "Copy Source", icon: "doc.on.doc", ink: copyInk,
                               shownText: copied.text, shownIcon: copied.icon) {
                    NSPasteboard.yahui.clearContents()
                    NSPasteboard.yahui.setString(source, forType: .string)
                    flashCopied()
                },
            ]
            if let asset = previewAsset {
                out.append(ToolbarControl(id: "copy-png", label: "Copy PNG", text: "Copy PNG", icon: "photo", ink: text) {
                    NSPasteboard.yahui.clearContents()
                    NSPasteboard.yahui.writeObjects([asset.nsImage])
                    flashCopied()
                })
                out.append(ToolbarControl(id: "save", label: "Save PNG…", text: "Save PNG…", icon: "square.and.arrow.down", ink: text) {
                    saveAsset(asset)
                })
            }
            return out
        }
    }

    @ViewBuilder
    private func stageView(for item: ZeroKitMediaModalItem) -> some View {
        switch item {
        case .image(_, let asset, _):
            ZeroKitInteractiveImageStage(asset: asset, commands: commands, onBackdropClick: onClose)
        case .mermaid(_, let source, _, let isDark, _):
            ZeroKitInteractiveMermaidStage(source: source, isDark: isDark, commands: commands)
        }
    }

    private var edgeNavigationArrows: some View {
        HStack {
            Button {
                stepItem(-1)
            } label: {
                Image(systemName: "chevron.left")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(canGoPrev ? theme.color(.text) : theme.color(.nativeTertiary))
                    .frame(width: 34, height: 48)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(.ultraThinMaterial)
                    )
            }
            .buttonStyle(.plain)
            .disabled(!canGoPrev)
            .help("Previous (←)")

            Spacer()

            Button {
                stepItem(1)
            } label: {
                Image(systemName: "chevron.right")
                    .font(.system(size: 16, weight: .semibold))
                    .foregroundStyle(canGoNext ? theme.color(.text) : theme.color(.nativeTertiary))
                    .frame(width: 34, height: 48)
                    .background(
                        RoundedRectangle(cornerRadius: 10, style: .continuous)
                            .fill(.ultraThinMaterial)
                    )
            }
            .buttonStyle(.plain)
            .disabled(!canGoNext)
            .help("Next (→)")
        }
        .padding(.horizontal, 12)
    }

    @ViewBuilder
    private func footerHint(for item: ZeroKitMediaModalItem) -> some View {
        let navHint = items.count > 1 ? "← / → Switch · " : ""
        let stageHint = switch item {
        case .mermaid:
            "Drag background to pan · Scroll to zoom · Drag text to select · Esc Close"
        case .image:
            "Drag to pan · Scroll/Pinch to zoom · Double-click to toggle Fit · Esc Close"
        }
        Text(navHint + stageHint)
            .font(.caption2)
            .foregroundStyle(theme.color(.secondary))
            .frame(maxWidth: .infinity, alignment: .center)
            .padding(.vertical, 6)
    }

    private func wireStageCallbacks() {
        commands.onZoomPercent = { pct in
            zoomPercent = pct
        }
        commands.onKeyAction = { key in
            switch key {
            case "escape": onClose()
            case "prev": stepItem(-1)
            case "next": stepItem(1)
            default: break
            }
        }
    }

    private func stepItem(_ delta: Int) {
        let next = safeIndex + delta
        guard items.indices.contains(next) else { return }
        selectedIndex = next
    }

    private func flashCopied() {
        copiedFeedback = true
        DispatchQueue.main.asyncAfter(deadline: .now() + 1.1) {
            copiedFeedback = false
        }
    }

    private func saveAsset(_ asset: ZeroKitRasterAsset) {
        let panel = NSSavePanel()
        panel.nameFieldStringValue = asset.suggestedName
        if panel.runModal() == .OK, let url = panel.url,
           let out = asset.rawData ?? ZeroKitRichBlockRasterizer.encodePNG(asset.cgImage) {
            try? out.write(to: url)
        }
    }

    private func installKeyMonitor() {
        removeKeyMonitor()
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak hostWindowBox] event in
            if let expectedWin = hostWindowBox?.window, event.window !== expectedWin {
                return event
            }
            let mods = event.modifierFlags.intersection([.command, .control, .option, .shift])
            if event.keyCode == 53 && mods.isEmpty { // Escape
                Task { @MainActor in onClose() }
                return nil
            }
            if event.keyCode == 123 && mods.isEmpty && items.count > 1 { // Left arrow
                Task { @MainActor in stepItem(-1) }
                return nil
            }
            if event.keyCode == 124 && mods.isEmpty && items.count > 1 { // Right arrow
                Task { @MainActor in stepItem(1) }
                return nil
            }
            return event
        }
    }

    private func removeKeyMonitor() {
        if let keyMonitor {
            NSEvent.removeMonitor(keyMonitor)
            self.keyMonitor = nil
        }
    }
}

/// One control of the picture viewer's toolbar. `label` is its help tag and accessibility label; `text` what it shows
/// with room (nil: always its icon); `shownText` and `shownIcon` replace text and icon for a moment (Copied).
private struct ToolbarControl: Identifiable {
    let id: String
    let label: String
    let text: String?
    let icon: String
    let ink: Color
    var shownText: String? = nil
    var shownIcon: String? = nil
    let action: () -> Void
}

@MainActor private final class WeakWindowBox {
    weak var window: NSWindow?
}

private struct ModalWindowReader: NSViewRepresentable {
    let box: WeakWindowBox
    func makeNSView(context: Context) -> NSView {
        let v = NSView(frame: .zero)
        DispatchQueue.main.async { box.window = v.window }
        return v
    }
    func updateNSView(_ nsView: NSView, context: Context) {
        if box.window !== nsView.window {
            DispatchQueue.main.async { box.window = nsView.window }
        }
    }
}

/// Smooth GPU-backed AppKit image pan & zoom stage for the in-pane modal.
private struct ZeroKitInteractiveImageStage: NSViewRepresentable {
    let asset: ZeroKitRasterAsset
    let commands: ZeroKitMediaStageCommands
    let onBackdropClick: () -> Void

    func makeNSView(context: Context) -> ImageStageNSView {
        let v = ImageStageNSView(asset: asset, commands: commands, onBackdropClick: onBackdropClick)
        return v
    }

    func updateNSView(_ nsView: ImageStageNSView, context: Context) {
        nsView.onBackdropClick = onBackdropClick
        nsView.setAsset(asset)
    }

    @MainActor final class ImageStageNSView: NSView {
        private var asset: ZeroKitRasterAsset
        private let commands: ZeroKitMediaStageCommands
        var onBackdropClick: () -> Void
        private var scale: CGFloat = 1.0
        private var pan: CGPoint = .zero
        private var didInitialFit = false
        private var dragStart: CGPoint?
        private var dragOriginPan: CGPoint = .zero
        private var dragMoved = false

        init(asset: ZeroKitRasterAsset, commands: ZeroKitMediaStageCommands, onBackdropClick: @escaping () -> Void) {
            self.asset = asset
            self.commands = commands
            self.onBackdropClick = onBackdropClick
            super.init(frame: .zero)
            wantsLayer = true
            layer?.backgroundColor = nil
            wireCommands()
        }

        @available(*, unavailable)
        required init?(coder: NSCoder) { fatalError() }

        func setAsset(_ newAsset: ZeroKitRasterAsset) {
            if newAsset.cgImage !== asset.cgImage {
                asset = newAsset
                didInitialFit = false
                fitToViewport()
            }
            wireCommands()
        }

        private func wireCommands() {
            commands.zoomBy = { [weak self] factor in self?.zoom(by: factor, around: nil) }
            commands.resetZoom = { [weak self] in self?.resetTo100() }
            commands.fitToViewport = { [weak self] in self?.fitToViewport() }
        }

        override func layout() {
            super.layout()
            if !didInitialFit && bounds.width > 20 && bounds.height > 20 {
                didInitialFit = true
                fitToViewport()
            }
        }

        private var fitScale: CGFloat {
            let pad: CGFloat = 36
            let w = max(1, asset.pointSize.width)
            let h = max(1, asset.pointSize.height)
            let sx = max(0.05, (bounds.width - pad) / w)
            let sy = max(0.05, (bounds.height - pad) / h)
            return min(1.0, min(sx, sy))
        }

        private func fitToViewport() {
            guard bounds.width > 20 && bounds.height > 20 else { return }
            scale = fitScale
            pan = .zero
            notifyZoom()
            needsDisplay = true
        }

        private func resetTo100() {
            scale = 1.0
            pan = .zero
            notifyZoom()
            needsDisplay = true
        }

        private func zoom(by factor: CGFloat, around viewPt: CGPoint?) {
            let next = max(0.15, min(10.0, scale * factor))
            if let pt = viewPt {
                let cx = bounds.midX + pan.x
                let cy = bounds.midY + pan.y
                let ratio = next / max(0.01, scale)
                pan.x = (pt.x - bounds.midX) - (pt.x - cx) * ratio
                pan.y = (pt.y - bounds.midY) - (pt.y - cy) * ratio
            }
            scale = next
            notifyZoom()
            needsDisplay = true
        }

        private func notifyZoom() {
            commands.onZoomPercent?(Int((scale * 100.0).rounded()))
        }

        private var imageDrawRect: CGRect {
            let w = asset.pointSize.width * scale
            let h = asset.pointSize.height * scale
            return CGRect(x: bounds.midX + pan.x - w * 0.5, y: bounds.midY + pan.y - h * 0.5, width: w, height: h)
        }

        override func draw(_ dirtyRect: NSRect) {
            guard let ctx = NSGraphicsContext.current?.cgContext else { return }
            ctx.saveGState()
            ctx.interpolationQuality = .high
            let r = imageDrawRect
            ctx.draw(asset.cgImage, in: r)
            ctx.restoreGState()
        }

        override func scrollWheel(with event: NSEvent) {
            let pt = convert(event.locationInWindow, from: nil)
            if event.hasPreciseScrollingDeltas, !event.modifierFlags.contains(.command), !event.modifierFlags.contains(.control) {
                let dy = event.scrollingDeltaY
                let dx = event.scrollingDeltaX
                if scale > fitScale + 0.01 {
                    pan.x += dx
                    pan.y -= dy
                    needsDisplay = true
                    return
                }
            }
            let raw = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY : event.scrollingDeltaY * 12.0
            let factor = exp(raw / 220.0)
            zoom(by: factor, around: pt)
        }

        override func magnify(with event: NSEvent) {
            let pt = convert(event.locationInWindow, from: nil)
            zoom(by: 1.0 + event.magnification, around: pt)
        }

        override func mouseDown(with event: NSEvent) {
            let pt = convert(event.locationInWindow, from: nil)
            if event.clickCount == 2 && imageDrawRect.contains(pt) {
                if scale > fitScale + 0.05 { fitToViewport() } else {
                    scale = max(1.0, fitScale * 2.0)
                    pan = .zero
                    notifyZoom()
                    needsDisplay = true
                }
                return
            }
            dragStart = pt
            dragOriginPan = pan
            dragMoved = false
        }

        override func mouseDragged(with event: NSEvent) {
            guard let start = dragStart else { return }
            let pt = convert(event.locationInWindow, from: nil)
            let dx = pt.x - start.x
            let dy = pt.y - start.y
            if hypot(dx, dy) > 3 { dragMoved = true }
            pan = CGPoint(x: dragOriginPan.x + dx, y: dragOriginPan.y + dy)
            needsDisplay = true
        }

        override func mouseUp(with event: NSEvent) {
            let pt = convert(event.locationInWindow, from: nil)
            let wasDrag = dragMoved
            dragStart = nil
            if !wasDrag && !imageDrawRect.contains(pt) {
                onBackdropClick()
            }
        }
    }
}

/// Interactive vector SVG Mermaid stage inside the pane modal (pan, cursor-centered wheel zoom, and selectable text).
private struct ZeroKitInteractiveMermaidStage: NSViewRepresentable {
    let source: String
    let isDark: Bool
    let commands: ZeroKitMediaStageCommands

    func makeCoordinator() -> Coordinator {
        Coordinator(commands: commands)
    }

    func makeNSView(context: Context) -> WKWebView {
        let cfg = WKWebViewConfiguration()
        cfg.websiteDataStore = .nonPersistent()
        cfg.userContentController.add(context.coordinator, name: "mermaidModal")
        let wv = WKWebView(frame: .zero, configuration: cfg)
        wv.setValue(false, forKey: "drawsBackground")
        wv.navigationDelegate = context.coordinator
        context.coordinator.webView = wv
        context.coordinator.pendingRender = (source, isDark)
        context.coordinator.wireCommands()
        if let url = Self.modalPageURL {
            wv.loadFileURL(url, allowingReadAccessTo: url.deletingLastPathComponent())
        }
        return wv
    }

    func updateNSView(_ nsView: WKWebView, context: Context) {
        context.coordinator.wireCommands()
        context.coordinator.renderIfNeeded(source: source, isDark: isDark)
    }

    static func dismantleNSView(_ nsView: WKWebView, coordinator: Coordinator) {
        nsView.stopLoading()
        nsView.navigationDelegate = nil
        nsView.configuration.userContentController.removeScriptMessageHandler(forName: "mermaidModal")
        coordinator.webView = nil
    }

    private static let modalPageURL: URL? = {
        if let r = Bundle.main.resourceURL {
            let packaged = r.appendingPathComponent("YahuiApp_ChatHost.bundle/Chat/zerokit-mermaid-modal.html")
            if FileManager.default.fileExists(atPath: packaged.path) { return packaged }
        }
        return Bundle.module.url(forResource: "Chat", withExtension: nil)?.appendingPathComponent("zerokit-mermaid-modal.html")
    }()

    @MainActor final class Coordinator: NSObject, WKNavigationDelegate, WKScriptMessageHandler {
        weak var webView: WKWebView?
        let commands: ZeroKitMediaStageCommands
        var pageReady = false
        var pendingRender: (source: String, isDark: Bool)?
        var lastRendered: (source: String, isDark: Bool)?

        init(commands: ZeroKitMediaStageCommands) {
            self.commands = commands
        }

        func wireCommands() {
            commands.zoomBy = { [weak self] factor in
                self?.webView?.evaluateJavaScript("window.ZeroKitMermaidModal && window.ZeroKitMermaidModal.zoomBy(\(Double(factor)));")
            }
            commands.resetZoom = { [weak self] in
                self?.webView?.evaluateJavaScript("window.ZeroKitMermaidModal && window.ZeroKitMermaidModal.resetZoom();")
            }
            commands.fitToViewport = { [weak self] in
                self?.webView?.evaluateJavaScript("window.ZeroKitMermaidModal && window.ZeroKitMermaidModal.fitToViewport();")
            }
        }

        func renderIfNeeded(source: String, isDark: Bool) {
            if let last = lastRendered, last.source == source && last.isDark == isDark { return }
            pendingRender = (source, isDark)
            flushRender()
        }

        private func flushRender() {
            guard pageReady, let webView, let target = pendingRender else { return }
            lastRendered = target
            Task { @MainActor in
                _ = try? await webView.callAsyncJavaScript(
                    "return await window.ZeroKitMermaidModal.render(args);",
                    arguments: ["args": ["source": target.source, "isDark": target.isDark]],
                    in: nil,
                    contentWorld: .page
                )
            }
        }

        func webView(_ webView: WKWebView, decidePolicyFor navigationAction: WKNavigationAction) async -> WKNavigationActionPolicy {
            if let url = navigationAction.request.url, url.isFileURL, url.lastPathComponent == "zerokit-mermaid-modal.html" {
                return .allow
            }
            return .cancel
        }

        func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
            pageReady = true
            flushRender()
        }

        func userContentController(_ userContentController: WKUserContentController, didReceive message: WKScriptMessage) {
            guard let dict = message.body as? [String: Any], let type = dict["type"] as? String else { return }
            if type == "zoom", let z = dict["zoom"] as? Int {
                commands.onZoomPercent?(z)
            } else if type == "key", let key = dict["key"] as? String {
                commands.onKeyAction?(key)
            }
        }
    }
}
#endif
