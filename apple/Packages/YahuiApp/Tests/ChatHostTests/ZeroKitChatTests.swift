import AppState
import CoreGraphics
import DesignSystem
import Foundation
import Testing
@testable import ChatHost
#if os(macOS)
import AppKit
import QuartzCore
import ZeroKitCore
import ZeroKitMac
#endif

@Suite("ZeroKit chat timeline & rendering", .serialized)
struct ZeroKitChatTests {
    @Test func timelineParsesSurfaceItemsOrdersPositionsAndGroupsWork() {
        let tl = ZeroKitChatTimeline()
        let header = """
        {"info":{"title":"Cache module","cwd":"/repo","branch":"main","settings":[{"category":"model","label":"Sonnet"}],"context":{"used_tokens":4000,"window_tokens":100000}},"live":{"activity":{"state":"working","freshness":"live"},"requests":[{"id":"req-1","kind":"permission","title":"Edit","subject":{"paths":["cache/store.go"]},"options":[{"id":"yes","label":"Yes","kind":"allow_once"}]}]},"has_more":true}
        """
        let upserts = [
            #"{"id":"i5","position":"1000","revision":"5","turn_id":"t1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Done **updating** `store.go`.\n\n```swift\nlet x = 1\n```"}}]}"#,
            #"{"id":"i1","position":"100","revision":"1","turn_id":"t1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Rename the cache module."}}]}"#,
            #"{"id":"w:i2","position":"200","revision":"4","turn_id":"t1","kind":"work","last_position":"400","tool_calls":2,"reasoning":1,"files_changed":1,"added_lines":3,"removed_lines":1}"#,
            #"{"id":"i4","position":"400","revision":"4","turn_id":"t1","head":true,"kind":"tool_call","call_id":"call-4","name":"Edit","tool_kind":"edit","state":"succeeded","summary":"cache/store.go","display":{"type":"diff","files":[{"path":"cache/store.go","op":"modify","added":3,"removed":1}]},"duration_ms":40}"#,
            #"{"id":"i45","position":"450","revision":"4","turn_id":"t1","kind":"hook","outcome":"passed","event":"PostToolUse","name":"format"}"#
        ]

        tl.showHooks = true
        tl.apply(.apply(headerJSON: header, upserts: upserts, removed: []))

        #expect(tl.header.title == "Cache module")
        #expect(tl.header.isWorking)
        #expect(tl.header.requests.count == 1)
        #expect(tl.orderedEntries.map(\.id) == ["i1", "w:i2", "i4", "i45", "i5"])

        // The live state says working: its line stays at the end, after the answer.
        let collapsedIds = tl.visibleRows().map(\.id)
        #expect(collapsedIds == ["i1", "w:i2", "i45", "i5", "working"])

        #expect(tl.toggleWorkExpanded("w:i2"))
        let expandedRows = tl.visibleRows()
        #expect(expandedRows.map(\.id) == ["i1", "w:i2", "i4", "i45", "i5", "working"])
        #expect(expandedRows[2].indented)
    }

    @Test func gfmMarkdownParsesTablesTasksMathMermaidImagesAndHerdrAddresses() {
        let md = """
        ## Summary
        It costs $5 and $10, while $E = mc^2$ and ~~old~~ **new** live in w1:t2:p3.
        - [x] Done task
          - [ ] Nested open task

        | Name | Value | Note |
        | :--- | :---: | ---: |
        | `a\\|b` | 42 | [file](src/main.swift#L12) |

        $$
        \\int_0^1 x^2 dx = \\frac{1}{3}
        $$

        ```mermaid
        flowchart LR
          A --> B
        ```

        ```mermaid
        flowchart TD
          StreamingUnclosed
        """

        let blocks = ZeroKitMarkdown.parse(md, allowHerdr: true)
        #expect(blocks.count == 8)

        if case .heading(let lvl, _) = blocks[0] {
            #expect(lvl == 2)
        } else {
            Issue.record("Expected heading")
        }

        if case .paragraph(let inlines) = blocks[1] {
            let hasCurrencyPlain = inlines.contains {
                if case .text(let s, _) = $0 { return s.contains("$5 and $10") }
                return false
            }
            let hasMath = inlines.contains {
                if case .inlineMath(let tex, _) = $0 { return tex == "E = mc^2" }
                return false
            }
            let hasStrike = inlines.contains {
                if case .text(let s, let st) = $0 { return s == "old" && st.isStrikethrough }
                return false
            }
            let hasHerdr = inlines.contains {
                if case .text(let s, let st) = $0, case .herdr(let addr) = st.target {
                    return s == "w1:t2:p3" && addr == "w1:t2:p3"
                }
                return false
            }
            #expect(hasCurrencyPlain)
            #expect(hasMath)
            #expect(hasStrike)
            #expect(hasHerdr)
        } else {
            Issue.record("Expected paragraph")
        }

        if case .listItem(let i0, _, let t0, _, _) = blocks[2],
           case .listItem(let i1, _, let t1, _, _) = blocks[3] {
            #expect(i0 == 0 && t0 == .checked)
            #expect(i1 == 1 && t1 == .unchecked)
        } else {
            Issue.record("Expected task list items")
        }

        if case .table(let headers, let aligns, let rows) = blocks[4] {
            #expect(headers.count == 3)
            #expect(aligns == [.leading, .center, .trailing])
            #expect(rows.count == 1)
        } else {
            Issue.record("Expected table")
        }

        if case .mathBlock(let tex) = blocks[5] {
            #expect(tex.contains("\\int_0^1"))
        } else {
            Issue.record("Expected mathBlock")
        }

        if case .mermaid(let src) = blocks[6] {
            #expect(src.contains("A --> B"))
        } else {
            Issue.record("Expected closed mermaid block")
        }

        // Verify unclosed streaming mermaid stays codeBlock
        let streaming = ZeroKitMarkdown.parse("```mermaid\nflowchart TD\n  A --> B")
        if case .codeBlock(let lang, _, let closed) = streaming.first {
            #expect(lang == "mermaid" && !closed)
        } else {
            Issue.record("Expected unclosed codeBlock for streaming mermaid")
        }
    }

    @Test func codeHighlighterHighlightsMultiLineCommentsAndKeywords() {
        let lines = [
            "/* start comment",
            "still comment */ let x = 42",
            "func greet(_ name: String) -> Bool { return true }"
        ]
        let out = ZeroKitCodeHighlighter.highlight(lines: lines, language: "swift")
        #expect(out.count == 3)
        #expect(out[0].first?.role == .comment)
        #expect(out[1].first?.role == .comment)
        #expect(out[1].contains { $0.role == .keyword && $0.text == "let" })
        #expect(out[1].contains { $0.role == .number && $0.text == "42" })
        #expect(out[2].contains { $0.role == .type && $0.text == "String" })
    }

    #if os(macOS)
    private static func hasNonEmptyLeftThirdPixels(_ cg: CGImage) -> Bool {
        let w = cg.width
        let h = cg.height
        guard w > 6, h > 4 else { return false }
        var buf = [UInt8](repeating: 0, count: w * h * 4)
        let cs = CGColorSpaceCreateDeviceRGB()
        guard let ctx = CGContext(
            data: &buf,
            width: w,
            height: h,
            bitsPerComponent: 8,
            bytesPerRow: w * 4,
            space: cs,
            bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue
        ) else { return false }
        ctx.draw(cg, in: CGRect(x: 0, y: 0, width: w, height: h))
        let maxX = max(1, w / 3)
        var opaqueCount = 0
        for y in 0..<h {
            for x in 0..<maxX {
                let a = buf[(y * w + x) * 4 + 3]
                if a > 24 { opaqueCount += 1 }
            }
        }
        return opaqueCount > 8
    }

    @MainActor
    @Test func offscreenRasterizerRendersKaTeXAndMermaidToCGImage() async {
        let r = ZeroKitRichBlockRasterizer.shared
        r.hibernateWebView()

        // Cold-start inline E = mc^2 + display integral to catch KaTeX font FOIT blank glyphs
        let coldSamples: [(String, Bool)] = [
            (#"E = mc^2"#, false),
            (#"\int_{-\infty}^{+\infty} e^{-x^2} dx = \sqrt{\pi}"#, true),
            (#"\begin{cases} x^2, & x < 0 \\ 0, & x = 0 \\ \sqrt{x}, & x > 0 \end{cases}"#, true)
        ]
        for (tex, display) in coldSamples {
            var done = false
            let st = r.mathState(tex: tex, display: display, colorHex: "#ffffff", fontSizePt: 15) {
                done = true
            }
            if case .loading = st {
                for _ in 0..<240 {
                    if done { break }
                    try? await Task.sleep(for: .milliseconds(25))
                }
            }
            let fin = r.mathState(tex: tex, display: display, colorHex: "#ffffff", fontSizePt: 15) {}
            if case .ready(let asset) = fin {
                #expect(asset.cgImage.width > 16)
                #expect(asset.cgImage.height > 10)
                #expect(Self.hasNonEmptyLeftThirdPixels(asset.cgImage), "Expected non-blank left glyphs for TeX: \(tex)")
            } else {
                Issue.record("Expected KaTeX asset for \(tex), got \(fin)")
            }
        }

        var mmdDone = false
        let initialMmd = r.mermaidState(source: "flowchart LR\n  A[Prompt] --> B[Metal]", isDark: true, maxWidthPt: 600) {
            mmdDone = true
        }
        if case .loading = initialMmd {
            for _ in 0..<240 {
                if mmdDone { break }
                try? await Task.sleep(for: .milliseconds(25))
            }
        }
        let finalMmd = r.mermaidState(source: "flowchart LR\n  A[Prompt] --> B[Metal]", isDark: true, maxWidthPt: 600) {}
        if case .ready(let asset) = finalMmd {
            #expect(asset.cgImage.width > 40)
            #expect(asset.cgImage.height > 20)
        } else {
            Issue.record("Expected Mermaid asset to rasterize, got \(finalMmd)")
        }

        r.hibernateWebView()
    }

    @MainActor
    @Test func headlessMetalRenderProducesGlyphsTablesHitRegionsAndZeroPtAnchorStability() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        var upserts: [String] = []
        for idx in 0..<18 {
            let pos = (idx + 1) * 100
            if idx % 3 == 0 {
                upserts.append(#"{"id":"u\#(idx)","position":"\#(pos)","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Question \#(idx) in w1:t2:p3"}}]}"#)
            } else if idx % 3 == 1 {
                upserts.append(#"{"id":"t\#(idx)","position":"\#(pos)","revision":"1","kind":"tool_call","call_id":"c\#(idx)","name":"Bash","tool_kind":"execute","state":"succeeded","summary":"echo ok","display":{"type":"shell","command":"echo ok","exit_code":0},"output":{"text":"line 1\nline 2\nline 3\nline 4\nline 5"}}"#)
            } else {
                upserts.append(#"{"id":"a\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Answer \#(idx) with ~~old~~ **bold** and `inline`.\n\n- [x] Ready\n- [ ] Pending\n\n| Col A | Col B |\n| :--- | ---: |\n| foo | 123 |\n\n```swift\nlet value = \#(idx)\n```"}}]}"#)
            }
        }
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Perf"}}"#, upserts: upserts, removed: []))

        let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 0, width: 960, height: 640))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()

        let snap1 = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(snap1.scene.totalGlyphQuads > 0)
        #expect(snap1.scene.totalUIInstances > 0)

        let toolHit = snap1.scene.hitRegions.first { $0.id.hasPrefix("tool:") }
        #expect(toolHit != nil)
        if let th = toolHit {
            let diag = snap1.scene.diagnoseClick(at: th.screenCenterPt, intendedTargetID: th.id)
            #expect(diag.reachable)
        }

        controller.isAutoFollow = false
        controller.scroll.snapTo(max(0, controller.scroll.maxOffset - 240))
        controller.captureScrollAnchor()
        if let topTool = upserts.indices.first(where: { $0 % 3 == 1 }) {
            controller.handleAction(id: "tool:t\(topTool)", pointPt: .zero, modifiers: [], clickCount: 1)
        }
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(controller.maxAnchorDriftPt < 0.5)

        var settled = false
        for _ in 0..<240 {
            if !controller.step(dt: 1.0 / 120.0, viewportPt: CGSize(width: 960, height: 640), now: 100.0) {
                settled = true
                break
            }
        }
        #expect(settled)
    }

    @MainActor
    @Test func scrollDirectionMatchesSystemNaturalScrollingForVerticalAndHorizontalAxes() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let longCode = String(repeating: "abcdef0123456789_", count: 12)
        var upserts: [String] = []
        for idx in 0..<18 {
            let pos = (idx + 1) * 100
            if idx == 17 {
                upserts.append(#"{"id":"a\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"```swift\nlet veryLongLine = \"\#(longCode)\"\n```"}}]}"#)
            } else {
                upserts.append(#"{"id":"a\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Message \#(idx) line 1\n\nMessage \#(idx) line 2"}}]}"#)
            }
        }
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Scroll"}}"#, upserts: upserts, removed: []))

        let viewport = CGSize(width: 640, height: 420)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()

        let initialSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(controller.scroll.maxOffset > 200)
        #expect(controller.isAutoFollow == true)
        #expect(abs(controller.scroll.offset - controller.scroll.maxOffset) < 1.0)

        // 1. Trackpad scroll UP toward earlier messages (dy < 0 in ZeroKit scroll-offset coords)
        canvas.processScrollEvent(deltaX: 0, deltaY: -60, locationPt: CGPoint(x: 320, y: 210), isPrecise: true, phase: .began, momentumPhase: [])
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: CGPoint(x: 320, y: 210), isPrecise: true, phase: .ended, momentumPhase: [])
        #expect(controller.isAutoFollow == false)
        #expect(controller.scroll.offset < controller.scroll.maxOffset - 50)

        // 2. Small upward nudge from bottom is NOT snapped back on terminal .ended
        controller.snapToLatest()
        controller.scroll.snapTo(controller.scroll.maxOffset)
        canvas.processScrollEvent(deltaX: 0, deltaY: -5, locationPt: CGPoint(x: 320, y: 210), isPrecise: true, phase: .began, momentumPhase: [])
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: CGPoint(x: 320, y: 210), isPrecise: true, phase: .ended, momentumPhase: [])
        #expect(controller.isAutoFollow == false)
        #expect(abs(controller.scroll.offset - (controller.scroll.maxOffset - 5)) < 0.5)

        // 3. Trackpad scroll DOWN toward latest messages (dy > 0)
        canvas.processScrollEvent(deltaX: 0, deltaY: 80, locationPt: CGPoint(x: 320, y: 210), isPrecise: true, phase: .began, momentumPhase: [])
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: CGPoint(x: 320, y: 210), isPrecise: true, phase: .ended, momentumPhase: [])
        for _ in 0..<60 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 1.0)
        }
        #expect(controller.isAutoFollow == true)
        #expect(abs(controller.scroll.offset - controller.scroll.maxOffset) < 1.0)

        // 4. Discrete mouse wheel UP (isPrecise: false, dy < 0)
        canvas.processScrollEvent(deltaX: 0, deltaY: -40, locationPt: CGPoint(x: 320, y: 210), isPrecise: false, phase: [], momentumPhase: [])
        for _ in 0..<20 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 2.0)
        }
        #expect(controller.isAutoFollow == false)
        #expect(controller.scroll.offset < controller.scroll.maxOffset - 20)

        // 5. Horizontal scroll on wide code block (dx > 0 shifts content left to reveal right columns)
        let copyHit = initialSnap.scene.hitRegions.first { $0.id == "copy-code:code:a17:0" }
        #expect(copyHit != nil)
        let zonePt = copyHit.map { CGPoint(x: $0.screenCenterPt.x - 60, y: $0.screenCenterPt.y + 18) } ?? CGPoint(x: 320, y: 360)
        canvas.processScrollEvent(deltaX: 45, deltaY: 0, locationPt: zonePt, isPrecise: true, phase: .began, momentumPhase: [])
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: zonePt, isPrecise: true, phase: .ended, momentumPhase: [])
        #expect(controller.horizontalScrollOffset(for: "code:a17:0") > 35)

        canvas.processScrollEvent(deltaX: -60, deltaY: 0, locationPt: zonePt, isPrecise: true, phase: .began, momentumPhase: [])
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: zonePt, isPrecise: true, phase: .ended, momentumPhase: [])
        #expect(controller.horizontalScrollOffset(for: "code:a17:0") == 0)
    }

    @Test func multiLineMathWithBlankLinesAndStandaloneEnvironmentsParseAsMathBlocks() {
        let md = """
        $$
        a = 1

        b = 2
        $$

        \\begin{aligned}
        \\nabla \\cdot \\mathbf{E} &= \\frac{\\rho}{\\varepsilon_0} \\\\
        \\nabla \\cdot \\mathbf{B} &= 0
        \\end{aligned}
        """
        let blocks = ZeroKitMarkdown.parse(md, allowHerdr: true)
        #expect(blocks.count == 2)
        if case .mathBlock(let t0) = blocks[0] {
            #expect(t0.contains("a = 1") && t0.contains("b = 2"))
        } else {
            Issue.record("Expected multi-line $$ math block with internal blank line")
        }
        if case .mathBlock(let t1) = blocks[1] {
            #expect(t1.contains("\\begin{aligned}") && t1.contains("\\end{aligned}"))
        } else {
            Issue.record("Expected standalone aligned math environment")
        }
    }

    @MainActor
    @Test func uxFixesScrollbarAutoHideWheelClampCursorMediaDragAndUserBubbleCollapse() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let longSingleLineCode = "very_long_inline_code_" + String(repeating: "token_segment_", count: 16) + "end"
        let longUserText = (1...26).map { "User line \($0)" }.joined(separator: "\n")
        var upserts: [String] = [
            #"{"id":"u0","position":"50","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"short"}}]}"#,
            #"{"id":"u1","position":"100","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"\#(longUserText.replacingOccurrences(of: "\n", with: "\\n"))"}}]}"#
        ]
        for idx in 2..<14 {
            let pos = idx * 100
            upserts.append(#"{"id":"a\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Here is `\#(longSingleLineCode)` and [web](https://example.com) and [file](src/main.swift)"}}]}"#)
        }
        upserts.append(#"{"id":"a99","position":"9900","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"```mermaid\nflowchart LR\n  A --> B\n```"}}]}"#)
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"UX"}}"#, upserts: upserts, removed: []))

        let viewport = CGSize(width: 480, height: 420)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()

        // Wait briefly for Mermaid preview rasterization so its hit region exists
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        // 1. Scrollbar hidden at rest; becomes visible only on user scroll
        #expect(controller.scrollbarAlpha == 0)
        for stepIdx in 0..<30 {
            canvas.processScrollEvent(deltaX: 0, deltaY: -400, locationPt: CGPoint(x: 240, y: 200), isPrecise: false, phase: [], momentumPhase: [])
            for sub in 0..<4 {
                let t = 100.0 + Double(stepIdx * 4 + sub) * (1.0 / 120.0)
                _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: t)
            }
        }
        #expect(controller.scrollbarAlpha > 0.5)
        for i in 0..<240 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 101.0 + Double(i) * (1.0 / 120.0))
        }
        // MX Master 3 discrete wheel clamp: never overshoots into huge negative blank space above offset 0
        #expect(controller.scroll.offset == 0)

        // Scrollbar fades back out after inactivity timeout
        for i in 0..<200 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 103.0 + Double(i) * (1.0 / 120.0))
        }
        #expect(controller.scrollbarAlpha < 0.05)

        // 2. User bubble expand toggle changes row height ("Show all 26 lines" <-> "Show less")
        controller.isAutoFollow = false
        controller.scroll.snapTo(0)
        let snapTop = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let moreHit = snapTop.scene.hitRegions.first { $0.id == "user-more:u1" }
        #expect(moreHit != nil)
        let hCollapsed = snapTop.scene.hitRegions.first { $0.id == "msg:u1" }?.rectPt.height ?? 0
        controller.handleAction(id: "user-more:u1", pointPt: .zero, modifiers: [], clickCount: 1)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for i in 0..<120 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 105.0 + Double(i) * (1.0 / 120.0))
        }
        let snapExpanded = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let hExpanded = snapExpanded.scene.hitRegions.first { $0.id == "msg:u1" }?.rectPt.height ?? 0
        #expect(hExpanded > hCollapsed + 60)

        // Short user bubble fits tightly instead of occupying 84% column width
        let shortW = snapTop.scene.hitRegions.first { $0.id == "msg:u0" }?.rectPt.width ?? 999
        #expect(shortW < 120)

        // 3. Long single-line inline code wraps cleanly within column and links draw inside viewport
        controller.isAutoFollow = false
        controller.scroll.snapTo(min(controller.scroll.maxOffset, 900))
        let codeLinkRowSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(codeLinkRowSnap.scene.hitRegions.contains { $0.id.hasPrefix("link:") })
        if let msgA2 = codeLinkRowSnap.scene.hitRegions.first(where: { $0.id.hasPrefix("msg:a") }) {
            #expect(msgA2.rectPt.height > 45)
        }

        // 4. Media modal drag vs click: >5pt drag must NOT open modal; <=5pt click opens modal
        var modalOpenCount = 0
        controller.onPresentMediaModal = { items, idx in
            modalOpenCount += 1
            #expect(!items.isEmpty)
            #expect(idx >= 0 && idx < items.count)
        }
        controller.snapToLatest()
        let botSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        if let mmdHit = botSnap.scene.hitRegions.first(where: { $0.id.hasPrefix("mmd-zoom:") }) {
            let p0 = mmdHit.screenCenterPt
            #expect(controller.handlePointerDown(pointPt: p0, clickCount: 1, modifiers: []))
            controller.handlePointerDrag(pointPt: CGPoint(x: p0.x + 20, y: p0.y))
            controller.handlePointerUp(pointPt: CGPoint(x: p0.x + 20, y: p0.y))
            #expect(modalOpenCount == 0)

            #expect(controller.handlePointerDown(pointPt: p0, clickCount: 1, modifiers: []))
            controller.handlePointerUp(pointPt: p0)
            #expect(modalOpenCount == 1)
        }
    }

    @MainActor
    @Test func liveResizeReflowStaysFastAndZeroOverlapAcrossLargeConversation() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let longCode = "internal/service/router/handler_" + String(repeating: "segment_", count: 10) + "v2"
        var upserts: [String] = []
        upserts.reserveCapacity(150)

        for idx in 0..<150 {
            let pos = (idx + 1) * 100
            if idx % 3 == 0 {
                let text = "请检查第 \(idx) 轮对话里的长文本与混合英文对齐情况，确保窗口拖拽 resize 时布局缓存和快速换行工作正常。"
                upserts.append(#"{"id":"m\#(idx)","position":"\#(pos)","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"\#(text)"}}]}"#)
            } else if idx % 10 == 4 {
                let md = "Analysis #\(idx): See [handler](src/handler.swift) and `\(longCode)`.\n\n| Column A | Column B | Notes |\n| :--- | :---: | ---: |\n| item_\(idx) | `val_\(idx)` | Ready for fast table layout caching |\n\n```swift\nlet step\(idx) = \(idx) * 2\n```"
                let escaped = md.replacingOccurrences(of: "\n", with: "\\n")
                upserts.append(#"{"id":"m\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"\#(escaped)"}}]}"#)
            } else {
                let text = "Step \(idx): 针对零卡顿窗口缩放（live resize）做的增量可见窗口重排与 CoreText 段落缓存测试，包含了较长的中文描述与英文标识符 `\(longCode)` 以及更多说明文字来验证折行性能和零重叠布局表现。"
                upserts.append(#"{"id":"m\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"\#(text)"}}]}"#)
            }
        }

        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"ResizePerf"}}"#, upserts: upserts, removed: []))

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 960, height: 520)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        // Anchor mid-conversation so both upward/downward anchor drift and message hit stacking are verified.
        controller.isAutoFollow = false
        controller.scroll.snapTo(controller.scroll.maxOffset * 0.6)
        controller.captureScrollAnchor()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        let widths: [CGFloat] = [
            920, 880, 840, 790, 740, 690, 640, 590, 540, 490, 440, 400,
            380, 420, 470, 520, 580, 630, 680, 730, 780, 820, 860, 840
        ]
        var samplesMs: [Double] = []
        samplesMs.reserveCapacity(widths.count)

        for w in widths {
            controller.captureScrollAnchor()
            canvas.frame = NSRect(origin: .zero, size: CGSize(width: w, height: 520))
            canvas.layoutSubtreeIfNeeded()
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            samplesMs.append(controller.lastSceneBuildMs)

            let msgRects = snap.scene.hitRegions
                .filter { $0.id.hasPrefix("msg:") }
                .sorted { $0.rectPt.minY < $1.rectPt.minY }
            for i in 1..<msgRects.count {
                #expect(msgRects[i].rectPt.minY >= msgRects[i - 1].rectPt.maxY - 0.5)
            }
        }

        let sorted = samplesMs.sorted()
        let medianMs = sorted[sorted.count / 2]
        let meanMs = samplesMs.reduce(0, +) / Double(samplesMs.count)
        #expect(medianMs < 8.0)
        #expect(meanMs < 8.0)
        #expect(controller.maxAnchorDriftPt < 0.5)
    }

    /// A long conversation of mixed rows: multi-line paragraphs, lists with inline code, collapsed work folds and many
    /// short messages, so a tall viewport shows more rows than a fixed window around one row would cover.
    private static func widthDragFixture() -> [String] {
        let longParagraph = "第一段说明：这里描述了配置加载的顺序，包括默认值、环境变量和命令行参数的覆盖关系。The loader reads `config/defaults.toml` first, then applies overrides in order, and reports every key it could not parse."
        let secondParagraph = "第二段补充：如果某个键在两处同时出现，以后读到的为准。This keeps the behaviour predictable when several sources disagree, and the log names the source that won."
        let listBody = "Changes in this step:\n\n- Moved the retry loop into `RetryPolicy.run(_:)` so every caller shares one backoff.\n- 删除了重复的超时处理，统一由调用方传入 `deadline`。\n- Added a test for the empty input case.\n\nNothing else changed."
        let numbered = "Plan:\n\n1. Read the current state from `state.json`.\n2. 比较新旧两份数据，只写回有变化的字段。\n3. Report the number of fields written.\n\nThe second step is the slow one on large files."
        var upserts: [String] = []
        var pos = 1_000
        for turn in 0..<36 {
            let userText: String
            switch turn % 4 {
            case 0: userText = "请看一下这个模块的启动流程，为什么第一次打开会慢？Please also check whether the cache directory is created twice."
            case 1: userText = "Continue."
            case 2: userText = "好的，继续。"
            default: userText = "Looks good."
            }
            upserts.append(#"{"id":"u\#(turn)","position":"\#(pos)","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":\#(Self.jsonStringLiteral(userText))}}]}"#)
            pos += 10
            if turn % 2 == 0 {
                upserts.append(#"{"id":"w\#(turn)","position":"\#(pos)","revision":"1","kind":"work","last_position":"\#(pos + 20)","tool_calls":2,"reasoning":1,"files_changed":1,"added_lines":4,"removed_lines":2}"#)
                upserts.append(#"{"id":"t\#(turn)","position":"\#(pos + 10)","revision":"1","kind":"tool_call","call_id":"c\#(turn)","name":"Read","tool_kind":"read","state":"succeeded","summary":"src/module_\#(turn).swift"}"#)
                upserts.append(#"{"id":"r\#(turn)","position":"\#(pos + 20)","revision":"1","kind":"reasoning","body":{"text":"Checking the order of calls."}}"#)
                pos += 30
            }
            let answer: String
            switch turn % 5 {
            case 0: answer = longParagraph + "\n\n" + secondParagraph
            case 1: answer = listBody
            case 2: answer = "Done."
            case 3: answer = numbered
            default: answer = "Updated `Sources/Loader.swift`; 测试已通过。"
            }
            upserts.append(#"{"id":"a\#(turn)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":\#(Self.jsonStringLiteral(answer))}}]}"#)
            pos += 10
            if turn % 3 == 1 {
                upserts.append(#"{"id":"s\#(turn)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"OK."}}]}"#)
                pos += 10
            }
        }
        return upserts
    }

    /// Problems with the rows on screen: a row placed at a height other than the one it measures at the drawn width,
    /// or a drawn line of a row outside the row's placed rectangle.
    @MainActor
    private static func rowsOnScreenProblems(_ controller: ZeroKitChatController, label: String) -> [String] {
        let probes = controller.rowsOnScreenForTesting()
        if probes.isEmpty { return ["\(label): no rows on screen"] }
        var problems: [String] = []
        for p in probes {
            if abs(p.height - p.freshHeight) > 0.5 {
                problems.append("\(label): \(p.id) placed at \(p.height) pt, measures \(p.freshHeight) pt")
            }
            for r in controller.selectableLineRectsByBlockID[p.id] ?? [] {
                if Float(r.minY) < p.screenTop - 0.5 || Float(r.maxY) > p.screenTop + p.height + 0.5 {
                    problems.append("\(label): \(p.id) draws a line at y \(r.minY)...\(r.maxY) outside its row \(p.screenTop)...\(p.screenTop + p.height)")
                    break
                }
            }
        }
        return problems
    }

    @MainActor
    @Test func widthDragPlacesEveryRowOnScreenAtItsMeasuredHeightAndSettlesWithoutMoving() throws {
        let upserts = Self.widthDragFixture()
        let viewportH: CGFloat = 900
        // Narrowing in 30 pt steps, then widening in 27.5 pt steps (half points included), like a divider drag.
        let widths: [CGFloat] = Array(stride(from: CGFloat(730), through: 520, by: -30)) + Array(stride(from: CGFloat(547.5), through: 760, by: 27.5))

        for position in ["top", "middle", "bottom"] {
            let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
            controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Drag"}}"#, upserts: upserts, removed: []))
            let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 0, width: 760, height: viewportH))
            canvas.controller = controller
            controller.canvasView = canvas
            canvas.layoutSubtreeIfNeeded()
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            controller.finishDeferredMeasurementForTesting()
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            #expect(controller.scroll.maxOffset > Float(viewportH) * 4)

            switch position {
            case "top":
                controller.isAutoFollow = false
                controller.scroll.snapTo(0)
            case "middle":
                controller.isAutoFollow = false
                controller.scroll.snapTo((controller.scroll.maxOffset * 0.5).rounded())
            default:
                controller.snapToLatest()
            }
            controller.captureScrollAnchor()
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            var problems = Self.rowsOnScreenProblems(controller, label: "\(position) at rest")

            for (frame, w) in widths.enumerated() {
                canvas.frame = NSRect(x: 0, y: 0, width: w, height: viewportH)
                canvas.layoutSubtreeIfNeeded()
                _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
                problems += Self.rowsOnScreenProblems(controller, label: "\(position) frame \(frame) width \(w)")
            }

            // The drag ends: the rows off screen get measured; nothing on screen may move.
            let beforeEnd = Dictionary(uniqueKeysWithValues: controller.rowsOnScreenForTesting().map { ($0.id, $0.screenTop) })
            controller.finishDeferredMeasurementForTesting()
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            problems += Self.rowsOnScreenProblems(controller, label: "\(position) after the drag")
            let afterEnd = Dictionary(uniqueKeysWithValues: controller.rowsOnScreenForTesting().map { ($0.id, $0.screenTop) })
            for (id, y) in beforeEnd.sorted(by: { $0.value < $1.value }) {
                if let y2 = afterEnd[id] {
                    if abs(y2 - y) > 0.5 { problems.append("\(position) after the drag: \(id) moved from y \(y) to \(y2)") }
                } else {
                    problems.append("\(position) after the drag: \(id) left the screen")
                }
            }

            #expect(problems.isEmpty, "\(problems.count) problems, first ones:\n\(problems.prefix(12).joined(separator: "\n"))")
        }
    }

    @MainActor
    @Test func loadEarlierAndLiveStreamingPreserveMomentumAndScaleLinearlyOnLongTimeline() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        var initialUpserts: [String] = []
        initialUpserts.reserveCapacity(600)

        var posCounter = 100_000
        for g in 0..<120 {
            let workStart = posCounter
            let workEnd = workStart + 30
            initialUpserts.append(#"{"id":"w:\#(g)","position":"\#(workStart)","revision":"1","kind":"work","last_position":"\#(workEnd)","tool_calls":2,"reasoning":1,"files_changed":1,"added_lines":2,"removed_lines":1}"#)
            initialUpserts.append(#"{"id":"t1:\#(g)","position":"\#(workStart + 10)","revision":"1","kind":"tool_call","call_id":"c1_\#(g)","name":"Read","tool_kind":"read","state":"succeeded","summary":"src/file_\#(g).swift"}"#)
            initialUpserts.append(#"{"id":"r1:\#(g)","position":"\#(workStart + 20)","revision":"1","kind":"reasoning","body":{"text":"Reasoning step \#(g)"}}"#)
            initialUpserts.append(#"{"id":"t2:\#(g)","position":"\#(workEnd)","revision":"1","kind":"tool_call","call_id":"c2_\#(g)","name":"Edit","tool_kind":"edit","state":"succeeded","summary":"src/file_\#(g).swift"}"#)
            initialUpserts.append(#"{"id":"m:\#(g)","position":"\#(workEnd + 10)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Group \#(g) completed cleanly with cached wrapping and fast two-pointer visibleRows."}}]}"#)
            posCounter += 100
        }
        let tailPos = posCounter + 100
        initialUpserts.append(#"{"id":"tail","position":"\#(tailPos)","revision":"1","kind":"assistant_message","streaming":true,"blocks":[{"type":"text","body":{"text":"Initial streaming response chunk."}}]}"#)

        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"LongTimeline"},"has_more":true}"#, upserts: initialUpserts, removed: []))

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 720, height: 500)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        // Scroll mid-way with active upward momentum and trigger loadEarlier prepending 80 items above.
        controller.isAutoFollow = false
        controller.scroll.snapTo(600)
        controller.scroll.velocity = -1400
        controller.captureScrollAnchor()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        var earlierUpserts: [String] = []
        earlierUpserts.reserveCapacity(80)
        for i in 0..<80 {
            let p = (i + 1) * 500
            earlierUpserts.append(#"{"id":"old:\#(i)","position":"\#(p)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Historical turn \#(i) prepended above current scroll anchor during upward momentum."}}]}"#)
        }
        controller.applyPush(.apply(headerJSON: #"{"has_more":true}"#, upserts: earlierUpserts, removed: []))
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        #expect(controller.scroll.velocity < -1200)
        #expect(controller.maxAnchorDriftPt < 0.5)

        // Stream 10 deltas into the tail assistant message and measure total apply + scene build time.
        var streamTimesMs: [Double] = []
        for s in 2...11 {
            let t0 = CACurrentMediaTime()
            let text = String(repeating: "Streaming delta token batch #\(s) with `inline_code_symbol`. ", count: 3)
            controller.applyPush(.apply(
                headerJSON: "{}",
                upserts: [#"{"id":"tail","position":"\#(tailPos)","revision":"\#(s)","kind":"assistant_message","streaming":true,"blocks":[{"type":"text","body":{"text":"\#(text)"}}]}"#],
                removed: []
            ))
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            let dtMs = (CACurrentMediaTime() - t0) * 1000.0
            streamTimesMs.append(dtMs)
        }

        let avgStreamMs = streamTimesMs.reduce(0, +) / Double(streamTimesMs.count)
        #expect(avgStreamMs < 8.0)
        #expect(controller.scroll.velocity < -1200)
    }

    @MainActor
    @Test func userBubbleMixedCJKAndLatinNeverWrapsOutsideBubbleAcrossWidths() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let msg1 = "卡顿的原因你找到了吗？是不是还是zerokit实时更新的性能问题？貌似长会话在往上滚动触发加载的时候也会卡顿"
        let msg2 = "我发现当前 pane w11:tF:p1X 现在如果我 resize pane 或者 window 的时候会变得非常卡"
        var mdLines = ["### Bubble Title Check", "- list item with inline `code_token_here`"]
        for i in 3...24 {
            mdLines.append("Line \(i) in markdown user bubble.")
        }
        let msg3 = mdLines.joined(separator: "\n").replacingOccurrences(of: "\n", with: "\\n")

        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"BubbleWrap"}}"#, upserts: [
            #"{"id":"u_cjk_latin","position":"100","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"\#(msg1)"}}]}"#,
            #"{"id":"u_herdr","position":"200","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"\#(msg2)"}}]}"#,
            #"{"id":"u_markdown","position":"300","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"\#(msg3)"}}]}"#
        ], removed: []))

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 980, height: 680)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.isAutoFollow = false
        controller.scroll.snapTo(0)

        let wideSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        if let bubble1 = wideSnap.scene.hitRegions.first(where: { $0.id == "msg:u_cjk_latin" }) {
            let lines1 = controller.selectableLineRectsByBlockID["u_cjk_latin"] ?? []
            #expect(lines1.count == 1)
            #expect(bubble1.rectPt.height < 52)
        } else {
            Issue.record("Missing u_cjk_latin hit region")
        }

        // Expand u_markdown as well so both collapsed previewBlocks and expanded Markdown blocks are checked.
        _ = controller.timeline.toggleItemExpanded("u_markdown")
        for width in stride(from: 340.0, through: 980.0, by: 37.3) {
            canvas.frame = NSRect(origin: .zero, size: CGSize(width: width, height: 680))
            canvas.layoutSubtreeIfNeeded()
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            for id in ["u_cjk_latin", "u_herdr", "u_markdown"] {
                guard let bubble = snap.scene.hitRegions.first(where: { $0.id == "msg:\(id)" }) else {
                    Issue.record("Missing msg:\(id) at width \(width)")
                    continue
                }
                let lineRects = controller.selectableLineRectsByBlockID[id] ?? []
                #expect(!lineRects.isEmpty)
                for lr in lineRects {
                    #expect(lr.minY >= bubble.rectPt.minY + 4)
                    #expect(lr.maxY <= bubble.rectPt.maxY - 4)
                }
            }
        }
    }

    @Test func commandCatalogRanksSlashCommandsWarnsBehaviorsAndResolvesModelEfforts() {
        let json = """
        {
          "commands": [
            {"text": "/context", "description": "Inspect token breakdown", "origin": "builtin"},
            {"text": "/compact", "description": "Summarize history", "argument_hint": "[focus]", "origin": "builtin"},
            {"text": "/new", "description": "Start a new session", "origin": "builtin", "behavior": "session_change"},
            {"text": "/review", "description": "Run code review skill", "origin": "user", "behavior": "terminal_answer"},
            {"text": "/model", "description": "Pick a model", "argument_hint": "<id>", "origin": "builtin", "behavior": "picker"}
          ],
          "settings": [
            {
              "category": "model",
              "switch": "command",
              "scope": "default",
              "options": [
                {"value": "model-fast", "label": "Fast Model", "efforts": ["low", "medium"]},
                {"value": "router/pro", "label": "Pro Model", "efforts": ["medium", "high"]}
              ]
            },
            {
              "category": "effort",
              "switch": "command",
              "options": [
                {"value": "low", "label": "Low"},
                {"value": "medium", "label": "Medium"},
                {"value": "high", "label": "High"}
              ]
            }
          ]
        }
        """

        let catalog = ZeroKitCommandCatalog.parse(json)
        #expect(catalog != nil)
        guard let catalog else { return }

        let matches = catalog.slashMatches(for: "/co", closedFor: nil) ?? []
        #expect(matches.map(\.item.text) == ["/context", "/compact"])
        #expect(ZeroKitCommandCatalog.insertion(for: matches[0].item) == "/context")
        #expect(ZeroKitCommandCatalog.insertion(for: matches[1].item) == "/compact ")
        #expect(catalog.slashMatches(for: "/co", closedFor: "/co") == nil)

        let wSession = catalog.warning(for: "/new", agentName: "Codex")
        #expect(wSession?.kind == "session" && wSession?.needsTerminal == false)
        let wPickerNoArg = catalog.warning(for: "/model", agentName: "Codex")
        #expect(wPickerNoArg?.kind == "picker" && wPickerNoArg?.needsTerminal == true)
        #expect(catalog.warning(for: "/model model-fast", agentName: "Codex") == nil)

        var header = ZeroKitChatTimeline.HeaderState()
        header.infoSettings = [
            .init(category: "model", value: "model-fast", label: "Fast", fromLive: false),
            .init(category: "effort", value: "low", label: "Low", fromLive: false)
        ]
        header.liveSettings = [
            .init(category: "model", value: "pro", label: "Pro", fromLive: true)
        ]
        let modelChip = catalog.resolvedChip(category: "model", header: header)
        #expect(modelChip?.value == "router/pro")
        #expect(modelChip?.label == "Pro Model")
        #expect(modelChip?.fromLive == true)

        #expect(catalog.effortAfter(newModel: "router/pro", currentEffort: "low") == "medium")
        #expect(catalog.effortAfter(newModel: "router/pro", currentEffort: "high") == nil)
        #expect(ZeroKitCommandCatalog.filterOptions(catalog.settingDefinition(for: "model")?.options ?? [], query: "pro").count == 1)

        let mention = ZeroKitMentionCompleter.activeMentionRange(in: "Check @src/Cha", cursorUTF16: 14)
        #expect(mention?.token == "src/Cha")
        #expect(ZeroKitMentionCompleter.activeMentionRange(in: "user@example.com", cursorUTF16: 16) == nil)
    }

    @MainActor
    @Test func interactiveOutboxUserAttachmentsAndReadingPositionRoundTrip() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        var upserts: [String] = []
        for idx in 0..<18 {
            let pos = (idx + 1) * 100
            if idx == 17 {
                upserts.append(#"{"id":"u17","position":"\#(pos)","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Inspect this spec"}},{"type":"file","name":"design.md","path":"docs/design.md"}]}"#)
            } else {
                upserts.append(#"{"id":"a\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Message line \#(idx) with enough height for scroll anchor testing."}}]}"#)
            }
        }
        let header = #"{"capabilities":{"available":["prompt.submit","agent.steer","agent.edit_queued"],"unavailable":{}},"info":{"title":"Parity"}}"#
        controller.applyPush(.apply(headerJSON: header, upserts: upserts, removed: []))
        controller.applyPush(.outbox([
            OutboxEntryValue(commandId: "cmd-q", kind: "prompt.submit", text: "queued follow-up", receipt: "delivered", queue: "queued"),
            OutboxEntryValue(commandId: "cmd-r", kind: "prompt.submit", text: "refused prompt", receipt: "refused", reason: "draft_present", overridable: true),
            OutboxEntryValue(commandId: "cmd-u", kind: "prompt.submit", text: "lost delivery", receipt: "delivered", unconfirmed: "source_lost")
        ]))

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 720, height: 480)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.snapToLatest()
        let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        let ids = Set(snap.scene.hitRegions.map(\.id))
        #expect(ids.contains("user-att:u17:0"))
        #expect(ids.contains("outbox-steer:cmd-q"))
        #expect(ids.contains("outbox-edit:cmd-q"))
        #expect(ids.contains("outbox-edit:cmd-r"))
        #expect(ids.contains("outbox-anyway:cmd-r"))
        #expect(ids.contains("outbox-dismiss:cmd-r"))
        #expect(ids.contains("outbox-retry:cmd-u"))
        #expect(ids.contains("outbox-dismiss:cmd-u"))

        let encoded = ZeroKitChatController.SavedReadingPosition.encode(following: false, anchorKey: "a6", anchorOff: 18)
        let decoded = ZeroKitChatController.SavedReadingPosition.decode(encoded)
        #expect(decoded?.following == false)
        #expect(decoded?.anchorKey == "a6")
        #expect(decoded?.anchorOff == 18)
        #expect(ZeroKitChatController.SavedReadingPosition.decode("{\"following\":true}")?.following == true)
    }

    @MainActor
    @Test func subagentTargetResolutionAndOpenHitRegion() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let header = """
        {"info":{"title":"Subagents"},"live":{"tasks":[{"id":"task-1","title":"Audit index","state":"running","child_conversation":"conv-child-1","launched_by":"tc-sub"}]}}
        """
        let upserts = [
            #"{"id":"tc-sub","position":"100","revision":"1","kind":"tool_call","head":true,"call_id":"call-sub","name":"Agent","state":"running","summary":"Audit index","display":{"type":"task","task_id":"task-1","description":"Audit index"}}"#,
            #"{"id":"tn-2","position":"200","revision":"1","kind":"task_notice","title":"Verify build","state":"completed","child_conversation":"conv-child-2"}"#
        ]
        controller.applyPush(.apply(headerJSON: header, upserts: upserts, removed: []))

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 760, height: 480)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.snapToLatest()
        let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        let ids = Set(snap.scene.hitRegions.map(\.id))
        #expect(ids.contains("subagent:tc-sub"))
        #expect(ids.contains("subagent:tn-2"))

        var openedId: String?
        var openedTitle: String?
        controller.onOpenSubagent = { cid, title in
            openedId = cid
            openedTitle = title
        }
        controller.handleAction(id: "subagent:tc-sub", pointPt: .zero, modifiers: [], clickCount: 1)
        #expect(openedId == "conv-child-1")
        #expect(openedTitle?.contains("Audit index") == true)
    }

    @MainActor
    @Test func richPendingRequestParsesTakesTextAndMultiQuestionAnswers() async throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let header = """
        {"capabilities":{"available":["request.answer"],"unavailable":{}},"live":{"requests":[{"id":"req-text","kind":"permission","title":"Run migration","subject":{"command":"alembic upgrade head","cwd":"/srv","diff":"--- a/db.py\\n+++ b/db.py\\n@@ -1 +1 @@\\n-v1\\n+v2"},"types_text":true,"options":[{"id":"allow","label":"Allow","kind":"allow_once"},{"id":"feedback","label":"Tell agent instead","takes_text":true}]},{"id":"req-multi","kind":"question","title":"Clarify rollout","answer_by":"questions","options":[{"id":"submit","label":"Submit"}],"questions":[{"id":"q1","header":"Region","text":"Which regions?","multi_select":true,"allows_text":true,"options":[{"id":"us","label":"US-East"},{"id":"eu","label":"EU-West"}]},{"id":"q2","header":"Secret","text":"Token mode","multi_select":false,"allows_text":false,"secret_unknown":true,"options":[{"id":"env","label":"From env"}]}]}]}}
        """
        let upserts = [
            #"{"id":"a0","position":"100","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Preparing migration."}}]}"#
        ]
        controller.applyPush(.apply(headerJSON: header, upserts: upserts, removed: []))

        #expect(controller.timeline.header.capabilities.canAnswerRequest == true)
        #expect(controller.timeline.header.requests.count == 2)

        let req1 = controller.timeline.header.requests[0]
        #expect(req1.command == "alembic upgrade head")
        #expect(req1.cwd == "/srv")
        #expect(req1.diffLines.count == 5)
        #expect(req1.typesText == true)
        #expect(req1.options.count == 2)
        #expect(req1.options[1].takesText == true)

        let req2 = controller.timeline.header.requests[1]
        #expect(req2.answerBy == "questions")
        #expect(req2.questions.count == 2)
        #expect(req2.questions[0].multiSelect == true)
        #expect(req2.questions[0].allowsText == true)
        #expect(req2.questions[1].secretUnknown == true)

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 720, height: 480)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()

        // In the conversation each request is one card: a press brings its folded form back; its options are
        // answered in the dock, through the requests' model.
        controller.showsRequestsInNativeDock = false
        let canvasDockSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let inline = Set(canvasDockSnap.scene.hitRegions.map(\.id))
        #expect(inline.contains("req-card:req-text") && inline.contains("req-card:req-multi"))
        #expect(!inline.contains { $0.hasPrefix("req-opt:") }, "no option buttons on the card")
        controller.requests.collapsed = true
        controller.handleAction(id: "req-card:req-text", pointPt: .zero, modifiers: [], clickCount: 1)
        #expect(controller.requests.collapsed == false)
        var sent: [ZeroKitRequestForm.Answer] = []
        controller.requests.send = { a in sent.append(a); return ("accepted", nil, nil, nil) }
        let dockReq = try #require(controller.requests.pending.first { $0.id == "req-text" })
        var draft = controller.requests.draft("req-text")
        await controller.requests.perform(ZeroKitRequestForm.press(dockReq, dockReq.options[0], &draft))
        #expect(sent == [ZeroKitRequestForm.Answer(requestId: "req-text", optionId: "allow")])

        controller.showsRequestsInNativeDock = true
        let nativeDockSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(!nativeDockSnap.scene.hitRegions.contains { $0.id.hasPrefix("req-card:") })
    }

    @MainActor
    @Test func findInConversationCountsStepsScrollsAndHighlightsMatches() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        var upserts: [String] = []
        for idx in 0..<24 {
            let pos = (idx + 1) * 100
            let body: String
            if idx == 2 {
                body = "First match needleToken and second match needleToken in early message \(idx)."
            } else if idx == 12 || idx == 21 {
                body = "Middle or late match needleToken inside message \(idx)."
            } else {
                body = "Filler message \(idx) with multiple lines of text to create scrollable height across the transcript viewport.\nSecond line for spacing \(idx)."
            }
            upserts.append(#"{"id":"a\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":\#(Self.jsonStringLiteral(body))}}]}"#)
        }
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Search"}}"#, upserts: upserts, removed: []))

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 720, height: 360)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        controller.snapToLatest()
        let bottomOffset = controller.scroll.offset
        #expect(bottomOffset > 50)

        var lastCount: (current: Int, total: Int) = (-1, -1)
        var findOpened = 0
        var findDismissed = 0
        controller.onSearchStateChanged = { cur, total in lastCount = (cur, total) }
        controller.onRequestFindBar = { findOpened += 1 }
        controller.onDismissFindBar = { findDismissed += 1 }

        controller.updateSearchQuery("needleToken", jumpToFirst: true)
        #expect(lastCount.current == 1)
        #expect(lastCount.total == 4)

        controller.stepSearchMatch(delta: 1)
        #expect(lastCount.current == 2)
        #expect(lastCount.total == 4)

        controller.stepSearchMatch(delta: 1)
        #expect(lastCount.current == 3)
        #expect(lastCount.total == 4)
        let midOffset = controller.scroll.offset
        #expect(midOffset < bottomOffset)

        controller.stepSearchMatch(delta: -1)
        #expect(lastCount.current == 2)

        #expect(controller.handleKeyDown(KeyEvent(keyCode: 3, characters: "f", charactersIgnoringModifiers: "f", modifiers: .command)))
        #expect(findOpened == 1)

        #expect(controller.handleKeyDown(KeyEvent(keyCode: 5, characters: "g", charactersIgnoringModifiers: "g", modifiers: .command)))
        #expect(lastCount.current == 3)

        #expect(controller.handleKeyDown(KeyEvent(keyCode: 53, characters: "\u{1b}", charactersIgnoringModifiers: "\u{1b}", modifiers: [])))
        #expect(findDismissed == 1)
    }

    @MainActor
    @Test func markdownCopyReconstructionAndLongCodeBlockCollapse() throws {
        let blocks = ZeroKitMarkdown.parse("## Heading\n\nUse **bold** and [docs](https://example.com).\n\n- [x] shipped")
        let md = blocks.map(\.markdownText).joined(separator: "\n\n")
        #expect(md.contains("## Heading"))
        #expect(md.contains("**bold**"))
        #expect(md.contains("[docs](https://example.com)"))
        #expect(md.contains("- [x] shipped"))

        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let codeLines = (1...40).map { "let line\($0) = \($0)" }.joined(separator: "\n")
        let upserts = [
            #"{"id":"a0","position":"100","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":\#(Self.jsonStringLiteral("## Heading\n\nUse **bold** text."))}}]}"#,
            #"{"id":"a1","position":"200","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":\#(Self.jsonStringLiteral("```swift\n\(codeLines)\n```"))}}]}"#
        ]
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Code & Copy"}}"#, upserts: upserts, removed: []))

        let viewport = CGSize(width: 760, height: 600)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.scroll.snapTo(0)

        let collapsedSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let toggleHit = collapsedSnap.scene.hitRegions.first { $0.id.hasPrefix("code-more:") }
        #expect(toggleHit != nil)
        #expect(toggleHit?.label == "Show all 40 lines")
        let collapsedHeight = collapsedSnap.scene.hitRegions.first { $0.id == "msg:a1" }?.rectPt.height ?? 0

        // Copy Code button still copies all 40 lines while collapsed
        let copyHit = collapsedSnap.scene.hitRegions.first { $0.label == "Copy code" }
        #expect(copyHit != nil)
        if let copyId = copyHit?.id {
            controller.handleAction(id: copyId, pointPt: .zero, modifiers: [], clickCount: 1)
            let copiedCode = NSPasteboard.yahui.string(forType: .string) ?? ""
            #expect(copiedCode.contains("let line1 = 1"))
            #expect(copiedCode.contains("let line40 = 40"))
        }

        // Toggle expand reveals full code block height
        if let toggleId = toggleHit?.id {
            controller.handleAction(id: toggleId, pointPt: .zero, modifiers: [], clickCount: 1)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            for i in 0..<120 {
                _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 200.0 + Double(i) * (1.0 / 120.0))
            }
            let expandedSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            let expandedHeight = expandedSnap.scene.hitRegions.first { $0.id == "msg:a1" }?.rectPt.height ?? 0
            #expect(expandedHeight > collapsedHeight + 120)
            #expect(expandedSnap.scene.hitRegions.first { $0.id == toggleId }?.label == "Show less")
        }

        // Selecting message a0 copies Markdown by default and Plain Text on explicit plain copy
        controller.scroll.snapTo(0)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let linesA0 = controller.selectableLineRectsByBlockID["a0"] ?? []
        #expect(!linesA0.isEmpty)
        if let first = linesA0.first, let last = linesA0.last {
            let startPt = CGPoint(x: first.minX + 1, y: first.midY)
            let endPt = CGPoint(x: last.maxX - 1, y: last.midY)
            #expect(controller.handlePointerDown(pointPt: startPt, clickCount: 1, modifiers: []))
            controller.handlePointerDrag(pointPt: endPt)
            controller.handlePointerUp(pointPt: endPt)
            #expect(controller.textSelection.hasSelection)

            controller.textSelection.anchor = TextSelectionAnchor(blockIndex: 0, utf16Offset: 0)
            controller.textSelection.head = TextSelectionAnchor(blockIndex: 0, utf16Offset: 999)
            #expect(controller.copyReadOnlySelection())
            let mdCopied = NSPasteboard.yahui.string(forType: .string) ?? ""
            #expect(mdCopied.contains("## Heading"))
            #expect(mdCopied.contains("**bold**"))

            #expect(controller.copySelectionAsPlainText())
            let plainCopied = NSPasteboard.yahui.string(forType: .string) ?? ""
            #expect(!plainCopied.contains("## "))
            #expect(!plainCopied.contains("**"))
            #expect(plainCopied.contains("Heading"))
        }
    }

    @MainActor
    @Test func workFoldGroupsThinkingPreservesToolInputCopyAndScrollsLongToolOutput() throws {
        _ = NSApplication.shared  // the scroll handler reads `NSApp.currentEvent`
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let longOut = (1...60).map { "output line \($0) from shell tool" }.joined(separator: "\n")
        var upserts: [String] = []
        // Enough messages above the work for the conversation to scroll well past the view once both calls are open.
        for idx in 0..<18 {
            let pos = (idx + 1) * 20
            upserts.append(#"{"id":"pre\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Prior assistant message \#(idx) creating outer scroll height."}}]}"#)
        }
        upserts.append(contentsOf: [
            #"{"id":"w:r1","position":"500","revision":"1","turn_id":"t1","kind":"work","last_position":"530","tool_calls":2,"reasoning":1}"#,
            #"{"id":"r1","position":"500","revision":"1","turn_id":"t1","kind":"reasoning","subject":"Planning rollout","body":{"text":"Inspecting steps before calling tools."}}"#,
            #"{"id":"tc1","position":"510","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"call-1","name":"update_steps","state":"succeeded","summary":"update steps","input":{"text":"{\"steps\":[{\"status\":\"done\",\"title\":\"Stage bundle\"}]}"},"output":{"text":"OK"}}"#,
            #"{"id":"tc2","position":"520","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"call-2","name":"run_command","tool_kind":"execute","state":"succeeded","display":{"type":"shell","command":"echo hello && ls -la","exit_code":0},"output":{"text":\#(Self.jsonStringLiteral(longOut))}}"#
        ])
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Tools"}}"#, upserts: upserts, removed: []))

        // Equal-position reasoning stays inside w:r1 when collapsed (never floats above tools).
        let collapsedIds = controller.timeline.visibleRows().map(\.id)
        #expect(collapsedIds.contains("w:r1"))
        #expect(!collapsedIds.contains("r1"))
        #expect(!collapsedIds.contains("tc1"))

        let viewport = CGSize(width: 820, height: 900)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        // Expand work fold -> verifies smooth unroll + r1 placed INSIDE w:r1 before tc1, tc2.
        controller.handleAction(id: "work:w:r1", pointPt: .zero, modifiers: [], clickCount: 1)
        let expandedRows = controller.timeline.visibleRows()
        let suffixIds = Array(expandedRows.suffix(4).map(\.id))
        #expect(suffixIds == ["w:r1", "r1", "tc1", "tc2"])
        #expect(expandedRows.suffix(3).map(\.indented) == [true, true, true])

        let snapAnimating = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let tc1InitialH = snapAnimating.scene.hitRegions.first { $0.id == "tool:tc1" }?.rectPt.height ?? 0
        #expect(tc1InitialH <= 26.5)

        // Expand both tool calls and settle animations
        controller.handleAction(id: "tool:tc1", pointPt: .zero, modifiers: [], clickCount: 1)
        controller.handleAction(id: "tool:tc2", pointPt: .zero, modifiers: [], clickCount: 1)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for i in 0..<120 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 10.0 + Double(i) * (1.0 / 120.0))
        }
        controller.snapToLatest()
        let outerBefore = controller.scroll.offset
        #expect(outerBefore > 50)

        let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let hitIDs = Set(snap.scene.hitRegions.map(\.id))
        #expect(hitIDs.contains("copy:tool:tc1:in"))
        #expect(hitIDs.contains("copy:tool:tc1:out"))
        #expect(hitIDs.contains("copy:tool:tc2:cmd"))

        controller.handleAction(id: "copy:tool:tc1:in", pointPt: .zero, modifiers: [], clickCount: 1)
        let copiedIn = NSPasteboard.yahui.string(forType: .string) ?? ""
        #expect(copiedIn.contains("\"steps\""))
        #expect(copiedIn.contains("\"Stage bundle\""))

        controller.handleAction(id: "copy:tool:tc2:cmd", pointPt: .zero, modifiers: [], clickCount: 1)
        #expect(NSPasteboard.yahui.string(forType: .string) == "echo hello && ls -la")

        // Nested vertical scroll inside tc2's long terminal output scrolls box without scrolling outer timeline.
        let termZone = controller.nestedVerticalZones.first { $0.id == "tool-scroll:tc2:term" }
        #expect(termZone != nil)
        #expect((termZone?.maxOffsetY ?? 0) > 50)
        if let tz = termZone {
            controller.setPointerLocationForTesting(CGPoint(x: tz.rectPt.midX, y: tz.rectPt.midY))
            controller.handleVerticalScroll(deltaY: 60, isPrecise: true, began: true, ended: false, viewportPt: viewport)
            controller.handleVerticalScroll(deltaY: 0, isPrecise: true, began: false, ended: true, viewportPt: viewport)
            #expect((controller.nestedVerticalOffsets["tool-scroll:tc2:term"] ?? 0) > 40)
            #expect(controller.scroll.offset == outerBefore)
        }
    }

    @MainActor
    @Test func topMomentumOverscrollSettlesWithoutBouncingAndMessageFooterSettingsRender() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        var upserts: [String] = []
        for idx in 0..<18 {
            let pos = (idx + 1) * 100
            upserts.append(#"{"id":"u\#(idx)","position":"\#(pos)","revision":"1","created_at":"2026-12-21T15:30:00Z","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Message \#(idx) with enough height for top edge momentum testing."}}]}"#)
        }
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Edge & Footer"}}"#, upserts: upserts, removed: []))

        let viewport = CGSize(width: 720, height: 420)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        // 1. Direct pull at top followed by momentum tail settles quickly without re-bouncing into negative offsets.
        controller.isAutoFollow = false
        controller.scroll.snapTo(0)
        canvas.processScrollEvent(deltaX: 0, deltaY: -40, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: .began, momentumPhase: [])
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: .ended, momentumPhase: [])
        let minAfterRelease = controller.scroll.offset
        #expect(minAfterRelease < 0)

        for i in 0..<25 {
            canvas.processScrollEvent(deltaX: 0, deltaY: -35, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: [], momentumPhase: .changed)
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 20.0 + Double(i) * (1.0 / 120.0))
            // Momentum tail must NEVER push offset further negative past minAfterRelease
            #expect(controller.scroll.offset >= minAfterRelease - 0.5)
        }
        for i in 25..<80 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 20.0 + Double(i) * (1.0 / 120.0))
        }
        #expect(abs(controller.scroll.offset) < 0.25)

        // 2. Enabling showMessageTimes & showCopyFinal increases row height and renders working copy button.
        let baseSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let baseH = baseSnap.scene.hitRegions.first { $0.id == "msg:u0" }?.rectPt.height ?? 0
        #expect(!baseSnap.scene.hitRegions.contains { $0.id == "copy:ans:u0" })

        controller.showMessageTimes = true
        controller.showCopyFinal = true
        let footerSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let footerH = footerSnap.scene.hitRegions.first { $0.id == "msg:u0" }?.rectPt.height ?? 0
        #expect(footerH > baseH + 10)
        #expect(footerSnap.scene.hitRegions.contains { $0.id == "copy:ans:u0" })

        controller.handleAction(id: "copy:ans:u0", pointPt: .zero, modifiers: [], clickCount: 1)
        #expect((NSPasteboard.yahui.string(forType: .string) ?? "").contains("Message 0"))
    }

    /// Settings › Appearance › Show frame rate: off by default, and off draws no badge (none of its
    /// glyphs, its plate or its shadow); on draws "ZeroKit Metal · N Hz" on the next frame.
    @MainActor
    @Test func frameRateBadgeIsDrawnOnlyWhileShown() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Rate"}}"#, upserts: [
            #"{"id":"a1","position":"100","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"A short answer."}}]}"#
        ], removed: []))
        let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 0, width: 640, height: 400))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        #expect(!controller.showFrameRate, "off by default")

        let off = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        controller.showFrameRate = true
        let on = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        controller.showFrameRate = false
        let offAgain = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        // "ZeroKitMetal·Hz" and at least one digit.
        #expect(on.scene.totalGlyphQuads - off.scene.totalGlyphQuads >= 16)
        #expect(on.scene.totalUIInstances > off.scene.totalUIInstances)
        #expect(offAgain.scene.totalGlyphQuads == off.scene.totalGlyphQuads)
        #expect(offAgain.scene.totalUIInstances == off.scene.totalUIInstances)
    }

    @MainActor
    @Test func headToWholeUpgradeUpdatesExpandedHeightAndTheEndStaysInViewAtTheBottom() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        var upserts: [String] = []
        for idx in 0..<16 {
            let pos = (idx + 1) * 100
            upserts.append(#"{"id":"m\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Message \#(idx) padding to make transcript scrollable before read_file."}}]}"#)
        }
        upserts.append(#"{"id":"rf1","position":"2000","revision":"1","head":true,"kind":"tool_call","call_id":"call-rf1","name":"read_file","tool_kind":"read","state":"succeeded","summary":"src/main.swift","display":{"type":"read","path":"src/main.swift"},"duration_ms":120}"#)
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"HeadToWhole"}}"#, upserts: upserts, removed: []))

        let viewport = CGSize(width: 780, height: 480)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        controller.snapToLatest()
        #expect(controller.isAutoFollow == true)

        let snapBefore = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let headerBefore = snapBefore.scene.hitRegions.first { $0.id == "tool:rf1" }
        #expect(headerBefore != nil)
        let beforeMinY = headerBefore?.rectPt.minY ?? 0
        let endBefore = try #require(controller.rowGroupReadingForTesting("rf1")).bottom

        // Opened at the end (head: true): the view moves with the growth, so the row's bottom stays at the end, over
        // the message box, the header rises by the growth, and the conversation follows its end at rest.
        controller.handleAction(id: "tool:rf1", pointPt: .zero, modifiers: [], clickCount: 1)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for i in 0..<60 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 30.0 + Double(i) * (1.0 / 120.0))
        }
        let snapHeadOpen = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let headerHeadOpen = snapHeadOpen.scene.hitRegions.first { $0.id == "tool:rf1" }
        let headOpenEnd = try #require(controller.rowGroupReadingForTesting("rf1"))
        #expect(abs(headOpenEnd.bottom - endBefore) < 1.0, "the end at \(headOpenEnd.bottom), before \(endBefore)")
        #expect((headerHeadOpen?.rectPt.minY ?? 0) < beforeMinY - 1, "the header rose: \(beforeMinY) → \(headerHeadOpen?.rectPt.minY ?? 0)")
        #expect(controller.isAutoFollow)
        let headOpenHeight = try #require(controller.rowsOnScreenForTesting().first { $0.id == "rf1" }).height

        // Upgrade rf1 from head:true -> head:false with the SAME revision "1" and full 25-line output (no resize!)
        let fileBody = (1...25).map { "  \($0)\tlet line_\($0) = \($0)" }.joined(separator: "\n")
        let wholeItem = #"{"id":"rf1","position":"2000","revision":"1","head":false,"kind":"tool_call","call_id":"call-rf1","name":"read_file","tool_kind":"read","state":"succeeded","summary":"src/main.swift","display":{"type":"read","path":"src/main.swift","start_line":1,"end_line":25,"total_lines":25},"output":{"text":\#(Self.jsonStringLiteral(fileBody))},"duration_ms":120}"#
        controller.applyPush(.apply(headerJSON: "", upserts: [wholeItem], removed: []))
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for i in 60..<180 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 30.0 + Double(i) * (1.0 / 120.0))
        }

        // The whole item grows the open row while the conversation follows its end: the end stays in view.
        let snapWholeOpen = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let headerWholeOpen = snapWholeOpen.scene.hitRegions.first { $0.id == "tool:rf1" }
        let wholeOpenEnd = try #require(controller.rowGroupReadingForTesting("rf1"))
        #expect(abs(wholeOpenEnd.bottom - endBefore) < 1.0, "the end at \(wholeOpenEnd.bottom), before \(endBefore)")
        #expect((headerWholeOpen?.rectPt.minY ?? 0) < (headerHeadOpen?.rectPt.minY ?? 0) - 1)
        #expect(controller.isAutoFollow)
        let rf1RowIdx = controller.timeline.visibleRows().firstIndex { $0.id == "rf1" }
        #expect(rf1RowIdx != nil)
        // The opened row takes the whole item's height; the read's lines scroll inside its box.
        let wholeOpen = try #require(controller.rowsOnScreenForTesting().first { $0.id == "rf1" })
        #expect(abs(wholeOpen.height - wholeOpen.freshHeight) < 0.5, "laid out at \(wholeOpen.height), measures \(wholeOpen.freshHeight)")
        #expect(wholeOpen.height > headOpenHeight + 200, "the row grows by the read: \(headOpenHeight) → \(wholeOpen.height)")
        #expect(controller.nestedVerticalZones.contains { $0.id == "tool-scroll:rf1:view" && $0.maxOffsetY > 100 })

        // Collapse at the exact same cursor position -> header stays pinned
        controller.handleAction(id: "tool:rf1", pointPt: .zero, modifiers: [], clickCount: 1)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for i in 180..<300 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 30.0 + Double(i) * (1.0 / 120.0))
        }
        let snapCollapsed = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let headerCollapsed = snapCollapsed.scene.hitRegions.first { $0.id == "tool:rf1" }
        #expect(abs((headerCollapsed?.rectPt.minY ?? 0) - beforeMinY) < 1.0)
        #expect(!controller.nestedVerticalZones.contains { $0.id == "tool-scroll:rf1:view" })
    }

    @MainActor
    @Test func zeroDeadZoneSubpixelScrollAndSmoothWheelInterpolation() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        var upserts: [String] = []
        for idx in 0..<24 {
            let pos = (idx + 1) * 100
            upserts.append(#"{"id":"s\#(idx)","position":"\#(pos)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Smooth scroll line \#(idx) verifying zero dead zone, critically damped wheel, 90Hz-on-120Hz interpolation, and subpixel glyphs."}}]}"#)
        }
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"SmoothScroll"}}"#, upserts: upserts, removed: []))

        let viewport = CGSize(width: 720, height: 420)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        // 1. 0.0pt vertical dead zone: < 4pt and < 0.05pt deltas respond immediately without swallowing
        controller.isAutoFollow = false
        let startMid = min(controller.scroll.maxOffset * 0.5, 400)
        controller.scroll.snapTo(startMid)
        canvas.processScrollEvent(deltaX: 0, deltaY: -0.4, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: .began, momentumPhase: [])
        #expect(abs(controller.scroll.offset - (startMid - 0.4)) < 0.001)
        for _ in 0..<5 {
            canvas.processScrollEvent(deltaX: 0, deltaY: -0.02, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: .changed, momentumPhase: [])
        }
        #expect(abs(controller.scroll.offset - (startMid - 0.5)) < 0.005)
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: .ended, momentumPhase: [])

        // 2. Smooth discrete wheel curve: frame 1 eases in gently (peak velocity in mid-glide, zero initial spike)
        controller.scroll.snapTo(startMid)
        canvas.processScrollEvent(deltaX: 0, deltaY: -40, locationPt: CGPoint(x: 360, y: 210), isPrecise: false, phase: [], momentumPhase: [])
        var wheelSteps: [Float] = []
        var prevOffset = controller.scroll.offset
        for i in 0..<45 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 40.0 + Double(i) * (1.0 / 120.0))
            let cur = controller.scroll.offset
            wheelSteps.append(prevOffset - cur)
            #expect(cur <= prevOffset + 0.001)
            prevOffset = cur
        }
        #expect(wheelSteps[0] > 0.05 && wheelSteps[0] < 3.0)
        let peakMidStep = wheelSteps[2..<12].max() ?? 0
        #expect(peakMidStep > wheelSteps[0] * 1.25)

        // 3. 90Hz-on-120Hz stateless precise mouse interpolation (zero frozen 4th ticks)
        controller.scroll.snapTo(startMid)
        let before90 = controller.scroll.offset
        for tick in 0..<12 {
            if tick % 4 != 3 {
                canvas.processScrollEvent(deltaX: 0, deltaY: -8.0, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: [], momentumPhase: [])
            }
            let p0 = controller.scroll.offset
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 50.0 + Double(tick) * (1.0 / 120.0))
            let p1 = controller.scroll.offset
            #expect(p1 < p0) // Every 120Hz tick moves strictly downward in offset (including tick % 4 == 3!)
        }
        canvas.finishStatelessScrollGesture()
        for i in 0..<24 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 51.0 + Double(i) * (1.0 / 120.0))
        }
        #expect(abs((before90 - controller.scroll.offset) - 72.0) < 0.25)

        // 4. 1-pass direct rendering & subpixel vertical glyph movement during motion, integer settle at rest
        controller.scroll.snapTo(200)
        let restSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(restSnap.scene.needsBlurPyramid == false)
        let restGlyphY = restSnap.scene.layerGlyphs[1].first?.first?.rect.y ?? 0
        #expect(abs(restGlyphY - restGlyphY.rounded()) < 0.01)

        // Start active scroll gesture (offset 200 -> 199.75 = +0.5px at 2x scale) -> exact 0.5px subpixel delta
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: .began, momentumPhase: [])
        controller.handleVerticalScroll(deltaY: 0, isPrecise: true, began: true, ended: false, isMomentum: false, isStatelessPrecise: false, viewportPt: viewport)
        #expect(controller.isScrollingInMotion == true)
        let activeSnapA = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(activeSnapA.scene.needsBlurPyramid == false)
        let activeGlyphYA = activeSnapA.scene.layerGlyphs[1].first?.first?.rect.y ?? 0

        canvas.processScrollEvent(deltaX: 0, deltaY: -0.25, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: .changed, momentumPhase: [])
        let activeSnapB = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let activeGlyphYB = activeSnapB.scene.layerGlyphs[1].first?.first?.rect.y ?? 0
        #expect(abs((activeGlyphYB - activeGlyphYA) - 0.5) < 0.05)
        let maxFrac = max(abs(activeGlyphYA - activeGlyphYA.rounded()), abs(activeGlyphYB - activeGlyphYB.rounded()))
        #expect(maxFrac > 0.2)

        // End gesture & settle -> snaps back to crisp integer backing pixels
        canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: CGPoint(x: 360, y: 210), isPrecise: true, phase: .ended, momentumPhase: [])
        for i in 0..<10 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 60.0 + Double(i) * (1.0 / 120.0))
        }
        #expect(controller.isScrollingInMotion == false)
        let settledSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let settledGlyphY = settledSnap.scene.layerGlyphs[1].first?.first?.rect.y ?? 0
        #expect(abs(settledGlyphY - settledGlyphY.rounded()) < 0.01)
    }

    @MainActor
    @Test func turnChangesSummaryCardAggregatesEditsExpandsInlineDiffAndTriggersShowChanges() throws {
        let model = AppModel(storage: MemoryStorage())
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
        let header = """
        {
          "turns": [
            {
              "id": "t1",
              "position": "400",
              "revision": "3",
              "state": "ended",
              "outcome": "completed",
              "started_at": "2026-12-21T10:00:00Z",
              "duration_ms": 8000,
              "summary": {"tool_calls": 2, "files_changed": 2, "added_lines": 6, "removed_lines": 3}
            }
          ],
          "live": {"activity": {"state": "idle"}}
        }
        """
        let upserts = [
            #"{"id":"u1","position":"100","revision":"1","turn_id":"t1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Update A and rename B"}}]}"#,
            #"{"id":"w:e1","position":"200","revision":"2","turn_id":"t1","kind":"work","last_position":"350","tool_calls":2,"files_changed":2,"added_lines":6,"removed_lines":3}"#,
            #"{"id":"tc-a","position":"300","revision":"2","turn_id":"t1","head":true,"kind":"tool_call","call_id":"call-a","name":"Edit","tool_kind":"edit","state":"succeeded","summary":"Sources/A.swift","display":{"type":"diff","files":[{"path":"Sources/A.swift","op":"modify","added":4,"removed":1,"diff":"-let oldVal = 1\n+let newVal = 42"}]}}"#,
            #"{"id":"tc-b","position":"350","revision":"2","turn_id":"t1","head":true,"kind":"tool_call","call_id":"call-b","name":"Edit","tool_kind":"edit","state":"succeeded","summary":"Sources/B2.swift","display":{"type":"diff","files":[{"path":"Sources/B.swift","op":"move","move_to":"Sources/B2.swift","added":2,"removed":2}]}}"#,
            #"{"id":"a1","position":"400","revision":"3","turn_id":"t1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"All edits complete."}}]}"#
        ]
        controller.applyPush(.apply(headerJSON: header, upserts: upserts, removed: []))

        let rows = controller.timeline.visibleRows()
        #expect(rows.contains { $0.id == "changes:t1" })
        guard let chgRow = rows.first(where: { $0.id == "changes:t1" }),
              case .turnChanges(let chg) = chgRow.entry.kind else {
            Issue.record("Expected changes:t1 TurnChanges row")
            return
        }
        #expect(chg.files.count == 2)
        #expect(chg.files[0].path == "Sources/A.swift")
        #expect(chg.files[1].moveTo == "Sources/B2.swift")

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 720, height: 520)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.snapToLatest()

        let collapsedSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(collapsedSnap.scene.hitRegions.contains { $0.id == "chg:t1" })

        controller.handleAction(id: "chg:t1", pointPt: .zero, modifiers: [], clickCount: 1)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for frame in 0..<25 {
            _ = controller.step(dt: 1.0 / 60.0, viewportPt: CGSize(width: 720, height: 520), now: 10.0 + Double(frame) * (1.0 / 60.0))
        }
        let expandedSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let expandedHits = Set(expandedSnap.scene.hitRegions.map(\.id))
        #expect(expandedHits.contains("chg-file:t1:Sources/A.swift"))
        #expect(expandedHits.contains("chg-file:t1:Sources/B.swift"))

        controller.handleAction(id: "chg-file:t1:Sources/A.swift", pointPt: .zero, modifiers: [], clickCount: 1)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for frame in 0..<25 {
            _ = controller.step(dt: 1.0 / 60.0, viewportPt: CGSize(width: 720, height: 520), now: 20.0 + Double(frame) * (1.0 / 60.0))
        }
        let fileExpandedSnap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(fileExpandedSnap.scene.hitRegions.contains { $0.id == "chg-open:t1:Sources/A.swift" })
    }

    @MainActor
    @Test func workingLiveStatusCarouselRollsStepsAndShowsPendingApproval() throws {
        // 1. Folded live work run single-step carousel rolling + approval badge
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let headerLiveFold = """
        {
          "turns": [{"id": "t2", "position": "400", "revision": "2", "state": "active", "started_at": "2026-12-21T10:01:00Z"}],
          "live": {
            "activity": {"state": "working", "since": "2026-12-21T10:01:00Z"},
            "requests": [{"id": "req-9", "kind": "permission", "tool_call_id": "call-live-1", "title": "Bash", "options": [{"id": "yes", "label": "Allow"}]}]
          }
        }
        """
        let upserts = [
            #"{"id":"u2","position":"100","revision":"1","turn_id":"t2","kind":"user_message","blocks":[{"type":"text","body":{"text":"Run tests"}}]}"#,
            #"{"id":"w:live","position":"200","revision":"2","turn_id":"t2","kind":"work","last_position":"350","tool_calls":1}"#,
            #"{"id":"tc1","position":"250","revision":"2","turn_id":"t2","kind":"tool_call","call_id":"call-live-1","name":"Bash","tool_kind":"bash","state":"running","summary":"swift test"}"#
        ]
        controller.applyPush(.apply(headerJSON: headerLiveFold, upserts: upserts, removed: []))

        let rows = controller.timeline.visibleRows()
        guard let foldRow = rows.first(where: { $0.id == "w:live" }) else {
            Issue.record("Expected collapsed w:live workRun row")
            return
        }
        #expect(foldRow.workStatus != nil)
        #expect(foldRow.workStatus?.liveCount == 1)
        #expect(foldRow.workStatus?.liveSteps.count == 1)
        #expect(foldRow.workStatus?.askingLabel == "Needs approval")

        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: CGSize(width: 720, height: 480)))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)

        // Transition active step -> LiveStepTransition should advance smoothly over step() ticks, and 4 parallel calls produce "+1 more"
        let updatedUpserts = [
            #"{"id":"tc1","position":"250","revision":"3","turn_id":"t2","kind":"tool_call","call_id":"call-live-1","name":"Bash","tool_kind":"bash","state":"succeeded","summary":"swift test"}"#,
            #"{"id":"tc2","position":"300","revision":"3","turn_id":"t2","kind":"tool_call","call_id":"call-live-2","name":"Grep","tool_kind":"search","state":"running","summary":"ZeroKit"}"#
        ]
        controller.applyPush(.apply(headerJSON: headerLiveFold, upserts: updatedUpserts, removed: []))
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        if let tr = controller.liveStepTransitions["w:live"] {
            let p0 = tr.progress
            _ = controller.step(dt: 0.08, viewportPt: CGSize(width: 720, height: 480), now: 100.0)
            let p1 = controller.liveStepTransitions["w:live"]?.progress ?? 1.0
            #expect(p1 >= p0)
        }

        let manyUpserts = [
            #"{"id":"tc3","position":"310","revision":"4","turn_id":"t2","kind":"tool_call","call_id":"call-live-3","name":"Read","tool_kind":"read","state":"running","summary":"A.swift"}"#,
            #"{"id":"tc4","position":"320","revision":"4","turn_id":"t2","kind":"tool_call","call_id":"call-live-4","name":"Read","tool_kind":"read","state":"running","summary":"B.swift"}"#,
            #"{"id":"tc5","position":"330","revision":"4","turn_id":"t2","kind":"tool_call","call_id":"call-live-5","name":"Read","tool_kind":"read","state":"running","summary":"C.swift"}"#
        ]
        controller.applyPush(.apply(headerJSON: headerLiveFold, upserts: manyUpserts, removed: []))
        let manyFold = controller.timeline.visibleRows().first(where: { $0.id == "w:live" })
        #expect(manyFold?.workStatus?.liveCount == 4)
        #expect(manyFold?.workStatus?.moreLiveCount == 1)

        // 2. Standalone Working row when active turn has no active work fold
        let standalone = ZeroKitChatController(machineId: "m1", paneId: "p2", model: nil)
        standalone.applyPush(.apply(
            headerJSON: #"{"turns":[{"id":"t3","position":"200","revision":"1","state":"active","started_at":"2026-12-21T10:02:00Z"}],"live":{"activity":{"state":"working"}}}"#,
            upserts: [#"{"id":"u3","position":"100","revision":"1","turn_id":"t3","kind":"user_message","blocks":[{"type":"text","body":{"text":"Think"}}]}"#],
            removed: []
        ))
        #expect(standalone.timeline.visibleRows().contains { $0.id == "working" })
    }

    @MainActor
    @Test func zeroKitDiffEngineAndViewerRenderCodeMarkdownAndUnifiedSplitDiffs() async throws {
        // 1. Language detection + diff engine + inline UTF-16 ranges + fold toggle + search
        let lang = ZeroKitViewerLanguage.detect(path: "Sources/App/Main.swift")
        #expect(lang.id == "swift")
        #expect(ZeroKitViewerLanguage.detect(path: "README.md").isMarkdown)

        let oldLines = (1...30).map { $0 == 14 ? "let timeoutSeconds = 15" : "func line\($0)() {}" }
        let newLines = (1...30).map { $0 == 14 ? "let timeoutSeconds = 30" : "func line\($0)() {}" }
        let doc = ZeroKitDiffEngine.compute(
            oldText: oldLines.joined(separator: "\n"),
            newText: newLines.joined(separator: "\n"),
            languageId: "swift"
        )
        #expect(doc.additions == 1)
        #expect(doc.deletions == 1)
        #expect(doc.hunkCount == 1)

        let foldedProj = doc.project(expandedFoldIds: [])
        #expect(foldedProj.unifiedRows.contains { if case .fold = $0 { return true }; return false })
        #expect(foldedProj.splitRows.contains { if case .fold = $0 { return true }; return false })

        // Verify intra-line diff highlights only the changed token suffix
        let removedLine = foldedProj.unifiedRows.first {
            if case .line(_, .removed, _, _, _, _) = $0 { return true }; return false
        }
        if case let .line(_, .removed, _, _, text, ranges)? = removedLine {
            #expect(ranges.count == 1)
            #expect((text as NSString).substring(with: ranges[0]) == "15")
        } else {
            Issue.record("Expected removed line with inline diff highlight")
        }

        // Unfolding expands all hidden unchanged context
        let firstFoldId = foldedProj.unifiedRows.compactMap { row -> String? in
            if case let .fold(id, _, _, _) = row { return id }; return nil
        }.first
        #expect(firstFoldId != nil)
        let unfoldedProj = doc.project(expandedFoldIds: Set([firstFoldId!]))
        #expect(unfoldedProj.unifiedRows.count > foldedProj.unifiedRows.count)

        let searchHits = ZeroKitSearchEngine.findAll(query: "timeoutSeconds", inUnified: foldedProj.unifiedRows)
        #expect(searchHits.count == 2)

        // 2. End-to-end ZeroKitViewerController + headless Metal rendering across Source, Markdown, Unified Diff & Split Diff
        let model = AppModel(storage: MemoryStorage())
        let fakeAPI = MockViewerFilesAndGitAPI(
            files: [
                "Sources/Demo.swift": "import Foundation\n\nfunc greet(name: String) -> String {\n    return \"Hello, \\(name)\"\n}\n",
                "README.md": "# Architecture\n\nSome **Markdown** text with `inline` code and a [link](Sources/Demo.swift).\n"
            ],
            oldSide: "let a = 1\nlet b = 2\nlet c = 3\nlet d = 4\nlet e = 5\nlet f = 6\nlet g = 7\nlet h = 8\nlet i = 9\nlet j = 10\n",
            newSide: "let a = 1\nlet b = 200\nlet c = 3\nlet d = 4\nlet e = 5\nlet f = 6\nlet g = 7\nlet h = 8\nlet i = 9\nlet j = 10\n"
        )
        model.filesOverride = fakeAPI
        model.gitOverride = fakeAPI

        let viewer = ZeroKitViewerController(model: model)
        let container = try ZeroKitViewerContainerView(controller: viewer)
        container.frame = NSRect(origin: .zero, size: CGSize(width: 680, height: 480))
        container.layoutSubtreeIfNeeded()

        // Open Swift source file
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: "Sources/Demo.swift"), line: 3, preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))
        let srcSnap = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(srcSnap.scene.needsBlurPyramid == false)
        viewer.updateFindQuery("greet", jumpToFirst: true)
        #expect(viewer.findMatches.count == 1)

        // Open Markdown file (Preview & Source toggle)
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: "README.md"), preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))
        let mdPreviewSnap = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(!mdPreviewSnap.scene.layerGlyphs.isEmpty)
        viewer.command("togglePreview")
        let mdSourceSnap = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(!mdSourceSnap.scene.layerGlyphs.isEmpty)

        // Open Diff file (Unified & Split)
        let cf = ChangedFile(
            path: "Sources/Demo.swift",
            section: "unstaged",
            status: "modified",
            old: GitSide(version: .head, path: "Sources/Demo.swift"),
            new: GitSide(version: .worktree, path: "Sources/Demo.swift")
        )
        model.openChange(machineId: "m1", workspaceId: "ws1", file: cf, pinned: true)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))

        viewer.setDiffLayout("unified")
        let uSnap = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(!uSnap.scene.layerGlyphs.isEmpty)

        viewer.setDiffLayout("split")
        let sSnap = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(!sSnap.scene.layerGlyphs.isEmpty)
    }

    private static let selectionFixture = """
    Intro with **bold words** and `code span` then [a link](https://example.com) end.

    Second paragraph here.

    | Name | Value |
    | --- | --- |
    | alpha | one |
    | beta | two |
    | gamma | three |

    After table.

    - item one
      - nested two
    - item three
    """

    @MainActor
    private static func renderSelectionFixture(size: CGSize = CGSize(width: 1100, height: 900))
        throws -> (ZeroKitChatController, ZeroKitChatContainerView, ZeroKitCanvasView) {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let upserts = [
            #"{"id":"u0","position":"100","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"First prompt line\n\nSecond prompt line"}}]}"#,
            #"{"id":"a1","position":"200","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":\#(Self.jsonStringLiteral(Self.selectionFixture))}}]}"#
        ]
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Select"}}"#, upserts: upserts, removed: []))
        let container = try ZeroKitChatContainerView(controller: controller)
        container.frame = NSRect(origin: .zero, size: size)
        let canvas = container.canvasView
        canvas.frame = NSRect(origin: .zero, size: size)
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.isAutoFollow = false
        controller.scroll.snapTo(0)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        return (controller, container, canvas)
    }

    @MainActor
    @Test func cursorStaysIBeamInsideTextBlocksWhilePointerSweeps() throws {
        let (controller, _, canvas) = try Self.renderSelectionFixture()
        var scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
        let lines = controller.textSelection.lines
        func line(_ text: String) throws -> SelectableLine { try #require(lines.first { $0.text == text }) }

        let itemOne = try line("item one"), itemThree = try line("item three")
        let header = try line("Name"), gamma = try line("gamma"), alpha = try line("alpha"), one = try line("one")
        let intro = try line("Intro with bold words and code span then a link end.")
        let prompt1 = try line("First prompt line"), prompt2 = try line("Second prompt line")
        // Sweeps that stay inside one text block: a list (across its items), a table (across cells, rows and
        // the header), a paragraph line (across words and inline pieces) and a user bubble (across its lines).
        let sweeps: [(String, CGPoint, CGPoint)] = [
            ("list", CGPoint(x: itemOne.rectPt.minX + 8, y: itemOne.rectPt.minY + 1), CGPoint(x: itemOne.rectPt.minX + 8, y: itemThree.rectPt.maxY - 1)),
            ("table rows", CGPoint(x: header.rectPt.minX + 4, y: header.rectPt.minY + 1), CGPoint(x: header.rectPt.minX + 4, y: gamma.rectPt.maxY - 1)),
            ("table row", CGPoint(x: alpha.rectPt.minX + 1, y: alpha.rectPt.midY), CGPoint(x: one.rectPt.maxX + 30, y: alpha.rectPt.midY)),
            ("paragraph", CGPoint(x: intro.rectPt.minX + 1, y: intro.rectPt.midY), CGPoint(x: intro.rectPt.maxX - 1, y: intro.rectPt.midY)),
            ("bubble", CGPoint(x: prompt1.rectPt.minX + 4, y: prompt1.rectPt.minY + 1), CGPoint(x: prompt1.rectPt.minX + 4, y: prompt2.rectPt.maxY - 1)),
        ]
        var arrows: [String] = []
        for rendersBetween in [false, true] {
            for (name, from, to) in sweeps {
                let steps = Int(max(abs(to.x - from.x), abs(to.y - from.y)) / 0.5) + 1
                for s in 0...steps {
                    let t = CGFloat(s) / CGFloat(steps)
                    let pt = CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t)
                    let ev = try #require(NSEvent.mouseEvent(with: .mouseMoved, location: canvas.convert(pt, to: nil), modifierFlags: [],
                                                             timestamp: 0, windowNumber: 0, context: nil, eventNumber: 0, clickCount: 0, pressure: 0))
                    canvas.mouseMoved(with: ev)
                    if rendersBetween && s % 3 == 0 {
                        scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
                    }
                    let cursor = controller.preferredCursor(for: scene.hitTest(pointPt: pt)?.id, pointPt: pt)
                    if cursor == nil || cursor == NSCursor.arrow {
                        arrows.append("\(name) \(rendersBetween ? "rendered" : "no frame") (\(pt.x), \(pt.y))")
                    }
                }
            }
        }
        #expect(arrows.isEmpty, "arrow inside a text block at \(arrows.prefix(6))")
    }

    /// Moves the pointer from `from` to `to` in half-point steps through `hover` and returns the pointer kinds
    /// seen after each step with repeats collapsed. With `rendersBetween`, a frame is drawn every third step.
    @MainActor
    private static func sweepPointerKinds(from: CGPoint, to: CGPoint, canvas: ZeroKitCanvasView, rendersBetween: Bool,
                                          hover: (String?, CGPoint) -> Void, kind: () -> ZeroKitPointerKind) throws -> [ZeroKitPointerKind] {
        var scene = try #require(canvas.lastScene)
        var kinds: [ZeroKitPointerKind] = []
        let steps = Int(max(abs(to.x - from.x), abs(to.y - from.y)) / 0.5) + 1
        for s in 0...steps {
            let t = CGFloat(s) / CGFloat(steps)
            let pt = CGPoint(x: from.x + (to.x - from.x) * t, y: from.y + (to.y - from.y) * t)
            hover(scene.hitTest(pointPt: pt)?.id, pt)
            if rendersBetween && s % 3 == 0 {
                scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
            }
            if kinds.last != kind() { kinds.append(kind()) }
        }
        return kinds
    }

    @MainActor
    @Test func chatPointerKindChangesOnceOnEnteringAndOnceOnLeavingAParagraph() throws {
        let (controller, _, canvas) = try Self.renderSelectionFixture()
        let lines = controller.textSelection.lines
        let second = try #require(lines.first { $0.text == "Second paragraph here." })
        #expect(controller.pointer.kind == .plain)

        let left = CGPoint(x: 2, y: second.rectPt.midY)
        let onText = CGPoint(x: second.rectPt.midX, y: second.rectPt.midY)
        try #require(controller.preferredCursor(for: nil, pointPt: left) == NSCursor.arrow)
        for rendersBetween in [false, true] {
            controller.handleHover(id: nil, pointerPt: left)
            let hover: (String?, CGPoint) -> Void = { controller.handleHover(id: $0, pointerPt: $1) }
            let entering = try Self.sweepPointerKinds(from: left, to: onText, canvas: canvas, rendersBetween: rendersBetween,
                                                      hover: hover, kind: { controller.pointer.kind })
            #expect(entering == [.plain, .text], "rendersBetween \(rendersBetween)")
            let leaving = try Self.sweepPointerKinds(from: onText, to: left, canvas: canvas, rendersBetween: rendersBetween,
                                                     hover: hover, kind: { controller.pointer.kind })
            #expect(leaving == [.text, .plain], "rendersBetween \(rendersBetween)")
        }

        // Over a link the pointing hand; the pointer leaving the canvas gives the arrow.
        let scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
        let link = try #require(scene.hitRegions.first { $0.id.hasPrefix("link:") })
        let onLink = CGPoint(x: link.rectPt.midX, y: link.rectPt.midY)
        controller.handleHover(id: scene.hitTest(pointPt: onLink)?.id, pointerPt: onLink)
        #expect(controller.pointer.kind == .link)
        controller.handleHover(id: nil, pointerPt: nil)
        #expect(controller.pointer.kind == .plain)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(controller.pointer.kind == .plain)
    }

    @MainActor
    @Test func chatPointerKindFollowsContentScrolledUnderARestingPointer() throws {
        let (controller, _, canvas) = try Self.renderSelectionFixture(size: CGSize(width: 1100, height: 260))
        try #require(controller.scroll.maxOffset > 60)
        // The pointer rests on a link; scrolling moves the paragraphs below it under the pointer.
        var scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
        let link = try #require(scene.hitRegions.first { $0.id.hasPrefix("link:") })
        let resting = CGPoint(x: link.rectPt.midX, y: link.rectPt.midY)
        controller.handleHover(id: scene.hitTest(pointPt: resting)?.id, pointerPt: resting)
        #expect(controller.pointer.kind == .link)
        var seen: Set<ZeroKitPointerKind> = [controller.pointer.kind]
        var offset: Float = 0
        while offset <= controller.scroll.maxOffset {
            controller.scroll.snapTo(offset)
            scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
            let wanted = ZeroKitPointerKind(controller.preferredCursor(for: scene.hitTest(pointPt: resting)?.id, pointPt: resting))
            #expect(controller.pointer.kind == wanted, "offset \(offset)")
            seen.insert(controller.pointer.kind)
            offset += 6
        }
        #expect(seen.isSuperset(of: [.link, .text]), "the content under the resting pointer went from a link to text")
    }

    @MainActor
    @Test func canvasContainersInstallNoCursorUpdateTrackingArea() async throws {
        let (_, chatContainer, _) = try Self.renderSelectionFixture()
        let (_, viewerContainer, _, model) = try await Self.openViewerFile("a.swift", files: ["a.swift": "let a = 1"])
        defer { withExtendedLifetime(model) {} }
        for container in [chatContainer as NSView, viewerContainer as NSView] {
            container.updateTrackingAreas()
            #expect(!container.trackingAreas.contains { $0.options.contains(.cursorUpdate) }, "\(type(of: container))")
        }
    }

    @MainActor
    @Test func viewerPointerKindIsTextOnSourceLinesAndPlainInTheGutter() async throws {
        let source = (1...40).map { "let value\($0) = \($0)" }.joined(separator: "\n")
        let (viewer, container, _, model) = try await Self.openViewerFile("Sources/Values.swift", files: ["Sources/Values.swift": source],
                                                                           size: CGSize(width: 680, height: 300))
        defer { withExtendedLifetime(model) {} }
        let ctl = viewer.canvasController
        let canvas = container.canvasView
        let line = try #require(ctl.textSelection.lines.first { $0.text == "let value3 = 3" })
        #expect(ctl.pointer.kind == .plain)

        let gutter = CGPoint(x: 2, y: line.rectPt.midY)
        let onText = CGPoint(x: line.rectPt.midX, y: line.rectPt.midY)
        try #require(ctl.preferredCursor(for: nil, pointPt: gutter) == NSCursor.arrow)
        for rendersBetween in [false, true] {
            ctl.handleHover(id: nil, pointerPt: gutter)
            let hover: (String?, CGPoint) -> Void = { ctl.handleHover(id: $0, pointerPt: $1) }
            let entering = try Self.sweepPointerKinds(from: gutter, to: onText, canvas: canvas, rendersBetween: rendersBetween,
                                                      hover: hover, kind: { ctl.pointer.kind })
            #expect(entering == [.plain, .text], "rendersBetween \(rendersBetween)")
            let leaving = try Self.sweepPointerKinds(from: onText, to: gutter, canvas: canvas, rendersBetween: rendersBetween,
                                                     hover: hover, kind: { ctl.pointer.kind })
            #expect(leaving == [.text, .plain], "rendersBetween \(rendersBetween)")
        }
        ctl.handleHover(id: nil, pointerPt: onText)
        #expect(ctl.pointer.kind == .text)
        ctl.handleHover(id: nil, pointerPt: nil)
        #expect(ctl.pointer.kind == .plain)

        // A pointer resting near the bottom of the pane: on a line at the top of the file, on blank space below
        // the last line once scrolled to the end; the next frame updates the kind.
        let resting = CGPoint(x: onText.x, y: 300 - 5)
        ctl.scroll.snapTo(0)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        ctl.handleHover(id: nil, pointerPt: resting)
        #expect(ctl.pointer.kind == .text)
        try #require(ctl.scroll.maxOffset > 20)
        ctl.scroll.snapTo(ctl.scroll.maxOffset)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(ctl.pointer.kind == .plain)
        ctl.scroll.snapTo(0)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(ctl.pointer.kind == .text)
    }

    @MainActor
    @Test func copyMatchesHighlightedTextAcrossInlineMarksTablesAndLists() throws {
        let (controller, _, canvas) = try Self.renderSelectionFixture()
        let atlas = canvas.compositor.atlas
        let lines = controller.textSelection.lines
        func line(_ text: String) throws -> SelectableLine { try #require(lines.first { $0.text == text }) }
        func point(_ l: SelectableLine, _ idx: Int) -> CGPoint {
            var remaining = idx
            for run in l.runs {
                let ns = run.text as NSString
                if remaining <= ns.length {
                    let w = atlas.measureWidth(text: ns.substring(to: remaining), role: run.role, sizePt: run.sizePt)
                    return CGPoint(x: l.rectPt.minX + run.xOffsetPt + run.textInsetPt + w + 0.3, y: l.rectPt.midY)
                }
                remaining -= ns.length
            }
            let w = atlas.measureWidth(text: (l.text as NSString).substring(to: min(idx, (l.text as NSString).length)), role: l.role, sizePt: l.sizePt)
            return CGPoint(x: l.rectPt.minX + w + 0.3, y: l.rectPt.midY)
        }
        func copies(from a: (String, Int), to b: (String, Int)) throws -> (plain: String, markdown: String) {
            let p0 = point(try line(a.0), a.1)
            let p1 = point(try line(b.0), b.1)
            #expect(controller.handlePointerDown(pointPt: p0, clickCount: 1, modifiers: []))
            controller.handlePointerDrag(pointPt: p1)
            controller.handlePointerUp(pointPt: p1)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            #expect(controller.copySelectionAsPlainText())
            let plain = NSPasteboard.yahui.string(forType: .string) ?? ""
            #expect(controller.copyReadOnlySelection())
            let md = NSPasteboard.yahui.string(forType: .string) ?? ""
            return (plain, md)
        }
        let parsed = ZeroKitMarkdown.parse(Self.selectionFixture)
        let table = try #require(parsed.first { if case .table = $0 { return true }; return false })
        guard case .table(_, let alignments, _) = table else { return }
        let listMarkdown = parsed.filter { if case .listItem = $0 { return true }; return false }.map(\.markdownText).joined(separator: "\n")
        let cell: (String) -> [ZeroKitMarkdown.InlineNode] = { [.text($0, .plain)] }
        let intro = "Intro with bold words and code span then a link end."

        // Inside bold and code runs of one paragraph
        var c = try copies(from: (intro, 12), to: (intro, 29))
        #expect(c.plain == "old words and cod")
        #expect(c.markdown == "**old words** and `cod`")
        // Across two paragraphs
        c = try copies(from: (intro, 48), to: ("Second paragraph here.", 10))
        #expect(c.plain == "end.\nSecond par")
        #expect(c.markdown == "end.\n\nSecond par")
        // One table cell
        c = try copies(from: ("alpha", 1), to: ("alpha", 4))
        #expect(c.plain == "lph")
        #expect(c.markdown == "lph")
        // Part of a row
        c = try copies(from: ("alpha", 1), to: ("one", 2))
        #expect(c.plain == "lpha\ton")
        #expect(c.markdown == "lpha\ton")
        // Whole rows
        c = try copies(from: ("alpha", 0), to: ("two", 3))
        #expect(c.plain == "alpha\tone\nbeta\ttwo")
        #expect(c.markdown == ZeroKitMarkdown.Block.table(headers: [cell("alpha"), cell("one")], alignments: alignments,
                                                          rows: [[cell("beta"), cell("two")]]).markdownText)
        // A table and the paragraphs around it
        c = try copies(from: ("Second paragraph here.", 7), to: ("After table.", 5))
        #expect(c.plain == "paragraph here.\nName\tValue\nalpha\tone\nbeta\ttwo\ngamma\tthree\nAfter")
        #expect(c.markdown == "paragraph here.\n\n\(table.markdownText)\n\nAfter")
        // Part of a nested list
        c = try copies(from: ("item one", 5), to: ("nested two", 6))
        #expect(c.plain == "one\nnested")
        #expect(c.markdown == "- one\n  - nested")
        // A whole list
        c = try copies(from: ("item one", 0), to: ("item three", 10))
        #expect(c.plain == "item one\nnested two\nitem three")
        #expect(c.markdown == listMarkdown)
    }

    @MainActor
    @Test func copyMatchesHighlightedTextInToolReasoningAndChangesRows() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let outLines = (1...30).map { String(format: "out line %02d", $0) }
        let header = """
        {"info":{"title":"Tools"},"turns":[{"id":"t1","position":"500","revision":"1","state":"ended","outcome":"completed",
        "started_at":"2000-01-01T00:00:00Z","duration_ms":8000,
        "summary":{"tool_calls":3,"files_changed":1,"added_lines":1,"removed_lines":1}}],"live":{"activity":{"state":"idle"}}}
        """
        let upserts = [
            #"{"id":"u1","position":"100","revision":"1","turn_id":"t1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Run the tools"}}]}"#,
            #"{"id":"a0","position":"150","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Before the tools.\n\nSecond paragraph."}}]}"#,
            #"{"id":"w:r1","position":"200","revision":"1","turn_id":"t1","kind":"work","last_position":"230","tool_calls":3,"reasoning":1,"files_changed":1,"added_lines":1,"removed_lines":1}"#,
            #"{"id":"r1","position":"200","revision":"1","turn_id":"t1","kind":"reasoning","subject":"Planning","body":{"text":"First thought line.\nSecond thought line.\nThird thought line."}}"#,
            #"{"id":"tc1","position":"210","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"call-1","name":"update_steps","state":"succeeded","summary":"update steps","input":{"text":"{\"steps\":[{\"status\":\"done\",\"title\":\"Stage bundle\"}]}"},"output":{"text":\#(Self.jsonStringLiteral(outLines.joined(separator: "\n")))}}"#,
            #"{"id":"tc2","position":"220","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"call-2","name":"run_command","tool_kind":"execute","state":"succeeded","display":{"type":"shell","command":"echo hello","exit_code":0},"output":{"text":"hello there\nsecond output\nlast output line"}}"#,
            #"{"id":"tc3","position":"230","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"call-3","name":"Edit","tool_kind":"edit","state":"succeeded","summary":"Sources/A.swift","display":{"type":"diff","files":[{"path":"Sources/A.swift","op":"modify","added":1,"removed":1,"diff":{"text":"@@ -1 +1 @@\n-let oldValue = 1\n+let newValue = 42"}}]}}"#,
            #"{"id":"a1","position":"500","revision":"1","turn_id":"t1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"All done."}}]}"#
        ]
        controller.applyPush(.apply(headerJSON: header, upserts: upserts, removed: []))

        let viewport = CGSize(width: 1000, height: 1700)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.isAutoFollow = false
        controller.scroll.snapTo(0)
        var now = 10.0
        func settle() throws {
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            for _ in 0..<90 {
                _ = controller.step(dt: 1.0 / 60.0, viewportPt: viewport, now: now)
                now += 1.0 / 60.0
            }
            controller.isAutoFollow = false
            controller.scroll.snapTo(0)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        }
        try settle()
        controller.handleAction(id: "work:w:r1", pointPt: .zero, modifiers: [], clickCount: 1)
        try settle()
        // Open every row that starts closed (some kinds start open).
        let toggles = ["r1": "reason:r1", "tc1": "tool:tc1", "tc2": "tool:tc2", "tc3": "tool:tc3"]
        for (row, action) in toggles where controller.timeline.visibleRows().first(where: { $0.id == row })?.isExpanded == false {
            controller.handleAction(id: action, pointPt: .zero, modifiers: [], clickCount: 1)
        }
        if !controller.timeline.expandedTurnChangesIds.contains("t1") {
            controller.handleAction(id: "chg:t1", pointPt: .zero, modifiers: [], clickCount: 1)
        }
        try settle()
        let rows = controller.timeline.visibleRows()
        for row in toggles.keys {
            try #require(rows.first { $0.id == row }?.isExpanded == true, "\(row) is open")
        }
        try #require(controller.timeline.expandedTurnChangesIds.contains("t1"))
        controller.handleAction(id: "chg-file:t1:Sources/A.swift", pointPt: .zero, modifiers: [], clickCount: 1)
        try settle()

        let atlas = canvas.compositor.atlas
        var lines = controller.textSelection.lines
        func index(_ row: String, _ text: String) throws -> Int {
            try #require(lines.firstIndex { $0.blockID == row && $0.text == text }, "no drawn line \"\(text)\" in \(row)")
        }
        func rowLines(_ row: String) -> [SelectableLine] { lines.filter { $0.blockID == row } }
        func point(_ l: SelectableLine, _ idx: Int) -> CGPoint {
            var remaining = idx
            for run in l.runs {
                let ns = run.text as NSString
                if remaining <= ns.length {
                    let w = atlas.measureWidth(text: ns.substring(to: remaining), role: run.role, sizePt: run.sizePt)
                    return CGPoint(x: l.rectPt.minX + run.xOffsetPt + run.textInsetPt + w + 0.3, y: l.rectPt.midY)
                }
                remaining -= ns.length
            }
            let w = atlas.measureWidth(text: (l.text as NSString).substring(to: min(idx, (l.text as NSString).length)), role: l.role, sizePt: l.sizePt)
            return CGPoint(x: l.rectPt.minX + w + 0.3, y: l.rectPt.midY)
        }
        // The highlighted text: from the start point to the end point over the drawn lines in reading order. No
        // line in this fixture wraps, so drawn lines meet at newlines.
        func highlighted(_ i0: Int, _ a: Int, _ i1: Int, _ b: Int) -> String {
            (i0...i1).map { i in
                let ns = lines[i].text as NSString
                let s = i == i0 ? a : 0
                let e = i == i1 ? b : ns.length
                return ns.substring(with: NSRange(location: s, length: e - s))
            }.joined(separator: "\n")
        }
        func copies(_ i0: Int, _ a: Int, _ i1: Int, _ b: Int) throws -> (plain: String, markdown: String) {
            let p0 = point(lines[i0], a)
            let p1 = point(lines[i1], b)
            #expect(controller.handlePointerDown(pointPt: p0, clickCount: 1, modifiers: []))
            controller.handlePointerDrag(pointPt: p1)
            controller.handlePointerUp(pointPt: p1)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            #expect(controller.copySelectionAsPlainText())
            let plain = NSPasteboard.yahui.string(forType: .string) ?? ""
            #expect(controller.copyReadOnlySelection())
            let md = NSPasteboard.yahui.string(forType: .string) ?? ""
            return (plain, md)
        }
        func expectCopy(_ name: String, from a: (Int, Int), to b: (Int, Int), plain expected: String? = nil, sameMarkdown: Bool = true) throws {
            let want = expected ?? highlighted(a.0, a.1, b.0, b.1)
            let c = try copies(a.0, a.1, b.0, b.1)
            #expect(c.plain == want, "\(name): plain copy")
            if sameMarkdown {
                #expect(c.markdown == want, "\(name): Markdown copy")
            }
        }

        let tc1 = rowLines("tc1")
        let inputLines = tc1.prefix { !outLines.contains($0.text) }
        let longestInput = try #require(inputLines.max { ($0.text as NSString).length < ($1.text as NSString).length })
        let inputIdx = try index("tc1", longestInput.text)
        // The input's last line, as an index into the lines of the current frame.
        func lastInputIndex() throws -> Int {
            try #require(lines.lastIndex { $0.blockID == "tc1" && !outLines.contains($0.text) })
        }

        // A tool call: inside its output, and from its input into its output.
        try expectCopy("output", from: (try index("tc1", "out line 03"), 4), to: (try index("tc1", "out line 06"), 7))
        try expectCopy("input to output", from: (inputIdx, 2), to: (try index("tc1", "out line 02"), 5))
        // A terminal tool's output.
        try expectCopy("terminal", from: (try index("tc2", "hello there"), 1), to: (try index("tc2", "last output line"), 4))
        // A diff tool.
        let tc3 = rowLines("tc3")
        try #require(tc3.count == 3)
        try expectCopy("diff", from: (try index("tc3", tc3[0].text), 1), to: (try index("tc3", tc3[2].text), 5))
        // An expanded reasoning row.
        try expectCopy("reasoning", from: (try index("r1", "First thought line."), 6), to: (try index("r1", "Third thought line."), 5))
        // A turn-changes card with one file's inline diff open.
        let chg = rowLines("changes:t1")
        try #require(chg.count == 3)
        try expectCopy("changes", from: (try index("changes:t1", chg[0].text), 1), to: (try index("changes:t1", chg[2].text), 4))
        // From an assistant message into an expanded tool row below it.
        try expectCopy("message to tool", from: (try index("a0", "Second paragraph."), 7), to: (try index("tc1", "out line 02"), 3),
                       sameMarkdown: false)

        // The output's own scroll area scrolled so that its first lines are clipped.
        let zone = try #require(controller.nestedVerticalZones.first { $0.id.hasPrefix("tool-scroll:tc1:") && $0.maxOffsetY > 50 })
        controller.setPointerLocationForTesting(CGPoint(x: zone.rectPt.midX, y: zone.rectPt.midY))
        controller.handleVerticalScroll(deltaY: 60, isPrecise: true, began: true, ended: false, viewportPt: viewport)
        controller.handleVerticalScroll(deltaY: 0, isPrecise: true, began: false, ended: true, viewportPt: viewport)
        #expect((controller.nestedVerticalOffsets[zone.id] ?? 0) > 40)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        lines = controller.textSelection.lines
        #expect(!lines.contains { $0.blockID == "tc1" && $0.text == "out line 01" })
        try expectCopy("scrolled output", from: (try index("tc1", "out line 06"), 2), to: (try index("tc1", "out line 09"), 5))
        // From the input into the scrolled output: the clipped lines between are part of the selection.
        let lastInput = try lastInputIndex()
        let inputTail = highlighted(try index("tc1", longestInput.text), 2, lastInput, (lines[lastInput].text as NSString).length)
        try expectCopy("input to scrolled output", from: (try index("tc1", longestInput.text), 2), to: (try index("tc1", "out line 08"), 3),
                       plain: ([inputTail] + outLines.prefix(7) + ["out"]).joined(separator: "\n"))
    }

    @MainActor
    @Test func composerPasteAttachesImagesAndFilesAndPastesText() throws {
        let tv = ZeroKitComposerTextView.ZeroKitInputTextView(frame: NSRect(x: 0, y: 0, width: 300, height: 40))
        tv.isRichText = false
        tv.importsGraphics = false
        tv.isEditable = true
        tv.canAttach = true
        let pb = NSPasteboard(name: NSPasteboard.Name("yahui-test-paste-\(UUID().uuidString)"))
        defer { pb.releaseGlobally() }
        tv.pasteboard = pb
        var images: [Data] = []
        var files: [[URL]] = []
        tv.onAttachImageData = { data, _, _ in images.append(data) }
        tv.onAttachFileURLs = { files.append($0) }
        let pasteItem = NSMenuItem(title: "Paste", action: #selector(NSText.paste(_:)), keyEquivalent: "v")
        let rep = try #require(NSBitmapImageRep(bitmapDataPlanes: nil, pixelsWide: 4, pixelsHigh: 4, bitsPerSample: 8, samplesPerPixel: 4,
                                                hasAlpha: true, isPlanar: false, colorSpaceName: .deviceRGB, bytesPerRow: 0, bitsPerPixel: 0))
        let png = try #require(rep.representation(using: .png, properties: [:]))
        let tiff = try #require(rep.tiffRepresentation)
        let pngSignature = Data([0x89, 0x50, 0x4E, 0x47])

        // A screenshot: PNG only
        pb.clearContents()
        pb.setData(png, forType: .png)
        #expect(tv.validateUserInterfaceItem(pasteItem))
        tv.paste(nil)
        #expect(images == [png])
        // An image from Preview: TIFF only, attached as PNG
        pb.clearContents()
        pb.setData(tiff, forType: .tiff)
        #expect(tv.validateUserInterfaceItem(pasteItem))
        tv.paste(nil)
        #expect(images.count == 2)
        #expect(images.last?.prefix(4) == pngSignature)
        // A browser's copied image: image data and its address
        pb.clearContents()
        pb.declareTypes([.png, .string], owner: nil)
        pb.setData(png, forType: .png)
        pb.setString("https://example.com/picture.png", forType: .string)
        tv.paste(nil)
        #expect(images.count == 3)
        // A file copied in Finder
        let url = URL(fileURLWithPath: "/Users/example/Pictures/shot.png")
        pb.clearContents()
        pb.writeObjects([url as NSURL])
        #expect(tv.validateUserInterfaceItem(pasteItem))
        tv.paste(nil)
        #expect(files == [[url]])
        #expect(tv.string.isEmpty)
        // Text only
        pb.clearContents()
        pb.setString("hello paste", forType: .string)
        #expect(tv.validateUserInterfaceItem(pasteItem))
        tv.paste(nil)
        #expect(tv.string == "hello paste")
        // Text with an image from an editor pastes the text
        pb.clearContents()
        pb.declareTypes([.string, .png], owner: nil)
        pb.setString(" and more", forType: .string)
        pb.setData(png, forType: .png)
        tv.paste(nil)
        #expect(tv.string == "hello paste and more")
        #expect(images.count == 3)
        #expect(files.count == 1)
    }

    @MainActor
    @Test func wrappedSourceRowsKeepTheirSyntaxColours() {
        let line = #"let greeting = "hello world" // a trailing comment that wraps"#
        let spans = ZeroKitCodeHighlighter.highlight(lines: [line], language: "swift")[0]
        func roles(_ s: [ZeroKitCodeHighlighter.Span]) -> [String] {
            s.flatMap { sp in Array(repeating: "\(sp.role)", count: (sp.text as NSString).length) }
        }
        let all = roles(spans)
        #expect(Set(all).count > 1)
        let ns = line as NSString
        for r in [NSRange(location: 0, length: 20), NSRange(location: 20, length: 20), NSRange(location: 40, length: ns.length - 40)] {
            let sliced = ZeroKitViewerCanvasController.sliceSpans(spans, utf16Range: r)
            #expect(sliced.map(\.text).joined() == ns.substring(with: r))
            #expect(roles(sliced) == Array(all[r.location..<NSMaxRange(r)]))
        }
    }

    @MainActor
    @Test func viewerCanvasFollowsContainerWidthInTheSameCall() throws {
        let model = AppModel(storage: MemoryStorage())
        let viewer = ZeroKitViewerController(model: model)
        let container = try ZeroKitViewerContainerView(controller: viewer)
        container.frame = NSRect(x: 0, y: 0, width: 300, height: 400)
        container.layoutSubtreeIfNeeded()
        #expect(container.canvasView.frame.size == CGSize(width: 300, height: 400))
        container.setFrameSize(NSSize(width: 400, height: 400))
        #expect(container.canvasView.frame.size == CGSize(width: 400, height: 400))
        container.setFrameSize(NSSize(width: 340, height: 420))
        #expect(container.canvasView.frame.size == CGSize(width: 340, height: 420))
    }

    /// The x of the caret before character `idx` of `l` (a hair right of it, so a press there lands on it).
    @MainActor
    private static func caretPoint(_ l: SelectableLine, _ idx: Int, atlas: GlyphAtlas) -> CGPoint {
        var remaining = idx
        for run in l.runs {
            let ns = run.text as NSString
            if remaining <= ns.length {
                let w = atlas.measureWidth(text: ns.substring(to: remaining), role: run.role, sizePt: run.sizePt)
                return CGPoint(x: l.rectPt.minX + run.xOffsetPt + run.textInsetPt + w + 0.3, y: l.rectPt.midY)
            }
            remaining -= ns.length
        }
        let w = atlas.measureWidth(text: (l.text as NSString).substring(to: min(idx, (l.text as NSString).length)), role: l.role, sizePt: l.sizePt)
        return CGPoint(x: l.rectPt.minX + w + 0.3, y: l.rectPt.midY)
    }

    @MainActor
    @Test func chatSelectionScrollsAtEdgesAndStopsOnRelease() throws {
        let size = CGSize(width: 1100, height: 260)
        let (c, container, canvas) = try Self.renderSelectionFixture(size: size)
        _ = container // Keep the canvas host alive throughout the drag.
        let line = try #require(c.textSelection.lines.first { $0.rectPt.midY > 30 && $0.rectPt.midY < 200 })
        #expect(c.handlePointerDown(pointPt: Self.caretPoint(line, 0, atlas: canvas.compositor.atlas), clickCount: 1, modifiers: []))
        let anchor = c.textSelection.anchor
        let bottom = CGPoint(x: 200, y: 280)
        c.handlePointerDrag(pointPt: bottom)
        let head = c.textSelection.head
        let initialCopy = c.textSelection.selectedText { c.rowSelectionText(at: $0)?.text }
        for i in 0..<30 {
            _ = c.step(dt: 1 / 60, viewportPt: size, now: Double(i) / 60)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2)
        }
        #expect(c.scroll.offset > 40, "a stationary pointer below the viewport keeps scrolling")
        #expect(c.textSelection.anchor == anchor)
        #expect(c.textSelection.head != head, "newly exposed text extends the selection")
        let expandedCopy = c.textSelection.selectedText { c.rowSelectionText(at: $0)?.text }
        #expect(expandedCopy.hasPrefix(initialCopy) && expandedCopy.count > initialCopy.count,
                "copy includes the newly exposed text and retains the original prefix")
        let down = c.scroll.offset
        c.handlePointerDrag(pointPt: CGPoint(x: 200, y: -20))
        for i in 30..<40 {
            _ = c.step(dt: 1 / 60, viewportPt: size, now: Double(i) / 60)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2)
        }
        #expect(c.scroll.offset < down)
        c.handlePointerDrag(pointPt: CGPoint(x: 200, y: 130))
        let middle = c.scroll.offset
        _ = c.step(dt: 0.1, viewportPt: size, now: 1)
        #expect(c.scroll.offset == middle, "no edge scrolling in the middle")
        c.handlePointerDrag(pointPt: bottom)
        c.handlePointerUp(pointPt: bottom)
        let released = c.scroll.offset
        _ = c.step(dt: 0.1, viewportPt: size, now: 2)
        #expect(c.scroll.offset == released, "release stops scrolling")
        #expect(c.selectionDragPoint == nil)
        // At either end, no overscroll and no ongoing animation request.
        c.isSelectingText = true
        c.selectionDragPoint = bottom
        c.scroll.snapTo(c.scroll.maxOffset)
        #expect(!c.stepSelectionScroll(dt: 1, viewport: size))
        #expect(c.scroll.offset == c.scroll.maxOffset)
        c.selectionDragPoint = CGPoint(x: 200, y: -20)
        c.scroll.snapTo(0)
        #expect(!c.stepSelectionScroll(dt: 1, viewport: size))
        #expect(c.scroll.offset == 0)
        c.handlePointerUp(pointPt: .zero)
    }

    @MainActor
    @Test func chatSelectionClickKeepsFollowingTheEnd() throws {
        let size = CGSize(width: 1100, height: 260)
        let (c, container, canvas) = try Self.renderSelectionFixture(size: size)
        _ = container
        c.isAutoFollow = true
        c.scroll.snapTo(c.scroll.maxOffset)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2)
        let line = try #require(c.textSelection.lines.first { $0.rectPt.midY > 30 && $0.rectPt.midY < 200 })
        let p = Self.caretPoint(line, 0, atlas: canvas.compositor.atlas)
        #expect(c.handlePointerDown(pointPt: p, clickCount: 1, modifiers: []))
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2)
        c.handlePointerUp(pointPt: p)
        #expect(c.isAutoFollow, "a plain click is no selection: the chat still follows its end")
        // A drag that extends the selection stops following.
        #expect(c.handlePointerDown(pointPt: p, clickCount: 1, modifiers: []))
        c.handlePointerDrag(pointPt: CGPoint(x: p.x + 200, y: p.y + 30))
        #expect(!c.isAutoFollow)
        c.handlePointerUp(pointPt: CGPoint(x: p.x + 200, y: p.y + 30))
    }

    @MainActor
    @Test func chatDragFromBlankSpaceSelectsFromTheNearestTextPosition() throws {
        let (controller, _, canvas) = try Self.renderSelectionFixture()
        let atlas = canvas.compositor.atlas
        let lines = controller.textSelection.lines
        func line(_ text: String) throws -> SelectableLine { try #require(lines.first { $0.text == text }) }
        func point(_ l: SelectableLine, _ idx: Int) -> CGPoint { Self.caretPoint(l, idx, atlas: atlas) }
        // Press at `start`, drag through `path`, release; the selected range and what copy gives.
        func select(from start: CGPoint, through path: [CGPoint]) throws -> (range: [TextSelectionAnchor?], copy: String?) {
            _ = controller.handlePointerDown(pointPt: start, clickCount: 1, modifiers: [])
            for p in path { controller.handlePointerDrag(pointPt: p) }
            controller.handlePointerUp(pointPt: path.last ?? start)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            let range = [controller.textSelection.anchor, controller.textSelection.head]
            let copied = controller.copySelectionAsPlainText() ? NSPasteboard.yahui.string(forType: .string) : nil
            return (range, copied)
        }

        let intro = try line("Intro with bold words and code span then a link end.")
        let second = try line("Second paragraph here.")
        let after = try line("After table.")
        let itemOne = try line("item one")
        let prompt2 = try line("Second prompt line")
        let afterLen = (after.text as NSString).length
        let secondLen = (second.text as NSString).length

        // The reported case: a press right of and just below the end of a paragraph's short last line, dragged up
        // and to the left over blank space and across the paragraphs above. It selects as if the press were on
        // the line's end.
        try #require(itemOne.rectPt.minY - after.rectPt.maxY > 4)
        let belowEnd = CGPoint(x: after.rectPt.maxX + 60, y: after.rectPt.maxY + 1.5)
        let upLeft = [CGPoint(x: second.rectPt.maxX + 40, y: second.rectPt.midY), point(intro, 6)]
        let onText = try select(from: point(after, afterLen), through: upLeft)
        let fromBlank = try select(from: belowEnd, through: upLeft)
        #expect(onText.range[0] != nil)
        #expect(fromBlank.range == onText.range, "blank press anchors at the end of the line")
        #expect(fromBlank.copy == "with bold words and code span then a link end.\nSecond paragraph here.\nName\tValue\nalpha\tone\nbeta\ttwo\ngamma\tthree\nAfter table.")
        #expect(!controller.textSelection.selectionRects(atlas: atlas).isEmpty)

        // The drag's moving end over blank space: left of a line gives its start, right of it gives its end.
        let toBlank = try select(from: point(second, 7), through: [CGPoint(x: intro.rectPt.minX - 18, y: intro.rectPt.midY)])
        let toStart = try select(from: point(second, 7), through: [point(intro, 0)])
        #expect(toBlank.range == toStart.range)
        #expect(toBlank.copy == "Intro with bold words and code span then a link end.\nSecond ")

        // The gap between two rows (a user message and the reply under it): the nearer line by height.
        try #require(intro.rectPt.minY - prompt2.rectPt.maxY > 8)
        let inGap = CGPoint(x: point(intro, 6).x, y: intro.rectPt.minY - 3)
        let gapText = try select(from: point(intro, 6), through: [point(second, 6)])
        let gapBlank = try select(from: inGap, through: [point(second, 6)])
        #expect(gapBlank.range == gapText.range)
        #expect(gapBlank.copy == "with bold words and code span then a link end.\nSecond")

        // The margin left of the text column, dragged to the blank space right of the same line: the whole line.
        try #require(second.rectPt.minX > 24)
        let leftMargin = CGPoint(x: second.rectPt.minX - 20, y: second.rectPt.midY)
        let wholeText = try select(from: point(second, 0), through: [point(second, secondLen)])
        let wholeBlank = try select(from: leftMargin, through: [CGPoint(x: second.rectPt.maxX + 50, y: second.rectPt.midY + 2)])
        #expect(wholeBlank.range == wholeText.range)
        #expect(wholeBlank.copy == "Second paragraph here.")

        // A press and release on blank space without a drag clears the selection and selects nothing.
        _ = controller.handlePointerDown(pointPt: leftMargin, clickCount: 1, modifiers: [])
        controller.handlePointerUp(pointPt: leftMargin)
        #expect(!controller.textSelection.hasSelection)
        #expect(!controller.copySelectionAsPlainText())
    }

    @MainActor
    private static func openViewerFile(_ path: String, files: [String: String], oldSide: String = "", newSide: String = "",
                                       size: CGSize = CGSize(width: 680, height: 480), firstFrameBeforeContent: Bool = false)
        async throws -> (ZeroKitViewerController, ZeroKitViewerContainerView, MockViewerFilesAndGitAPI, AppModel) {
        let model = AppModel(storage: MemoryStorage())
        let api = MockViewerFilesAndGitAPI(files: files, oldSide: oldSide, newSide: newSide)
        model.filesOverride = api
        model.gitOverride = api
        let viewer = ZeroKitViewerController(model: model)
        let container = try ZeroKitViewerContainerView(controller: viewer)
        container.frame = NSRect(origin: .zero, size: size)
        container.layoutSubtreeIfNeeded()
        if firstFrameBeforeContent {
            _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        }
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: path), preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        if firstFrameBeforeContent {
            _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        }
        try await Task.sleep(for: .milliseconds(80))
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        return (viewer, container, api, model)
    }

    @MainActor
    @Test func viewerDragFromBlankSpaceSelectsFromTheNearestTextPosition() async throws {
        let source = "import Foundation\nfunc greet(name: String) -> String {\n    return name\n}"
        // The model is kept: the viewer holds it weakly.
        let (viewer, container, _, model) = try await Self.openViewerFile("Sources/Greet.swift", files: ["Sources/Greet.swift": source])
        defer { withExtendedLifetime(model) {} }
        let ctl = viewer.canvasController
        let canvas = container.canvasView
        let atlas = canvas.compositor.atlas
        let lines = ctl.textSelection.lines
        func line(_ text: String) throws -> SelectableLine { try #require(lines.first { $0.text == text }) }
        func point(_ l: SelectableLine, _ idx: Int) -> CGPoint { Self.caretPoint(l, idx, atlas: atlas) }
        func select(from start: CGPoint, through path: [CGPoint]) throws -> (pressed: Bool, range: [TextSelectionAnchor?], copy: String?) {
            let pressed = ctl.handlePointerDown(pointPt: start, clickCount: 1, modifiers: [])
            for p in path { ctl.handlePointerDrag(pointPt: p) }
            ctl.handlePointerUp(pointPt: path.last ?? start)
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            let range = [ctl.textSelection.anchor, ctl.textSelection.head]
            let copied = ctl.copyReadOnlySelection() ? NSPasteboard.yahui.string(forType: .string) : nil
            return (pressed, range, copied)
        }
        let importLine = try line("import Foundation")
        let funcLine = try line("func greet(name: String) -> String {")
        let returnLine = try line("    return name")
        let closing = try line("}")

        // Right of a line's end (and a little below its middle), dragged up and left to another line.
        let rightOfEnd = CGPoint(x: funcLine.rectPt.maxX + 80, y: funcLine.rectPt.midY + 3)
        let onText = try select(from: point(funcLine, (funcLine.text as NSString).length), through: [point(importLine, 7)])
        let fromBlank = try select(from: rightOfEnd, through: [CGPoint(x: importLine.rectPt.maxX + 120, y: importLine.rectPt.midY), point(importLine, 7)])
        #expect(onText.range[0] != nil)
        #expect(fromBlank.range == onText.range, "blank press anchors at the end of the line")
        #expect(fromBlank.copy == "Foundation\nfunc greet(name: String) -> String {")

        // Below the last line: the end of the text.
        let belowLast = CGPoint(x: closing.rectPt.minX + 200, y: closing.rectPt.maxY + 40)
        let endText = try select(from: point(closing, 1), through: [point(returnLine, 4)])
        let endBlank = try select(from: belowLast, through: [point(returnLine, 4)])
        #expect(endBlank.range == endText.range)
        #expect(endBlank.copy == "return name\n}")

        // The line-number gutter keeps its behaviour: a press there selects nothing and clears the selection.
        let inGutter = CGPoint(x: 8, y: importLine.rectPt.midY)
        try #require(inGutter.x < importLine.rectPt.minX - 12)
        let gutter = try select(from: inGutter, through: [point(returnLine, 4)])
        #expect(gutter.pressed == false)
        #expect(gutter.copy == nil)
    }

    @MainActor
    @Test func viewerScrollsSidewaysWhenWrapIsOff() async throws {
        let wide = "let wideLine = [" + (1...80).map(String.init).joined(separator: ", ") + "]"
        // The pane's first frame has no content; the file arrives after it.
        let (viewer, container, _, model) = try await Self.openViewerFile(
            "Sources/Wide.swift",
            files: ["Sources/Wide.swift": "import Foundation\n\(wide)\nlet done = true"],
            oldSide: "let a = 1\n\(wide)\nlet c = 3",
            newSide: "let a = 2\n\(wide)\nlet c = 3",
            // Wide enough for a diff side by side.
            size: CGSize(width: 960, height: 400),
            firstFrameBeforeContent: true
        )
        defer { withExtendedLifetime(model) {} }
        let ctl = viewer.canvasController
        let canvas = container.canvasView
        #expect(viewer.wrapLines == false)
        func wideMinX() throws -> CGFloat { try #require(ctl.textSelection.lines.first { $0.text == wide }).rectPt.minX }
        func swipe(_ dx: Float) {
            let pt = CGPoint(x: 300, y: 200)
            canvas.processScrollEvent(deltaX: dx, deltaY: 0, locationPt: pt, isPrecise: true, phase: .began, momentumPhase: [])
            canvas.processScrollEvent(deltaX: 0, deltaY: 0, locationPt: pt, isPrecise: true, phase: .ended, momentumPhase: [])
        }
        func expectScrollsSideways(_ view: String) throws {
            #expect(ctl.maxHorizontalOffset > 100, "\(view): the wide line is wider than the pane")
            let x0 = try wideMinX()
            swipe(60)
            #expect(abs(ctl.horizontalOffset - 60) < 0.5, "\(view): a sideways swipe scrolls")
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            #expect(abs((x0 - (try wideMinX())) - 60) < 0.5, "\(view): the text moved left by the swipe")
            swipe(-200)
            #expect(ctl.horizontalOffset == 0, "\(view): swiping back stops at the start")
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        }

        try expectScrollsSideways("source")

        let cf = ChangedFile(path: "Sources/Wide.swift", section: "unstaged", status: "modified",
                             old: GitSide(version: .head, path: "Sources/Wide.swift"), new: GitSide(version: .worktree, path: "Sources/Wide.swift"))
        model.openChange(machineId: "m1", workspaceId: "ws1", file: cf, pinned: true)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))
        viewer.setDiffLayout("split")
        viewer.setDiffLayout("unified")
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        try expectScrollsSideways("unified diff")
        viewer.setDiffLayout("split")
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        try expectScrollsSideways("split diff")
    }

    @MainActor
    @Test func viewerWidestLineFollowsAReloadThatKeepsTheFirstAndLastLines() async throws {
        let wide = "let wideLine = [" + (1...80).map(String.init).joined(separator: ", ") + "]"
        let path = "Sources/Reload.swift"
        let (viewer, container, api, model) = try await Self.openViewerFile(path, files: [path: "import Foundation\nlet short = 1\nlet done = true"],
                                                                             size: CGSize(width: 600, height: 400))
        defer { withExtendedLifetime(model) {} }
        let ctl = viewer.canvasController
        #expect(ctl.maxHorizontalOffset == 0)
        // The file changes on disk: same line count, same first and last lines, a new revision.
        api.files[path] = "import Foundation\n\(wide)\nlet done = true"
        api.revision = "rev2"
        viewer.command("retry")
        try await Task.sleep(for: .milliseconds(80))
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(ctl.textSelection.lines.contains { $0.text == wide })
        #expect(ctl.maxHorizontalOffset > 100, "the reloaded wide line can be scrolled to")
    }

    /// Presses at character `a.1` of drawn line `a.0`, drags to character `b.1` of drawn line `b.0`, releases, and
    /// draws a frame.
    @MainActor
    private static func viewerDrag(_ ctl: ZeroKitViewerCanvasController, _ canvas: ZeroKitCanvasView,
                                   from a: (SelectableLine, Int), to b: (SelectableLine, Int)) throws {
        let atlas = canvas.compositor.atlas
        let p1 = caretPoint(b.0, b.1, atlas: atlas)
        _ = ctl.handlePointerDown(pointPt: caretPoint(a.0, a.1, atlas: atlas), clickCount: 1, modifiers: [])
        ctl.handlePointerDrag(pointPt: p1)
        ctl.handlePointerUp(pointPt: p1)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
    }

    /// What copying the viewer's selection puts on the pasteboard named `pasteboard`; nil when it copies nothing.
    @MainActor
    private static func viewerCopy(_ ctl: ZeroKitViewerCanvasController, pasteboard: String) -> String? {
        YahuiPasteboard.$scoped.withValue(pasteboard) {
            NSPasteboard.yahui.clearContents()
            return ctl.copyReadOnlySelection() ? NSPasteboard.yahui.string(forType: .string) : nil
        }
    }

    @MainActor
    @Test func viewerCopyKeepsEmptyLinesIndentationAndTrailingSpaces() async throws {
        let fileLines = ["struct Sample {", "    let first = 1", "", "", "    let second = 2   ", "", "}"]
        let path = "Sources/Sample.swift"
        let (viewer, container, _, model) = try await Self.openViewerFile(path, files: [path: fileLines.joined(separator: "\n")])
        defer { withExtendedLifetime(model) {} }
        let pasteboard = "yahui-test-viewer-copy-\(UUID().uuidString)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        let ctl = viewer.canvasController
        let canvas = container.canvasView
        let atlas = canvas.compositor.atlas
        let rows = ctl.textSelection.lines
        try #require(rows.map(\.text) == fileLines)
        func copies(from a: (Int, Int), to b: (Int, Int)) throws -> String? {
            try Self.viewerDrag(ctl, canvas, from: (rows[a.0], a.1), to: (rows[b.0], b.1))
            return Self.viewerCopy(ctl, pasteboard: pasteboard)
        }
        // The rows that show selection: a highlight on the row's height; on an empty row it starts at the row's start.
        func highlightedRows() -> [Int] {
            let rects = ctl.selectionHighlightRects(atlas: atlas)
            return rows.indices.filter { i in
                rects.contains { r in
                    r.minY <= rows[i].rectPt.midY && rows[i].rectPt.midY <= r.maxY
                        && (!rows[i].text.isEmpty || abs(r.minX - rows[i].rectPt.minX) < 1)
                }
            }
        }

        // Across indented lines, two empty lines, a line ending in spaces and another empty line.
        #expect(try copies(from: (0, 7), to: (6, 1)) == "Sample {\n    let first = 1\n\n\n    let second = 2   \n\n}")
        #expect(highlightedRows() == [0, 1, 2, 3, 4, 5, 6])
        // From a line's end: its line break and the empty lines after it.
        #expect(try copies(from: (1, 17), to: (4, 8)) == "\n\n\n    let ")
        #expect(highlightedRows() == [1, 2, 3, 4])
        // Ending at the start of an empty line: up to and including the line break before it.
        #expect(try copies(from: (4, 4), to: (5, 0)) == "let second = 2   \n")
        #expect(highlightedRows() == [4])
        // From the start of an empty line, dragged upwards.
        #expect(try copies(from: (3, 0), to: (1, 8)) == "first = 1\n\n")
        #expect(highlightedRows() == [1, 2])
    }

    @MainActor
    @Test func viewerCopyKeepsASoftWrappedLineWhole() async throws {
        let words = ["alpha", "bravo", "charlie", "delta", "echo", "foxtrot", "golf", "hotel", "india", "juliet",
                     "kilo", "lima", "mike", "november", "oscar", "papa"]
        let long = "    let note = \"" + words.joined(separator: " ") + "\""
        let fileLines = ["func wrapped() {", long, "", "    return", "}"]
        let paragraph = "This paragraph is long enough to wrap onto several lines in a narrow pane, and every wrap point is a space."
        let path = "Sources/Wrapped.swift"
        let (viewer, container, _, model) = try await Self.openViewerFile(
            path,
            files: [path: fileLines.joined(separator: "\n"), "Notes.md": "# Notes\n\n\(paragraph)\n\n## Next steps\n"],
            size: CGSize(width: 420, height: 400)
        )
        defer { withExtendedLifetime(model) {} }
        let pasteboard = "yahui-test-viewer-copy-\(UUID().uuidString)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        let ctl = viewer.canvasController
        let canvas = container.canvasView
        viewer.command("toggleWrap")
        #expect(viewer.wrapLines)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        var rows = ctl.textSelection.lines
        func line(_ text: String) throws -> SelectableLine { try #require(rows.first { $0.text == text }) }
        let segments = rows.filter { !$0.text.isEmpty && $0.text != long && long.contains($0.text) }
        try #require(segments.count >= 2, "the long line wraps")
        try #require(segments.map(\.text).joined() == long)
        let first = segments[0], last = segments[segments.count - 1]
        let longNS = long as NSString

        // Across the wrapped line: no line break at its wrap points.
        try Self.viewerDrag(ctl, canvas, from: (try line("func wrapped() {"), 5), to: (try line("    return"), 6))
        #expect(Self.viewerCopy(ctl, pasteboard: pasteboard) == "wrapped() {\n\(long)\n\n    re")
        // Inside the wrapped line, from its first row to its last.
        try Self.viewerDrag(ctl, canvas, from: (first, 4), to: (last, 3))
        let lastStart = longNS.length - (last.text as NSString).length
        #expect(Self.viewerCopy(ctl, pasteboard: pasteboard) == longNS.substring(with: NSRange(location: 4, length: lastStart + 3 - 4)))

        // A Markdown preview paragraph wrapped in the pane copies as one line.
        model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: "Notes.md"), preview: false)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))
        // A Markdown file opens in Source.
        viewer.command("togglePreview")
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        rows = ctl.textSelection.lines
        let paraRows = rows.filter { !$0.text.isEmpty && paragraph.contains($0.text) }
        try #require(paraRows.count >= 2, "the paragraph wraps")
        try Self.viewerDrag(ctl, canvas, from: (paraRows[0], 5), to: (try line("Next steps"), 4))
        #expect(Self.viewerCopy(ctl, pasteboard: pasteboard) == String(paragraph.dropFirst(5)) + "\nNext")
    }

    @MainActor
    @Test func viewerDiffCopyKeepsEmptyLinesInUnifiedAndSplitLayouts() async throws {
        let path = "Sources/Pair.swift"
        let (viewer, container, _, model) = try await Self.openViewerFile(
            path,
            files: [path: "let a = 1"],
            oldSide: "let a = 1\n\nlet b = 2\n    let c = 3  \nlet d = 4",
            newSide: "let a = 1\n\nlet b = 20\n\n    let c = 3  \nlet d = 4",
            // Wide enough for a diff side by side.
            size: CGSize(width: 960, height: 480)
        )
        defer { withExtendedLifetime(model) {} }
        let pasteboard = "yahui-test-viewer-copy-\(UUID().uuidString)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        let ctl = viewer.canvasController
        let canvas = container.canvasView
        let cf = ChangedFile(path: path, section: "unstaged", status: "modified",
                             old: GitSide(version: .head, path: path), new: GitSide(version: .worktree, path: path))
        model.openChange(machineId: "m1", workspaceId: "ws1", file: cf, pinned: true)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))

        // Unified: a selection copies the text of each line, without the +/- marks or line numbers.
        viewer.setDiffLayout("unified")
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let unified = ctl.textSelection.lines
        try #require(unified.map(\.text) == ["let a = 1", "", "let b = 2", "let b = 20", "", "    let c = 3  ", "let d = 4"])
        try Self.viewerDrag(ctl, canvas, from: (unified[0], 4), to: (unified[5], 15))
        #expect(Self.viewerCopy(ctl, pasteboard: pasteboard) == "a = 1\n\nlet b = 2\nlet b = 20\n\n    let c = 3  ")

        // Split: a selection stays on the side it starts on and copies that side's lines.
        viewer.setDiffLayout("split")
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let mid = canvas.bounds.midX
        let left = ctl.textSelection.lines.filter { $0.rectPt.minX < mid }
        let right = ctl.textSelection.lines.filter { $0.rectPt.minX >= mid }
        try #require(left.map(\.text) == ["let a = 1", "", "let b = 2", "    let c = 3  ", "let d = 4"])
        try #require(right.map(\.text) == ["let a = 1", "", "let b = 20", "", "    let c = 3  ", "let d = 4"])
        try Self.viewerDrag(ctl, canvas, from: (left[0], 4), to: (left[3], 15))
        #expect(Self.viewerCopy(ctl, pasteboard: pasteboard) == "a = 1\n\nlet b = 2\n    let c = 3  ")
        try Self.viewerDrag(ctl, canvas, from: (right[2], 4), to: (right[4], 4))
        #expect(Self.viewerCopy(ctl, pasteboard: pasteboard) == "b = 20\n\n    ")
        // Dragged across into the other side: the selection keeps to the side it started on.
        _ = ctl.handlePointerDown(pointPt: Self.caretPoint(left[0], 4, atlas: canvas.compositor.atlas), clickCount: 1, modifiers: [])
        let intoRight = CGPoint(x: right[2].rectPt.minX + 30, y: right[2].rectPt.midY)
        ctl.handlePointerDrag(pointPt: intoRight)
        ctl.handlePointerUp(pointPt: intoRight)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(Self.viewerCopy(ctl, pasteboard: pasteboard) == "a = 1\n\nlet b = 2")
    }

    @MainActor
    @Test func viewerAnswersTheStandardCopyCommandAfterAClick() async throws {
        let path = "Sources/Copy.swift"
        let (viewer, container, _, model) = try await Self.openViewerFile(path, files: [path: "let first = 1\n\nlet third = 3"])
        defer { withExtendedLifetime(model) {} }
        let pasteboard = "yahui-test-viewer-copy-\(UUID().uuidString)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 680, height: 480), styleMask: [.titled], backing: .buffered, defer: true)
        window.contentView = container
        container.layoutSubtreeIfNeeded()
        let ctl = viewer.canvasController
        let canvas = container.canvasView
        let atlas = canvas.compositor.atlas
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let rows = ctl.textSelection.lines
        try #require(rows.map(\.text) == ["let first = 1", "", "let third = 3"])

        func mouse(_ type: NSEvent.EventType, _ pt: CGPoint) throws -> NSEvent {
            try #require(NSEvent.mouseEvent(with: type, location: canvas.convert(pt, to: nil), modifierFlags: [], timestamp: 0,
                                            windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
        }
        func click(_ a: CGPoint, dragTo b: CGPoint? = nil) throws {
            canvas.mouseDown(with: try mouse(.leftMouseDown, a))
            if let b { canvas.mouseDragged(with: try mouse(.leftMouseDragged, b)) }
            canvas.mouseUp(with: try mouse(.leftMouseUp, b ?? a))
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        }
        // Edit › Copy (⌘C) goes to the first responder, or the first responder after it that implements copy.
        let copyItem = NSMenuItem(title: "Copy", action: #selector(NSText.copy(_:)), keyEquivalent: "c")
        func copyTarget() -> NSResponder? {
            var r = window.firstResponder
            while let cur = r {
                if cur.responds(to: #selector(NSText.copy(_:))) { return cur }
                r = cur.nextResponder
            }
            return nil
        }
        func copyEnabled() -> Bool {
            guard let t = copyTarget() else { return false }
            return (t as? NSMenuItemValidation)?.validateMenuItem(copyItem) ?? true
        }
        func performCopy() -> String? {
            YahuiPasteboard.$scoped.withValue(pasteboard) {
                NSPasteboard.yahui.clearContents()
                _ = window.firstResponder?.tryToPerform(#selector(NSText.copy(_:)), with: copyItem)
                return NSPasteboard.yahui.string(forType: .string)
            }
        }

        // A click on the text makes the viewer the first responder; with nothing selected Copy is off.
        try click(Self.caretPoint(rows[0], 4, atlas: atlas))
        #expect(window.firstResponder === canvas)
        #expect(!ctl.textSelection.hasSelection)
        #expect(!copyEnabled())
        // A drag selects; Copy is on and copies the selection.
        try click(Self.caretPoint(rows[0], 4, atlas: atlas), dragTo: Self.caretPoint(rows[2], 9, atlas: atlas))
        #expect(window.firstResponder === canvas)
        #expect(copyEnabled())
        #expect(performCopy() == "first = 1\n\nlet third")
        // The context menu's Copy is the same command.
        let menu = try #require(ctl.contextMenu(at: Self.caretPoint(rows[0], 6, atlas: atlas), hit: nil, defaultMenu: nil))
        let menuCopy = try #require(menu.items.first { $0.title == "Copy" })
        #expect(menuCopy.action == #selector(NSText.copy(_:)))
        #expect((menuCopy.target as? NSMenuItemValidation)?.validateMenuItem(menuCopy) == true)
        // A click in the line-number gutter clears the selection, and Copy is off again.
        try click(CGPoint(x: 8, y: rows[0].rectPt.midY))
        #expect(!ctl.textSelection.hasSelection)
        #expect(!copyEnabled())
    }

    // MARK: - Viewer: the saved state of its tabs

    /// A file panel showing owner `m1/t/t1` with `files` opened in it (and a diff tab for each of `diffs`); the
    /// tab ids by path (`diff:` before a diff tab's path).
    @MainActor
    private static func viewerPanel(files: [String: String], diffs: [String] = [], oldSide: String = "", newSide: String = "")
        -> (model: AppModel, ids: [String: String]) {
        let model = AppModel(storage: MemoryStorage())
        let api = MockViewerFilesAndGitAPI(files: files, oldSide: oldSide, newSide: newSide)
        model.filesOverride = api
        model.gitOverride = api
        let panel = model.filePanel
        panel.show(key: "m1/t/t1", fallback: .narrow)
        for path in files.keys.sorted() {
            panel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: path), preview: false)
        }
        for path in diffs {
            model.openChange(machineId: "m1", workspaceId: "ws1",
                             file: ChangedFile(path: path, section: "unstaged", status: "modified",
                                               old: GitSide(version: .head, path: path), new: GitSide(version: .worktree, path: path)),
                             pinned: true)
        }
        panel.pendingOpen = nil
        var ids: [String: String] = [:]
        for (id, ref) in panel.current.files { ids[ref.diff == nil ? ref.path : "diff:" + ref.path] = id }
        return (model, ids)
    }

    /// Saves `tabs` as the shown owner's tab list, the way the web viewer reports it (`tabsChanged`).
    @MainActor
    private static func saveViewerTabs(_ tabs: [[String: Any]], active: String?, in model: AppModel) throws {
        var top: [String: Any] = ["tabs": tabs]
        if let active { top["active"] = active }
        model.filePanel.pageTabsChanged(String(decoding: try JSONSerialization.data(withJSONObject: top), as: UTF8.self))
    }

    /// A new ZeroKit viewer showing the panel's owner, its active tab read and drawn.
    @MainActor
    private static func showSavedViewer(_ model: AppModel, size: CGSize = CGSize(width: 680, height: 480)) async throws
        -> (ZeroKitViewerController, ZeroKitViewerContainerView) {
        let viewer = ZeroKitViewerController(model: model)
        let container = try ZeroKitViewerContainerView(controller: viewer)
        container.frame = NSRect(origin: .zero, size: size)
        container.layoutSubtreeIfNeeded()
        viewer.show(key: model.filePanel.key)
        try await Task.sleep(for: .milliseconds(80))
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        return (viewer, container)
    }

    /// The saved tab entries by tab id.
    @MainActor
    private static func savedViewerEntries(_ model: AppModel) -> [String: [String: Any]] {
        var out: [String: [String: Any]] = [:]
        for e in model.filePanel.current.pageTabs().tabs {
            if let id = e["tabId"] as? String { out[id] = e }
        }
        return out
    }

    /// Two JSON values are the same (null included); a missing value is the same as nothing else.
    private static func sameJSON(_ a: Any?, _ b: Any?) -> Bool {
        guard let a, let b else { return false }
        let da = try? JSONSerialization.data(withJSONObject: [a], options: .sortedKeys)
        let db = try? JSONSerialization.data(withJSONObject: [b], options: .sortedKeys)
        return da != nil && da == db
    }

    @MainActor
    @Test func viewerKeepsEverySavedTabFieldItDoesNotChange() async throws {
        let source = (1...200).map { "let value\($0) = \($0)" }.joined(separator: "\n")
        let (model, ids) = Self.viewerPanel(files: ["Sources/Alpha.swift": source, "Notes/Guide.md": "# Guide\n\nPlain words for a guide.\n"],
                                            diffs: ["Sources/Beta.swift"], oldSide: "let beta = 1\n", newSide: "let beta = 2\n")
        defer { withExtendedLifetime(model) {} }
        let alpha = try #require(ids["Sources/Alpha.swift"])
        let guide = try #require(ids["Notes/Guide.md"])
        let beta = try #require(ids["diff:Sources/Beta.swift"])
        // The tab list as the web viewer saves it, with a field neither viewer knows.
        let saved: [[String: Any]] = [
            ["tabId": alpha, "path": "Sources/Alpha.swift", "displayName": "Alpha.swift", "rootLabel": "project",
             "absolutePath": "/Users/example/project/Sources/Alpha.swift", "preview": false,
             "view": ["scroll": ["line": 12, "offset": 3], "selection": ["anchor": 40, "head": 52], "wrap": NSNull(), "mode": "source"],
             "laterField": ["kept": true, "count": 2]],
            ["tabId": guide, "path": "Notes/Guide.md", "displayName": "Guide.md", "rootLabel": "project", "absolutePath": NSNull(),
             "preview": false, "view": ["scroll": NSNull(), "selection": ["anchor": 2, "head": 7], "wrap": true, "mode": "preview"]],
            ["tabId": beta, "path": "Sources/Beta.swift", "displayName": "Beta.swift", "rootLabel": "project", "absolutePath": NSNull(),
             "preview": false, "view": ["scroll": NSNull(), "selection": NSNull(), "wrap": NSNull(), "mode": "source"],
             "diff": ["section": "unstaged", "status": "modified", "oldPath": NSNull(), "sectionLabel": "Unstaged"]],
        ]
        try Self.saveViewerTabs(saved, active: alpha, in: model)

        let (viewer, container) = try await Self.showSavedViewer(model)
        #expect(viewer.tabs.map(\.id) == [alpha, guide, beta])
        // Another tab shown, its wrap toggled, back, a third tab closed.
        viewer.selectTab(guide)
        try await Task.sleep(for: .milliseconds(80))
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        viewer.command("toggleWrap")
        viewer.selectTab(alpha)
        viewer.closeTab(beta)
        try await Task.sleep(for: .milliseconds(80))
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        try await Task.sleep(for: .milliseconds(20))

        let (tabs, active) = model.filePanel.current.pageTabs()
        #expect(active == alpha)
        #expect(tabs.compactMap { $0["tabId"] as? String } == [alpha, guide])
        let entries = Self.savedViewerEntries(model)
        // Every field saved before keeps its value; the one thing changed here (the guide's wrap) is written.
        var guideWant = saved[1]
        guideWant["view"] = (saved[1]["view"] as? [String: Any] ?? [:]).merging(["wrap": false]) { $1 }
        for (id, want) in [(alpha, saved[0]), (guide, guideWant)] {
            let got = entries[id] ?? [:]
            for (key, value) in want where key != "view" {
                #expect(Self.sameJSON(got[key], value), "\(key) of \(id): \(String(describing: got[key]))")
            }
            let gotView = got["view"] as? [String: Any] ?? [:]
            for (key, value) in want["view"] as? [String: Any] ?? [:] {
                #expect(Self.sameJSON(gotView[key], value), "view.\(key) of \(id): \(String(describing: gotView[key]))")
            }
        }
    }

    @MainActor
    @Test func viewerKeepsWrapAndMarkdownModePerTabAndRestoresThem() async throws {
        let model = AppModel(storage: MemoryStorage())
        let api = MockViewerFilesAndGitAPI(files: ["Sources/One.swift": "let one = 1\n", "Docs/Two.md": "# Two\n\nSome text.\n"],
                                           oldSide: "", newSide: "")
        model.filesOverride = api
        model.gitOverride = api
        model.filePanel.show(key: "m1/t/t1", fallback: .narrow)
        let viewer = ZeroKitViewerController(model: model)
        let container = try ZeroKitViewerContainerView(controller: viewer)
        container.frame = NSRect(origin: .zero, size: CGSize(width: 680, height: 480))
        container.layoutSubtreeIfNeeded()
        viewer.show(key: "m1/t/t1")
        for path in ["Sources/One.swift", "Docs/Two.md"] {
            model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: path), preview: false)
            if let p = model.filePanel.pendingOpen { viewer.open(p) }
            try await Task.sleep(for: .milliseconds(80))
        }
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        let one = try #require(viewer.tabs.first { $0.file.path == "Sources/One.swift" }?.id)
        let two = try #require(viewer.tabs.first { $0.file.path == "Docs/Two.md" }?.id)

        // A Markdown file opens in Source, with wrap off.
        #expect(viewer.activeTabId == two)
        #expect(viewer.activeTab?.showMarkdownSource == true)
        #expect(!viewer.wrapLines)
        viewer.command("toggleWrap")
        viewer.command("togglePreview")
        #expect(viewer.wrapLines)
        #expect(viewer.activeTab?.showMarkdownSource == false)
        // Wrap belongs to the tab.
        viewer.selectTab(one)
        #expect(!viewer.wrapLines)
        viewer.selectTab(two)
        #expect(viewer.wrapLines)

        // Saved in the web viewer's values; a tab opened here also saves what the web viewer rebuilds it from.
        let entries = Self.savedViewerEntries(model)
        let twoView = entries[two]?["view"] as? [String: Any]
        let oneView = entries[one]?["view"] as? [String: Any]
        #expect(twoView?["wrap"] as? Bool == true)
        #expect(twoView?["mode"] as? String == "preview")
        #expect(oneView?["mode"] as? String == "source")
        #expect((oneView?["wrap"] as? Bool ?? false) == false)
        #expect(entries[one]?["path"] as? String == "Sources/One.swift")
        #expect(entries[one]?["displayName"] as? String == "One.swift")
        #expect(entries[one]?["rootLabel"] is String)
        #expect(entries[one]?.keys.contains("absolutePath") == true)

        // Read back by a new viewer, as after a relaunch.
        let (again, _) = try await Self.showSavedViewer(model)
        #expect(again.tabs.map(\.id) == [one, two])
        #expect(again.activeTabId == two)
        #expect(again.wrapLines)
        #expect(again.activeTab?.showMarkdownSource == false)
        again.selectTab(one)
        #expect(!again.wrapLines)
        #expect(again.activeTab?.showMarkdownSource == true)
    }

    @MainActor
    @Test func viewerRestoresAndSavesTheFirstShownLineAsTheWebViewerDoes() async throws {
        let source = (1...300).map { "let value\($0) = \($0)" }.joined(separator: "\n")
        let (model, ids) = Self.viewerPanel(files: ["Sources/Long.swift": source])
        defer { withExtendedLifetime(model) {} }
        let long = try #require(ids["Sources/Long.swift"])
        try Self.saveViewerTabs([["tabId": long, "path": "Sources/Long.swift", "displayName": "Long.swift", "rootLabel": "project",
                                  "absolutePath": NSNull(), "preview": false,
                                  "view": ["scroll": ["line": 40, "offset": 0], "selection": NSNull(), "wrap": NSNull(), "mode": "source"]]],
                                active: long, in: model)
        let (viewer, container) = try await Self.showSavedViewer(model)
        let ctl = viewer.canvasController
        func firstShownLine() -> String? { ctl.textSelection.lines.first { $0.rectPt.minY <= 0.5 && $0.rectPt.maxY > 0.5 }?.text }
        func savedScroll() -> [String: Any]? {
            (Self.savedViewerEntries(model)[long]?["view"] as? [String: Any])?["scroll"] as? [String: Any]
        }

        // The saved first line is the first line shown.
        #expect(firstShownLine() == "let value40 = 40")
        // Scrolled: the new first line, and how far it is scrolled past, are saved in the same encoding.
        ctl.scroll.snapTo(995)
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        try await Task.sleep(for: .milliseconds(20))
        #expect(firstShownLine() == "let value50 = 50")
        #expect(savedScroll()?["line"] as? Int == 50)
        #expect(savedScroll()?["offset"] as? Int == 5)
        // Wrap toggled: the same line stays first.
        viewer.command("toggleWrap")
        _ = try container.canvasView.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(firstShownLine() == "let value50 = 50")
    }

    @MainActor
    @Test func viewerShowsADiffSideBySideOnlyWhenThePaneIsWide() async throws {
        let path = "Sources/Pair.swift"
        let (viewer, container, _, model) = try await Self.openViewerFile(path, files: [path: "let a = 1"],
                                                                         oldSide: "let a = 1\nlet b = 2\n", newSide: "let a = 1\nlet b = 3\n")
        defer { withExtendedLifetime(model) {} }
        let canvas = container.canvasView
        let cf = ChangedFile(path: path, section: "unstaged", status: "modified",
                             old: GitSide(version: .head, path: path), new: GitSide(version: .worktree, path: path))
        model.openChange(machineId: "m1", workspaceId: "ws1", file: cf, pinned: true)
        if let p = model.filePanel.pendingOpen { viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))
        viewer.setDiffLayout("split")
        func sideBySide(width: CGFloat) throws -> Bool {
            container.setFrameSize(NSSize(width: width, height: 480))
            _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            let mid = canvas.bounds.midX
            return viewer.canvasController.textSelection.lines.contains { $0.rectPt.minX >= mid }
        }
        #expect(try !sideBySide(width: 680), "narrow: one column")
        #expect(try !sideBySide(width: 899), "narrow: one column")
        #expect(try sideBySide(width: 900), "wide: side by side")
        #expect(try !sideBySide(width: 680))
        viewer.setMaximized(true)
        #expect(try sideBySide(width: 680), "maximised: side by side")
        // The layout the user chose stays.
        #expect(model.filePanel.diffLayout == "split")
    }

    // MARK: - Viewer: read-only keys

    /// A viewer in a window, its file read and drawn, beside a view that can take the keyboard instead.
    @MainActor
    private static func hostedViewer(_ path: String, files: [String: String], oldSide: String = "", newSide: String = "",
                                     size: CGSize = CGSize(width: 680, height: 480)) async throws -> ViewerKeyHost {
        let (viewer, container, _, model) = try await Self.openViewerFile(path, files: files, oldSide: oldSide, newSide: newSide, size: size)
        let host = ViewerKeyHost(viewer: viewer, container: container, model: model, size: size)
        try host.frame()
        return host
    }

    private static func functionKey(_ k: Int) -> String { String(Character(Unicode.Scalar(UInt32(k))!)) }

    @MainActor
    @Test func viewerSelectAllKeySelectsTheWholeTextOfTheView() async throws {
        let fileLines = (1...120).map { "let item\($0) = \($0)" }
        let path = "Sources/Many.swift"
        let host = try await Self.hostedViewer(path, files: [path: fileLines.joined(separator: "\n"),
                                                             "Docs/Page.md": "# Page\n\nFirst paragraph.\n\n- a list item\n\nLast paragraph.\n"],
                                               oldSide: "let a = 1\nlet b = 2\n", newSide: "let a = 1\nlet b = 3\nlet c = 4\n",
                                               size: CGSize(width: 960, height: 480))
        let pasteboard = "yahui-test-viewer-copy-\(UUID().uuidString)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        let atlas = host.canvas.compositor.atlas

        // The source view: the whole file, the lines not drawn too.
        try host.click(Self.caretPoint(host.ctl.textSelection.lines[0], 2, atlas: atlas))
        try #require(host.window.firstResponder === host.canvas)
        try host.press(0, "a", .command)
        #expect(host.copy(pasteboard) == fileLines.joined(separator: "\n"))
        // With the keyboard in another view the viewer's selection stays as it is.
        host.ctl.textSelection.clear()
        host.window.makeFirstResponder(host.other)
        try host.press(0, "a", .command)
        #expect(!host.ctl.textSelection.hasSelection)
        #expect(host.other.keys == 1)

        // A side-by-side diff: the column clicked in.
        let cf = ChangedFile(path: path, section: "unstaged", status: "modified",
                             old: GitSide(version: .head, path: path), new: GitSide(version: .worktree, path: path))
        host.model.openChange(machineId: "m1", workspaceId: "ws1", file: cf, pinned: true)
        if let p = host.model.filePanel.pendingOpen { host.viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))
        host.viewer.setDiffLayout("split")
        try host.frame()
        let mid = host.canvas.bounds.midX
        let right = try #require(host.ctl.textSelection.lines.first { $0.rectPt.minX >= mid && !$0.text.isEmpty })
        let left = try #require(host.ctl.textSelection.lines.first { $0.rectPt.minX < mid && !$0.text.isEmpty })
        try host.click(Self.caretPoint(right, 1, atlas: atlas))
        try host.press(0, "a", .command)
        #expect(host.copy(pasteboard) == "let a = 1\nlet b = 3\nlet c = 4")
        try host.click(Self.caretPoint(left, 1, atlas: atlas))
        try host.press(0, "a", .command)
        #expect(host.copy(pasteboard) == "let a = 1\nlet b = 2")
        // A unified diff: its text.
        host.viewer.setDiffLayout("unified")
        try host.frame()
        try host.click(Self.caretPoint(host.ctl.textSelection.lines[0], 1, atlas: atlas))
        try host.press(0, "a", .command)
        #expect(host.copy(pasteboard) == "let a = 1\nlet b = 2\nlet b = 3\nlet c = 4")

        // A Markdown preview: its selectable text.
        host.model.filePanel.open(FileRef(machineId: "m1", scope: .workspace("ws1"), path: "Docs/Page.md"), preview: false)
        if let p = host.model.filePanel.pendingOpen { host.viewer.open(p) }
        try await Task.sleep(for: .milliseconds(80))
        if host.viewer.activeTab?.showMarkdownSource == true { host.viewer.command("togglePreview") }
        try host.frame()
        let para = try #require(host.ctl.textSelection.lines.first { $0.text == "First paragraph." })
        try host.click(Self.caretPoint(para, 2, atlas: atlas))
        try host.press(0, "a", .command)
        #expect(host.copy(pasteboard) == "Page\nFirst paragraph.\nLast paragraph.")
    }

    @MainActor
    @Test func viewerShiftClickExtendsTheSelectionFromItsAnchor() async throws {
        let path = "Sources/Shift.swift"
        let host = try await Self.hostedViewer(path, files: [path: "let first = 1\n\nlet third = 3"])
        let pasteboard = "yahui-test-viewer-copy-\(UUID().uuidString)"
        defer { NSPasteboard(name: NSPasteboard.Name(pasteboard)).releaseGlobally() }
        let atlas = host.canvas.compositor.atlas
        let rows = host.ctl.textSelection.lines
        try #require(rows.map(\.text) == ["let first = 1", "", "let third = 3"])

        try host.click(Self.caretPoint(rows[0], 4, atlas: atlas))
        #expect(!host.ctl.textSelection.hasSelection)
        try host.click(Self.caretPoint(rows[2], 9, atlas: atlas), flags: .shift)
        #expect(host.copy(pasteboard) == "first = 1\n\nlet third")
        // Again: from the same anchor.
        try host.click(Self.caretPoint(rows[0], 8, atlas: atlas), flags: .shift)
        #expect(host.copy(pasteboard) == "firs")
        // A click without Shift starts again.
        try host.click(Self.caretPoint(rows[2], 4, atlas: atlas))
        #expect(!host.ctl.textSelection.hasSelection)
    }

    @MainActor
    @Test func viewerScrollsByKeyboard() async throws {
        let wide = "let wideLine = [" + (1...80).map(String.init).joined(separator: ", ") + "]"
        let fileLines = ["import Foundation", wide] + (3...300).map { "let value\($0) = \($0)" }
        let path = "Sources/Keys.swift"
        let host = try await Self.hostedViewer(path, files: [path: fileLines.joined(separator: "\n")])
        let atlas = host.canvas.compositor.atlas
        try host.click(Self.caretPoint(host.ctl.textSelection.lines[0], 1, atlas: atlas))
        try #require(host.window.firstResponder === host.canvas)
        let up = Self.functionKey(NSUpArrowFunctionKey), down = Self.functionKey(NSDownArrowFunctionKey)
        let leftKey = Self.functionKey(NSLeftArrowFunctionKey), rightKey = Self.functionKey(NSRightArrowFunctionKey)
        let arrow: NSEvent.ModifierFlags = [.function, .numericPad]
        func offset() -> Float { host.ctl.scroll.offset }
        let line: Float = 20
        let page: Float = 480 - line

        try host.press(125, down, arrow)
        #expect(offset() == line, "↓: one line")
        try host.press(126, up, arrow)
        #expect(offset() == 0, "↑: one line")
        try host.press(121, Self.functionKey(NSPageDownFunctionKey), .function)
        #expect(offset() == page, "Page Down: a page less a line")
        try host.press(49, " ")
        #expect(offset() == 2 * page, "Space: a page")
        try host.press(49, " ", .shift)
        #expect(offset() == page, "Shift-Space: a page back")
        try host.press(116, Self.functionKey(NSPageUpFunctionKey), .function)
        #expect(offset() == 0, "Page Up")
        let bottom = host.ctl.scroll.maxOffset
        #expect(bottom > 2 * page)
        try host.press(119, Self.functionKey(NSEndFunctionKey), .function)
        #expect(offset() == bottom, "End")
        try host.press(115, Self.functionKey(NSHomeFunctionKey), .function)
        #expect(offset() == 0, "Home")
        try host.press(125, down, arrow.union(.command))
        #expect(offset() == bottom, "⌘↓")
        try host.press(126, up, arrow.union(.command))
        #expect(offset() == 0, "⌘↑")

        // Sideways, while the widest line is wider than the pane.
        try host.frame()
        #expect(host.ctl.maxHorizontalOffset > 100)
        try host.press(124, rightKey, arrow)
        let step = host.ctl.horizontalOffset
        #expect(step > 10 && step < 60, "→: a few characters, got \(step)")
        try host.press(124, rightKey, arrow)
        #expect(abs(host.ctl.horizontalOffset - 2 * step) < 0.01)
        try host.press(123, leftKey, arrow)
        try host.press(123, leftKey, arrow)
        #expect(host.ctl.horizontalOffset == 0, "←")

        // With the keyboard in another view the viewer does not move.
        host.window.makeFirstResponder(host.other)
        try host.press(125, down, arrow)
        try host.press(49, " ")
        try host.press(125, down, arrow.union(.command))
        try host.press(124, rightKey, arrow)
        #expect(offset() == 0)
        #expect(host.ctl.horizontalOffset == 0)
        #expect(host.other.keys == 4)
    }

    @MainActor
    @Test func viewerFindKeysUseTheSelectionAndStepThroughMatches() async throws {
        let path = "Sources/Find.swift"
        let host = try await Self.hostedViewer(path, files: [path: "let needle = 1\nlet other = needle\nlet needle2 = other"])
        let atlas = host.canvas.compositor.atlas
        let rows = host.ctl.textSelection.lines
        try #require(rows.map(\.text) == ["let needle = 1", "let other = needle", "let needle2 = other"])
        let viewer = host.viewer

        // ⌘F with a selection on one line: the selection is the query.
        try host.click(Self.caretPoint(rows[0], 4, atlas: atlas), dragTo: Self.caretPoint(rows[0], 10, atlas: atlas))
        try host.press(3, "f", .command)
        #expect(viewer.findBarVisible)
        #expect(viewer.findQuery == "needle")
        #expect(viewer.findMatches.count == 3)
        #expect(viewer.findMatchIndex == 0)
        try host.press(5, "g", .command)
        #expect(viewer.findMatchIndex == 1, "⌘G: next")
        try host.press(5, "g", [.command, .shift])
        #expect(viewer.findMatchIndex == 0, "⇧⌘G: previous")
        // ⌘E: the selection becomes the query.
        try host.click(Self.caretPoint(rows[1], 4, atlas: atlas), dragTo: Self.caretPoint(rows[1], 9, atlas: atlas))
        try host.press(14, "e", .command)
        #expect(viewer.findQuery == "other")
        #expect(viewer.findMatches.count == 2)
        // Esc closes the find bar; the viewer keeps the keyboard.
        try host.press(53, "\u{1b}")
        #expect(!viewer.findBarVisible)
        #expect(host.window.firstResponder === host.canvas)
        // A selection over two lines is not a query.
        try host.click(Self.caretPoint(rows[0], 4, atlas: atlas), dragTo: Self.caretPoint(rows[1], 3, atlas: atlas))
        try host.press(3, "f", .command)
        #expect(viewer.findBarVisible)
        #expect(viewer.findQuery == "other")
    }

    @MainActor
    @Test func viewerAnswersTheEditMenusFindItems() async throws {
        let path = "Sources/Menu.swift"
        let host = try await Self.hostedViewer(path, files: [path: "let needle = 1\nlet other = needle\nlet needle2 = other"])
        let atlas = host.canvas.compositor.atlas
        let rows = host.ctl.textSelection.lines
        let viewer = host.viewer
        func item(_ action: Selector, _ tag: Int) -> NSMenuItem {
            let i = NSMenuItem(title: "", action: action, keyEquivalent: "")
            i.tag = tag
            return i
        }
        let textFinder = #selector(NSResponder.performTextFinderAction(_:))
        let findPanel = #selector(NSTextView.performFindPanelAction(_:))

        try host.click(Self.caretPoint(rows[0], 4, atlas: atlas), dragTo: Self.caretPoint(rows[0], 10, atlas: atlas))
        // Use Selection for Find.
        #expect(host.enabled(item(textFinder, 7)))
        #expect(host.perform(item(textFinder, 7)))
        #expect(viewer.findQuery == "needle")
        // Find…, Find Next, Find Previous.
        #expect(host.enabled(item(textFinder, 1)))
        #expect(host.perform(item(textFinder, 1)))
        #expect(viewer.findBarVisible)
        #expect(host.perform(item(textFinder, 2)))
        #expect(viewer.findMatchIndex == 1)
        #expect(host.perform(item(findPanel, 3)))
        #expect(viewer.findMatchIndex == 0)
        // Replace does not apply to a read-only view.
        #expect(!host.enabled(item(textFinder, 12)))
    }

    @MainActor
    @Test func viewerFindBarGivesTheKeyboardBackWhenItCloses() async throws {
        let path = "Sources/Bar.swift"
        let host = try await Self.hostedViewer(path, files: [path: "let needle = 1"])
        let field = NSTextField(frame: NSRect(x: 0, y: 0, width: 80, height: 20))
        host.window.contentView?.addSubview(field)
        host.viewer.command("find")
        let serial = host.viewer.findFocusSerial
        host.viewer.command("find")
        #expect(host.viewer.findFocusSerial == serial + 1, "⌘F again puts the keyboard in the field again")
        // Esc in the find field: the bar closes and the viewer has the keyboard.
        host.window.makeFirstResponder(field)
        host.viewer.closeFindBar()
        #expect(!host.viewer.findBarVisible)
        #expect(host.window.firstResponder === host.canvas)
    }

    /// The fills of the rects drawn exactly over `rectPt`, in drawing order.
    private static func fills(over rectPt: CGRect, in scene: RenderScene) -> [SIMD4<Float>] {
        let s = scene.scale
        let want = SIMD4<Float>(Float(rectPt.minX) * s, Float(rectPt.minY) * s, Float(rectPt.width) * s, Float(rectPt.height) * s)
        return scene.layerUI.joined().filter {
            let d = $0.rect - want
            return max(abs(d.x), abs(d.y), abs(d.z), abs(d.w)) < 0.01
        }.map(\.fillColor)
    }

    /// A control drawn as a shape shows its pressed look while the pointer holds it down inside it: a veil over its
    /// hover look. Dragged out, neither look is drawn; dragged back in, the pressed look returns; released inside,
    /// the action runs and the hover look stays. A link drawn as text keeps its hover look and takes no veil.
    @MainActor
    @Test func chatControlsShowThePressedLookOnlyWhileHeldInside() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let header = #"{"capabilities":{"available":["request.answer"],"unavailable":{}},"live":{"requests":[{"id":"req-1","kind":"permission","title":"Run migration","options":[{"id":"allow","label":"Allow","kind":"allow_once"}]}]}}"#
        controller.applyPush(.apply(headerJSON: header, upserts: [
            #"{"id":"a1","position":"100","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Read [the guide](https://example.com/guide) first."}}]}"#,
            #"{"id":"tc1","position":"200","revision":"1","kind":"tool_call","head":true,"call_id":"call-1","name":"Bash","state":"succeeded","summary":"list files"}"#
        ], removed: []))
        let window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 720, height: 480), styleMask: [.titled], backing: .buffered, defer: true)
        let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 0, width: 720, height: 480))
        window.contentView = canvas
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        controller.snapToLatest()
        var scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
        func send(_ type: NSEvent.EventType, _ pt: CGPoint) throws {
            try sendMouse(type, pt, to: canvas)
            scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
        }
        let away = CGPoint(x: 2, y: 2)
        try #require(scene.hitTest(pointPt: away) == nil)

        for id in ["req-card:req-1", "tool:tc1"] {
            let rect = try #require(scene.hitRegions.first { $0.id == id }).rectPt
            let inside = CGPoint(x: rect.midX, y: rect.midY)
            let plain = Self.fills(over: rect, in: scene)
            try send(.mouseMoved, inside)
            let hover = Self.fills(over: rect, in: scene)
            try send(.leftMouseDown, inside)
            let pressed = Self.fills(over: rect, in: scene)
            #expect(pressed.count == hover.count + 1, "\(id): one veil over the hover look")
            #expect(Array(pressed.prefix(hover.count)) == hover, "\(id)")
            try send(.leftMouseDragged, away)
            #expect(Self.fills(over: rect, in: scene) == plain, "\(id): dragged out")
            try send(.leftMouseDragged, inside)
            #expect(Self.fills(over: rect, in: scene) == pressed, "\(id): dragged back in")
            try send(.leftMouseUp, inside)
            #expect(Self.fills(over: rect, in: scene) == hover, "\(id): released")
        }
        #expect(controller.timeline.expandedItemIds.contains("tc1"), "the release inside the tool header opened it")

        let link = try #require(scene.hitRegions.first { $0.id.hasPrefix("link:a1:") })
        let onLink = CGPoint(x: link.rectPt.midX, y: link.rectPt.midY)
        try send(.mouseMoved, onLink)
        let linkHover = scene.totalUIInstances
        try send(.leftMouseDown, onLink)
        #expect(scene.totalUIInstances == linkHover, "a held text link draws nothing more than its hover look")
        try send(.leftMouseDragged, away)
        try send(.leftMouseUp, away)
    }

    /// The viewer's buttons show the same pressed look while held inside.
    @MainActor
    @Test func viewerButtonsShowThePressedLookOnlyWhileHeldInside() async throws {
        let path = "Docs/Code.md"
        let host = try await Self.hostedViewer(path, files: [path: "# Code\n\n```swift\nlet x = 1\n```\n"])
        if host.viewer.activeTab?.showMarkdownSource == true { host.viewer.command("togglePreview") }
        try host.frame()
        var scene = try #require(host.canvas.lastScene)
        let rect = try #require(scene.hitRegions.first { $0.id.hasPrefix("md-copy-code:") }).rectPt
        let inside = CGPoint(x: rect.midX, y: rect.midY)
        let away = CGPoint(x: 2, y: host.canvas.bounds.maxY - 2)
        func send(_ type: NSEvent.EventType, _ pt: CGPoint) throws {
            try sendMouse(type, pt, to: host.canvas)
            try host.frame()
            scene = try #require(host.canvas.lastScene)
        }
        let plain = Self.fills(over: rect, in: scene)
        try send(.leftMouseDown, inside)
        let pressed = Self.fills(over: rect, in: scene)
        #expect(pressed.count == plain.count + 1, "one veil over the button")
        #expect(Array(pressed.prefix(plain.count)) == plain)
        try send(.leftMouseDragged, away)
        #expect(Self.fills(over: rect, in: scene) == plain, "dragged out")
        try send(.leftMouseUp, away)
        #expect(Self.fills(over: rect, in: scene) == plain, "released outside")
    }

    /// A link's hit id stays the same while its message scrolls, whether or not the blocks above it are culled, so a
    /// press on it is still taken at the release.
    @MainActor
    @Test func linkIdsStayTheSameWhileTheBlocksAboveAreCulled() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        let text = ((0..<30).map { "Paragraph \($0) of the answer." } + ["The end, see [the guide](https://example.com/guide)."])
            .joined(separator: "\n\n")
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Links"}}"#, upserts: [
            #"{"id":"a1","position":"100","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":\#(Self.jsonStringLiteral(text))}}]}"#
        ], removed: []))
        let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 0, width: 720, height: 300))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        controller.isAutoFollow = false
        try #require(controller.scroll.maxOffset > 400)
        var ids: Set<String> = []
        var frames = 0
        var offset = controller.scroll.maxOffset
        while offset > controller.scroll.maxOffset - 150 {
            controller.scroll.snapTo(offset)
            let scene = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0).scene
            let linkIds = scene.hitRegions.map(\.id).filter { $0.hasPrefix("link:") }
            if !linkIds.isEmpty { frames += 1 }
            ids.formUnion(linkIds)
            offset -= 7
        }
        try #require(frames > 10)
        #expect(ids.count == 1, "\(ids.sorted())")
    }

    private static func jsonStringLiteral(_ raw: String) -> String {
        let data = try! JSONSerialization.data(withJSONObject: [raw])
        let arr = String(data: data, encoding: .utf8)!
        return String(arr.dropFirst().dropLast())
    }
    #endif
}

#if os(macOS)
/// A mouse event of `type` at `pt` (in the canvas) given to `canvas` as its window gives it: a move, or a press, drag
/// or release of the left button.
@MainActor
private func sendMouse(_ type: NSEvent.EventType, _ pt: CGPoint, to canvas: ZeroKitCanvasView) throws {
    let e = try #require(NSEvent.mouseEvent(with: type, location: canvas.convert(pt, to: nil), modifierFlags: [], timestamp: 0,
                                            windowNumber: canvas.window?.windowNumber ?? 0, context: nil, eventNumber: 0,
                                            clickCount: 1, pressure: 1))
    switch type {
    case .leftMouseDown: canvas.mouseDown(with: e)
    case .leftMouseDragged: canvas.mouseDragged(with: e)
    case .leftMouseUp: canvas.mouseUp(with: e)
    default: canvas.mouseMoved(with: e)
    }
}

/// A view that takes the keyboard instead of the viewer (as a terminal or a composer does) and counts the keys it gets.
private final class KeyTakingView: NSView {
    var keys = 0
    override var acceptsFirstResponder: Bool { true }
    override func keyDown(with event: NSEvent) { keys += 1 }
}

/// A ZeroKit viewer in a window beside a `KeyTakingView`; clicks, keys and menu items reach them as the window
/// delivers them.
@MainActor
private final class ViewerKeyHost {
    let viewer: ZeroKitViewerController
    let container: ZeroKitViewerContainerView
    let model: AppModel
    let window: NSWindow
    let other = KeyTakingView()
    var canvas: ZeroKitCanvasView { container.canvasView }
    var ctl: ZeroKitViewerCanvasController { viewer.canvasController }

    init(viewer: ZeroKitViewerController, container: ZeroKitViewerContainerView, model: AppModel, size: CGSize) {
        self.viewer = viewer
        self.container = container
        self.model = model
        window = NSWindow(contentRect: NSRect(origin: .zero, size: size), styleMask: [.titled], backing: .buffered, defer: true)
        let root = NSView(frame: NSRect(origin: .zero, size: size))
        container.frame = root.bounds
        root.addSubview(container)
        other.frame = NSRect(x: 0, y: 0, width: 1, height: 1)
        root.addSubview(other)
        window.contentView = root
        root.layoutSubtreeIfNeeded()
    }

    func frame() throws { _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0) }

    private func mouse(_ type: NSEvent.EventType, _ pt: CGPoint, _ flags: NSEvent.ModifierFlags) throws -> NSEvent {
        try #require(NSEvent.mouseEvent(with: type, location: canvas.convert(pt, to: nil), modifierFlags: flags, timestamp: 0,
                                        windowNumber: window.windowNumber, context: nil, eventNumber: 0, clickCount: 1, pressure: 1))
    }

    /// A press at `a` (dragged to `b`), released, and a frame drawn.
    func click(_ a: CGPoint, dragTo b: CGPoint? = nil, flags: NSEvent.ModifierFlags = []) throws {
        canvas.mouseDown(with: try mouse(.leftMouseDown, a, flags))
        if let b { canvas.mouseDragged(with: try mouse(.leftMouseDragged, b, flags)) }
        canvas.mouseUp(with: try mouse(.leftMouseUp, b ?? a, flags))
        try frame()
    }

    /// A key pressed: a key with ⌘ is offered to the window's views as a key equivalent first (AppKit does so
    /// before the menu bar), then it goes to the first responder.
    func press(_ keyCode: UInt16, _ chars: String, _ flags: NSEvent.ModifierFlags = []) throws {
        let e = try #require(NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: flags, timestamp: 0,
                                              windowNumber: window.windowNumber, context: nil, characters: chars,
                                              charactersIgnoringModifiers: chars, isARepeat: false, keyCode: keyCode))
        if flags.contains(.command), window.contentView?.performKeyEquivalent(with: e) == true { return }
        window.firstResponder?.keyDown(with: e)
    }

    /// What Edit › Copy puts on the pasteboard named `pasteboard`; nil when it copies nothing.
    func copy(_ pasteboard: String) -> String? {
        YahuiPasteboard.$scoped.withValue(pasteboard) {
            NSPasteboard.yahui.clearContents()
            _ = window.firstResponder?.tryToPerform(#selector(NSText.copy(_:)), with: nil)
            return NSPasteboard.yahui.string(forType: .string)
        }
    }

    /// The responder a menu item's action goes to: the first responder or the first one after it that implements it.
    private func target(_ item: NSMenuItem) -> NSResponder? {
        guard let action = item.action else { return nil }
        var r = window.firstResponder
        while let cur = r {
            if cur.responds(to: action) { return cur }
            r = cur.nextResponder
        }
        return nil
    }

    /// Whether the menu item is enabled, as the menu bar asks.
    func enabled(_ item: NSMenuItem) -> Bool {
        guard let t = target(item) else { return false }
        return (t as? NSMenuItemValidation)?.validateMenuItem(item) ?? true
    }

    /// The menu item chosen: its action sent through the responder chain.
    func perform(_ item: NSMenuItem) -> Bool {
        guard let action = item.action else { return false }
        return window.firstResponder?.tryToPerform(action, with: item) ?? false
    }
}

/// Files and git for a viewer in tests: `files` by path, one diff of `oldSide` and `newSide`.
final class MockViewerFilesAndGitAPI: FilesAPI, GitAPI, @unchecked Sendable {
    var files: [String: String]
    var revision = "rev1"
    let oldSide: String
    let newSide: String

    init(files: [String: String], oldSide: String, newSide: String) {
        self.files = files
        self.oldSide = oldSide
        self.newSide = newSide
    }

    func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }

    func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?, conversationId: String?) async throws -> ResolvedFile {
        ResolvedFile(root: FileRoot(scope: .workspace(workspaceId ?? "ws1"), dir: "/repo"),
                     scope: .workspace(workspaceId ?? "ws1"), path: link, absolute: "/repo/\(link)",
                     stat: FileStat(kind: "text", size: 100, revision: "rev1"))
    }

    func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat {
        FileStat(kind: "text", size: UInt64(files[path]?.utf8.count ?? 0), revision: revision)
    }

    func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?, revision: String?) async throws -> FileChunk {
        guard let content = files[path] else { throw FilesError(code: "not_found", message: path) }
        return FileChunk(root: FileRoot(scope: scope, dir: "/repo"), path: path, kind: "text",
                         size: UInt64(content.utf8.count), revision: self.revision,
                         offset: 0, nextOffset: UInt64(content.utf8.count), eof: true, text: content)
    }

    func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }

    func changes(machineId: String, workspaceId: String) -> (any ChangesHandle)? { nil }

    func readSide(machineId: String, workspaceId: String, side: GitSide) async throws -> SideContent {
        let txt = (side.version == .head) ? oldSide : newSide
        return SideContent(image: false, text: txt, size: UInt64(txt.utf8.count), revision: side.version == .head ? "h" : "w")
    }

    func gitDiff(machineId: String, workspaceId: String, file: ChangedFile, mergeBase: String?) async throws -> GitPatch {
        GitPatch(patch: "@@ -1 +1 @@\n-old\n+new\n")
    }
}
#endif

// The chat settings the ZeroKit renderer honours as the web renderer does (Settings › Appearance › Chat, Pane menu).
#if os(macOS)
extension ZeroKitChatTests {
    private static let endedTurnHeader = #"{"turns":[{"id":"t1","position":"100","revision":"1","state":"ended"}]}"#

    private static func foldCounts(_ row: ZeroKitChatTimeline.DisplayRow?) -> (tools: Int, reasoning: Int)? {
        guard let row, case .workRun(_, let tools, let reasoning, _, _, _, _) = row.entry.kind else { return nil }
        return (tools, reasoning)
    }

    @Test func unrenderableItemsAreLeftOutByDefaultAndNotCountedInFolds() {
        let tl = ZeroKitChatTimeline()
        let upserts = [
            #"{"id":"u1","position":"100","revision":"1","turn_id":"t1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Check the parser."}}]}"#,
            #"{"id":"tc1","position":"200","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"c1","name":"Read","tool_kind":"read","state":"succeeded","summary":"parser.swift"}"#,
            #"{"id":"r1","position":"210","revision":"1","turn_id":"t1","kind":"reasoning","visibility":"encrypted"}"#,
            #"{"id":"r2","position":"220","revision":"1","turn_id":"t1","kind":"reasoning","body":{"text":"The parser reads one line at a time."}}"#,
            #"{"id":"x1","position":"230","revision":"1","turn_id":"t1","kind":"unsupported","label":"Unmapped record"}"#,
            #"{"id":"g1","position":"240","revision":"1","turn_id":"t1","kind":"gap","reason":"Records missing"}"#,
            #"{"id":"k1","position":"250","revision":"1","turn_id":"t1","kind":"later_kind","label":"New kind"}"#,
            #"{"id":"a1","position":"300","revision":"1","turn_id":"t1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"The parser is fine."}}]}"#
        ]
        tl.apply(.apply(headerJSON: Self.endedTurnHeader, upserts: upserts, removed: []))

        let rows = tl.visibleRows()
        #expect(rows.map(\.id) == ["u1", "fold:tc1", "a1"])
        let counts = Self.foldCounts(rows.first { $0.id == "fold:tc1" })
        #expect(counts?.tools == 1 && counts?.reasoning == 1, "fold counts \(String(describing: counts))")
    }

    @Test func hookEventsAreLeftOutByDefault() {
        let tl = ZeroKitChatTimeline()
        let upserts = [
            #"{"id":"u1","position":"100","revision":"1","turn_id":"t1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Format the file."}}]}"#,
            #"{"id":"tc1","position":"200","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"c1","name":"Edit","tool_kind":"edit","state":"succeeded","summary":"main.swift"}"#,
            #"{"id":"h1","position":"210","revision":"1","turn_id":"t1","kind":"hook","event":"PostToolUse","name":"format","outcome":"passed"}"#,
            #"{"id":"tc2","position":"220","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"c2","name":"Read","tool_kind":"read","state":"succeeded","summary":"main.swift"}"#,
            #"{"id":"a1","position":"300","revision":"1","turn_id":"t1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Formatted."}}]}"#
        ]
        tl.apply(.apply(headerJSON: Self.endedTurnHeader, upserts: upserts, removed: []))

        let rows = tl.visibleRows()
        #expect(rows.map(\.id) == ["u1", "fold:tc1", "a1"])
        #expect(Self.foldCounts(rows.first { $0.id == "fold:tc1" })?.tools == 2)
    }

    @Test func finishedTasksAreOnlyTheFiveFinishedStates() {
        func task(_ state: String?) -> ZeroKitChatTimeline.LiveTaskItem {
            ZeroKitChatTimeline.LiveTaskItem(id: "task", kind: "subagent", title: nil, state: state, childConversationId: nil,
                                             launchedBy: nil, parentTaskId: nil, model: nil, lastEvent: nil, startedAt: nil,
                                             durationMs: nil, toolCalls: nil, tokens: nil)
        }
        for state in ["completed", "failed", "stopped", "interrupted", "ended"] {
            #expect(task(state).isDone, "\(state) is finished")
        }
        for state in ["unknown", "waiting_background", "running", "pending", "waiting", "a_later_state"] as [String?] + [nil] {
            #expect(!task(state).isDone, "\(state ?? "no state") is not finished")
        }
    }

    /// Twelve earlier messages, then one turn whose shell call has a long output, the call open.
    @MainActor
    private static func longOutputPane(model: AppModel?) throws -> (ZeroKitChatController, ZeroKitCanvasView, CGSize) {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
        let longOut = (1...60).map { "output line \($0) from the shell" }.joined(separator: "\n")
        var upserts: [String] = []
        for idx in 0..<12 {
            upserts.append(#"{"id":"pre\#(idx)","position":"\#((idx + 1) * 20)","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Earlier message \#(idx) giving the conversation some height."}}]}"#)
        }
        upserts.append(#"{"id":"tc2","position":"520","revision":"1","turn_id":"t1","kind":"tool_call","call_id":"call-2","name":"run_command","tool_kind":"execute","state":"succeeded","display":{"type":"shell","command":"cat notes.txt","exit_code":0},"output":{"text":\#(Self.jsonStringLiteral(longOut))}}"#)
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Output"}}"#, upserts: upserts, removed: []))
        let viewport = CGSize(width: 820, height: 900)
        let canvas = try ZeroKitCanvasView(frame: NSRect(origin: .zero, size: viewport))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        controller.handleAction(id: "tool:tc2", pointPt: .zero, modifiers: [], clickCount: 1)
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for i in 0..<120 {
            _ = controller.step(dt: 1.0 / 120.0, viewportPt: viewport, now: 10.0 + Double(i) * (1.0 / 120.0))
        }
        controller.snapToLatest()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        return (controller, canvas, viewport)
    }

    /// Scrolls the output box to its end in one gesture, then up past its top in a second one; returns how far the
    /// conversation moved in the second.
    @MainActor
    private static func scrollPastInnerTop(_ controller: ZeroKitChatController, viewport: CGSize) throws -> Float {
        let zone = try #require(controller.nestedVerticalZones.first { $0.id == "tool-scroll:tc2:term" && $0.maxOffsetY > 100 })
        controller.setPointerLocationForTesting(CGPoint(x: zone.rectPt.midX, y: zone.rectPt.midY))
        controller.handleVerticalScroll(deltaY: zone.maxOffsetY, isPrecise: true, began: true, ended: false, viewportPt: viewport)
        controller.handleVerticalScroll(deltaY: 0, isPrecise: true, began: false, ended: true, viewportPt: viewport)
        #expect(abs((controller.nestedVerticalOffsets[zone.id] ?? 0) - zone.maxOffsetY) < 0.5)
        let outerBefore = controller.scroll.offset
        controller.handleVerticalScroll(deltaY: -(zone.maxOffsetY + 120), isPrecise: true, began: true, ended: false, viewportPt: viewport)
        #expect((controller.nestedVerticalOffsets[zone.id] ?? -1) < 0.5)
        return outerBefore - controller.scroll.offset
    }

    @MainActor
    @Test func innerScrollPassesTheRestToTheConversationUnlessKeepInnerScrollIsOn() throws {
        _ = NSApplication.shared  // the scroll handler reads `NSApp.currentEvent`
        let model = AppModel(storage: MemoryStorage())
        #expect(model.preferences.keepInnerScroll == false)
        let (off, _, viewport) = try Self.longOutputPane(model: model)
        let movedOff = try Self.scrollPastInnerTop(off, viewport: viewport)
        // The scroll state eases the first sample of a gesture: part of the 120 pt arrives at once.
        #expect(movedOff > 20, "setting off: the conversation moved \(movedOff) pt")

        model.preferences.keepInnerScroll = true
        let (on, _, viewportOn) = try Self.longOutputPane(model: model)
        let movedOn = try Self.scrollPastInnerTop(on, viewport: viewportOn)
        #expect(abs(movedOn) < 0.5, "setting on: the conversation moved \(movedOn) pt")
    }

    @MainActor
    @Test func messageColumnScalesWithChatZoom() throws {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: nil)
        controller.applyPush(.apply(headerJSON: #"{"info":{"title":"Zoom"}}"#, upserts: [
            #"{"id":"a1","position":"100","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"A short answer."}}]}"#
        ], removed: []))
        controller.messageWidth = .standard
        let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 0, width: 2000, height: 700))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        let gutter = DesignTokens.Spacing.chatContentGutter
        let maxW = try #require(ChatColumn.maxWidth(.standard))
        for zoom in [100, 150] {
            controller.zoomPercent = zoom
            controller.requestRender()
            let snap = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
            let rect = try #require(snap.scene.hitRegions.first { $0.id == "msg:a1" }?.rectPt)
            let expected = maxW * CGFloat(zoom) / 100 - 2 * gutter
            #expect(abs(rect.width - expected) < 1, "zoom \(zoom): column \(rect.width) pt, expected \(expected) pt")
        }
    }

    /// A drawn pane of `upserts`, 820 × `height` pt.
    @MainActor
    private static func drawnPane(_ upserts: [String], header: String = #"{"info":{"title":"Settings"}}"#, model: AppModel? = nil,
                                  height: CGFloat = 900) throws -> (ZeroKitChatController, ZeroKitCanvasView) {
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
        controller.applyPush(.apply(headerJSON: header, upserts: upserts, removed: []))
        let canvas = try ZeroKitCanvasView(frame: NSRect(x: 0, y: 0, width: 820, height: height))
        canvas.controller = controller
        controller.canvasView = canvas
        canvas.layoutSubtreeIfNeeded()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        controller.finishDeferredMeasurementForTesting()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        return (controller, canvas)
    }

    @MainActor
    @Test func showingUnrenderableItemsAndHooksTakesEffectOnTheNextFrame() throws {
        let upserts = [
            #"{"id":"u1","position":"100","revision":"1","turn_id":"t1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Check the parser."}}]}"#,
            #"{"id":"x1","position":"230","revision":"1","turn_id":"t1","kind":"unsupported","label":"Unmapped record"}"#,
            #"{"id":"h1","position":"240","revision":"1","turn_id":"t1","kind":"hook","event":"Stop","name":"lint","outcome":"passed"}"#,
            #"{"id":"a1","position":"300","revision":"1","turn_id":"t1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"The parser is fine."}}]}"#
        ]
        let (controller, canvas) = try Self.drawnPane(upserts, header: Self.endedTurnHeader)
        #expect(controller.rowsOnScreenForTesting().map(\.id) == ["u1", "a1"])

        controller.showUnrenderable = true
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(controller.rowsOnScreenForTesting().map(\.id) == ["u1", "x1", "a1"])

        controller.showHooks = true
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(controller.rowsOnScreenForTesting().map(\.id) == ["u1", "x1", "h1", "a1"])

        controller.showUnrenderable = false
        controller.showHooks = false
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(controller.rowsOnScreenForTesting().map(\.id) == ["u1", "a1"])
    }

    @MainActor
    @Test func showingHiddenItemsKeepsTheReadingPosition() throws {
        var upserts = Self.widthDragFixture()
        for k in 1...5 {
            upserts.append(#"{"id":"hook\#(k)","position":"\#(1000 + k)","revision":"1","kind":"hook","event":"Stop","name":"check \#(k)","outcome":"passed"}"#)
        }
        for k in 6...8 {
            upserts.append(#"{"id":"odd\#(k)","position":"\#(1000 + k)","revision":"1","kind":"unsupported","label":"Record \#(k)"}"#)
        }
        let (controller, canvas) = try Self.drawnPane(upserts)
        controller.isAutoFollow = false
        controller.scroll.snapTo((controller.scroll.maxOffset * 0.5).rounded())
        controller.captureScrollAnchor()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let before = try #require(controller.rowsOnScreenForTesting().first { $0.screenTop >= 0 })
        #expect(!controller.timeline.visibleRows().contains { $0.id.hasPrefix("hook") || $0.id.hasPrefix("odd") })

        controller.showHooks = true
        controller.showUnrenderable = true
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(controller.timeline.visibleRows().filter { $0.id.hasPrefix("hook") || $0.id.hasPrefix("odd") }.count == 8)
        let after = try #require(controller.rowsOnScreenForTesting().first { $0.id == before.id })
        #expect(abs(after.screenTop - before.screenTop) < 0.5, "\(before.id) moved from \(before.screenTop) to \(after.screenTop)")
    }

    @MainActor
    @Test func rowsBeforeTheNewestCompactionAreGreyedUnlessTheSettingIsOff() throws {
        let upserts = [
            #"{"id":"u1","position":"100","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"First question."}}]}"#,
            #"{"id":"a1","position":"200","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"First answer."}}]}"#,
            #"{"id":"c1","position":"300","revision":"1","kind":"compaction","state":"completed"}"#,
            #"{"id":"u2","position":"400","revision":"1","kind":"user_message","blocks":[{"type":"text","body":{"text":"Second question."}}]}"#,
            #"{"id":"c2","position":"500","revision":"1","kind":"compaction","state":"completed"}"#,
            #"{"id":"a2","position":"600","revision":"1","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Second answer."}}]}"#
        ]
        let (controller, canvas) = try Self.drawnPane(upserts)
        #expect(controller.timeline.visibleRows().filter(\.dimmed).map(\.id) == ["u1", "a1", "c1", "u2"])
        #expect(controller.dimCompacted)
        let dim = Float(DesignTokens.Opacity.compactedContext)
        func alphas() -> [String: Float] {
            Dictionary(uniqueKeysWithValues: controller.rowsOnScreenForTesting().map { ($0.id, $0.alpha) })
        }
        let greyed = alphas()
        #expect(greyed.count == 6)
        for id in ["u1", "a1", "c1", "u2"] { #expect(abs((greyed[id] ?? 0) - dim) < 0.01, "\(id) at \(greyed[id] ?? -1)") }
        for id in ["c2", "a2"] { #expect(abs((greyed[id] ?? 0) - 1) < 0.01, "\(id) at \(greyed[id] ?? -1)") }

        controller.dimCompacted = false
        controller.requestRender()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        for (id, a) in alphas() { #expect(abs(a - 1) < 0.01, "\(id) at \(a) with the setting off") }
    }

    @Test func dismissedTasksAreKeptByTheirRunAndOnlyFinishedOnesLeaveTheStrip() {
        func task(_ id: String, _ state: String, startedAt: String? = nil) -> ZeroKitChatTimeline.LiveTaskItem {
            ZeroKitChatTimeline.LiveTaskItem(id: id, kind: "subagent", title: nil, state: state, childConversationId: nil,
                                             launchedBy: nil, parentTaskId: nil, model: nil, lastEvent: nil, startedAt: startedAt,
                                             durationMs: nil, toolCalls: nil, tokens: nil)
        }
        #expect(task("s1", "completed", startedAt: "2026-01-01T10:00:00Z").dismissalKey == "s1@2026-01-01T10:00:00Z")
        #expect(task("s2", "completed").dismissalKey == "s2")
        let dismissed: Set<String> = ["s1@2026-01-01T10:00:00Z", "s2", "s3"]
        let tasks = [
            task("s1", "running", startedAt: "2026-01-01T11:00:00Z"),   // resumed: runs again under the same id
            task("s2", "completed"),
            task("s3", "waiting_background"),
            task("s4", "failed")
        ]
        #expect(ZeroKitTaskDismissal.shown(tasks, dismissed: dismissed).map(\.id) == ["s1", "s3", "s4"])
    }

    @MainActor
    @Test func finishedTasksAreDismissedAutomaticallyFiveSecondsAfterTheyAreFirstSeenFinished() {
        let model = AppModel(storage: MemoryStorage())
        let controller = ZeroKitChatController(machineId: "m1", paneId: "p1", model: model)
        controller.conversationIdForTesting = "conv1"
        var clock = Date(timeIntervalSince1970: 1_000_000)
        controller.now = { clock }
        func push(_ tasks: [String]) {
            let header = #"{"live":{"activity":{"state":"working"},"tasks":[\#(tasks.joined(separator: ","))]}}"#
            controller.applyPush(.apply(headerJSON: header, upserts: [], removed: []))
        }
        func dismissed() -> [String] { model.chats.dismissedTasks(machineId: "m1", conversationId: "conv1") }
        let running = #"{"id":"s1","kind":"subagent","state":"running","started_at":"2026-01-01T10:00:00Z"}"#
        let finished = #"{"id":"s1","kind":"subagent","state":"completed","started_at":"2026-01-01T10:00:00Z"}"#
        let waiting = #"{"id":"b1","kind":"background_shell","state":"waiting_background"}"#
        let unknown = #"{"id":"q1","kind":"subagent","state":"unknown"}"#

        // Off by default: nothing is timed.
        push([finished])
        #expect(controller.nextAutoDismissAt == nil)
        #expect(dismissed().isEmpty)

        controller.autoDismissTasks = true
        // Turning it on counts from now.
        #expect(controller.nextAutoDismissAt == clock.addingTimeInterval(5))
        controller.autoDismissTasks = false
        #expect(controller.nextAutoDismissAt == nil)
        clock += 10
        controller.autoDismissTasks = true
        // Off forgot when it was first seen: five seconds from now again, nothing dismissed yet.
        #expect(dismissed().isEmpty)
        #expect(controller.nextAutoDismissAt == clock.addingTimeInterval(5))

        push([running, waiting, unknown])
        #expect(controller.nextAutoDismissAt == nil)
        clock += 1
        push([finished, waiting, unknown])
        let seen = clock
        #expect(controller.nextAutoDismissAt == seen.addingTimeInterval(5))
        clock += 4.9
        push([finished, waiting, unknown])
        #expect(dismissed().isEmpty)
        // The timer fires.
        clock += 0.2
        controller.autoDismissFinishedTasks()
        #expect(dismissed() == ["s1@2026-01-01T10:00:00Z"])
        #expect(controller.nextAutoDismissAt == nil)

        // A launch shown: nothing is timed.
        let resumedDone = #"{"id":"s1","kind":"subagent","state":"failed","started_at":"2026-01-01T11:00:00Z"}"#
        controller.attach(session: nil, launchJSON: #"{"agent":"agent"}"#)
        controller.conversationIdForTesting = "conv1"
        push([resumedDone])
        #expect(controller.nextAutoDismissAt == nil)
        controller.attach(session: nil, launchJSON: nil)
        push([resumedDone])
        #expect(controller.nextAutoDismissAt == clock.addingTimeInterval(5))
    }

    @MainActor
    @Test func messageTimesAreLabelledAgainWhenTheLocalDateChanges() throws {
        let created = "2026-03-10T10:15:00Z"
        let (controller, canvas) = try Self.drawnPane([
            #"{"id":"a1","position":"100","revision":"1","created_at":"\#(created)","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"An answer with a time."}}]}"#
        ])
        var clock = try #require(ISO8601DateFormatter().date(from: created))
        controller.now = { clock }
        controller.showMessageTimes = true
        controller.localDayChanged()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        let sameDay = MessageTimeText.label(created, now: clock)
        #expect(controller.messageTimeLabelForTesting("a1") == sameDay)

        clock += 2 * 86_400
        let laterDay = MessageTimeText.label(created, now: clock)
        #expect(laterDay != sameDay)
        NotificationCenter.default.post(name: .NSCalendarDayChanged, object: nil)
        controller.localDayChanged()
        _ = try canvas.captureHeadlessSnapshot(scaleOverride: 2.0)
        #expect(controller.messageTimeLabelForTesting("a1") == laterDay)
    }

    @MainActor
    @Test func aMessageMenuHasNoTimeRow() throws {
        let (controller, _) = try Self.drawnPane([
            #"{"id":"u1","position":"100","revision":"1","created_at":"2026-03-10T10:10:00Z","kind":"user_message","blocks":[{"type":"text","body":{"text":"Please **build** it."}}]}"#,
            #"{"id":"a1","position":"200","revision":"1","created_at":"2026-03-10T10:15:00Z","kind":"assistant_message","blocks":[{"type":"text","body":{"text":"Built **it**."}}]}"#
        ])
        controller.showMessageTimes = true
        #expect(controller.messageTimeLabelForTesting("a1") != nil)
        func items(_ id: String) throws -> [String] {
            let hit = HitRegion(id: "msg:\(id)", rectPt: .zero, clipRectPt: .zero, zOrder: 1, role: .group, label: "Message")
            let menu = try #require(controller.contextMenu(at: .zero, hit: hit, defaultMenu: nil))
            return menu.items.map { $0.isSeparatorItem ? "-" : $0.title }
        }
        // An agent's message: Copy as Markdown and as plain text; a user's: its text. The renderer's items are
        // not offered here (`AppModel.offersChatRendererSwitch`), so the menu ends at its last group.
        #expect(try items("a1") == ["Copy", "Copy Message as Plain Text"])
        #expect(try items("u1") == ["Copy"])
    }

}
#endif
