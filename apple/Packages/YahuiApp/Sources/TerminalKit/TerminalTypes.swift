import Foundation
import GhosttyKit

// The terminal host's types, shared by the Mac (AppKit) and iPhone/iPad
// (UIKit) surface views. Moved unchanged from TerminalSurfaceView.swift.

/// Where bytes written by the terminal come from (ghostty_surface_io_write_e).
public enum TerminalWriteSource: Sendable {
    /// Encoded user input (keys, text, paste, mouse).
    case input
    /// An automatic reply (DA, DSR, size/color/focus reports, ...).
    case reply
}

/// How key presses leave the view.
public enum TerminalInputRoute {
    /// Ghostty encodes keys; the bytes arrive through `onWrite(.input, ...)`
    /// (stream views, standalone use).
    case encode
    /// Keys become semantic events through `onSemanticKey`; Ghostty sees only
    /// key bindings (rendered views). Everything Ghostty writes is dropped
    /// by the host.
    case semantic
}

/// One key for a rendered view: a Herdr key name or one character, with
/// crossterm modifier bits (shift 1, control 2, alt 4, super 8) and the
/// Kitty keyboard protocol's details, which the backend encodes.
public struct TerminalKeyEvent: Sendable, Equatable {
    public var name: String
    public var modifiers: UInt8
    public var release: Bool
    public var isRepeat: Bool
    public var shiftedCodepoint: UInt32?
    /// The text the key produced (option-composed and dead-key results).
    public var text: String?
    /// The macOS virtual key code (on iOS: the same code for the same key,
    /// `TerminalKeys.macKeyCode`).
    public var physicalKey: UInt32

    public init(name: String, modifiers: UInt8, release: Bool, isRepeat: Bool, shiftedCodepoint: UInt32?,
                text: String?, physicalKey: UInt32) {
        self.name = name; self.modifiers = modifiers; self.release = release; self.isRepeat = isRepeat
        self.shiftedCodepoint = shiftedCodepoint; self.text = text; self.physicalKey = physicalKey
    }
}

/// One mouse event for a rendered view while the program reports the mouse.
public struct TerminalMouseEvent: Sendable, Equatable {
    public enum Action: String, Sendable { case down, up, drag, move, wheelUp, wheelDown, wheelLeft, wheelRight }
    public var action: Action
    /// 0 left, 1 middle, 2 right.
    public var button: UInt8?
    public var column: UInt16
    public var row: UInt16
    public var modifiers: UInt8
    public var lines: UInt16?
}

/// A semantic input from the view (rendered mode).
public enum TerminalSemanticKey: Sendable {
    /// A key press or release.
    case key(TerminalKeyEvent)
    /// Committed text (IME commits).
    case text(String)
    /// A paste (Cmd-V; the backend brackets it when the program asked).
    case paste(String)
}

/// The grid a surface's view size holds, and its cell in pixels.
public struct TerminalGridSize {
    public let cols: Int, rows: Int
    public let widthPx: Int, heightPx: Int
    public let cellWidthPx: Int, cellHeightPx: Int
}

/// Holds the host's write handler; its address is the C callback's userdata.
final class TerminalIOBridge: @unchecked Sendable {
    var onWrite: ((TerminalWriteSource, Data) -> Void)?

    static let callback: ghostty_surface_io_write_cb = { ud, source, ptr, len in
        guard let ud else { return }
        let me = Unmanaged<TerminalIOBridge>.fromOpaque(ud).takeUnretainedValue()
        let data = Data(bytes: ptr, count: Int(len))
        me.onWrite?(source == GHOSTTY_SURFACE_IO_WRITE_REPLY ? .reply : .input, data)
    }
}
