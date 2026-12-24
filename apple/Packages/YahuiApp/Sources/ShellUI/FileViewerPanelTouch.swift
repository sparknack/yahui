#if os(iOS)
import AppState
import ChatHost
import DesignSystem
import SwiftUI

/// The file viewer beside or over the panes drawn by ZeroKit by touch: a bar as high as a plate's header with the open
/// files' tabs (a tap shows one; the shown one has its ✕; a long press keeps a preview tab open or copies the path),
/// a diff's previous and next change, Maximize or Restore, and ••• with the viewer's actions (`ZeroKitTouchViewerMenu`;
/// Open File, and the layout where there is room for side by side); under it the touch viewer with its find bar. In a pane the viewer keeps its bounce at the top (no sheet to hand a drag down to).
struct ZeroKitTouchViewerPanel: View {
    let controller: ZeroKitViewerController
    @Environment(\.theme) private var theme

    private typealias L = DesignTokens.Layout

    var body: some View {
        VStack(spacing: 0) {
            bar
            Rectangle().fill(theme.color(.nativeSeparator)).frame(height: L.macSeparator)
            ZeroKitTouchViewerBody(controller: controller, inSheet: false)
        }
    }

    private var bar: some View {
        HStack(spacing: 0) {
            ScrollViewReader { proxy in
                ScrollView(.horizontal, showsIndicators: false) {
                    HStack(spacing: 2) {
                        ForEach(controller.tabs) { tabChip($0) }
                    }
                    .padding(.horizontal, 6)
                }
                .onChange(of: controller.activeTabId) { _, id in
                    if let id { withAnimation { proxy.scrollTo(id) } }
                }
            }
            .frame(maxWidth: .infinity, alignment: .leading)
            ZeroKitTouchViewerChangeSteps(viewer: controller) { glyph($0) }
                .buttonStyle(.plain)
            control(controller.maximized ? "arrow.down.right.and.arrow.up.left" : "arrow.up.left.and.arrow.down.right",
                    L10n.t(controller.maximized ? "menu.restoreViewer" : "menu.maximizeViewer"), id: "fileViewer.maximize") {
                controller.onToggleMaximize?()
            }
            ZeroKitTouchViewerMenu(viewer: controller, hasTabs: true) { glyph("ellipsis") }
                .menuIndicator(.hidden)
                .fixedSize()
                .accessibilityIdentifier("fileViewer.menu")
        }
        .padding(.trailing, L.macPlateHeaderTrailing)
        .frame(height: L.touchPlateHeaderHeight)
    }

    /// A tab: its title (italic while it is a preview tab), the shown one picked as a sidebar row is, with its ✕.
    private func tabChip(_ tab: ZeroKitViewerTab) -> some View {
        let active = tab.id == controller.activeTabId
        return HStack(spacing: 0) {
            Text(tab.title)
                .font(.yahui(.macPaneTitle))
                .italic(tab.preview)
                .foregroundStyle(theme.color(active ? .nativeText : .nativeSecondary))
                .lineLimit(1)
                .padding(.leading, 12)
                .padding(.trailing, active ? 0 : 12)
                .frame(height: L.touchTarget)
                .contentShape(Rectangle())
                .onTapGesture { controller.selectTab(tab.id) }
            if active {
                Button { controller.closeTab(tab.id) } label: {
                    Image(systemName: "xmark")
                        .font(.system(size: 11, weight: .semibold))
                        .foregroundStyle(theme.color(.nativeSecondary))
                        .frame(width: L.touchTarget, height: L.touchTarget)
                        .contentShape(Rectangle())
                }
                .buttonStyle(.plain)
                .accessibilityLabel(L10n.t("viewer.closeTab"))
                .accessibilityIdentifier("fileViewer.tab.close")
            }
        }
        .background {
            if active {
                RoundedRectangle(cornerRadius: 10, style: .continuous).fill(theme.color(.link).opacity(0.18)).padding(.vertical, 5)
            }
        }
        .contextMenu {
            Section(tab.file.path) {
                if tab.preview {
                    Button(L10n.t("files.keepOpen"), systemImage: "pin") { controller.pinTab(tab.id) }
                }
                Button(L10n.t("command.copyPath"), systemImage: "doc.on.doc") { controller.command("copyPath", tabId: tab.id) }
            }
        }
        .id(tab.id)
        .accessibilityElement(children: .contain)
        .accessibilityIdentifier("fileViewer.tab.\(tab.title)")
        .accessibilityAddTraits(active ? .isSelected : [])
    }

    /// A control of the bar, drawn as a plate header's by touch, with a finger-sized hit area.
    private func control(_ symbol: String, _ label: String, id: String, action: @escaping () -> Void) -> some View {
        Button(action: action) { glyph(symbol) }
            .buttonStyle(.plain)
            .accessibilityLabel(label)
            .accessibilityIdentifier(id)
    }

    private func glyph(_ symbol: String) -> some View {
        Image(systemName: symbol)
            .font(.yahui(.touchPaneControlGlyph))
            .foregroundStyle(theme.color(.nativeSecondary))
            .frame(width: L.touchPaneControl, height: L.touchPaneControl)
            .frame(width: L.touchTarget, height: L.touchTarget)
            .contentShape(Rectangle())
    }
}
#endif
