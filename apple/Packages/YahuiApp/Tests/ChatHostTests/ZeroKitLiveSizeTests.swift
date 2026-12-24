import AppKit
import AppState
import CoreGraphics
import DesignSystem
import Foundation
import QuartzCore
import Testing
@testable import ChatHost
import ZeroKitMac

/// A chat that lays out live through a plate's motion (a pinch from the plate's place to the whole pane area and back,
/// a maximize and a restore): its host is given a new size in every frame at 120 a second, and every frame is laid out
/// for that frame's size, with the reading place held and no more than the live resize's budget per frame.
@MainActor @Suite struct ZeroKitLiveSizeTests {
    /// A long conversation: short and long messages, lists and code, so rows wrap differently at every width.
    static func conversation() -> [String] {
        var upserts: [String] = []
        for i in 0..<160 {
            let pos = (i + 1) * 100
            switch i % 4 {
            case 0:
                upserts.append(#"{"id":"u\#(i)","position":"\#(pos)","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Please look at step \#(i) again: why does the second pass read the whole file when only the header changed?"}}]}"#)
            case 1:
                let md = "Step \(i): the reader keeps an offset per section.\\n\\n- It seeks to the header first.\\n- 然后只读取变化的部分，其余保持不变。\\n- The rest is mapped lazily.\\n\\n```swift\\nlet offset\(i) = header.end + \(i)\\n```"
                upserts.append(#"{"id":"a\#(i)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"\#(md)"}}]}"#)
            case 2:
                upserts.append(#"{"id":"u\#(i)","position":"\#(pos)","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Continue."}}]}"#)
            default:
                upserts.append(#"{"id":"a\#(i)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Done with step \#(i). The cache now stores the parsed header next to the file's size and time, so a second open with nothing changed reads nothing but those two values, and a change to the body alone reparses only the sections it touches."}}]}"#)
            }
        }
        return upserts
    }

    /// The chat's size in each frame of a pinch at 120 a second: from a plate's place (`from`) toward the whole pane
    /// area (`to`) under the fingers, the spring after they lift, then back the same way from the whole area.
    static func pinchSizes(from: CGSize, to: CGSize) -> [CGSize] {
        let travel = PinchMotion.travel(from: (Double(from.width), Double(from.height)), to: (Double(to.width), Double(to.height)))
        var sizes: [CGSize] = []
        func size(_ q: Double) -> CGSize {
            CGSize(width: (from.width + (to.width - from.width) * q).rounded(), height: (from.height + (to.height - from.height) * q).rounded())
        }
        for (start, scales) in [(PinchMotion.Side.layout, stride(from: 1.0, through: 1.9, by: 0.03)),
                                (PinchMotion.Side.alone, stride(from: 1.0, through: 0.55, by: -0.015))] {
            var m = PinchMotion()
            m.begin(start: start, travel: travel, resists: false)
            for s in scales {
                m.change(scale: s)
                sizes.append(size(m.progress))
            }
            m.end(scale: scales.reversed().first ?? 1, scaleVelocity: 0)
            for _ in 0..<240 {
                let arrived = m.step(dt: 1.0 / 120)
                sizes.append(size(m.progress))
                if arrived != nil { break }
            }
        }
        return sizes
    }

    /// The width the rows are laid out for in a chat `width` wide (`ZeroKitChatController.columnRect`).
    static func columnWidth(_ controller: ZeroKitChatController, _ width: CGFloat) -> Float {
        let gutter = DesignTokens.Spacing.chatContentGutter
        return Float(max(180, Int(max(180, min(width - 2 * gutter, controller.columnTextMaxWidth ?? .infinity)).rounded())))
    }

    func run(following: Bool) throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Motion"}}"#, upserts: Self.conversation(), removed: []))
        let plate = CGSize(width: 480, height: 640), area = CGSize(width: 1000, height: 860)
        let container = try ZeroKitChatContainerView(controller: controller)
        container.frame = NSRect(origin: .zero, size: plate)
        container.layoutSubtreeIfNeeded()
        let canvas = container.canvasView
        controller.canvasView = canvas
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        controller.finishDeferredMeasurementForTesting()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        if following {
            controller.snapToLatest()
        } else {
            controller.isAutoFollow = false
            controller.scroll.snapTo((controller.scroll.maxOffset * 0.5).rounded())
            controller.captureScrollAnchor()
        }
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let top = controller.rowOnScreen(atY: controller.contentInsetTop + 1)?.id
        #expect(top != nil)

        var problems: [String] = []
        var buildMs: [Double] = []
        var t = 50.0
        let sizes = Self.pinchSizes(from: plate, to: area)
        #expect(Set(sizes.map(\.width)).count > 40, "the sizes change in every frame")
        for (frame, size) in sizes.enumerated() {
            t += 1.0 / 120
            container.setFrameSize(size)
            container.needsLayout = true
            container.layoutSubtreeIfNeeded()
            if canvas.frame.size != size { problems.append("frame \(frame): the canvas is \(canvas.frame.size), the chat \(size)") }
            _ = controller.step(dt: 1.0 / 120, viewportPt: canvas.bounds.size, now: t)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            buildMs.append(controller.lastSceneBuildMs)
            let laid = controller.layoutWidthForTesting, want = Self.columnWidth(controller, size.width)
            if laid != want { problems.append("frame \(frame) \(size): laid out at \(laid), the frame's column is \(want)") }
            if following {
                let gap = controller.scroll.maxOffset - controller.scroll.offset
                if !controller.isAutoFollow || abs(gap) > 0.5 {
                    problems.append("frame \(frame) \(size): following \(controller.isAutoFollow), \(gap) pt from the end")
                }
            } else {
                let now = controller.rowOnScreen(atY: controller.contentInsetTop + 1)?.id
                if now != top { problems.append("frame \(frame) \(size): \(now ?? "-") at the top, not \(top ?? "-")") }
            }
        }
        #expect(problems.isEmpty, "\(problems.count) problems, first ones:\n\(problems.prefix(12).joined(separator: "\n"))")
        let sorted = buildMs.sorted()
        let median = sorted[sorted.count / 2]
        print("ZeroKitLiveSizeTests following=\(following) frames=\(sizes.count) build median=\(String(format: "%.2f", median)) worst=\(String(format: "%.2f", sorted.last ?? 0)) ms")
        #expect(median < 8.0, "the median frame's layout and build, as the live resize's budget")
    }

    @Test func aPinchOutAndBackLaysEveryFrameOutForItsSizeAndKeepsTheTopRow() throws {
        try run(following: false)
    }

    @Test func aPinchOutAndBackLaysEveryFrameOutForItsSizeAndKeepsTheEndAtTheBox() throws {
        try run(following: true)
    }
}
