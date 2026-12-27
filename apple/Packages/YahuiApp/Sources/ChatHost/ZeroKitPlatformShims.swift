import AppState
import CoreGraphics
import SwiftUI
import ZeroKitCore
#if os(macOS)
import AppKit
import ZeroKitMac
#elseif os(iOS)
import UIKit
import ZeroKitIOS
#endif

/// A view that draws a ZeroKit controller (a chat, a viewer) in a canvas of its own: one of the claimants of the
/// controller's canvas (`ZeroKitCanvasClaims`).
@MainActor public protocol ZeroKitCanvasClaimant: AnyObject {
    /// The canvas the claimant draws in.
    var claimedCanvas: (any ZeroKitCanvasHost)? { get }
    /// The claimant holds the controller from now on (true), or no longer (false): only the holder's own parts (its
    /// scroll view, its text, what presents from it) are bound to the controller.
    func holdChanged(_ holds: Bool)
}

/// The views that would draw one controller, by `NewestClaim`: the newest live one holds it, and the controller draws
/// in that view's canvas (`canvasHost`). When the holder changes, the old holder lets go first, then the new one takes
/// the controller and a frame of it is asked for at once, without waiting for an update of the view.
@MainActor public final class ZeroKitCanvasClaims {
    private let claims: NewestClaim<any ZeroKitCanvasClaimant>

    /// `host` sets the controller's canvas; `render` asks it for a frame.
    public init(host: @escaping @MainActor ((any ZeroKitCanvasHost)?) -> Void, render: @escaping @MainActor () -> Void) {
        claims = NewestClaim { old, new in
            old?.holdChanged(false)
            host(new?.claimedCanvas)
            new?.holdChanged(true)
            render()
        }
    }

    public func claim(_ c: any ZeroKitCanvasClaimant) { claims.claim(c) }
    public func release(_ c: any ZeroKitCanvasClaimant) { claims.release(c) }
    public func holds(_ c: any ZeroKitCanvasClaimant) -> Bool { claims.holds(c) }
}

/// The canvas a ZeroKit page draws in: `ZeroKitCanvasView` on the Mac, `ZeroKitIOSCanvasView` on touch.
@MainActor public protocol ZeroKitCanvasHost: AnyObject {
    var compositor: Compositor { get }
    var lastScene: RenderScene? { get }
    func requestRender(immediateWake: Bool)
    /// The canvas draws no frames.
    var isRenderingIdle: Bool { get }
    /// Frames drawn per second while it draws.
    var framesPerSecond: Double { get }
    /// The canvas can be seen: in a window, not hidden, and (on the Mac) the window not covered or minimised. When it
    /// cannot, animations ask for no frames; the canvas asks for one when it is shown again.
    var isOnScreen: Bool { get }
}

#if os(macOS)
extension ZeroKitCanvasView: ZeroKitCanvasHost {
    public var isRenderingIdle: Bool { isDisplayLinkPaused }
    public var framesPerSecond: Double { liveFPS }
    public var isOnScreen: Bool {
        guard let window, !isHiddenOrHasHiddenAncestor else { return false }
        return window.occlusionState.contains(.visible)
    }
}
#elseif os(iOS)
extension ZeroKitIOSCanvasView: ZeroKitCanvasHost {
    public var isRenderingIdle: Bool { isIdleSuspended }
    public var framesPerSecond: Double { currentFPS }
    public var isOnScreen: Bool { window != nil && !isHidden && !isSuspended }
}
#endif

/// A SwiftUI colour as the sRGB components the canvas draws with.
enum ZeroKitColorShim {
    static func srgba(_ color: Color) -> SIMD4<Float> {
        #if os(macOS)
        let c = NSColor(color).usingColorSpace(.sRGB) ?? NSColor.white
        #else
        let c = UIColor(color)
        #endif
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        c.getRed(&r, green: &g, blue: &b, alpha: &a)
        return SIMD4<Float>(Float(r), Float(g), Float(b), Float(a))
    }

    /// `color` in the light or dark appearance: a system colour takes the value it has there, not the one of the
    /// appearance the app shows now.
    static func srgba(_ color: Color, isLight: Bool) -> SIMD4<Float> {
        #if os(macOS)
        guard let appearance = NSAppearance(named: isLight ? .aqua : .darkAqua) else { return srgba(color) }
        var out = SIMD4<Float>(1, 1, 1, 1)
        appearance.performAsCurrentDrawingAppearance { out = srgba(color) }
        return out
        #else
        let c = UIColor(color).resolvedColor(with: UITraitCollection(userInterfaceStyle: isLight ? .light : .dark))
        var r: CGFloat = 0, g: CGFloat = 0, b: CGFloat = 0, a: CGFloat = 0
        c.getRed(&r, green: &g, blue: &b, alpha: &a)
        return SIMD4<Float>(Float(r), Float(g), Float(b), Float(a))
        #endif
    }
}
