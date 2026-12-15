import TerminalSession

/// A hosted surface tells its session the grid it shows and the facts of its last frame (its own
/// `grid` and `frameFacts`): where the cells of a link found on it stand in the terminal, which a
/// wrapped link's reads need (`TabTerminalSession.resolveLink`).
extension HostedSurface: TerminalFrameSource {}
