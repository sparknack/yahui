import DesignSystem
import Testing
@testable import ChatHost

/// The Latest pill floats over the conversation: its fill is the pane's surface, opaque, light in the light
/// appearance and dark in the dark one, so the text under it does not show through.
@MainActor struct ZeroKitFloatingSurfaceTests {
    @Test(arguments: [true, false])
    func theLatestPillsFillIsOpaqueSurface(light: Bool) {
        let fill = ResolvedColors(theme: Theme.system(for: light ? .light : .dark), isLight: light).floatingSurface
        #expect(fill.w == 1, "opaque: \(fill)")
        let luma = 0.2126 * fill.x + 0.7152 * fill.y + 0.0722 * fill.z
        if light {
            #expect(luma > 0.95, "the light surface: \(fill)")
        } else {
            #expect(luma < 0.15, "the dark surface: \(fill)")
        }
    }

    /// On a touch pane's opaque ground the user's bubble takes the stronger fill; on the Mac's glass the lighter one.
    @Test(arguments: [true, false])
    func theUsersBubbleIsStrongerOnAnOpaqueGround(light: Bool) {
        let theme = Theme.system(for: light ? .light : .dark)
        let glass = ResolvedColors(theme: theme, isLight: light, opaqueGround: false).userBubble
        let opaque = ResolvedColors(theme: theme, isLight: light, opaqueGround: true).userBubble
        let lighter: Float = 0x1F / 255
        let stronger: Float = (light ? 0x33 : 0x40) / 255
        #expect(abs(glass.w - lighter) < 0.005, "the glass ground's fill: \(glass)")
        #expect(abs(opaque.w - stronger) < 0.005, "the opaque ground's fill: \(opaque)")
        #expect(opaque.w > glass.w + 0.07)
    }
}
