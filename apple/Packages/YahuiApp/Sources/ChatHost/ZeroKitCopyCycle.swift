import AppState
import CoreGraphics
import Foundation
import SharedUI
import ZeroKitCore

/// The copy shortcut's presses on one selection: the first copies in the setting's format (Markdown or plain text),
/// each further press in the other format than the press before. Any change of the selection starts again.
struct ZeroKitCopyCycle: Equatable {
    private(set) var presses = 0

    /// One press: the format it copies in, and whether the pill says so (from the second press on).
    mutating func press(preferMarkdown: Bool) -> (markdown: Bool, announce: Bool) {
        presses += 1
        return (presses % 2 == 1 ? preferMarkdown : !preferMarkdown, presses >= 2)
    }

    mutating func selectionChanged() { presses = 0 }

    /// What the copy pill says for a press in `markdown`'s format.
    static func text(markdown: Bool) -> String { L10n.t(markdown ? "chat.copied.markdown" : "chat.copied.plain") }

    /// The copy pill's width: the wider of its two texts, so it keeps its size when the text changes.
    static func pillWidth(measure: (String) -> CGFloat) -> CGFloat {
        CopyPill.width([text(markdown: true), text(markdown: false)], measure: measure)
    }
}

/// The copy pill (`CopyPill`) in the chat: centred at the bottom where the Latest pill is, directly above it while it
/// shows, drawn as it is drawn. It takes no hits and moves nothing.
extension ZeroKitChatController {
    /// The selection changed (made, extended, shrunk, cleared or replaced): the copy shortcut starts again.
    func textSelectionDidChange() { copyCycle.selectionChanged() }

    private var copyPillNow: TimeInterval { clock().timeIntervalSinceReferenceDate }

    var copyPillFading: Bool {
        guard let pill = copyPill else { return false }
        let now = copyPillNow
        return pill.isFading(at: now) || pill.isGone(at: now)
    }

    /// A press from the second on: the pill shows `markdown`'s text, a new one or the one that is up.
    func announceCopy(markdown: Bool) { announceCopy(text: ZeroKitCopyCycle.text(markdown: markdown)) }

    /// A copy the pill says `text` for (a press of the copy shortcut, a command's copy for the pane): a new pill or
    /// the one that is up.
    public func announceCopy(text: String) {
        copyPill = CopyPill.announce(copyPill, text: text, at: copyPillNow, reducesMotion: Self.reducesMotion)
        copyPillWake?.cancel()
        let item = DispatchWorkItem { [weak self] in
            self?.copyPillWake = nil
            self?.requestRender(immediateWake: true)
        }
        copyPillWake = item
        DispatchQueue.main.asyncAfter(deadline: .now() + CopyPill.hold + 0.01, execute: item)
        requestRender(immediateWake: true)
    }

    func copyPillRect(_ vpRect: CGRect, width: CGFloat) -> CGRect {
        let y = showsLatestPill
            ? latestPillMinY(vpRect) - CopyPill.stackGap - CopyPill.height
            : vpRect.maxY - CGFloat(contentInsetBottom + liveSpaceAtLayout) - CopyPill.edgeGap - CopyPill.height
        return CGRect(x: (vpRect.midX - width / 2).rounded(), y: y, width: width, height: CopyPill.height)
    }

    func drawCopyPill(ctx: RenderContext, vpRect: CGRect, palette: ResolvedColors) {
        drawnCopyPill = nil
        guard let pill = copyPill else { return }
        let now = copyPillNow
        if pill.isGone(at: now) {
            copyPill = nil
            return
        }
        let opacity = pill.opacity(at: now)
        guard opacity > 0 else { return }
        let size = CopyPill.fontSize
        let measure = { (s: String) in CGFloat(ctx.atlas.measureWidth(text: s, role: .semibold, sizePt: size)) }
        let text = pill.text
        // A format's pill keeps its size when the format changes; any other text is its own width.
        let formats = [ZeroKitCopyCycle.text(markdown: true), ZeroKitCopyCycle.text(markdown: false)]
        let rect = copyPillRect(vpRect, width: formats.contains(text) ? ZeroKitCopyCycle.pillWidth(measure: measure)
                                                                      : CopyPill.width([text], measure: measure))
        // The colours are `CopyPill`'s tokens: `floatingSurface` is `surface` made opaque, `line` and `textPrimary`
        // are `border` and `ink`.
        ctx.addSoftShadow(rect, radiusPt: Float(CopyPill.radius), sigmaPt: Float(CopyPill.shadowSigma), offsetYPt: Float(CopyPill.shadowOffsetY),
                          color: SIMD4<Float>(0, 0, 0, Float(CopyPill.shadowOpacity(light: palette.isLight)) * opacity),
                          clipPt: vpRect, layer: .overlay)
        ctx.addRect(rect, radiusPt: Float(CopyPill.radius), fill: palette.floatingSurface, border: palette.line,
                    borderWidthPt: Float(CopyPill.borderWidth), opacity: opacity, continuous: true, clipPt: vpRect, layer: .overlay)
        let ink = palette.textPrimary
        ctx.drawText(text, xPt: Float(rect.midX - measure(text) / 2), yPt: Float(rect.minY + CopyPill.textTop), role: .semibold, sizePt: size,
                     color: SIMD4<Float>(ink.x, ink.y, ink.z, ink.w * opacity), clipPt: vpRect, layer: .overlay)
        drawnCopyPill = (text, rect, opacity)
    }
}
