import TerminalSession

/// A hosted surface tells its session the grid it shows, the facts of its last frame (its own
/// `grid` and `frameFacts`) and the text drawn in its cells: where the cells of a link found on it
/// stand in the terminal, which a wrapped link's reads need (`TabTerminalSession.resolveLink`), and
/// whether the cells under a link changed since it was resolved (`TabTerminalSession.link`).
extension HostedSurface: TerminalFrameSource {
    public func drawnText(from start: ViewportCell, to end: ViewportCell) -> String? {
        view.core.viewportText(from: start, to: end)
    }
}
