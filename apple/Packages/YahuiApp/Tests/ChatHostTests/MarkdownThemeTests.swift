import Foundation
import AppState
import DesignSystem
import Testing
@testable import ChatHost

@MainActor @Test func markdownThemeChangesInkOnly() throws {
    let store = MemoryStorage()
    let preferences = AppPreferences(storage: store)
    let controller = ZeroKitChatController(machineId: "m", paneId: "p", model: nil)
    #expect(preferences.markdownTheme == .standard)
    let source = "**one** then **two**"
    let blocks = ZeroKitMarkdown.parse(source)
    for theme in MarkdownTheme.allCases.dropFirst() {
        preferences.markdownTheme = theme
        #expect(AppPreferences(storage: store).markdownTheme == theme)
        let settings = ZeroKitChatSettings(preferences)
        #expect(settings.apply(to: controller))
        #expect(!settings.apply(to: controller))
        #expect(controller.markdownTheme == theme && settings.forSubagent.markdownTheme == theme)
        for dark in [false, true] {
            var colors = ResolvedColors(theme: .system(for: dark ? .dark : .light), isLight: !dark)
            let palette = try #require(theme.palette(dark: dark))
            colors.markdown = palette
            let bold = ZeroKitMarkdown.InlineStyle(isBold: true)
            #expect(colors.inlineColor(bold, heading: nil, linkActive: false) == ResolvedColors.markdownRGB(palette.strong))
            #expect(colors.inlineColor(bold, heading: 2, linkActive: false) == ResolvedColors.markdownRGB(palette.heading(2)))
            #expect(colors.inlineColor(bold, heading: nil, linkActive: true) == ResolvedColors.markdownRGB(palette.link))
            #expect(colors.inlineColor(.plain, heading: nil, linkActive: false) == colors.textPrimary)
        }
        let selection = ZeroKitMarkdown.SelectionText(blocks: blocks)
        #expect(selection.markdown(in: NSRange(location: 0, length: 3), beyondText: false) == "**one**")
        #expect(selection.markdown(in: NSRange(location: 9, length: 3), beyondText: false) == "**two**")
    }
    #expect(MarkdownTheme.catppuccin.palette(dark: true)?.strong == 0xf38ba8)
    #expect(MarkdownTheme.dracula.palette(dark: false)?.strong == 0xa34d14)
    #expect(MarkdownTheme.standard.palette(dark: false) == nil)
}

@MainActor @Test func markdownThemeUnknownValueKeepsPreferences() {
    let store = MemoryStorage()
    store.set(Data(#"{"markdownTheme":"future","showMessageTimes":true}"#.utf8), forKey: PreferenceKey.appearance)
    let preferences = AppPreferences(storage: store)
    #expect(preferences.markdownTheme == .standard)
    #expect(preferences.showMessageTimes)
}
