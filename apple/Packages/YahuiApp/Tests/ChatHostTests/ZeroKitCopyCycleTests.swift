#if os(macOS)
import AppKit
import AppState
import CoreGraphics
import DesignSystem
import Foundation
import SharedUI
import SwiftUI
import Testing
@testable import ChatHost
import ZeroKitCore
import ZeroKitMac

/// The copy shortcut on one selection alternates between the setting's format and the other one; any change of the
/// selection starts again; the menu's Copy copies in the setting's format and does not count. From the second press a
/// pill at the bottom of the chat says what was copied: one pill, as wide as its wider text, above the Latest pill
/// when that shows, taking no hits, gone after its time.
@Suite("ZeroKit copy cycle", .serialized)
@MainActor
struct ZeroKitCopyCycleTests {
    typealias Fixture = ZeroKitHoverTipTests.Fixture

    static let items = [ZeroKitHoverTipTests.answer(1, "Run **make** now, then look again.")]
    static let markdown = "Run **make** now, then look again."
    static let plain = "Run make now, then look again."

    @Test func pressesAlternateFromTheSettingAndStartAgainOnASelectionChange() {
        for prefer in [true, false] {
            var cycle = ZeroKitCopyCycle()
            let got = (0..<4).map { _ in cycle.press(preferMarkdown: prefer) }
            #expect(got.map(\.markdown) == [prefer, !prefer, prefer, !prefer])
            #expect(got.map(\.announce) == [false, true, true, true])
            cycle.selectionChanged()
            let again = cycle.press(preferMarkdown: prefer)
            #expect(again.markdown == prefer && !again.announce)
        }
    }

    @Test func thePillIsAsWideAsItsWiderText() {
        let wide: [String: CGFloat] = ["Copied as Markdown": 120, "Copied as Plain Text": 131.5]
        let plainWider: CGFloat = ZeroKitCopyCycle.pillWidth { wide[$0] ?? 0 }
        #expect(plainWider == 156)
        let other: [String: CGFloat] = ["Copied as Markdown": 140, "Copied as Plain Text": 90]
        let markdownWider: CGFloat = ZeroKitCopyCycle.pillWidth { other[$0] ?? 0 }
        #expect(markdownWider == 164)
    }

    private func copied(_ copy: () -> Void) -> String? {
        let name = "local.yahui.test.zerokit-copy-cycle.\(ProcessInfo.processInfo.processIdentifier)"
        defer { NSPasteboard(name: NSPasteboard.Name(name)).releaseGlobally() }
        return YahuiPasteboard.$scoped.withValue(name) {
            let board = NSPasteboard(name: NSPasteboard.Name(name))
            board.clearContents()
            copy()
            return board.string(forType: .string)
        }
    }

    /// ⌘C (and Edit › Copy): the canvas's copy command.
    private func shortcut(_ f: Fixture) -> String? { copied { f.canvas.copy(nil) } }

    private func line(_ f: Fixture, _ prefix: String) throws -> SelectableLine {
        try #require(f.controller.textSelection.lines.first { $0.text.hasPrefix(prefix) }, "a line \(prefix)")
    }

    /// A drag over the line from its start to `fraction` of its width.
    private func select(_ f: Fixture, _ l: SelectableLine, to fraction: CGFloat = 1) throws {
        let y = l.rectPt.midY
        let start = CGPoint(x: l.rectPt.minX + 1, y: y)
        let end = CGPoint(x: l.rectPt.minX + max(2, (l.rectPt.width - 1) * fraction), y: y)
        #expect(f.controller.handlePointerDown(pointPt: start, clickCount: 1, modifiers: []))
        f.controller.handlePointerDrag(pointPt: end)
        f.controller.handlePointerUp(pointPt: end)
        try f.frame()
        #expect(f.controller.textSelection.hasSelection)
    }

    @Test func theShortcutAlternatesOnOneSelectionAndThePillSaysWhatWasCopied() throws {
        let f = try Fixture(items: Self.items)
        let l = try line(f, "Run")
        try select(f, l)
        let mid = CGPoint(x: f.viewport.width / 2, y: f.controller.copyPillRect(CGRect(origin: .zero, size: f.viewport), width: 100).midY)
        let underBefore = f.canvas.lastScene?.hitTest(pointPt: mid)?.id

        #expect(shortcut(f) == Self.markdown, "press 1: the setting's format")
        f.t += 0.3
        try f.frame()
        #expect(f.controller.copyPill == nil && f.controller.drawnCopyPill == nil, "press 1 shows nothing")

        #expect(shortcut(f) == Self.plain, "press 2: the other format")
        f.t += 0.3
        try f.frame(shot: "copy-pill-plain-light")
        let first = try #require(f.controller.copyPill)
        let drawn = try #require(f.controller.drawnCopyPill)
        #expect(drawn.text == "Copied as Plain Text" && drawn.opacity == 1)
        #expect(!f.hits.contains { $0.rectPt == drawn.rectPt }, "the pill takes no hits")
        #expect(f.canvas.lastScene?.hitTest(pointPt: mid)?.id == underBefore, "what is under it keeps its hits")

        // The menu's Copy: the setting's format, and the count stays.
        let menu = try #require(f.controller.contextMenu(at: CGPoint(x: l.rectPt.minX + 4, y: l.rectPt.midY), hit: nil, defaultMenu: nil))
        let item = try #require(menu.items.first { $0.title == "Copy" })
        #expect(copied { NSApplication.shared.sendAction(item.action!, to: item.target, from: item) } == Self.markdown)

        #expect(shortcut(f) == Self.markdown, "press 3: the first format again")
        f.t += 0.3
        try f.frame(shot: "copy-pill-markdown-light")
        let third = try #require(f.controller.drawnCopyPill)
        #expect(f.controller.copyPill?.id == first.id, "the same pill")
        #expect(third.text == "Copied as Markdown" && third.rectPt == drawn.rectPt, "its text changes in place at the same size")

        // Fully shown, an idle chat asks no frames; its fade out does.
        #expect(!f.controller.step(dt: 1.0 / 60.0, viewportPt: f.viewport, now: 500))
        f.t += CopyPill.hold - 0.3 + CopyPill.fade / 2
        try f.frame()
        let fading = try #require(f.controller.drawnCopyPill)
        #expect(fading.opacity > 0 && fading.opacity < 1)
        #expect(f.controller.step(dt: 1.0 / 60.0, viewportPt: f.viewport, now: 501))
        f.t += CopyPill.fade
        try f.frame()
        #expect(f.controller.copyPill == nil && f.controller.drawnCopyPill == nil, "gone after its time")

        // A new selection, even of the same range: the setting's format again, and no pill.
        try select(f, l)
        #expect(shortcut(f) == Self.markdown)
        f.t += 0.3
        try f.frame()
        #expect(f.controller.copyPill == nil)
        // A shrunk selection starts again too.
        #expect(shortcut(f) == Self.plain)
        try select(f, l, to: 0.5)
        #expect(shortcut(f)?.hasPrefix("Run **make**") == true)
    }

    @Test func withTheSettingOffPlainTextComesFirst() throws {
        let f = try Fixture(items: Self.items)
        f.model.preferences.copyMarkdown = false
        try select(f, try line(f, "Run"))
        #expect(shortcut(f) == Self.plain)
        #expect(shortcut(f) == Self.markdown)
        f.t += 0.3
        try f.frame()
        #expect(f.controller.drawnCopyPill?.text == "Copied as Markdown")
        #expect(shortcut(f) == Self.plain)
    }

    /// The touch selection (set by the system's text interaction) counts the same way: a change of it starts again,
    /// setting the same range does not.
    @Test func theTouchSelectionCountsTheSameWay() throws {
        let f = try Fixture(items: Self.items)
        let l = try line(f, "Run")
        let start = l.blockUTF16Start ?? 0
        let a = ZeroKitTextLocation(row: l.blockID, offset: start)
        let b = ZeroKitTextLocation(row: l.blockID, offset: start + (l.text as NSString).length)
        func press() -> String? { copied { f.controller.resolveTouchSelection(); _ = f.controller.copyReadOnlySelection() } }

        f.controller.setTouchSelection(from: a, to: b)
        #expect(press() == Self.markdown)
        #expect(press() == Self.plain)
        f.controller.setTouchSelection(from: b, to: a)
        #expect(press() == Self.markdown, "the same range: no change, the count goes on")
        #expect(press() == Self.plain)
        f.controller.setTouchSelection(from: a, to: ZeroKitTextLocation(row: l.blockID, offset: start + 3))
        #expect(press() == "Run", "a shrunk selection starts again")
        #expect(f.controller.copyPill?.text == "Copied as Plain Text", "the pill stays as the last announcing press left it")
        f.controller.clearTouchSelection()
        f.controller.setTouchSelection(from: a, to: b)
        #expect(press() == Self.markdown, "cleared and selected again: starts again")
    }

    @Test(arguments: [(720.0, true), (720.0, false), (380.0, true), (380.0, false)])
    func thePillKeepsItsWidthForBothTexts(width: Double, light: Bool) throws {
        let f = try Fixture(items: Self.items, viewport: CGSize(width: width, height: 420), light: light)
        try select(f, try line(f, "Run"))
        let name = "copy-pill-\(Int(width))-\(light ? "light" : "dark")"
        _ = shortcut(f)
        _ = shortcut(f)
        f.t += 0.3
        try f.frame(shot: "\(name)-plain")
        let plain = try #require(f.controller.drawnCopyPill)
        _ = shortcut(f)
        f.t += 0.3
        try f.frame(shot: "\(name)-markdown")
        let markdown = try #require(f.controller.drawnCopyPill)
        #expect(plain.rectPt == markdown.rectPt)
        try saveStacked(f, crop: plain.rectPt.insetBy(dx: -40, dy: -14), name: "\(name)-both")
        #expect(abs(plain.rectPt.midX - width / 2) <= 0.5)
        #expect(plain.rectPt.height == 28)
    }

    /// The strip `crop` (points) of the pill as it is now and after one more press, one above the other, so the two
    /// texts' pills can be compared; saved when the pictures' folder is set.
    private func saveStacked(_ f: Fixture, crop: CGRect, name: String) throws {
        guard let dir = ProcessInfo.processInfo.environment["YAHUI_HOVERTIP_SHOTS_DIR"], !dir.isEmpty else { return }
        let scale: CGFloat = 2
        let r = CGRect(x: crop.minX * scale, y: crop.minY * scale, width: crop.width * scale, height: crop.height * scale).integral
        _ = shortcut(f)
        f.t += 0.3
        let first = try f.canvas.captureHeadlessSnapshot(scaleOverride: 2.0).image
        _ = shortcut(f)
        f.t += 0.3
        let second = try f.canvas.captureHeadlessSnapshot(scaleOverride: 2.0).image
        guard let a = first.cropping(to: r), let b = second.cropping(to: r),
              let ctx = CGContext(data: nil, width: a.width, height: a.height * 2, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
        let light = f.controller.theme.appearance == .light
        ctx.setFillColor(light ? CGColor(red: 1, green: 1, blue: 1, alpha: 1) : CGColor(red: 0.11, green: 0.11, blue: 0.12, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: a.width, height: a.height * 2))
        ctx.draw(a, in: CGRect(x: 0, y: a.height, width: a.width, height: a.height))
        ctx.draw(b, in: CGRect(x: 0, y: 0, width: b.width, height: b.height))
        guard let out = ctx.makeImage(), let png = ZeroKitRichBlockRasterizer.encodePNG(out) else { return }
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("\(name).png"))
    }

    /// The chat's pill and the one a terminal's plate draws natively (`CopyPillLabel`) with the same text, side by side
    /// at the same scale on the same ground: the same height, and as wide as their text makes them.
    @Test(arguments: [true, false])
    func theNativePillMatchesTheChats(light: Bool) throws {
        let f = try Fixture(items: Self.items, light: light)
        try select(f, try line(f, "Run"))
        _ = shortcut(f)
        _ = shortcut(f)
        f.t += 0.3
        try f.frame()
        let chat = try #require(f.controller.drawnCopyPill)
        let scale: CGFloat = 2
        // Room around it for its shadow.
        let room: CGFloat = 16
        let renderer = ImageRenderer(content: CopyPillLabel(text: chat.text)
            .padding(room)
            .environment(\.theme, f.controller.theme)
            .environment(\.colorScheme, light ? .light : .dark))
        renderer.scale = scale
        let native = try #require(renderer.cgImage)
        #expect(CGFloat(native.height) == (CopyPill.height + 2 * room) * scale, "the same height")
        let textOnly = CopyPill.width([chat.text]) { s in
            (s as NSString).size(withAttributes: [.font: NSFont.systemFont(ofSize: CopyPill.fontSize, weight: .semibold)]).width
        }
        #expect(abs(CGFloat(native.width) / scale - 2 * room - textOnly) <= 1.5, "its text and the padding")
        #expect(chat.rectPt.height == CopyPill.height)

        guard let dir = ProcessInfo.processInfo.environment["YAHUI_HOVERTIP_SHOTS_DIR"], !dir.isEmpty else { return }
        let crop = chat.rectPt.insetBy(dx: -30, dy: -16)
        let r = CGRect(x: crop.minX * scale, y: crop.minY * scale, width: crop.width * scale, height: crop.height * scale).integral
        let shot = try f.canvas.captureHeadlessSnapshot(scaleOverride: Float(scale)).image
        guard let left = shot.cropping(to: r),
              let ctx = CGContext(data: nil, width: left.width * 2, height: left.height, bitsPerComponent: 8, bytesPerRow: 0,
                                  space: CGColorSpaceCreateDeviceRGB(), bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue) else { return }
        ctx.setFillColor(light ? CGColor(red: 1, green: 1, blue: 1, alpha: 1) : CGColor(red: 0.11, green: 0.11, blue: 0.12, alpha: 1))
        ctx.fill(CGRect(x: 0, y: 0, width: left.width * 2, height: left.height))
        ctx.draw(left, in: CGRect(x: 0, y: 0, width: left.width, height: left.height))
        // The native pill where the chat's is in its half: its bottom as far above the crop's bottom.
        let bottom = (crop.maxY - chat.rectPt.maxY - room) * scale
        ctx.draw(native, in: CGRect(x: CGFloat(left.width) + (CGFloat(left.width) - CGFloat(native.width)) / 2, y: bottom,
                                    width: CGFloat(native.width), height: CGFloat(native.height)))
        guard let out = ctx.makeImage(), let png = ZeroKitRichBlockRasterizer.encodePNG(out) else { return }
        try? FileManager.default.createDirectory(atPath: dir, withIntermediateDirectories: true)
        try? png.write(to: URL(fileURLWithPath: dir).appendingPathComponent("copy-pill-chat-and-native-\(light ? "light" : "dark").png"))
    }

    @Test func aboveTheLatestPillWhichStaysWhereItIs() throws {
        let f = try Fixture(items: ZeroKitHoverTipTests.long)
        var now = 1000.0
        f.controller.handleVerticalScroll(deltaY: 260, isPrecise: true, began: true, ended: true, isMomentum: false,
                                          isStatelessPrecise: false, viewportPt: f.viewport)
        for _ in 0..<60 {
            _ = f.controller.step(dt: 1.0 / 60.0, viewportPt: f.viewport, now: now)
            now += 1.0 / 60.0
        }
        try f.frame()
        if !f.controller.showsLatestPill {
            f.controller.handleVerticalScroll(deltaY: -260, isPrecise: true, began: true, ended: true, isMomentum: false,
                                              isStatelessPrecise: false, viewportPt: f.viewport)
            for _ in 0..<60 {
                _ = f.controller.step(dt: 1.0 / 60.0, viewportPt: f.viewport, now: now)
                now += 1.0 / 60.0
            }
            try f.frame()
        }
        #expect(f.controller.showsLatestPill)
        let latest = try #require(f.hits.first { $0.id == "latest-pill" })
        let l = try #require(f.controller.textSelection.lines.first { $0.rectPt.minY > 60 && $0.rectPt.maxY < 300 })
        try select(f, l)
        _ = shortcut(f)
        _ = shortcut(f)
        f.t += 0.3
        try f.frame(shot: "copy-pill-latest-light")
        let drawn = try #require(f.controller.drawnCopyPill)
        #expect(abs(drawn.rectPt.maxY + CopyPill.stackGap - latest.rectPt.minY) < 0.01, "directly above it")
        #expect(abs(drawn.rectPt.midX - latest.rectPt.midX) <= 0.5)
        #expect(f.hits.first { $0.id == "latest-pill" }?.rectPt == latest.rectPt, "the Latest pill does not move")
    }
}
#endif
