// Generated from apple/Packages/YahuiApp/Sources/DesignSystem/tokens.json by scripts/generate-design-tokens.mjs. Do not edit.

import SwiftUI

/// Theme-independent native token values.
public enum DesignTokens {
    public enum Spacing {
        /// Max width of the transcript column and composer mount (`--chat-content-max-width`).
        public static let chatContentMaxWidth: CGFloat = 948
        /// The column's max width for Message width Narrow (`--chat-content-max-width` under `data-msg-width`).
        public static let chatContentMaxWidthNarrow: CGFloat = 760
        /// The column's max width for Message width Wide (`--chat-content-max-width` under `data-msg-width`).
        public static let chatContentMaxWidthWide: CGFloat = 1240
        /// Side gutter of the transcript column and composer (`--chat-content-gutter`).
        public static let chatContentGutter: CGFloat = 24
        /// Space below each turn; transcript header top padding; Latest pill bottom offset.
        public static let turnGap: CGFloat = 16
        /// Gap between disclosure children; tool body padding; user bubble vertical padding.
        public static let blockGap: CGFloat = 12
        /// Gap between nodes inside a turn; composer inner padding; pane header side padding.
        public static let nodeGap: CGFloat = 10
        /// Gap inside pane headers and attachment chips.
        public static let inlineGap: CGFloat = 6
    }

    public enum Radius {
        /// Inline code.
        public static let inlineCode: CGFloat = 4
        /// Agent panel buttons and fields.
        public static let control: CGFloat = 5
        /// Transcript images, attachment thumbnails, agent request cards.
        public static let image: CGFloat = 6
        /// Code blocks.
        public static let codeBlock: CGFloat = 7
        /// Menu rows, menu search field, tooltip, pane mode button.
        public static let option: CGFloat = 8
        /// Composer toolbar buttons.
        public static let button: CGFloat = 9
        /// Expanded tool bodies, attachment chips.
        public static let tool: CGFloat = 10
        /// Composer popover menus.
        public static let menu: CGFloat = 14
        /// Latest pill.
        public static let pill: CGFloat = 16
        /// User message bubble and the composer's glass panel.
        public static let bubble: CGFloat = 18
        /// Mac: the floating sidebar's Liquid Glass surface (RoundedRectangle(cornerRadius: 12)).
        public static let sidebarGlass: CGFloat = 12
        /// Mac: the New Workspace Location box (machines, Recent, folder).
        public static let locationBox: CGFloat = 12
        /// Mac: a list row's selection inside a sheet (`.mac-row`).
        public static let row: CGFloat = 7
        /// Mac: the monogram mark of an agent without its own mark (16pt, `agent-generic` fill).
        public static let agentMonogram: CGFloat = 5
        /// Mac: agent picker choices in the New Workspace sheet.
        public static let agentChoice: CGFloat = 6
        /// Mac: workspace operation toast.
        public static let toast: CGFloat = 7
        /// Every floating surface on the window: pane plates, the sidebar glass, the tab capsule's concentric shapes and the inspector plate. Inner shapes nest concentrically (plate 16 − inset).
        public static let plate: CGFloat = 16
        /// Mac: rounded tile behind a tab provider mark (22pt tile).
        public static let tabTile: CGFloat = 7
        /// Mac: shortcut field in Settings › Shortcuts.
        public static let shortcutField: CGFloat = 5
        /// Mac: theme preview tiles in Settings › Appearance.
        public static let themeTile: CGFloat = 8
        /// Mac: plates inside a theme preview miniature (radius-theme-tile minus mac-theme-tile-inset, concentric).
        public static let themeTilePlate: CGFloat = 4
        /// Mac: directory suggestion list under the New Workspace directory field.
        public static let directorySuggestions: CGFloat = 5
        /// Mac Network Debug: No client measurements note.
        public static let debugNote: CGFloat = 6
        /// Mac Network Debug: edge metrics label.
        public static let debugLabel: CGFloat = 7
        /// Mac Network Debug: topology node.
        public static let debugNode: CGFloat = 9
        /// Fully rounded capsule ends (banner capsules); any height.
        public static let full: CGFloat = 999
    }

    public enum Layout {
        /// Main window minimum width.
        public static let macWindowMinWidth: CGFloat = 760
        /// Main window minimum height.
        public static let macWindowMinHeight: CGFloat = 460
        /// Sidebar column minimum width.
        public static let macSidebarMin: CGFloat = 220
        /// Sidebar column ideal width.
        public static let macSidebarIdeal: CGFloat = 270
        /// Sidebar column maximum width.
        public static let macSidebarMax: CGFloat = 420
        /// Gap between the window edge and the floating glass sidebar on every side; also the gap between pane plates and their inset from the workspace web view edges (web).
        public static let macSidebarInset: CGFloat = 8
        /// GlassEffectContainer spacing of the pane plates: zero, so plates one `mac-sidebar-inset` apart never blend into one shape.
        public static let macPlateGlassSpacing: CGFloat = 0
        /// Horizontal padding of the sidebar footer actions (New Workspace, Settings).
        public static let macSidebarRowInset: CGFloat = 20
        /// Inspector column minimum width.
        public static let macInspectorMin: CGFloat = 240
        /// Inspector column ideal width.
        public static let macInspectorIdeal: CGFloat = 290
        /// Inspector column maximum width.
        public static let macInspectorMax: CGFloat = 400
        /// Workspace tab strip height and tab hit height.
        public static let macTabstripHeight: CGFloat = 36
        /// Width of the inspector toggle at the tab strip's trailing end.
        public static let macTabstripControl: CGFloat = 44
        /// Leading edge of the tab capsule while the sidebar is hidden: clear of the traffic lights and of Toggle Sidebar, which sits just before it.
        public static let macWindowControlsClearance: CGFloat = 148
        /// Operation toast width.
        public static let macToastWidth: CGFloat = 360
        /// Workspace management sheet width (padding 24).
        public static let macSheetWidth: CGFloat = 580
        /// New Workspace sheet width (padding 24): the Location box (machines and Recent | folder) over Agent and Worktree.
        public static let macNewWorkspaceWidth: CGFloat = 760
        /// Height of the New Workspace Location box.
        public static let macNewWorkspaceLocationHeight: CGFloat = 260
        /// Width of the Location box's Machine and Recent column.
        public static let macNewWorkspaceMachineColumn: CGFloat = 220
        /// Width of the New Workspace Worktree group.
        public static let macNewWorkspaceWorktreeColumn: CGFloat = 250
        /// Settings window sidebar ideal width (160–220).
        public static let macSettingsSidebarIdeal: CGFloat = 180
        /// Settings window sidebar minimum width.
        public static let macSettingsSidebarMin: CGFloat = 160
        /// Settings window sidebar maximum width.
        public static let macSettingsSidebarMax: CGFloat = 220
        /// Vertical padding of the sidebar footer actions (8–12).
        public static let macSidebarFooterPadding: CGFloat = 10
        /// Gap between a sidebar agent row's title and its `.caption` status line.
        public static let macSidebarStatusSpacing: CGFloat = 2
        /// Minimum gap between a sidebar agent row's text and its trailing attention dot.
        public static let macSidebarAttentionSpacing: CGFloat = 6
        /// Tab capsule height (radius is half of it: fully rounded).
        public static let macTabCapsuleHeight: CGFloat = 40
        /// Inner padding of the tab capsule around the 32pt tabs.
        public static let macTabCapsulePadding: CGFloat = 4
        /// Height of each inner tab capsule.
        public static let macTabHeight: CGFloat = 32
        /// Horizontal padding inside a tab.
        public static let macTabPadding: CGFloat = 14
        /// Gap between a tab tile, title, subtitle and attention dot.
        public static let macTabSpacing: CGFloat = 7
        /// Rounded tile behind a tab provider mark.
        public static let macTabTile: CGFloat = 22
        /// Provider mark inside a tab tile.
        public static let macTabMark: CGFloat = 14
        /// Widest a tab grows under Tab width › Fixed, where the capsule shrinks to its tabs' content.
        public static let macTabContentMax: CGFloat = 260
        /// Narrowest tab under Tab width › Fill (at least `mac-tab-content-max`, so filling never narrows a tab); when the equal share would be narrower, the tabs take the Fixed layout.
        public static let macTabFillMin: CGFloat = 260
        /// Height of separators between unselected tabs.
        public static let macTabSeparatorHeight: CGFloat = 14
        /// Width of separators between unselected tabs.
        public static let macTabSeparatorWidth: CGFloat = 1
        /// Gap between the tab capsule and round buttons (GlassEffectContainer spacing).
        public static let macTabbarSpacing: CGFloat = 8
        /// Round glass buttons after the tab capsule (New Tab, inspector toggle).
        public static let macRoundButton: CGFloat = 40
        /// Hit area of Toggle Sidebar inside the sidebar glass, on the traffic-light row (while the sidebar is hidden it is a `mac-round-button`).
        public static let macSidebarToggle: CGFloat = 28
        /// Attention / status dot on tabs, plate headers and sidebar rows.
        public static let macAttentionDot: CGFloat = 7
        /// Pane plate header height (no divider).
        public static let macPlateHeaderHeight: CGFloat = 40
        /// Leading padding of the plate header.
        public static let macPlateHeaderLeading: CGFloat = 14
        /// Trailing padding of the plate header (after the controls).
        public static let macPlateHeaderTrailing: CGFloat = 8
        /// Gap between plate header items.
        public static let macPlateHeaderSpacing: CGFloat = 8
        /// Hit area of each pane plate control.
        public static let macPaneControl: CGFloat = 26
        /// Glyph size of pane plate controls inside their 26pt hit areas.
        public static let macPaneControlIcon: CGFloat = 15
        /// Gap between adjacent pane plate controls.
        public static let macPaneControlSpacing: CGFloat = 2
        /// Provider mark in plate headers, agent choices and sidebar agent rows.
        public static let macProviderMark: CGFloat = 16
        /// Operation toast content padding.
        public static let macToastPadding: CGFloat = 14
        /// Gap between toast symbol, message and buttons.
        public static let macToastSpacing: CGFloat = 10
        /// Toast distance from the window edges.
        public static let macToastMargin: CGFloat = 16
        /// Gap between stacked toasts.
        public static let macToastStackSpacing: CGFloat = 12
        /// Frame of the leading toast symbol or progress view.
        public static let macToastSymbol: CGFloat = 18
        /// Height of the toast countdown bar.
        public static let macToastCountdown: CGFloat = 3
        /// Toast border width.
        public static let macToastBorder: CGFloat = 1
        /// Workspace sheet padding.
        public static let macSheetPadding: CGFloat = 24
        /// Vertical gap between sheet title, fields and actions.
        public static let macSheetSpacing: CGFloat = 16
        /// Agent choice button minimum height.
        public static let macAgentChoiceMinHeight: CGFloat = 32
        /// Gap between agent choices and inside a choice (mark to name).
        public static let macAgentChoiceSpacing: CGFloat = 6
        /// Unselected agent choice stroke width.
        public static let macAgentChoiceStroke: CGFloat = 1
        /// Selected agent choice stroke width.
        public static let macAgentChoiceSelectedStroke: CGFloat = 1.5
        /// Accent ring around the selected theme tile.
        public static let macThemeTileRing: CGFloat = 3
        /// Native focus/recording ring width (shortcut field, theme picker keyboard focus).
        public static let macFocusRing: CGFloat = 2
        /// Gap between the selected theme tile ring and the theme picker focus ring, which encloses every tile and name.
        public static let macFocusRingOffset: CGFloat = 3
        /// Transcript root font size before Dynamic Type scaling (`@ScaledMetric` relative to `.body`); the web transcript's em sizes scale from it.
        public static let macTranscriptFontSize: CGFloat = 15
        /// Main window default width.
        public static let macWindowDefaultWidth: CGFloat = 1120
        /// Main window default height.
        public static let macWindowDefaultHeight: CGFloat = 740
        /// Network Debug window default width.
        public static let macDebugWindowDefaultWidth: CGFloat = 1120
        /// Network Debug window default height.
        public static let macDebugWindowDefaultHeight: CGFloat = 800
        /// Settings window minimum width.
        public static let macSettingsWindowMinWidth: CGFloat = 720
        /// Settings window minimum height.
        public static let macSettingsWindowMinHeight: CGFloat = 520
        /// Settings window ideal width.
        public static let macSettingsWindowIdealWidth: CGFloat = 800
        /// Settings window ideal height.
        public static let macSettingsWindowIdealHeight: CGFloat = 600
        /// Theme preview tile height in Settings › Appearance.
        public static let macThemeTileHeight: CGFloat = 64
        /// Gap between theme preview tiles.
        public static let macThemeTileSpacing: CGFloat = 14
        /// Gap between a theme preview tile and its label.
        public static let macThemeTileLabelSpacing: CGFloat = 6
        /// Padding around the theme tile row inside its form row.
        public static let macThemeTilePadding: CGFloat = 10
        /// Width of the sidebar plate in a theme preview miniature.
        public static let macThemeTileSidebar: CGFloat = 28
        /// The one inset and gap between plates in a theme preview miniature (its mac-sidebar-inset).
        public static let macThemeTileInset: CGFloat = 4
        /// Height of the tab capsule in a theme preview miniature.
        public static let macThemeTileCapsule: CGFloat = 8
        /// Height of a text-line hint in a theme preview miniature.
        public static let macThemeTileLine: CGFloat = 3
        /// Gap between text-line hints in a theme preview miniature.
        public static let macThemeTileLineSpacing: CGFloat = 3
        /// Inset of text-line hints inside a theme preview miniature's plates.
        public static let macThemeTileLinePadding: CGFloat = 5
        /// Width of a number field beside its stepper in Settings (Appearance › Transcript prompt line limit).
        public static let macSettingsNumberField: CGFloat = 48
        /// Width of the short (second) text-line hint in a theme preview miniature.
        public static let macThemeTileLineShort: CGFloat = 12
        /// Shortcut field minimum width in Settings › Shortcuts.
        public static let macShortcutFieldMinWidth: CGFloat = 64
        /// Shortcut field height.
        public static let macShortcutFieldHeight: CGFloat = 20
        /// Shortcut field horizontal padding.
        public static let macShortcutFieldPadding: CGFloat = 8
        /// Shortcut field `attention` outline width when its shortcut conflicts.
        public static let macShortcutConflictStroke: CGFloat = 1.5
        /// Status dot diameter (Settings › Machines rows and detail).
        public static let macStatusDot: CGFloat = 7
        /// Label/control spacing in sheet form grids and between list entries in sheets.
        public static let macFormGridSpacing: CGFloat = 12
        /// Spacing between stacked lines describing one item (name, machine, path).
        public static let macFormLineSpacing: CGFloat = 4
        /// Spacing between a value and its caption inside a form row.
        public static let macFormDetailSpacing: CGFloat = 2
        /// Workspace management sheet minimum height.
        public static let macSheetMinHeight: CGFloat = 240
        /// New Workspace sheet minimum height while directory suggestions are open.
        public static let macSheetExpandedMinHeight: CGFloat = 540
        /// Workspace management sheet maximum height.
        public static let macSheetMaxHeight: CGFloat = 720
        /// Operation toast dismiss button hit frame.
        public static let macToastDismiss: CGFloat = 18
        /// libghostty configuration editor minimum height in Settings.
        public static let macTerminalConfigEditorMinHeight: CGFloat = 200
        /// Native hairline width (theme tile outline and other native hairlines).
        public static let macSeparator: CGFloat = 1
        /// Directory field height in the New Workspace sheet.
        public static let macDirectoryFieldHeight: CGFloat = 24
        /// Gap between the directory field and its suggestion list.
        public static let macDirectorySuggestionsGap: CGFloat = 3
        /// Directory suggestion row height.
        public static let macDirectorySuggestionHeight: CGFloat = 26
        /// Directory suggestion row horizontal padding.
        public static let macDirectorySuggestionPadding: CGFloat = 9
        /// Gap between a directory suggestion's folder glyph and name.
        public static let macDirectorySuggestionSpacing: CGFloat = 8
        /// Directory suggestion list maximum height (10 rows).
        public static let macDirectorySuggestionsMaxHeight: CGFloat = 260
        /// Gap between a sheet field label and its control.
        public static let macFieldLabelSpacing: CGFloat = 6
        /// Gap between labelled fields in a sheet form (AgentPicker card).
        public static let macSheetFieldSpacing: CGFloat = 14
        /// Gap between the sidebar footer's workspace actions (New Workspace…, operation bell).
        public static let macSidebarActionsSpacing: CGFloat = 8
        /// Network Debug: window minimum width.
        public static let macDebugWindowMinWidth: CGFloat = 1020
        /// Network Debug: window minimum height.
        public static let macDebugWindowMinHeight: CGFloat = 680
        /// Network Debug: window content padding.
        public static let macDebugPadding: CGFloat = 20
        /// Network Debug: gap between sections and between the two charts.
        public static let macDebugSectionSpacing: CGFloat = 20
        /// Network Debug: gap between header lines.
        public static let macDebugHeaderSpacing: CGFloat = 5
        /// Network Debug: gap between the status dot, status and time.
        public static let macDebugStatusSpacing: CGFloat = 7
        /// Network Debug: gap between connection detail blocks.
        public static let macDebugDetailsSpacing: CGFloat = 14
        /// Network Debug: empty state minimum height.
        public static let macDebugEmptyMinHeight: CGFloat = 240
        /// Network Debug: gap between a chart title and its chart.
        public static let macDebugChartSpacing: CGFloat = 8
        /// Network Debug: chart height.
        public static let macDebugChartHeight: CGFloat = 160
        /// Network Debug: traffic table column spacing.
        public static let macDebugTableColumnSpacing: CGFloat = 24
        /// Network Debug: traffic table row spacing.
        public static let macDebugTableRowSpacing: CGFloat = 6
        /// Network Debug: method sort picker width.
        public static let macDebugSortPickerWidth: CGFloat = 210
        /// Network Debug: method table height.
        public static let macDebugMethodTableHeight: CGFloat = 220
        /// Network Debug: recent request table height.
        public static let macDebugRequestTableHeight: CGFloat = 260
        /// Network Debug: method table Method column minimum width.
        public static let macDebugColumnMethod: CGFloat = 190
        /// Network Debug: request table Method column minimum width.
        public static let macDebugColumnRequestMethod: CGFloat = 180
        /// Network Debug: Class columns.
        public static let macDebugColumnClass: CGFloat = 95
        /// Network Debug: TX/RX total columns.
        public static let macDebugColumnBytes: CGFloat = 85
        /// Network Debug: Outcome column.
        public static let macDebugColumnOutcome: CGFloat = 85
        /// Network Debug: Calls, In flight, p50 and p95 columns.
        public static let macDebugColumnCount: CGFloat = 60
        /// Network Debug: Last RTT and Peer queue columns.
        public static let macDebugColumnWideTime: CGFloat = 75
        /// Network Debug: Err / cancel / timeout column.
        public static let macDebugColumnErrors: CGFloat = 140
        /// Network Debug: request Total column.
        public static let macDebugColumnTotal: CGFloat = 70
        /// Network Debug: request Queue, RTT and Peer columns.
        public static let macDebugColumnTime: CGFloat = 65
        /// Network Debug: Trace column minimum width.
        public static let macDebugColumnTrace: CGFloat = 90
        /// Network Debug: topology diagram minimum height.
        public static let macDebugTopologyMinHeight: CGFloat = 260
        /// Network Debug: vertical pitch of Source rows.
        public static let macDebugTopologyRow: CGFloat = 76
        /// Network Debug: height added to the Source rows.
        public static let macDebugTopologyRowPadding: CGFloat = 44
        /// Network Debug: center of the first Source row.
        public static let macDebugTopologyFirstRow: CGFloat = 62
        /// Network Debug: column heading baseline center.
        public static let macDebugTopologyHeadingY: CGFloat = 10
        /// Network Debug: Client node center from the leading edge.
        public static let macDebugTopologyClientX: CGFloat = 74
        /// Network Debug: Client edge start from the leading edge.
        public static let macDebugTopologyClientEdgeStart: CGFloat = 142
        /// Network Debug: Client and Hub node width.
        public static let macDebugTopologyNodeWidth: CGFloat = 136
        /// Network Debug: Source node width.
        public static let macDebugTopologySourceWidth: CGFloat = 168
        /// Network Debug: Source node center from the trailing edge.
        public static let macDebugTopologySourceInset: CGFloat = 88
        /// Network Debug: Source edge end from the trailing edge.
        public static let macDebugTopologySourceEdgeInset: CGFloat = 174
        /// Network Debug: Source edge branch offset from the Hub.
        public static let macDebugTopologyBranch: CGFloat = 8
        /// Network Debug: empty Sources note minimum width.
        public static let macDebugTopologyNoteMinWidth: CGFloat = 180
        /// Network Debug: space the empty Sources note leaves at the trailing edge.
        public static let macDebugTopologyNoteInset: CGFloat = 120
        /// Network Debug: topology vertical padding.
        public static let macDebugTopologyPadding: CGFloat = 6
        /// Network Debug: column heading letter spacing.
        public static let macDebugHeadingTracking: CGFloat = 1
        /// Network Debug: dash length of stale or offline edges.
        public static let macDebugDash: CGFloat = 5
        /// Network Debug: dash gap of stale or offline edges.
        public static let macDebugDashGap: CGFloat = 4
        /// Network Debug: dash length of a stale node outline.
        public static let macDebugNodeDash: CGFloat = 4
        /// Network Debug: dash gap of a stale node outline.
        public static let macDebugNodeDashGap: CGFloat = 3
        /// Network Debug: edge width.
        public static let macDebugEdgeStroke: CGFloat = 1.5
        /// Network Debug: selected or hovered edge width.
        public static let macDebugEdgeStrokeEmphasized: CGFloat = 2.5
        /// Network Debug: edge hit area width.
        public static let macDebugEdgeHit: CGFloat = 20
        /// Network Debug: padding of the No client measurements note.
        public static let macDebugNotePadding: CGFloat = 7
        /// Network Debug: gap between node symbol and text.
        public static let macDebugNodeSpacing: CGFloat = 7
        /// Network Debug: gap between node title and subtitle.
        public static let macDebugNodeLineSpacing: CGFloat = 4
        /// Network Debug: node padding.
        public static let macDebugNodePadding: CGFloat = 9
        /// Network Debug: node minimum height.
        public static let macDebugNodeMinHeight: CGFloat = 58
        /// Network Debug: node status dot diameter.
        public static let macDebugStatusDot: CGFloat = 6
        /// Network Debug: node status dot glow radius.
        public static let macDebugStatusGlow: CGFloat = 3
        /// Network Debug: edge metrics column spacing.
        public static let macDebugMetricsColumnSpacing: CGFloat = 2
        /// Network Debug: edge metrics row spacing.
        public static let macDebugMetricsRowSpacing: CGFloat = 3
        /// Network Debug: edge metrics label/arrow slot.
        public static let macDebugMetricsLabel: CGFloat = 28
        /// Network Debug: edge metrics number slot.
        public static let macDebugMetricsNumber: CGFloat = 40
        /// Network Debug: edge metrics unit slot.
        public static let macDebugMetricsUnit: CGFloat = 34
        /// Network Debug: edge metrics trailing unit slot.
        public static let macDebugMetricsUnitShort: CGFloat = 28
        /// Network Debug: edge metrics RTT source slot.
        public static let macDebugMetricsSource: CGFloat = 70
        /// Network Debug: edge metrics separator slot.
        public static let macDebugMetricsSeparator: CGFloat = 8
        /// Network Debug: edge metrics horizontal padding.
        public static let macDebugMetricsPaddingHorizontal: CGFloat = 8
        /// Network Debug: edge metrics vertical padding.
        public static let macDebugMetricsPaddingVertical: CGFloat = 6
        /// Network Debug: edge metrics width.
        public static let macDebugMetricsWidth: CGFloat = 244
        /// Folded work row and its ticker line (the ticker scrolls by exactly this height).
        public static let foldRowHeight: CGFloat = 28
        /// Transient banner above the composer (limit, overload, compacting, background tasks).
        public static let bannerHeight: CGFloat = 40
        /// One usage window bar in the composer (5h, 7d).
        public static let meterWidth: CGFloat = 32
        /// Usage and progress bars.
        public static let meterHeight: CGFloat = 4
        /// Width of the period mark on a usage bar: the vertical line at the elapsed share of the window's period.
        public static let meterMark: CGFloat = 1.5
        /// Vertical padding of a radio option card in a sheet (CloseOptions, ChangeAgent).
        public static let macOptionCardPadding: CGFloat = 10
        /// Horizontal padding of radio option cards and keep lines in a sheet.
        public static let macOptionCardPaddingHorizontal: CGFloat = 12
        /// Gap between stacked radio option cards in a sheet.
        public static let macOptionCardSpacing: CGFloat = 8
        /// Gap between a radio option card's radio and its text, and between a keep line's dot and sentence.
        public static let macOptionCardColumnSpacing: CGFloat = 10
        /// Corner radius of radio option cards and keep lines in a sheet.
        public static let macOptionCardRadius: CGFloat = 10
        /// Vertical padding of a keep line (the `code`-filled line saying what stays and what is cancelled).
        public static let macKeepLinePadding: CGFloat = 8
        /// Sessions sheet width (list beside preview).
        public static let macSessionsSheetWidth: CGFloat = 820
        /// Sessions sheet height.
        public static let macSessionsSheetHeight: CGFloat = 520
        /// Width of the session list column in the Sessions sheet.
        public static let macSessionsListWidth: CGFloat = 330
        /// Width of the search field in the Sessions sheet header.
        public static let macSessionsSearchWidth: CGFloat = 200
        /// Horizontal padding of the running / not running pill on a session row.
        public static let macSessionPillPadding: CGFloat = 7
        /// Width of the From branch popover in New Worktree.
        public static let macBranchPopoverWidth: CGFloat = 400
        /// Maximum height of the From branch list before it scrolls.
        public static let macBranchPopoverMaxHeight: CGFloat = 320
        /// Link outline around every member of a lifted linked workspace group while dragging.
        public static let macGroupOutline: CGFloat = 1.5
        /// Thickness of the link drop line showing where a dragged sidebar group lands.
        public static let macDropLine: CGFloat = 2
        /// Corner radius of a highlighted sidebar row (lifted group member).
        public static let macSidebarRowRadius: CGFloat = 7
        /// Padding inside a user bubble in the read-only Sessions preview.
        public static let macPreviewBubblePadding: CGFloat = 10
        /// Settings › Machines: height of the machines table (header plus five mac-table rows).
        public static let macMachinesTableHeight: CGFloat = 150
        /// Settings › Machines: width of the On column holding the mini switch (switch plus the table's cell insets).
        public static let macMachinesToggleColumn: CGFloat = 44
        /// Inspector plate width while a Changes diff is open (ideal width of the Changes tab with a selection).
        public static let macInspectorDiffWidth: CGFloat = 470
        /// Horizontal inset of the inspector Files/Changes header and filter field (ins-head).
        public static let macInspectorPadding: CGFloat = 14
        /// Space above the inspector Files/Changes header line.
        public static let macInspectorHeaderPaddingTop: CGFloat = 10
        /// Space below the inspector Files/Changes header line.
        public static let macInspectorHeaderPaddingBottom: CGFloat = 6
        /// Gap between inspector header items, row columns and diff header items.
        public static let macInspectorSpacing: CGFloat = 8
        /// Width of the git status letter column (M, A, D, ?) in Changes rows.
        public static let macInspectorStatusWidth: CGFloat = 16
        /// Horizontal padding of the branch chip in the Changes header.
        public static let macInspectorBranchPaddingHorizontal: CGFloat = 8
        /// Vertical padding of the branch chip in the Changes header.
        public static let macInspectorBranchPaddingVertical: CGFloat = 2
        /// Gap between the branch glyph, name and ahead/behind counts in the branch chip.
        public static let macInspectorBranchSpacing: CGFloat = 5
        /// Horizontal padding of a Files breadcrumb chip.
        public static let macInspectorCrumbPaddingHorizontal: CGFloat = 10
        /// Vertical padding of a Files breadcrumb chip.
        public static let macInspectorCrumbPaddingVertical: CGFloat = 4
        /// Gap between Files breadcrumb chips and their › separators.
        public static let macInspectorCrumbSpacing: CGFloat = 3
        /// Space above the Files filter field.
        public static let macInspectorFilterPaddingTop: CGFloat = 4
        /// Space below the Files filter field.
        public static let macInspectorFilterPaddingBottom: CGFloat = 6
        /// Indent per folder level in the Files tree.
        public static let macInspectorTreeIndent: CGFloat = 14
        /// Width of the disclosure chevron column in the Files tree.
        public static let macInspectorTreeChevron: CGFloat = 12
        /// Folder and document icon size in the Files tree.
        public static let macInspectorTreeIcon: CGFloat = 14
        /// Margin around the diff block and the file preview inside the inspector plate.
        public static let macInspectorCardInset: CGFloat = 8
        /// Horizontal padding of the diff block and file preview headers, and of the large-diff Show row.
        public static let macInspectorCardHeadPaddingHorizontal: CGFloat = 10
        /// Vertical padding of the file preview header (path, lines, size).
        public static let macInspectorPreviewHeadPaddingVertical: CGFloat = 6
        /// Line height of the file preview text (11.5pt mono × 1.55).
        public static let macInspectorPreviewLineHeight: CGFloat = 17.8
        /// Vertical padding of the native diff block header (file, +/− counts, Stage).
        public static let macDiffHeadPaddingVertical: CGFloat = 7
        /// Line height of a native diff block row (12pt mono × 1.55).
        public static let macDiffLineHeight: CGFloat = 18.6
        /// Horizontal padding of the code column and hunk header in a native diff block.
        public static let macDiffCellPadding: CGFloat = 8
        /// Horizontal padding of the old/new line number columns in a native diff block.
        public static let macDiffNumberPadding: CGFloat = 6
        /// Leading padding of the +/− sign column in a native diff block.
        public static let macDiffSignPaddingLeading: CGFloat = 2
        /// Trailing padding of the +/− sign column in a native diff block.
        public static let macDiffSignPaddingTrailing: CGFloat = 4
        /// Vertical padding of a hunk header row (@@ … @@) in a native diff block.
        public static let macDiffHunkPaddingVertical: CGFloat = 2
        /// Vertical padding of the large-diff row ("1,204 lines · Show") in a native diff block.
        public static let macDiffMorePaddingVertical: CGFloat = 5
        /// Provider mark in the status popover's usage rows and Settings › Usage rows (`.um .pm`).
        public static let macUsageMark: CGFloat = 12
        /// Square Settings gear button in the sidebar footer and the Settings › Usage preview (`.gearb`).
        public static let macGearButton: CGFloat = 28
        /// Gap between the connection pill and the folded usage ring in the sidebar status slot (`.sf-slot`).
        public static let macStatusSlotSpacing: CGFloat = 4
        /// Height of the status slot's connection pill ("Reconnecting · build-box", `.sf-pill`).
        public static let macStatusPillHeight: CGFloat = 22
        /// Horizontal padding of the status slot's connection pill.
        public static let macStatusPillPadding: CGFloat = 9
        /// Gap between the spinner or dot and the text in the status pill and the route pill.
        public static let macStatusPillSpacing: CGFloat = 6
        /// Height of the Gateway route pill ("Direct · LAN · 4 ms", `.yx-route`).
        public static let macRoutePillHeight: CGFloat = 24
        /// Horizontal padding of the Gateway route pill.
        public static let macRoutePillPadding: CGFloat = 10
        /// Width of the status popover, the route popover and the blocking connection card (`.sf-pop`, `.yx-card`).
        public static let macStatusCardWidth: CGFloat = 300
        /// Horizontal padding of the route popover and the blocking connection card (`.yx-card`).
        public static let macStatusCardPadding: CGFloat = 14
        /// Vertical padding of the route popover and the blocking connection card.
        public static let macStatusCardPaddingVertical: CGFloat = 12
        /// Padding inside the status popover (`.sf-pop`).
        public static let macStatusPopoverPadding: CGFloat = 8
        /// Gap between a status popover or route row's dot/mark, text and trailing value.
        public static let macStatusPopoverSpacing: CGFloat = 8
        /// Horizontal padding of a status popover row and its section headings.
        public static let macStatusPopoverRowPadding: CGFloat = 6
        /// Vertical padding of a status popover row.
        public static let macStatusPopoverRowPaddingVertical: CGFloat = 5
        /// Vertical padding of a candidate route row in the route popover (`.yx-routes .r`).
        public static let macRouteRowPadding: CGFloat = 7
        /// Leading padding of the degraded connection banner floating over the plates (`.yx-banner`).
        public static let macConnectionBannerPadding: CGFloat = 14
        /// Trailing padding of the degraded connection banner (around Retry now).
        public static let macConnectionBannerPaddingTrailing: CGFloat = 10
        /// Gap between the degraded connection banner's spinner, text and Retry now.
        public static let macConnectionBannerSpacing: CGFloat = 10
        /// Width of the area that grabs a gap between plates with a pointer (the 8pt gap and 4pt on either side).
        public static let macGapHit: CGFloat = 16
        /// Touch: the smallest hit area of any control, row, tab or handle.
        public static let touchTarget: CGFloat = 44
        /// Touch: pane plate header height, and the folded line.
        public static let touchPlateHeaderHeight: CGFloat = 44
        /// Touch: drawn size of the round glass controls in a plate header (their hit area is `touch-target`).
        public static let touchPaneControl: CGFloat = 30
        /// Touch: glyph size of the plate header controls.
        public static let touchPaneControlIcon: CGFloat = 17
        /// Touch: the gap drawn between plates (the same as `mac-sidebar-inset`).
        public static let touchGap: CGFloat = 8
        /// Touch: width of the area that grabs a gap along its grabber band (`touch-grabber-band`).
        public static let touchGapHit: CGFloat = 44
        /// Touch: width of the area that grabs a gap outside its grabber band.
        public static let touchGapHitEdge: CGFloat = 24
        /// Touch: thickness of the grabber drawn in the middle of a gap (text at `opacity-grabber`).
        public static let touchGrabberThickness: CGFloat = 5
        /// Touch: length of the grabber drawn in the middle of a gap.
        public static let touchGrabberLength: CGFloat = 36
        /// Touch: length of the gap, centred on its grabber, that has the full hit width `touch-gap-hit`.
        public static let touchGrabberBand: CGFloat = 120
        /// Touch: a dragged gap within this distance of 1/3, 1/2 or 2/3 of its split settles there, with a haptic tick.
        public static let touchSnapCatch: CGFloat = 12
        /// Touch: sidebar and inspector row height.
        public static let touchRow: CGFloat = 44
        /// Touch: inspector Files and Changes row height at Row density Compact (Roomy: `touch-row`).
        public static let touchRowCompact: CGFloat = 32
        /// Touch: inspector Files and Changes row height at Row density Standard, the default.
        public static let touchRowStandard: CGFloat = 38
        /// Touch: top and bottom inset of a Home list row at Row density Standard.
        public static let touchRowInsetStandard: CGFloat = 4
        /// Touch: width of the sidebar card (beside the plates it takes this and the gap to the window's edge).
        public static let touchSidebarWidth: CGFloat = 320
    }

    public enum Scale {
        /// Touch: a plate or tab picked up by a long press (with the menu shadow).
        public static let touchLift: CGFloat = 1.03
    }

    public enum Motion {
        /// Fade of hover-revealed controls and hover fills (pane mode button, plate controls, tab hover).
        public static let hoverFade: TimeInterval = 0.12
        /// One cycle of the working ✻ pulse; stops with Reduce Motion.
        public static let workingPulse: TimeInterval = 1.2
        /// One turn of small spinners (thinking, tool running, plan chip).
        public static let spinner: TimeInterval = 1
        /// One sweep of the "loading earlier turns" progress bar.
        public static let earlierProgress: TimeInterval = 1.1
        /// Fast-mode activation particle burst; skipped with Reduce Motion.
        public static let fastBurst: TimeInterval = 1
        /// Update interval of elapsed-time tickers (thinking seconds, tool elapsed, retry countdowns, tab working time).
        public static let ticker: TimeInterval = 1
        /// Expand/collapse of tool rows, thinking, plan cards and work summaries.
        public static let disclosure: TimeInterval = 0.18
        /// A folded tool group's line moving up to the next tool when it starts; skipped with Reduce Motion.
        public static let toolAdvance: TimeInterval = 0.24
        /// Composer collapsing into the Message pill and expanding back.
        public static let composerCollapse: TimeInterval = 0.22
        /// Operation toast appearing and leaving.
        public static let toastTransition: TimeInterval = 0.2
        /// Operation toast auto-dismiss countdown (paused while hovered).
        public static let toastCountdown: TimeInterval = 6
        /// Time a transient system notice stays before fading.
        public static let noticeDismiss: TimeInterval = 4
        /// Time a copy button shows its result (the plate header's Copy Herdr address check) before its icon returns.
        public static let copyFeedback: TimeInterval = 2
        /// Native pane plate glass tint and shadow change when focus moves.
        public static let plateFocus: TimeInterval = 0.15
        /// Ease-in-out slide of the sidebar and inspector columns showing or hiding (buttons, View menu, shortcuts); the tab strip and pane plates follow the detail's intermediate widths. AppKit's default split-view animation length. Skipped with Reduce Motion.
        public static let splitColumn: TimeInterval = 0.25
        /// Liquid Glass merge/morph inside one GlassEffectContainer (tab selection, round buttons).
        public static let glassMorph: TimeInterval = 0.3
        /// The sidebar's selection capsule lifting (scale 1.03, deeper shadow) before it moves to another row. Skipped with Reduce Motion.
        public static let selectionLift: TimeInterval = 0.08
        /// The sidebar's selection capsule travelling on a spring from the old row to the new. Skipped with Reduce Motion.
        public static let selectionTravel: TimeInterval = 0.3
        /// The sidebar's selection capsule settling at the new row (back to scale 1 and its rest shadow). Skipped with Reduce Motion.
        public static let selectionSettle: TimeInterval = 0.12
        /// With Reduce Motion: the sidebar's selection capsule fading out at the old row, then in at the new (each half).
        public static let selectionFade: TimeInterval = 0.14
        /// Hover and press feedback; chip value swaps. Skipped with Reduce Motion.
        public static let durInstant: TimeInterval = 0.08
        /// Fold row expand/collapse, tooltip in, the sidebar's hover capsule in and out. Skipped with Reduce Motion.
        public static let durFast: TimeInterval = 0.14
        /// Ticker line change in a folded work row; a notice settling into history. Skipped with Reduce Motion.
        public static let durBase: TimeInterval = 0.22
        /// Banners and docked cards entering or collapsing; the answer demotion when a stop hook continues work. Skipped with Reduce Motion.
        public static let durSlow: TimeInterval = 0.32
        /// Countdown and elapsed-time refresh; under 1 min left shows seconds, otherwise minutes (refresh still 1s, text changes per minute).
        public static let tickInterval: TimeInterval = 1
        /// Minimum time a tool name stays in the folded work row before the next one may replace it (quick tools are coalesced, not flashed).
        public static let tickerHold: TimeInterval = 1.2
        /// How long a resolved transient (limit reset, login success, back online) stays visible before it collapses into its history line.
        public static let settleLinger: TimeInterval = 2.4
        /// Background flash on a chip whose value just changed (model, effort, mode, goal).
        public static let flash: TimeInterval = 0.6
    }

    public enum Easing {
        /// Default for moves and size changes.
        public static let easeStandard: UnitCurve = .bezier(startControlPoint: UnitPoint(x: 0.2, y: 0), endControlPoint: UnitPoint(x: 0, y: 1))
        /// Things appearing (banner, card, chip).
        public static let easeEnter: UnitCurve = .bezier(startControlPoint: UnitPoint(x: 0, y: 0), endControlPoint: UnitPoint(x: 0.2, y: 1))
        /// Things leaving (banner collapse, chip removal).
        public static let easeExit: UnitCurve = .bezier(startControlPoint: UnitPoint(x: 0.4, y: 0), endControlPoint: UnitPoint(x: 1, y: 1))
        /// Glass controls growing (pane map, a card returning from collapsed). Never on text.
        public static let easeSpring: UnitCurve = .bezier(startControlPoint: UnitPoint(x: 0.34, y: 1.4), endControlPoint: UnitPoint(x: 0.64, y: 1))
    }

    public enum Opacity {
        /// Hover fill: `text` / `.primary` at 5.5% (tabs, rows, plate controls).
        public static let hover: Double = 0.055
        /// Floating glass control fill at rest: `text` at 5%.
        public static let glassControl: Double = 0.05
        /// Floating glass control fill on hover: `text` at 12%.
        public static let glassControlHover: Double = 0.12
        /// Light glass appearance: canvas fill inside the focused plate glass (unfocused plates have none).
        public static let plateFillLightFocused: Double = 0.35
        /// Canvas fill inside unfocused plate glass (Standard glass appearance).
        public static let plateFill: Double = 0.2
        /// Canvas fill inside the focused plate glass (Standard glass appearance): more opaque than unfocused plates.
        public static let plateFillFocused: Double = 0.75
        /// Strong glass appearance: canvas fill inside unfocused plate glass.
        public static let plateFillStrong: Double = 0.45
        /// Strong glass appearance: canvas fill inside the focused plate glass.
        public static let plateFillStrongFocused: Double = 0.88
        /// Tab provider-mark tile fill: `.primary` at 8%.
        public static let tabTile: Double = 0.08
        /// Tab separators: `.primary` at 10%.
        public static let tabSeparator: Double = 0.1
        /// Toast border: `.primary` at 14%.
        public static let toastBorder: Double = 0.14
        /// Unselected agent choice fill: `.primary` at 4%.
        public static let agentChoiceFill: Double = 0.04
        /// Unselected agent choice stroke: `.primary` at 16%.
        public static let agentChoiceStroke: Double = 0.16
        /// Selected agent choice fill: accent at 16%.
        public static let agentChoiceSelectedFill: Double = 0.16
        /// Toast shadow: black at 15%.
        public static let shadowToast: Double = 0.15
        /// Focused plate shadow: black at 12%.
        public static let shadowPlateFocused: Double = 0.12
        /// Unfocused plate shadow: black at 7%.
        public static let shadowPlate: Double = 0.07
        /// Selected tab shadow: black at 12%.
        public static let shadowTabSelected: Double = 0.12
        /// Turns above a context-compaction boundary are dimmed to 55%.
        public static let compactedContext: Double = 0.55
        /// Send button with nothing to send.
        public static let sendDisabled: Double = 0.35
        /// Disabled composer toolbar buttons and unavailable pane plate controls.
        public static let controlDisabled: Double = 0.55
        /// Disabled primary (solid `text`) buttons in request cards.
        public static let primaryDisabled: Double = 0.4
        /// Disabled catalog refresh button.
        public static let catalogRefreshDisabled: Double = 0.45
        /// Disabled transcript buttons.
        public static let transcriptControlDisabled: Double = 0.6
        /// Keyboard hints next to labels (⌘L, ↩, esc).
        public static let shortcutHint: Double = 0.6
        /// Lowest opacity of the working ✻ pulse.
        public static let workingPulseMin: Double = 0.4
        /// Loading-earlier progress bar.
        public static let earlierProgress: Double = 0.45
        /// Loading-earlier bar with Reduce Motion (static).
        public static let earlierProgressReduced: Double = 0.25
        /// Diff line numbers in `secondary` at 75%.
        public static let diffLineNumber: Double = 0.75
        /// Accent halo (3px) around Stop while the agent runs.
        public static let sendHalo: Double = 0.22
        /// Fast toggle fill: `fast-active` at 16%.
        public static let fastActiveFill: Double = 0.16
        /// Shortcut field hairline (`.primary` at 16%).
        public static let shortcutFieldBorder: Double = 0.16
        /// Theme preview tile hairline (`.primary` at 14%).
        public static let themeTileBorder: Double = 0.14
        /// Keyboard focus ring of custom native controls: accent at 50%.
        public static let focusRing: Double = 0.5
        /// Primary (solid `text`) button on hover: `text` mixed toward Canvas at this weight.
        public static let primaryHover: Double = 0.86
        /// Brightness of the send circle on hover.
        public static let sendHover: Double = 0.9
        /// Selected directory suggestion fill (accent at 18%).
        public static let directorySuggestionSelected: Double = 0.18
        /// Directory suggestion list hairline (`.primary` at 18%).
        public static let directorySuggestionsBorder: Double = 0.18
        /// Directory suggestion list shadow (black at 14%).
        public static let shadowDirectorySuggestions: Double = 0.14
        /// Network Debug: edge stroke (`.secondary`).
        public static let debugEdge: Double = 0.45
        /// Network Debug: placeholder edge without a client (`.secondary`).
        public static let debugEdgeEmpty: Double = 0.4
        /// Network Debug: edge label outline (`.secondary`).
        public static let debugOutline: Double = 0.18
        /// Network Debug: node fill at rest (`.secondary`).
        public static let debugNodeFill: Double = 0.05
        /// Network Debug: hovered or selected node fill (accent).
        public static let debugNodeFillActive: Double = 0.08
        /// Network Debug: node outline at rest (`.secondary`).
        public static let debugNodeOutline: Double = 0.25
        /// Network Debug: status dot glow.
        public static let debugStatusGlow: Double = 0.45
        /// Lifted linked group member fill: `link` at 12%.
        public static let groupLiftFill: Double = 0.12
        /// Running session pill border: `success` at 40%.
        public static let sessionRunningStroke: Double = 0.4
        /// Status slot pill fill: its tone (`attention`, `danger`) at 12%.
        public static let macStatusPillFill: Double = 0.12
        /// A sidebar machine row while the machine is offline (dimmed, says "offline").
        public static let macOfflineRow: Double = 0.5
        /// Provider mark of a Settings › Usage row that can't be chosen (reports no limits).
        public static let macUsageMarkOff: Double = 0.45
        /// Translucent pane background: the Opacity slider's lowest value (its highest is 1).
        public static let paneBackgroundMin: Double = 0.5
        /// Translucent pane background: the Opacity of a fresh install.
        public static let paneBackgroundDefault: Double = 0.8
        /// Flat pane background: the focused plate's fill is this much more opaque than the unfocused plates' (at most 1).
        public static let plateFocusedLift: Double = 0.08
        /// Touch: the grabber in the middle of a gap between plates, `text` at 30%.
        public static let grabber: Double = 0.3
        /// Touch: content of a plate that would fold when the dragged gap is let go (it dims to its header line).
        public static let foldPreview: Double = 0.4
    }
}

/// Every native color token; resolve with `Theme.color(_:)`.
public enum ColorToken: String, CaseIterable, Sendable {
    /// Primary text in transcripts, pane headers and buttons; reads on the window's translucent ground and on `code` (14:1 light, 11.8:1 dark).
    case text = "text"
    /// Secondary text: status lines, event summaries, pane provider labels, blockquotes, captions, empty states. 5.4:1 or better on `code` in both themes.
    case secondary = "secondary"
    /// Hairlines: pane header divider, pane dividers, table cells, hr, blockquote rule, Latest pill border.
    case line = "line"
    /// Raised neutral fill: inline code, code blocks, table headers, expanded tool bodies, the Latest pill.
    case code = "code"
    /// Links, transcript action buttons and the 2px focus ring (outline-offset 3px).
    case link = "link"
    /// Fill of the user's own message bubble (12% blue over the glass ground), both themes.
    case userBubble = "user-bubble"
    /// The user's bubble on an opaque ground (the iPhone's chat: white or OLED black, no glass): 20% / 25% blue, at least 1.25:1 against the ground; the text keeps over 7:1. (Without it the bubble was invisible in dark mode on the iPhone.)
    case userBubbleOpaque = "user-bubble-opaque"
    /// Text selection highlight in the transcript.
    case selection = "selection"
    /// Background flash on a chip whose value just changed (model, effort, mode, goal), for `flash`.
    case flashFill = "flash-fill"
    /// Default `--agent` accent (Codex/OpenAI, and agents without a brand), set on the pane root from its provider: send button, caret, spinners, the plan's current step, menu focus outline, drag outline. White glyph on it is 4.4:1 (passes 3:1 for the 24px send glyph).
    case agentOpenai = "agent-openai"
    /// `--agent` of a pane whose provider is Claude. White send glyph on it is 3.2:1: passes only as a large icon, keep text off it.
    case agentClaude = "agent-claude"
    /// `--agent` of a pane whose provider is Pi. White on it is 4.9:1.
    case agentPi = "agent-pi"
    /// `--agent` for any agent without its own colour: a slate blue at full strength, apart from Claude's amber, OpenAI's blue and Pi's green and from the grey of secondary text and disabled controls (an earlier grey slate, #5f6378 / #a2a6bb, read as disabled). Its mark is a monogram (first letter) on this fill; Canvas text on it is 5.7:1 (light) and 6.6:1 (dark).
    case agentGeneric = "agent-generic"
    /// Fast-mode toggle when active (icon color; fill is this at 16%). 2.6:1 on a light ground, below the 3:1 icon floor: kept exact from code, flagged.
    case fastActive = "fast-active"
    /// Particles of the fast-mode activation burst.
    case fastBurst = "fast-burst"
    /// Glow (box-shadow) around fast-burst particles.
    case fastGlow = "fast-glow"
    /// Neutral gray for composer placeholder, option details, receipts, context meter. Theme-independent; 3.5:1 on white, so only for supporting text.
    case neutralMuted = "neutral-muted"
    /// Theme-independent gray at 27%: composer outline, menu and tooltip borders, menu search field, pressed control fill.
    case neutralBorder = "neutral-border"
    /// Attachment chip borders.
    case neutralHairline = "neutral-hairline"
    /// Hover fill of composer toolbar buttons and highlighted menu rows; catalog row separators.
    case neutralHover = "neutral-hover"
    /// Borders of controls in the workspace agent panel (buttons, selects, request cards).
    case controlBorder = "control-border"
    /// Default terminal background (explicit configuration wins).
    case terminalBackground = "terminal-background"
    /// Default terminal foreground on `terminal-background`.
    case terminalForeground = "terminal-foreground"
    /// Default terminal cursor.
    case terminalCursor = "terminal-cursor"
    /// ANSI 0 (black) of the terminal palette, on `terminal-background`.
    case ansi00 = "ansi-00"
    /// ANSI 1 (red) of the terminal palette, on `terminal-background`.
    case ansi01 = "ansi-01"
    /// ANSI 2 (green) of the terminal palette, on `terminal-background`.
    case ansi02 = "ansi-02"
    /// ANSI 3 (yellow) of the terminal palette, on `terminal-background`.
    case ansi03 = "ansi-03"
    /// ANSI 4 (blue) of the terminal palette, on `terminal-background`.
    case ansi04 = "ansi-04"
    /// ANSI 5 (magenta) of the terminal palette, on `terminal-background`.
    case ansi05 = "ansi-05"
    /// ANSI 6 (cyan) of the terminal palette, on `terminal-background`.
    case ansi06 = "ansi-06"
    /// ANSI 7 (white) of the terminal palette, on `terminal-background`.
    case ansi07 = "ansi-07"
    /// ANSI 8 (bright-black) of the terminal palette, on `terminal-background`.
    case ansi08 = "ansi-08"
    /// ANSI 9 (bright-red) of the terminal palette, on `terminal-background`.
    case ansi09 = "ansi-09"
    /// ANSI 10 (bright-green) of the terminal palette, on `terminal-background`.
    case ansi10 = "ansi-10"
    /// ANSI 11 (bright-yellow) of the terminal palette, on `terminal-background`.
    case ansi11 = "ansi-11"
    /// ANSI 12 (bright-blue) of the terminal palette, on `terminal-background`.
    case ansi12 = "ansi-12"
    /// ANSI 13 (bright-magenta) of the terminal palette, on `terminal-background`.
    case ansi13 = "ansi-13"
    /// ANSI 14 (bright-cyan) of the terminal palette, on `terminal-background`.
    case ansi14 = "ansi-14"
    /// ANSI 15 (bright-white) of the terminal palette, on `terminal-background`.
    case ansi15 = "ansi-15"
    /// Proposed. Needs-you state: pending permission or question dot and label, shortcut conflicts. Text-safe (5:1+ on Canvas and `code` in both themes); always paired with a word or icon.
    case attention = "attention"
    /// Proposed. Destructive actions (Deny, Remove machine, Cancel queued message) and failed states. Pair with an icon or word: it sits at the same lightness as `success`. Mac: operation toast error symbol.
    case danger = "danger"
    /// Proposed. Completed and allowed states (plan step done, permission allowed, machine connected). Pair with ✓ or a word.
    case success = "success"
    /// Proposed. Added-line sign and +N counts in diffs; lines also carry a + sign.
    case diffAddText = "diff-add-text"
    /// Proposed. Removed-line sign and −N counts in diffs; lines also carry a − sign.
    case diffRemoveText = "diff-remove-text"
    /// Proposed. Background of added lines (12% green), both themes.
    case diffAddBg = "diff-add-bg"
    /// Proposed. Background of removed lines (10% red), both themes.
    case diffRemoveBg = "diff-remove-bg"
    /// Proposed. Image viewer backdrop (78% black), both themes.
    case scrim = "scrim"
    /// Native primary text and glyphs (`.primary`); the native match of `text`.
    case nativeText = "native-text"
    /// Native supporting text: subtitles, sidebar status lines, inspector values, toast dismiss glyph (`.secondary`); the native match of `secondary`.
    case nativeSecondary = "native-secondary"
    /// Native tertiary text and disabled glyphs (`.tertiary`).
    case nativeTertiary = "native-tertiary"
    /// Native hairlines: inspector leading edge, form separators (`.separator`); the native match of `line`.
    case nativeSeparator = "native-separator"
    /// System accent: selection, primary buttons, toast info symbol and countdown bar, selected agent choice, recording shortcut field, selected theme tile ring.
    case nativeAccent = "native-accent"
    /// System Canvas: labels on solid `native-text` buttons, shortcut field fill, theme tile ground, the flat fill of the large surfaces with a Translucent or Opaque pane background.
    case nativeCanvas = "native-canvas"
    /// The Mac window's solid backdrop where nothing shows through it: behind the plates and the side columns with the Opaque pane background, and the whole window in full screen. A tone apart from the plates' `native-canvas` (light gray under white, darker than the dark canvas) so plates and the gaps between them show; the tones of the theme preview miniatures' window ground (`native-theme-tile-ground`).
    case nativeBackdrop = "native-backdrop"
    /// Hover fill of tabs, plate controls and round buttons (`.primary` at 5.5%).
    case nativeHoverFill = "native-hover-fill"
    /// Selected row of a list inside a sheet (New Workspace machine and folder rows): `CanvasText` at 11%, the neutral selection (the sidebar's selection capsule is tinted with it: `native-row-selected-glass-tint`).
    case nativeRowSelectedFill = "native-row-selected-fill"
    /// Tint of the sidebar's selection capsule glass: the colour of `native-row-selected-fill`.
    case nativeRowSelectedGlassTint = "native-row-selected-glass-tint"
    /// Tint of the sidebar's hover capsule glass, so the capsule is weaker than the selection capsule and still seen: in light the hover fill's colour (`native-hover-fill`), half the selection capsule's tint; in dark black at 30%, as clear glass alone is brighter there than the selection capsule.
    case nativeRowHoverGlassTint = "native-row-hover-glass-tint"
    /// Fill of a small floating glass control at rest (`.primary` at 5%).
    case nativeGlassControlFill = "native-glass-control-fill"
    /// Fill of a small floating glass control on hover (`.primary` at 12%).
    case nativeGlassControlHoverFill = "native-glass-control-hover-fill"
    /// Light glass appearance: canvas fill inside the focused plate glass (unfocused plates have none).
    case nativePlateFillLightFocused = "native-plate-fill-light-focused"
    /// Canvas fill inside unfocused plate glass (Standard glass appearance).
    case nativePlateFill = "native-plate-fill"
    /// Canvas fill inside the focused plate glass (Standard glass appearance): more opaque than unfocused plates.
    case nativePlateFillFocused = "native-plate-fill-focused"
    /// Strong glass appearance: canvas fill inside unfocused plate glass.
    case nativePlateFillStrong = "native-plate-fill-strong"
    /// Strong glass appearance: canvas fill inside the focused plate glass.
    case nativePlateFillStrongFocused = "native-plate-fill-strong-focused"
    /// Strong glass appearance: tint of the sidebar peek's glass (the label colour at 12%).
    case nativeSidebarPeekTintStrong = "native-sidebar-peek-tint-strong"
    /// Fill of the 22pt rounded tile behind a tab provider mark.
    case nativeTabTileFill = "native-tab-tile-fill"
    /// 14pt separators between unselected neighbouring tabs.
    case nativeTabSeparator = "native-tab-separator"
    /// Operation toast 1pt border (`.primary` at 14%).
    case nativeToastBorder = "native-toast-border"
    /// Unselected agent choice fill (`.primary` at 4%).
    case nativeAgentChoiceFill = "native-agent-choice-fill"
    /// Unselected agent choice 1pt stroke (`.primary` at 16%).
    case nativeAgentChoiceStroke = "native-agent-choice-stroke"
    /// Selected agent choice fill (accent at 16%).
    case nativeAgentChoiceSelectedFill = "native-agent-choice-selected-fill"
    /// Selected agent choice 1.5pt stroke.
    case nativeAgentChoiceSelectedStroke = "native-agent-choice-selected-stroke"
    /// Shortcut field 1pt hairline in Settings › Shortcuts.
    case nativeShortcutFieldBorder = "native-shortcut-field-border"
    /// Window ground of a theme preview miniature (the behind-window material).
    case nativeThemeTileGround = "native-theme-tile-ground"
    /// Floating sidebar plate of a theme preview miniature.
    case nativeThemeTileSidebar = "native-theme-tile-sidebar"
    /// Tab capsule and pane plates of a theme preview miniature.
    case nativeThemeTilePlate = "native-theme-tile-plate"
    /// Text-line hints inside a theme preview miniature's plates.
    case nativeThemeTileLine = "native-theme-tile-line"
    /// Theme preview tile 1pt hairline.
    case nativeThemeTileBorder = "native-theme-tile-border"
    /// Keyboard focus ring of custom controls (the theme picker): lighter than the solid accent selection ring and drawn around the whole control.
    case nativeFocusRing = "native-focus-ring"
    /// Selected directory suggestion row.
    case nativeDirectorySuggestionSelectedFill = "native-directory-suggestion-selected-fill"
    /// Directory suggestion list 1pt hairline.
    case nativeDirectorySuggestionsBorder = "native-directory-suggestions-border"
    /// Network Debug: topology edge at rest.
    case nativeDebugEdge = "native-debug-edge"
    /// Network Debug: placeholder edge without a client.
    case nativeDebugEdgeEmpty = "native-debug-edge-empty"
    /// Network Debug: edge label outline at rest.
    case nativeDebugOutline = "native-debug-outline"
    /// Network Debug: node fill at rest.
    case nativeDebugNodeFill = "native-debug-node-fill"
    /// Network Debug: hovered or selected node fill.
    case nativeDebugNodeFillActive = "native-debug-node-fill-active"
    /// Network Debug: node outline at rest.
    case nativeDebugNodeOutline = "native-debug-node-outline"
    /// Shadow color of the operation toast (black at 15%).
    case nativeShadowToast = "native-shadow-toast"
    /// Shadow color of the focused pane plate.
    case nativeShadowPlateFocused = "native-shadow-plate-focused"
    /// Shadow color of unfocused pane plates.
    case nativeShadowPlate = "native-shadow-plate"
    /// Shadow color of the selected tab capsule.
    case nativeShadowTabSelected = "native-shadow-tab-selected"
    /// Shadow color of the directory suggestion list.
    case nativeShadowDirectorySuggestions = "native-shadow-directory-suggestions"
    /// The iPhone pane screen's dim over the content behind the tab list and the pane switcher (black at 12% light, 24% dark), drawn as far as the popup is in front; not behind the pane menu, never over the popup itself.
    case nativePopupDim = "native-popup-dim"
    /// Light scrim behind the glass image viewer (the blur does the separation).
    case scrimViewer = "scrim-viewer"
    /// Dark overlay carrying "+N" on the third user image thumbnail.
    case overlayMore = "overlay-more"
}

/// Native type styles; resolve with `Font.yahui(_:)`.
public enum TypeToken: String, CaseIterable, Sendable {
    /// Native 13pt body: sidebar rows, form rows, sheet fields, inspector rows.
    case macBody = "mac-body"
    /// Sidebar agent status line ("workspace · status") and other native metadata.
    case macCaption = "mac-caption"
    /// Operation toast message; explanatory notes in workspace sheets.
    case macCallout = "mac-callout"
    /// Unselected tab title in the tab capsule.
    case macTabLabel = "mac-tab-label"
    /// Selected tab title.
    case macTabLabelSelected = "mac-tab-label-selected"
    /// Tab subtitle (focused pane title or directory), in `native-secondary`; truncates before the title.
    case macTabSubtitle = "mac-tab-subtitle"
    /// Unselected agent choice and theme tile labels.
    case macPickerLabel = "mac-picker-label"
    /// Selected agent choice and theme tile labels.
    case macPickerLabelSelected = "mac-picker-label-selected"
    /// Pane plate header title.
    case macPaneTitle = "mac-pane-title"
    /// Pane plate header subtitle (agent name or directory), in `native-secondary`.
    case macPaneSubtitle = "mac-pane-subtitle"
    /// Workspace sheet and dialog titles.
    case macSheetTitle = "mac-sheet-title"
    /// Keys inside a shortcut field in Settings › Shortcuts.
    case macShortcutKey = "mac-shortcut-key"
    /// SF Symbol size of the pane plate controls (split, maximize, close, mode).
    case macPaneControlGlyph = "mac-pane-control-glyph"
    /// Touch: SF Symbol size of the plate header controls (mode, •••).
    case touchPaneControlGlyph = "touch-pane-control-glyph"
    /// SF Symbol size in the 40pt round glass buttons (New Tab, inspector).
    case macRoundButtonGlyph = "mac-round-button-glyph"
    /// SF Symbol size of `terminal` inside a tab tile.
    case macTabTileGlyph = "mac-tab-tile-glyph"
    /// Leading toast symbol (`info.circle.fill`, `exclamationmark.circle.fill`).
    case macToastSymbol = "mac-toast-symbol"
    /// Toast `xmark` dismiss glyph, in `native-secondary`.
    case macToastDismissGlyph = "mac-toast-dismiss-glyph"
    /// Item names in sheets: workspace location, repository and worktree headings.
    case macHeadline = "mac-headline"
    /// Error codes and command ids in sheets; libghostty configuration keys and editor.
    case macCaptionMono = "mac-caption-mono"
    /// Directory suggestion status lines and the More folders… button.
    case macSuggestionNote = "mac-suggestion-note"
    /// Sheet field labels above their controls, in `native-secondary`.
    case macFieldLabel = "mac-field-label"
    /// Network Debug: window title.
    case macDebugTitle = "mac-debug-title"
    /// Network Debug: chart titles.
    case macDebugChartTitle = "mac-debug-chart-title"
    /// Network Debug: topology column headings.
    case macDebugAxisHeading = "mac-debug-axis-heading"
    /// Network Debug: topology node symbol.
    case macDebugNodeSymbol = "mac-debug-node-symbol"
    /// Network Debug: topology node title.
    case macDebugNodeTitle = "mac-debug-node-title"
    /// Network Debug: topology node subtitle.
    case macDebugNodeSubtitle = "mac-debug-node-subtitle"
    /// Network Debug: edge metrics numbers.
    case macDebugMetrics = "mac-debug-metrics"
    /// Network Debug: edge metrics direction arrows.
    case macDebugMetricsGlyph = "mac-debug-metrics-glyph"
    /// Repository name in the inspector Changes header.
    case macInspectorTitle = "mac-inspector-title"
    /// Inspector Files/Changes header line (machine, refresh time) and the diff block header.
    case macInspectorHead = "mac-inspector-head"
    /// Changes and Files rows (path with the file name in bold).
    case macInspectorRow = "mac-inspector-row"
    /// Changes section headings (Staged · 1) and their bulk actions.
    case macInspectorSection = "mac-inspector-section"
    /// Git status letters (M, A, D, ?) in Changes and Files rows.
    case macInspectorStatus = "mac-inspector-status"
    /// +/− counts on Changes rows and the facts in the file preview header (tabular digits).
    case macInspectorMeta = "mac-inspector-meta"
    /// Branch chip in the Changes header (⎇ composer-anchor ↑2).
    case macInspectorBranch = "mac-inspector-branch"
    /// Files breadcrumb chips.
    case macInspectorCrumb = "mac-inspector-crumb"
    /// Disclosure chevrons in the Files tree.
    case macInspectorChevron = "mac-inspector-chevron"
    /// File preview text, its line numbers and the previewed path.
    case macInspectorPreviewCode = "mac-inspector-preview-code"
    /// Native diff block body, line numbers, hunk headers and file name (ToolDiff on Mac).
    case macDiff = "mac-diff"

    public var style: TypeStyle {
        switch self {
        case .macBody: TypeStyle(size: 13, weight: .regular)
        case .macCaption: TypeStyle(textStyle: .caption, weight: .regular)
        case .macCallout: TypeStyle(textStyle: .callout, weight: .regular)
        case .macTabLabel: TypeStyle(size: 12, weight: .regular)
        case .macTabLabelSelected: TypeStyle(size: 12, weight: .semibold)
        case .macTabSubtitle: TypeStyle(size: 12, weight: .regular)
        case .macPickerLabel: TypeStyle(size: 12, weight: .regular)
        case .macPickerLabelSelected: TypeStyle(size: 12, weight: .semibold)
        case .macPaneTitle: TypeStyle(size: 13, weight: .semibold)
        case .macPaneSubtitle: TypeStyle(size: 12, weight: .regular)
        case .macSheetTitle: TypeStyle(textStyle: .title2, weight: .semibold)
        case .macShortcutKey: TypeStyle(size: 12, weight: .regular)
        case .macPaneControlGlyph: TypeStyle(size: 15, weight: .regular)
        case .touchPaneControlGlyph: TypeStyle(size: 17, weight: .regular)
        case .macRoundButtonGlyph: TypeStyle(size: 15, weight: .medium)
        case .macTabTileGlyph: TypeStyle(size: 12, weight: .medium)
        case .macToastSymbol: TypeStyle(size: 18, weight: .regular)
        case .macToastDismissGlyph: TypeStyle(size: 10, weight: .semibold)
        case .macHeadline: TypeStyle(textStyle: .headline, weight: .semibold)
        case .macCaptionMono: TypeStyle(textStyle: .caption, weight: .regular, design: .monospaced)
        case .macSuggestionNote: TypeStyle(size: 12, weight: .regular)
        case .macFieldLabel: TypeStyle(size: 12, weight: .regular)
        case .macDebugTitle: TypeStyle(textStyle: .title2, weight: .bold)
        case .macDebugChartTitle: TypeStyle(textStyle: .subheadline, weight: .medium)
        case .macDebugAxisHeading: TypeStyle(textStyle: .caption2, weight: .semibold)
        case .macDebugNodeSymbol: TypeStyle(size: 20, weight: .regular)
        case .macDebugNodeTitle: TypeStyle(size: 12, weight: .semibold)
        case .macDebugNodeSubtitle: TypeStyle(size: 10, weight: .regular)
        case .macDebugMetrics: TypeStyle(size: 10.5, weight: .regular, design: .monospaced)
        case .macDebugMetricsGlyph: TypeStyle(size: 9, weight: .medium)
        case .macInspectorTitle: TypeStyle(size: 13, weight: .bold)
        case .macInspectorHead: TypeStyle(size: 12, weight: .regular)
        case .macInspectorRow: TypeStyle(size: 12.5, weight: .regular)
        case .macInspectorSection: TypeStyle(size: 11, weight: .semibold)
        case .macInspectorStatus: TypeStyle(size: 11, weight: .semibold, design: .monospaced)
        case .macInspectorMeta: TypeStyle(size: 11.5, weight: .regular)
        case .macInspectorBranch: TypeStyle(size: 11.5, weight: .regular, design: .monospaced)
        case .macInspectorCrumb: TypeStyle(size: 13, weight: .regular, design: .monospaced)
        case .macInspectorChevron: TypeStyle(size: 10, weight: .semibold)
        case .macInspectorPreviewCode: TypeStyle(size: 11.5, weight: .regular, design: .monospaced)
        case .macDiff: TypeStyle(size: 12, weight: .regular, design: .monospaced)
        }
    }
}

/// Native shadows; apply with `.yahuiShadow(_:)`.
public enum ShadowToken: String, CaseIterable, Sendable {
    /// Operation toast.
    case toast = "shadow-toast"
    /// Focused pane plate: deeper than unfocused plates.
    case plateFocused = "shadow-plate-focused"
    /// Unfocused pane plates.
    case plate = "shadow-plate"
    /// Selected tab raised inner capsule.
    case tabSelected = "shadow-tab-selected"
    /// The sidebar's selection capsule at rest.
    case sidebarSelection = "shadow-sidebar-selection"
    /// The sidebar's selection capsule lifted while it moves to another row (the deeper shadow).
    case sidebarSelectionLifted = "shadow-sidebar-selection-lifted"
    /// Directory suggestion list under the New Workspace directory field.
    case directorySuggestions = "shadow-directory-suggestions"

    public var style: ShadowStyle {
        switch self {
        case .toast: ShadowStyle(color: .nativeShadowToast, radius: 8, x: 0, y: 3)
        case .plateFocused: ShadowStyle(color: .nativeShadowPlateFocused, radius: 11, x: 0, y: 6)
        case .plate: ShadowStyle(color: .nativeShadowPlate, radius: 5, x: 0, y: 2)
        case .tabSelected: ShadowStyle(color: .nativeShadowTabSelected, radius: 2, x: 0, y: 1)
        case .sidebarSelection: ShadowStyle(color: .nativeShadowTabSelected, radius: 2, x: 0, y: 1)
        case .sidebarSelectionLifted: ShadowStyle(color: .nativeShadowTabSelected, radius: 8, x: 0, y: 4)
        case .directorySuggestions: ShadowStyle(color: .nativeShadowDirectorySuggestions, radius: 5, x: 0, y: 2)
        }
    }
}

/// Glass appearance levels (Settings › Appearance); per-level surfaces resolve with `SurfaceToken.style(_:)`.
public enum GlassAppearance: String, CaseIterable, Identifiable, Sendable {
    case light = "light"
    case standard = "standard"
    case strong = "strong"

    public static let `default`: GlassAppearance = .standard
    public var id: Self { self }

    /// The level's name in Settings.
    public var name: String {
        switch self {
        case .light: "Light"
        case .standard: "Standard"
        case .strong: "Strong"
        }
    }
}

/// Native glass and material surfaces; apply with `.yahuiSurface(_:in:)`.
public enum SurfaceToken: String, CaseIterable, Sendable {
    /// The tab capsule (`.glassEffect(.regular, in: Capsule())`).
    case tabCapsule = "surface-tab-capsule"
    /// Round glass buttons after the tab capsule.
    case roundButton = "surface-round-button"
    /// Selected tab raised inner capsule fill.
    case tabSelected = "surface-tab-selected"
    /// The sidebar's selection capsule: one Liquid Glass capsule over the selected row, tinted with the selection colour.
    case sidebarSelection = "surface-sidebar-selection"
    /// The sidebar's hover capsule: the selection capsule's shape under the row the pointer is over, weaker than it (clear glass, its own tint, no shadow).
    case sidebarHover = "surface-sidebar-hover"
    /// The focused pane plate behind the workspace web view: more opaque than unfocused plates.
    case plateFocused = "surface-plate-focused"
    /// Unfocused pane plates behind the workspace web view, and the file viewer's plate.
    case plate = "surface-plate"
    /// The collapsed sidebar shown over the panes (the peek): its panel. Solid when flat: the panes' text would show through a translucent fill and run into the sidebar rows.
    case sidebarPeek = "surface-sidebar-peek"
    /// Operation toast background (`.regularMaterial`).
    case toast = "surface-toast"

    public func style(_ appearance: GlassAppearance) -> SurfaceStyle {
        switch self {
        case .tabCapsule: .glass(.regular, tint: nil, fill: nil, interactive: false)
        case .roundButton: .glass(.regular, tint: nil, fill: nil, interactive: true)
        case .tabSelected: .material(.regular)
        case .sidebarSelection: .glass(.regular, tint: .nativeRowSelectedGlassTint, fill: nil, interactive: false)
        case .sidebarHover: .glass(.clear, tint: .nativeRowHoverGlassTint, fill: nil, interactive: false)
        case .plateFocused:
            switch appearance {
            case .light: .glass(.clear, tint: nil, fill: .nativePlateFillLightFocused, interactive: false)
            case .standard: .glass(.regular, tint: nil, fill: .nativePlateFillFocused, interactive: false)
            case .strong: .glass(.regular, tint: nil, fill: .nativePlateFillStrongFocused, interactive: false)
            }
        case .plate:
            switch appearance {
            case .light: .glass(.clear, tint: nil, fill: nil, interactive: false)
            case .standard: .glass(.regular, tint: nil, fill: .nativePlateFill, interactive: false)
            case .strong: .glass(.regular, tint: nil, fill: .nativePlateFillStrong, interactive: false)
            }
        case .sidebarPeek:
            switch appearance {
            case .light: .glass(.clear, tint: nil, fill: nil, interactive: false)
            case .standard: .glass(.regular, tint: nil, fill: nil, interactive: false)
            case .strong: .glass(.regular, tint: .nativeSidebarPeekTintStrong, fill: nil, interactive: false)
            }
        case .toast: .material(.regular)
        }
    }

    /// The style with a Translucent or Opaque pane background (`flat`); nil: the surface keeps `style(_:)`.
    public var flatStyle: SurfaceStyle? {
        switch self {
        case .tabCapsule: nil
        case .roundButton: nil
        case .tabSelected: nil
        case .sidebarSelection: nil
        case .sidebarHover: nil
        case .plateFocused: .flat(fill: .nativeCanvas, opacity: .pane(lift: 0.08))
        case .plate: .flat(fill: .nativeCanvas, opacity: .pane(lift: 0))
        case .sidebarPeek: .flat(fill: .nativeCanvas, opacity: .solid)
        case .toast: nil
        }
    }
}

extension Theme {
    /// Theme used for the System preference in light appearance.
    public static let systemLightID = "light"
    /// Theme used for the System preference in dark appearance.
    public static let systemDarkID = "dark"

    /// Every theme, complete after base fallback, in file order.
    public static let all: [Theme] = [
        Theme(id: "light", name: "Light", appearance: .light, colors: [
            .text: .hex(0x242424FF),
            .secondary: .hex(0x63636BFF),
            .line: .hex(0xDADADEFF),
            .code: .hex(0xF3F3F5FF),
            .link: .hex(0x075ED0FF),
            .userBubble: .hex(0x0088FF1F),
            .userBubbleOpaque: .hex(0x0088FF33),
            .selection: .hex(0x388BFF55),
            .flashFill: .hex(0x388BFF2E),
            .agentOpenai: .hex(0x1670FAFF),
            .agentClaude: .hex(0xCC7C5EFF),
            .agentPi: .hex(0x59795FFF),
            .agentGeneric: .hex(0x6455C8FF),
            .fastActive: .hex(0xD59627FF),
            .fastBurst: .hex(0xE6A522FF),
            .fastGlow: .hex(0xEDB64488),
            .neutralMuted: .hex(0x888888FF),
            .neutralBorder: .hex(0x88888844),
            .neutralHairline: .hex(0x88888833),
            .neutralHover: .hex(0x88888822),
            .controlBorder: .hex(0x88888866),
            .terminalBackground: .hex(0xFFFFFFFF),
            .terminalForeground: .hex(0x24292FFF),
            .terminalCursor: .hex(0x24292FFF),
            .ansi00: .hex(0x24292FFF),
            .ansi01: .hex(0xB42318FF),
            .ansi02: .hex(0x18753CFF),
            .ansi03: .hex(0x795600FF),
            .ansi04: .hex(0x175AB5FF),
            .ansi05: .hex(0x8250A0FF),
            .ansi06: .hex(0x087E8BFF),
            .ansi07: .hex(0x626B76FF),
            .ansi08: .hex(0x57606AFF),
            .ansi09: .hex(0xCF222EFF),
            .ansi10: .hex(0x116329FF),
            .ansi11: .hex(0x8A6700FF),
            .ansi12: .hex(0x0969DAFF),
            .ansi13: .hex(0xA03B9AFF),
            .ansi14: .hex(0x0B7285FF),
            .ansi15: .hex(0x343A40FF),
            .attention: .hex(0x9A5800FF),
            .danger: .hex(0xC0281BFF),
            .success: .hex(0x1D7A3EFF),
            .diffAddText: .hex(0x1A7F37FF),
            .diffRemoveText: .hex(0xB42318FF),
            .diffAddBg: .hex(0x2DA44E1F),
            .diffRemoveBg: .hex(0xCF222E1A),
            .scrim: .hex(0x000000C7),
            .nativeText: .system(.label),
            .nativeSecondary: .system(.secondaryLabel),
            .nativeTertiary: .system(.tertiaryLabel),
            .nativeSeparator: .system(.separator),
            .nativeAccent: .system(.accent),
            .nativeCanvas: .system(.textBackground),
            .nativeBackdrop: .hex(0xE6E6EAFF),
            .nativeHoverFill: .system(.label, opacity: 0.055),
            .nativeRowSelectedFill: .system(.label, opacity: 0.11),
            .nativeRowSelectedGlassTint: .system(.label, opacity: 0.11),
            .nativeRowHoverGlassTint: .system(.label, opacity: 0.055),
            .nativeGlassControlFill: .system(.label, opacity: 0.05),
            .nativeGlassControlHoverFill: .system(.label, opacity: 0.12),
            .nativePlateFillLightFocused: .system(.textBackground, opacity: 0.35),
            .nativePlateFill: .system(.textBackground, opacity: 0.2),
            .nativePlateFillFocused: .system(.textBackground, opacity: 0.75),
            .nativePlateFillStrong: .system(.textBackground, opacity: 0.45),
            .nativePlateFillStrongFocused: .system(.textBackground, opacity: 0.88),
            .nativeSidebarPeekTintStrong: .system(.label, opacity: 0.12),
            .nativeTabTileFill: .system(.label, opacity: 0.08),
            .nativeTabSeparator: .system(.label, opacity: 0.1),
            .nativeToastBorder: .system(.label, opacity: 0.14),
            .nativeAgentChoiceFill: .system(.label, opacity: 0.04),
            .nativeAgentChoiceStroke: .system(.label, opacity: 0.16),
            .nativeAgentChoiceSelectedFill: .system(.accent, opacity: 0.16),
            .nativeAgentChoiceSelectedStroke: .system(.accent),
            .nativeShortcutFieldBorder: .system(.label, opacity: 0.16),
            .nativeThemeTileGround: .hex(0xE6E6EAFF),
            .nativeThemeTileSidebar: .hex(0xF4F4F6FF),
            .nativeThemeTilePlate: .hex(0xFFFFFFFF),
            .nativeThemeTileLine: .hex(0x0000001F),
            .nativeThemeTileBorder: .system(.label, opacity: 0.14),
            .nativeFocusRing: .system(.accent, opacity: 0.5),
            .nativeDirectorySuggestionSelectedFill: .system(.accent, opacity: 0.18),
            .nativeDirectorySuggestionsBorder: .system(.label, opacity: 0.18),
            .nativeDebugEdge: .system(.secondaryLabel, opacity: 0.45),
            .nativeDebugEdgeEmpty: .system(.secondaryLabel, opacity: 0.4),
            .nativeDebugOutline: .system(.secondaryLabel, opacity: 0.18),
            .nativeDebugNodeFill: .system(.secondaryLabel, opacity: 0.05),
            .nativeDebugNodeFillActive: .system(.accent, opacity: 0.08),
            .nativeDebugNodeOutline: .system(.secondaryLabel, opacity: 0.25),
            .nativeShadowToast: .hex(0x00000026),
            .nativeShadowPlateFocused: .hex(0x0000001F),
            .nativeShadowPlate: .hex(0x00000012),
            .nativeShadowTabSelected: .hex(0x0000001F),
            .nativeShadowDirectorySuggestions: .hex(0x00000024),
            .nativePopupDim: .hex(0x0000001F),
            .scrimViewer: .hex(0x0000001F),
            .overlayMore: .hex(0x00000073),
        ]),
        Theme(id: "dark", name: "Dark", appearance: .dark, colors: [
            .text: .hex(0xE8E8EDFF),
            .secondary: .hex(0xA9A9B1FF),
            .line: .hex(0x46464CFF),
            .code: .hex(0x29292EFF),
            .link: .hex(0x79B6FFFF),
            .userBubble: .hex(0x0088FF1F),
            .userBubbleOpaque: .hex(0x0088FF40),
            .selection: .hex(0x388BFF55),
            .flashFill: .hex(0x388BFF2E),
            .agentOpenai: .hex(0x1670FAFF),
            .agentClaude: .hex(0xCC7C5EFF),
            .agentPi: .hex(0x59795FFF),
            .agentGeneric: .hex(0xA497F5FF),
            .fastActive: .hex(0xD59627FF),
            .fastBurst: .hex(0xE6A522FF),
            .fastGlow: .hex(0xEDB64488),
            .neutralMuted: .hex(0x888888FF),
            .neutralBorder: .hex(0x88888844),
            .neutralHairline: .hex(0x88888833),
            .neutralHover: .hex(0x88888822),
            .controlBorder: .hex(0x88888866),
            .terminalBackground: .hex(0x000000FF),
            .terminalForeground: .hex(0xDDDDDDFF),
            .terminalCursor: .hex(0xD6E1F0FF),
            .ansi00: .hex(0x1D2028FF),
            .ansi01: .hex(0xE06C75FF),
            .ansi02: .hex(0x98C379FF),
            .ansi03: .hex(0xE5C07BFF),
            .ansi04: .hex(0x61AFEFFF),
            .ansi05: .hex(0xC678DDFF),
            .ansi06: .hex(0x56B6C2FF),
            .ansi07: .hex(0xABB2BFFF),
            .ansi08: .hex(0x5C6370FF),
            .ansi09: .hex(0xFF7A85FF),
            .ansi10: .hex(0xB2DF8AFF),
            .ansi11: .hex(0xFFD68AFF),
            .ansi12: .hex(0x82C7FFFF),
            .ansi13: .hex(0xDFA1FFFF),
            .ansi14: .hex(0x7FD6DFFF),
            .ansi15: .hex(0xF1F3F5FF),
            .attention: .hex(0xF2B24FFF),
            .danger: .hex(0xFF7B70FF),
            .success: .hex(0x62CF86FF),
            .diffAddText: .hex(0x6FDD8BFF),
            .diffRemoveText: .hex(0xFF8A80FF),
            .diffAddBg: .hex(0x2DA44E1F),
            .diffRemoveBg: .hex(0xCF222E1A),
            .scrim: .hex(0x000000C7),
            .nativeText: .system(.label),
            .nativeSecondary: .system(.secondaryLabel),
            .nativeTertiary: .system(.tertiaryLabel),
            .nativeSeparator: .system(.separator),
            .nativeAccent: .system(.accent),
            .nativeCanvas: .system(.textBackground),
            .nativeBackdrop: .hex(0x141417FF),
            .nativeHoverFill: .system(.label, opacity: 0.055),
            .nativeRowSelectedFill: .system(.label, opacity: 0.11),
            .nativeRowSelectedGlassTint: .system(.label, opacity: 0.11),
            .nativeRowHoverGlassTint: .hex(0x0000004D),
            .nativeGlassControlFill: .system(.label, opacity: 0.05),
            .nativeGlassControlHoverFill: .system(.label, opacity: 0.12),
            .nativePlateFillLightFocused: .system(.textBackground, opacity: 0.35),
            .nativePlateFill: .system(.textBackground, opacity: 0.2),
            .nativePlateFillFocused: .system(.textBackground, opacity: 0.75),
            .nativePlateFillStrong: .system(.textBackground, opacity: 0.45),
            .nativePlateFillStrongFocused: .system(.textBackground, opacity: 0.88),
            .nativeSidebarPeekTintStrong: .system(.label, opacity: 0.12),
            .nativeTabTileFill: .system(.label, opacity: 0.08),
            .nativeTabSeparator: .system(.label, opacity: 0.1),
            .nativeToastBorder: .system(.label, opacity: 0.14),
            .nativeAgentChoiceFill: .system(.label, opacity: 0.04),
            .nativeAgentChoiceStroke: .system(.label, opacity: 0.16),
            .nativeAgentChoiceSelectedFill: .system(.accent, opacity: 0.16),
            .nativeAgentChoiceSelectedStroke: .system(.accent),
            .nativeShortcutFieldBorder: .system(.label, opacity: 0.16),
            .nativeThemeTileGround: .hex(0x141417FF),
            .nativeThemeTileSidebar: .hex(0x232327FF),
            .nativeThemeTilePlate: .hex(0x2B2B30FF),
            .nativeThemeTileLine: .hex(0xFFFFFF29),
            .nativeThemeTileBorder: .system(.label, opacity: 0.14),
            .nativeFocusRing: .system(.accent, opacity: 0.5),
            .nativeDirectorySuggestionSelectedFill: .system(.accent, opacity: 0.18),
            .nativeDirectorySuggestionsBorder: .system(.label, opacity: 0.18),
            .nativeDebugEdge: .system(.secondaryLabel, opacity: 0.45),
            .nativeDebugEdgeEmpty: .system(.secondaryLabel, opacity: 0.4),
            .nativeDebugOutline: .system(.secondaryLabel, opacity: 0.18),
            .nativeDebugNodeFill: .system(.secondaryLabel, opacity: 0.05),
            .nativeDebugNodeFillActive: .system(.accent, opacity: 0.08),
            .nativeDebugNodeOutline: .system(.secondaryLabel, opacity: 0.25),
            .nativeShadowToast: .hex(0x00000026),
            .nativeShadowPlateFocused: .hex(0x0000001F),
            .nativeShadowPlate: .hex(0x00000012),
            .nativeShadowTabSelected: .hex(0x0000001F),
            .nativeShadowDirectorySuggestions: .hex(0x00000024),
            .nativePopupDim: .hex(0x0000003D),
            .scrimViewer: .hex(0x0000001F),
            .overlayMore: .hex(0x00000073),
        ])
    ]
}
