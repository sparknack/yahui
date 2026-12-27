import Foundation

/// Chat-only adaptations of the projects' Markdown syntax colours.
/// Sources: primer/github-vscode-theme src/theme-syntax.js (Primer 11.10.1),
/// dracula/visual-studio-code src/dracula.yml (Alucard and Dracula Classic),
/// nordtheme/visual-studio-code themes/nord-color-theme.json, and
/// catppuccin/vscode packages/catppuccin-vsc/src/theme/tokens/markdown.ts.
public enum MarkdownTheme: String, Codable, CaseIterable, Identifiable, Sendable {
    case standard, github, dracula, nord, catppuccin

    public var id: String { rawValue }
    public var name: String { L10n.t("settings.markdownTheme.\(rawValue)") }

    /// sRGB text colours. The host still owns the background and code highlighting.
    public struct Palette: Sendable {
        public let headings: [Int]
        public let strong, emphasis, code, link, marker, quote: Int

        public func heading(_ level: Int) -> Int {
            headings.indices.contains(level - 1) ? headings[level - 1] : headings[0]
        }
    }

    public func palette(dark: Bool) -> Palette? {
        switch self {
        case .standard: return nil
        case .github:
            let blue = dark ? 0x79c0ff : 0x0550ae
            let text = dark ? 0xf0f6fc : 0x1f2328
            return Palette(headings: [blue], strong: text, emphasis: text, code: blue,
                           link: dark ? 0x4493f8 : 0x0969da, marker: dark ? 0xf2cc60 : 0x3b2300,
                           quote: dark ? 0x7ee787 : blue)
        case .dracula:
            let cyan = dark ? 0x8be9fd : 0x036a96
            return Palette(headings: [dark ? 0xbd93f9 : 0x644ac9], strong: dark ? 0xffb86c : 0xa34d14,
                           emphasis: dark ? 0xf1fa8c : 0x846e15, code: dark ? 0x50fa7b : 0x14710a,
                           link: cyan, marker: cyan, quote: cyan)
        case .nord:
            // Nord is dark. Use Polar Night for legible text on Yahui's light surfaces.
            let text = dark ? 0xeceff4 : 0x2e3440
            return Palette(headings: [dark ? 0x88c0d0 : 0x434c5e], strong: text, emphasis: text,
                           code: dark ? 0x8fbcbb : 0x4c566a, link: dark ? 0x88c0d0 : 0x434c5e,
                           marker: dark ? 0x81a1c1 : 0x5e81ac, quote: dark ? 0x8fbcbb : 0x5e81ac)
        case .catppuccin:
            // Mocha and Latte. Darken low-contrast Latte accents on white.
            let headings = dark ? [0xf38ba8, 0xfab387, 0xf9e2af, 0xa6e3a1, 0x74c7ec, 0xb4befe]
                                : [0xd20f39, 0xb34508, 0x95600c, 0x307521, 0x126e81, 0x5362c4]
            return Palette(headings: headings, strong: headings[0], emphasis: headings[0], code: headings[3],
                           link: dark ? 0x89b4fa : 0x1e66f5, marker: dark ? 0x94e2d5 : 0x179299,
                           quote: dark ? 0xf5c2e7 : 0xea76cb)
        }
    }
}
