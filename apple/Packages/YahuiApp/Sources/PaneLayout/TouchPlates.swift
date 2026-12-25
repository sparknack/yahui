#if os(iOS)
import UIKit
#endif
import AppState
import DesignSystem
import Foundation
import Observation
import SwiftUI
import TerminalKit

/// The plate sizes: the touch sizes on a touch screen (iPad, a foldable
/// iPhone laid flat), the Mac's on the Mac. A pointer attached to a touch
/// screen keeps the sizes (a header that changed height would resize every
/// terminal); it only brings hover back (`touch` false). Chosen by the input
/// (`PointerInput`) and the screen, not by the device.
public struct PlateMetrics: Equatable, Sendable {
    /// Touch rules: no hover, ••• on every plate and the other controls only on the focused one, grabbers in the gaps.
    public var touch: Bool
    public var header: CGFloat
    /// A header control's drawn size and its hit area.
    public var control: CGFloat
    public var controlHit: CGFloat
    public var glyph: TypeToken

    private typealias L = DesignTokens.Layout

    public static let pointer = PlateMetrics(touch: false, header: L.macPlateHeaderHeight, control: L.macPaneControl,
                                             controlHit: L.macPaneControl, glyph: .macPaneControlGlyph)
    public static let touchSizes = PlateMetrics(touch: true, header: L.touchPlateHeaderHeight, control: L.touchPaneControl,
                                                controlHit: L.touchTarget, glyph: .touchPaneControlGlyph)

    /// The metrics for a pointer attached or not, on a touch screen or not (the Mac).
    public static func input(pointer: Bool, touchScreen: Bool) -> PlateMetrics {
        guard touchScreen else { return .pointer }
        var m = touchSizes
        m.touch = !pointer
        return m
    }

    /// The metrics now (observed: hover comes and goes as a pointer connects or leaves).
    @MainActor public static var current: PlateMetrics { input(pointer: PointerInput.shared.attached, touchScreen: !Platform.isMac) }
}

/// Moving a plate by touch: a long press on its header lifts the plate, and
/// any move from there carries it in a system drag of the item `item` makes
/// for the pane (the plate follows the finger; `PlateHandle`). The item records what it carries
/// (`TouchLift.plateItem`), lifted as the drag begins; drop targets read
/// that, not the item. Without a `plateLift` in the environment
/// plates do not move by touch; with a pointer the header's own drag moves
/// them (`PaneDragHandler`).
public struct PlateLift: Sendable {
    public let item: @MainActor @Sendable (_ paneId: String) -> NSItemProvider

    public init(item: @escaping @MainActor @Sendable (_ paneId: String) -> NSItemProvider) { self.item = item }
}

extension EnvironmentValues {
    /// How a plate lifted by touch is carried (`PlateLift`); nil: it is not.
    @Entry public var plateLift: PlateLift? = nil
    /// A foldable screen's fold in the window's space while it divides the window (the device partly open); nil
    /// otherwise. The grid then draws a split the fold crosses on it, a gap that is Yahui's own and cannot be
    /// dragged.
    @Entry public var paneCrease: PaneGeometry.Crease? = nil
}

#if os(iOS)
/// The software keyboard as the plates see it: docked at the bottom edge
/// (its frame in the key window's space; the key bar alone with a hardware
/// keyboard), or up in any form (`KeyboardForm`). A floating or split keyboard
/// changes no layout.
@MainActor @Observable public final class SoftwareKeyboard {
    public static let shared = SoftwareKeyboard()

    /// The docked keyboard's frame in the key window's coordinates; nil while hidden, floating or split.
    public private(set) var docked: CGRect?
    /// A keyboard of any form (or the key bar) is on screen.
    public private(set) var up = false
    /// Its form, as last seen.
    public private(set) var form = KeyboardForm.hidden
    /// A hardware keyboard is in use: the last keyboard shown was the key bar alone. Unknown (false) until
    /// a keyboard was shown once (a connected keyboard is not proof: the simulator always reports one).
    @ObservationIgnored public private(set) var hardware = false

    @ObservationIgnored private var observers: [NSObjectProtocol] = []

    private init() {
        let center = NotificationCenter.default
        observers.append(center.addObserver(forName: UIResponder.keyboardWillChangeFrameNotification, object: nil, queue: .main) { n in
            let end = n.userInfo?[UIResponder.keyboardFrameEndUserInfoKey] as? CGRect
            MainActor.assumeIsolated { SoftwareKeyboard.shared.changed(end) }
        })
        observers.append(center.addObserver(forName: UIResponder.keyboardWillHideNotification, object: nil, queue: .main) { _ in
            MainActor.assumeIsolated { SoftwareKeyboard.shared.changed(nil) }
        })
    }

    private func changed(_ end: CGRect?) {
        let window = UIApplication.shared.connectedScenes.compactMap { $0 as? UIWindowScene }
            .flatMap(\.windows).first(where: \.isKeyWindow)
        guard let end, let window else { set(.hidden, docked: nil); return }
        let screen = window.screen.bounds
        let f = KeyboardForm.of(frame: PaneGeometry.Rect(x: end.minX, y: end.minY, width: end.width, height: end.height),
                                screenWidth: screen.width, screenHeight: screen.height,
                                accessory: TerminalKeyBarLayout.rowHeight)
        set(f, docked: f.atBottom ? window.convert(end, from: window.screen.coordinateSpace) : nil)
    }

    private func set(_ form: KeyboardForm, docked: CGRect?) {
        hardware = form.hardwareKeyboard(was: hardware)
        if self.form != form { self.form = form }
        if self.docked != docked { self.docked = docked }
        if up != form.up { up = form.up }
    }
}
#endif
