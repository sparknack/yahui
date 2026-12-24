import Foundation

/// The software keyboard's form, read from the frame UIKit reports for it (in the screen's space): docked
/// at the bottom edge across the screen; the input accessory alone there (a hardware keyboard is in use and
/// only the key bar shows); floating (narrower than the screen); split or undocked (across the screen,
/// above its bottom edge); hidden. Platform-neutral so it is tested anywhere.
public enum KeyboardForm: Equatable, Sendable {
    case hidden, docked, hardware, floating, split

    /// A docked frame at most this much taller than the input accessory is the accessory alone.
    public static let hardwareSlack: Double = 60

    /// The form for the keyboard's end frame `frame` (nil: it is going away) on a screen of the given size,
    /// with an input accessory `accessory` points tall.
    public static func of(frame: PaneGeometry.Rect?, screenWidth: Double, screenHeight: Double, accessory: Double) -> KeyboardForm {
        guard let f = frame else { return .hidden }
        let visibleWidth = min(f.maxX, screenWidth) - max(f.x, 0)
        let visibleHeight = min(f.maxY, screenHeight) - max(f.y, 0)
        guard visibleWidth > 0, visibleHeight > 0 else { return .hidden }
        guard f.width >= screenWidth - 1 else { return .floating }
        guard abs(f.maxY - screenHeight) < 1 else { return .split }
        return visibleHeight < accessory + hardwareSlack ? .hardware : .docked
    }

    /// What of the layout the keyboard's end frame `frame` covers: the frame while it lies at the bottom edge across
    /// the screen (docked, or the key bar alone), nil while it floats, is split or undocked, or goes away: those cover
    /// nothing that is laid out around them.
    public static func covering(_ frame: PaneGeometry.Rect?, screenWidth: Double, screenHeight: Double) -> PaneGeometry.Rect? {
        of(frame: frame, screenWidth: screenWidth, screenHeight: screenHeight, accessory: 0).atBottom ? frame : nil
    }

    /// Something of the keyboard is on screen.
    public var up: Bool { self != .hidden }

    /// At the bottom edge across the screen: the plates are fitted above it.
    public var atBottom: Bool { self == .docked || self == .hardware }

    /// Whether a hardware keyboard is in use after this form was seen (`was`: before it). The key bar alone
    /// says yes; software keys of any form say no; a keyboard going away says nothing new.
    public func hardwareKeyboard(was: Bool) -> Bool {
        switch self {
        case .hardware: true
        case .docked, .floating, .split: false
        case .hidden: was
        }
    }
}
