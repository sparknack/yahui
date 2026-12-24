import AppState
import CoreGraphics
import Foundation
import Testing
@testable import ChatHost
#if os(macOS)
import AppKit
import ZeroKitCore
import ZeroKitMac

/// While a trackpad gesture moves the conversation, everything the conversation draws moves by the scroll offset's
/// exact fraction of a device pixel: text, symbols, row fills and icons glide with the gesture instead of stepping a
/// whole pixel at a time.
@Suite("ZeroKit chat motion", .serialized)
struct ZeroKitChatMotionTests {
    static let scale: Float = 2
    static let viewport = CGSize(width: 760, height: 640)
    /// Left of the text column, so a gesture there never lands in an inner scroll box.
    static let gesturePoint = CGPoint(x: 6, y: 320)

    /// One of each kind of row the transcript draws, `copies` times: user messages with and without an attached file,
    /// an assistant message with a heading, inline styles, a link, a terminal address, bullet, numbered and task lists,
    /// a quote, a table and a code block, shell, edit and read tool rows, and reasoning.
    static func fixture(copies: Int) -> [String] {
        let markdown = [
            "## Parser notes",
            "",
            "The parser reads **one line** at a time, keeps `state` in a struct, follows [the guide](https://example.com/guide) and reports to w1:t2:p3.",
            "",
            "- First point with *emphasis*",
            "- Second point",
            "  - Nested point",
            "",
            "1. Step one",
            "2. Step two",
            "",
            "- [x] Done task",
            "- [ ] Open task",
            "",
            "> A quoted remark on one line.",
            "",
            "| Name | Value | Note |",
            "| :--- | :---: | ---: |",
            "| alpha | 42 | first |",
            "| beta | 7 | second |",
            "",
            "```swift",
            "struct Parser {",
            "    var state = 0",
            "    func next() -> Int { state + 1 }",
            "}",
            "```"
        ].joined(separator: "\\n")
        var items: [String] = []
        for k in 0..<copies {
            let base = (k + 1) * 1000
            items.append(#"{"id":"u\#(k)","position":"\#(base + 10)","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Check the parser and tell me what changed."}}]}"#)
            items.append(#"{"id":"a\#(k)","position":"\#(base + 20)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"\#(markdown)"}}]}"#)
            items.append(#"{"id":"ts\#(k)","position":"\#(base + 30)","revision":"1","kind":"tool_call","call_id":"cs\#(k)","name":"Bash","tool_kind":"execute","state":"succeeded","summary":"swift build","display":{"type":"shell","command":"swift build","exit_code":0},"output":{"text":"Compiling Parser.swift\nCompiling Lexer.swift\nLinking\nBuild complete"}}"#)
            items.append(#"{"id":"te\#(k)","position":"\#(base + 40)","revision":"1","kind":"tool_call","call_id":"ce\#(k)","name":"Edit","tool_kind":"edit","state":"succeeded","summary":"Sources/Parser.swift","display":{"type":"diff","files":[{"path":"Sources/Parser.swift","op":"modify","added":1,"removed":1,"diff":"-let oldValue = 1\n+let newValue = 42"}]}}"#)
            items.append(#"{"id":"tr\#(k)","position":"\#(base + 50)","revision":"1","kind":"tool_call","call_id":"cr\#(k)","name":"Read","tool_kind":"read","state":"succeeded","summary":"Sources/Lexer.swift","display":{"type":"read","path":"Sources/Lexer.swift"}}"#)
            items.append(#"{"id":"r\#(k)","position":"\#(base + 60)","revision":"1","kind":"reasoning","subject":"Planning","body":{"text":"First thought line.\nSecond thought line."}}"#)
            items.append(#"{"id":"f\#(k)","position":"\#(base + 70)","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Also read this spec"}},{"type":"file","name":"design.md","path":"docs/design.md"}]}"#)
        }
        return items
    }

    /// A canvas showing the fixture with every work group and tool row opened and every row settled. The client's
    /// catalog has a pane at the fixture's terminal address, so the address is drawn as a link (a pane address is a
    /// link only while a pane has it); the model is returned to be kept for as long as the canvas is used.
    @MainActor
    static func preparedCanvas(copies: Int = 4) async throws -> (ZeroKitChatController, ZeroKitCanvasView, AppModel) {
        _ = NSApplication.shared  // the scroll handler reads `NSApp.currentEvent`
        let model = AppModel(storage: MemoryStorage())
        model.attach(AddressClient())
        for _ in 0..<300 where model.catalog.catalog("m1") == nil { try await Task.sleep(for: .milliseconds(10)) }
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Motion"}}"#, upserts: fixture(copies: copies), removed: []))
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: scale)
        controller.isAutoFollow = false
        var opened = Set<String>()
        var offset: Float = 0
        var now: CFTimeInterval = 10
        while offset <= controller.scroll.maxOffset {
            controller.scroll.snapTo(offset)
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: scale)
            for hit in snap.scene.hitRegions where (hit.id.hasPrefix("work:") || hit.id.hasPrefix("tool:"))
                && !hit.isSelected && !opened.contains(hit.id) {
                opened.insert(hit.id)
                controller.handleAction(id: hit.id, pointPt: .zero, modifiers: [], clickCount: 1)
            }
            for _ in 0..<90 {
                now += 1.0 / 120.0
                _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: now)
            }
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: scale)
            offset += Float(viewport.height) * 0.5
        }
        return (controller, canvas, model)
    }

    /// The top edge of every glyph, symbol, fill and sprite in the layers that scroll (all but `.overlay`, where the
    /// scroll bar and the jump-to-latest pill stay put), grouped by what a vertical move leaves unchanged, in drawing
    /// order.
    static func tops(_ scene: RenderScene) -> [String: [Float]] {
        var out: [String: [Float]] = [:]
        func f(_ v: SIMD4<Float>) -> String { "\(v.x),\(v.y),\(v.z),\(v.w)" }
        let scrolling = RenderLayer.allCases.filter { $0 != .overlay }.map(\.rawValue)
        for (set, groups) in [("g", scene.layerGlyphs), ("gl", scene.layerVibrantLighterGlyphs), ("gd", scene.layerVibrantDarkerGlyphs)] {
            for layer in scrolling where layer < groups.count {
                for (page, glyphs) in groups[layer].enumerated() {
                    for g in glyphs {
                        out["\(set)\(layer).\(page) x\(g.rect.x) w\(g.rect.z) h\(g.rect.w) uv \(f(g.uvRect)) c \(f(g.color))", default: []].append(g.rect.y)
                    }
                }
            }
        }
        for layer in scrolling where layer < scene.layerUI.count {
            for u in scene.layerUI[layer] {
                out["ui\(layer) x\(u.rect.x) w\(u.rect.z) h\(u.rect.w) fill \(f(u.fillColor)) border \(f(u.borderColor)) p \(f(u.params0))", default: []].append(u.rect.y)
            }
        }
        for layer in scrolling where layer < scene.layerCards.count {
            for c in scene.layerCards[layer] {
                out["card\(layer) x\(c.instance.rect.x) w\(c.instance.rect.z) h\(c.instance.rect.w) uv \(f(c.instance.uvRect))", default: []].append(c.instance.rect.y)
            }
        }
        return out
    }

    @MainActor
    @Test func everyRowGlidesByTheScrollFractionDuringAGesture() async throws {
        let (controller, canvas, model) = try await Self.preparedCanvas()
        defer { withExtendedLifetime(model) {} }
        let stepPt: Float = 0.125
        let expectedPx = stepPt * Self.scale
        let pt = Self.gesturePoint
        let span = controller.scroll.maxOffset
        #expect(span > Float(Self.viewport.height) * 3)

        var glidedKinds = Set<String>()
        var drawnHits = Set<String>()
        var start = Float(Self.viewport.height) * 0.25
        while start + Float(Self.viewport.height) * 0.25 < span {
            // At rest on a whole device pixel, then a gesture that moves a quarter of a device pixel per event.
            controller.scroll.snapTo((start * Self.scale).rounded() / Self.scale)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: Self.scale)
            canvas.processScrollEvent(deltaX: 0, deltaY: -stepPt, locationPt: pt, isPrecise: true, phase: .began, momentumPhase: [])
            #expect(controller.isScrollingInMotion)
            var prev = try canvas.captureHeadlessSnapshot(scaleOverride: Self.scale).scene
            var prevOffset = controller.scroll.offset
            for step in 0..<8 {
                canvas.processScrollEvent(deltaX: 0, deltaY: -stepPt, locationPt: pt, isPrecise: true, phase: .changed, momentumPhase: [])
                let scene = try canvas.captureHeadlessSnapshot(scaleOverride: Self.scale).scene
                for hit in scene.hitRegions { drawnHits.insert(String(hit.id.prefix { $0 != ":" })) }
                let movedPx = (prevOffset - controller.scroll.offset) * Self.scale
                #expect(abs(movedPx - expectedPx) < 0.001, "offset \(start) step \(step): the conversation moved \(movedPx)px")

                let before = Self.tops(prev)
                let after = Self.tops(scene)
                var glided = 0
                var stepped: [String] = []
                for (key, ys) in before {
                    // A row that enters or leaves the drawn range changes the count; its instances are not compared.
                    guard let ys2 = after[key], ys2.count == ys.count else { continue }
                    for i in ys.indices {
                        let d = ys2[i] - ys[i]
                        if abs(d - movedPx) < 0.01 {
                            glided += 1
                            glidedKinds.insert(String(key.prefix { $0 != " " }.prefix { !$0.isNumber }))
                        } else if abs(d) > 0.01 {
                            stepped.append("\(key) y \(ys[i]) moved \(d)px")
                        }
                    }
                }
                #expect(stepped.isEmpty, "offset \(start) step \(step): \(stepped.count) instances did not move by \(movedPx)px: \(stepped.prefix(6))")
                #expect(glided > 200, "offset \(start) step \(step): only \(glided) instances moved with the conversation")
                prev = scene
                prevOffset = controller.scroll.offset
            }
            canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: pt, isPrecise: true, phase: .ended, momentumPhase: [])
            start += Float(Self.viewport.height) * 0.5
        }
        // Text and symbols (glyphs) and fills took part, in messages, work groups, tool rows, links, terminal
        // addresses, attached files and code blocks (whose copy button is a symbol). Sprites (images, rendered math)
        // are compared the same way whenever they are drawn.
        #expect(glidedKinds.isSuperset(of: ["g", "ui"]), "kinds that glided: \(glidedKinds.sorted())")
        #expect(drawnHits.isSuperset(of: ["msg", "work", "tool", "link", "herdr", "user-att", "copy-code"]),
                "rows drawn: \(drawnHits.sorted())")
    }
}
#endif
