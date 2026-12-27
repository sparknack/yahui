import AppState
import CoreGraphics
import CoreText
import DesignSystem
import Metal
import QuartzCore
import SharedUI
import SwiftUI
import ZeroKitCore
import simd

/// Retains one `ZeroKitChatController` per `(model, machineId, paneId)` so scroll position,
/// expanded work runs, and Metal glyph atlas state survive Web <-> ZeroKit toggles and tab switches.
@MainActor public final class ZeroKitChatRegistry {
    public static let shared = ZeroKitChatRegistry()
    private var controllers: [String: ZeroKitChatController] = [:]

    private func key(_ machineId: String, _ paneId: String, _ model: AppModel) -> String {
        "\(UInt(bitPattern: ObjectIdentifier(model).hashValue))/\(machineId)/\(paneId)"
    }

    public func controller(machineId: String, paneId: String, model: AppModel) -> ZeroKitChatController {
        let k = key(machineId, paneId, model)
        if let existing = controllers[k], existing.model === model {
            return existing
        }
        if let local = model.pendingPane(machineId, paneId)?.id, local != paneId,
           let pending = controllers[key(machineId, local, model)], pending.model === model {
            controllers.removeValue(forKey: key(machineId, local, model))
            pending.handOver(to: paneId)
            controllers[k] = pending
            return pending
        }
        prune(model: model)
        let created = ZeroKitChatController(machineId: machineId, paneId: paneId, model: model)
        controllers[k] = created
        return created
    }

    public func existing(machineId: String, paneId: String, model: AppModel? = nil) -> ZeroKitChatController? {
        controllers.values.first { $0.machineId == machineId && $0.paneId == paneId && (model == nil || $0.model === model) }
    }

    public func prune(model: AppModel) {
        for (k, c) in controllers {
            let gone = c.model == nil || (c.model === model && !model.paneHasChatPage(c.machineId, c.paneId))
            if gone {
                c.detach()
                controllers.removeValue(forKey: k)
            }
        }
    }

    public func remove(model: AppModel) {
        for (k, c) in controllers where c.model === model || c.model == nil {
            c.detach()
            controllers.removeValue(forKey: k)
        }
    }
}

/// Direct-to-Metal `ZeroKitPageController` rendering Yahui's `ChatSession` timeline at up to 120 Hz
/// with `0 Hz` idle suspension, `0.0 pt` scroll-anchor stability, GFM Markdown, syntax highlighting,
/// GPU-textured images, LaTeX math, and Mermaid diagrams.
@MainActor public final class ZeroKitChatController {
    public let machineId: String
    public private(set) var paneId: String
    public weak var model: AppModel?

    public let timeline = ZeroKitChatTimeline()
    public private(set) var session: ChatSession?
    private var observerId: UUID?
    private(set) var launchJSON: String?
    /// The pane's launch while an agent is being started: drawn in place of the conversation.
    public internal(set) var launch: ZeroKitLaunch?
    /// The messages sent while the agent starts, held here until it takes them (`ZeroKitHeldMessage`).
    public internal(set) var heldMessages: [ZeroKitHeldMessage] = []
    var heldSeq = 0
    /// The held messages were handed over to the conversation shown now: they go with `prompt.submit`.
    var launchCarried = false
    /// The launch as it was when `launch.send` was refused for not being ready: nothing goes again until it changes.
    var launchStall: String?
    /// The diagnosis of a launch that needs the terminal is open.
    var launchDetailsOpen = false
    /// The ask option whose `launch.answer` is on its way.
    var launchAnswering: String?
    /// The actions of the launch views, the banner, the held and the queued rows drawn in the last frame, by hit id.
    var sessionActions: [String: SessionAction] = [:]
    /// The space the banner took at the last layout (the rows start below it).
    var bannerSpaceAtLayout: Float = 0
    /// The actions of the live rows drawn in the last frame, by hit id.
    var liveActions: [String: LiveAction] = [:]
    /// The live row opened into its card (one at a time), and for the goal which goal it was.
    var liveOpen: ZeroKitLiveRowKind?
    var liveOpenGoal: String?
    /// How far each live row is open while it opens or closes (`ZeroKitLiveRowOpening`).
    var liveOpening = ZeroKitLiveRowOpening()
    /// Each live row's line as last drawn: a row that went is drawn from it while it shrinks.
    var liveLastHeads: [ZeroKitLiveRowKind: LiveHead] = [:]
    /// The space the live rows took over the message box at the last layout.
    var liveSpaceAtLayout: Float = 0
    /// A call to bring into view once laid out (a task's launch), and the call lit up until a time.
    var pendingLiveJump: String?
    var liveJumpFlash: (rowId: String, until: Date)?
    #if DEBUG
    /// The call the last jump brought into view (the UI tests' reading).
    var lastLiveJump: String?
    /// When a message box last sent (`beginSend`), and the row its message is drawn as now (the bubble, then the
    /// record's message in its place): the UI tests' reading of a send.
    var sendBegunAt: CFTimeInterval?
    var sendRow: String?
    #endif

    public var theme: Theme = Theme.system(for: .dark)
    public var messageWidth: MessageWidth = .standard
    public var zoomPercent: Int = 100
    var markdownTheme = MarkdownTheme.standard
    public var showMessageTimes: Bool = false
    public var showCopyFinal: Bool = false
    /// Settings › Appearance › Show frame rate: the "ZeroKit Metal · N Hz" badge at the top right. Off: not drawn.
    public var showFrameRate: Bool = false
    /// Settings › Appearance › Chat › "Show items Yahui can't display" (`ZeroKitChatTimeline.showUnrenderable`).
    /// A change keeps the row at the top of the view where it is.
    public var showUnrenderable: Bool {
        get { timeline.showUnrenderable }
        set {
            guard newValue != timeline.showUnrenderable else { return }
            captureScrollAnchor()
            timeline.showUnrenderable = newValue
        }
    }
    /// Settings › Appearance › Chat › "Show hook events" (`ZeroKitChatTimeline.showHooks`), kept in place like the above.
    public var showHooks: Bool {
        get { timeline.showHooks }
        set {
            guard newValue != timeline.showHooks else { return }
            captureScrollAnchor()
            timeline.showHooks = newValue
        }
    }
    /// Settings › Appearance › Chat › "Grey out compacted messages": rows before the newest compaction
    /// (`DisplayRow.dimmed`) are drawn at `DesignTokens.Opacity.compactedContext`.
    public var dimCompacted: Bool = true
    /// Settings › Appearance › Chat › "Dismiss finished tasks automatically" (`autoDismissFinishedTasks`).
    public var autoDismissTasks: Bool = false {
        didSet { if autoDismissTasks != oldValue { autoDismissFinishedTasks() } }
    }
    /// The clock automatic dismissal and message times read.
    var now: () -> Date = { Date() }
    /// The conversation dismissals are kept for when no session is attached (tests).
    var conversationIdForTesting: String?
    /// When each finished task (by `ZeroKitTaskDismissal.key`) was first seen finished.
    private var taskDoneSeen: [String: Date] = [:]
    private var autoDismissWorkItem: DispatchWorkItem?
    /// When the next finished task falls due for automatic dismissal; nil: none waiting.
    private(set) var nextAutoDismissAt: Date?
    private var dayChangeObserver: NSObjectProtocol?
#if os(macOS)
    public var paneMenu: (@MainActor () -> [NSMenuItem])?
#endif
    /// The touch message box's link for this chat: its backend is `composer`.
    public let composerLink = ChatComposerLink()
    /// The composer's rules for this chat (the touch message box draws its state).
    public let composer = ZeroKitComposerModel()
    /// The pending requests' answer forms (the Mac's dock and the touch dock draw them).
    public let requests = ZeroKitRequests()
    public var onComposerEvent: ((ZeroKitChatTimeline.HeaderState, [OutboxEntryValue], ComposerState) -> Void)?
    public var onPresentMediaModal: (([ZeroKitMediaModalItem], Int) -> Void)?
    /// The touch viewer: a picture tapped opens it over every picture of the conversation, at the tapped one.
    public var onPresentMedia: (([ZeroKitMediaEntry], Int) -> Void)?
    public var onTakeBackToComposer: (([String], [String]) -> Void)?
    /// The Mac's box: Send anyway asked from the chat (a launch's card, a held message's row), its question to show.
    public var onAskAnyway: ((ZeroKitAnywayAsk) -> Void)?
    /// The Mac's box: a send of its text made here (a held message) was refused; it says why.
    public var onSendRefused: ((ZeroKitComposerModel.Refusal) -> Void)?
    /// The Mac's box: the shown conversation's saved draft is now this (what was typed for a launch, handed over).
    public var onComposerDraftMoved: ((String) -> Void)?
    public var onOpenSubagent: ((String, String) -> Void)?
    public var onRequestFindBar: (() -> Void)?
    public var onDismissFindBar: (() -> Void)?
    public var onSearchStateChanged: ((Int, Int) -> Void)?
    public var showsRequestsInNativeDock: Bool = false
    /// A document read from its start (a plan), not a conversation that grows at its end: no Latest pill.
    public var isDocument = false

    public struct SearchMatch: Equatable, Sendable {
        public let rowId: String
        public let occurrenceInRow: Int
    }

    public private(set) var searchQuery: String = ""
    public private(set) var searchMatches: [SearchMatch] = []
    public private(set) var currentSearchMatchIndex: Int = 0
    /// The current match as the last frame drew it (viewport points); nil: not drawn.
    private(set) var drawnSearchMatchRect: CGRect?
    /// The current match was brought on screen by where its text is in its row, its line not drawn: the frames
    /// left in which to bring it by its line once drawn (`revealSearchMatch`).
    private var pendingSearchReveal = 0
    /// The band the chat is read in (between what lies over its top and over its bottom) and its width, as the last
    /// frame had them; whether that frame drew the current match whole in it; and whether the last frame before the
    /// band began to change did (nil: no change since `searchBandSettled`).
    private var lastSearchBand: SIMD3<Float>?
    private var searchMatchInBand = false
    private var searchMatchInBandBeforeChange: Bool?
#if os(iOS)
    /// Find on touch: open or not, the text searched for and the count (the pane menu opens it, the find bar draws it).
    public let touchFind = ZeroKitTouchFind()
#endif

    public struct SavedReadingPosition: Equatable, Sendable {
        public let following: Bool
        public let anchorKey: String?
        public let anchorOff: Float

        public static func decode(_ json: String?) -> SavedReadingPosition? {
            guard let json,
                  let data = json.data(using: .utf8),
                  let obj = (try? JSONSerialization.jsonObject(with: data)) as? [String: Any],
                  let following = obj["following"] as? Bool else {
                return nil
            }
            if following {
                return SavedReadingPosition(following: true, anchorKey: nil, anchorOff: 0)
            }
            guard let anchor = obj["anchor"] as? [String: Any],
                  let key = anchor["key"] as? String, !key.isEmpty else {
                return SavedReadingPosition(following: true, anchorKey: nil, anchorOff: 0)
            }
            let off = (anchor["off"] as? NSNumber)?.floatValue ?? 0
            return SavedReadingPosition(following: false, anchorKey: key, anchorOff: off)
        }

        public static func encode(following: Bool, anchorKey: String?, anchorOff: Float) -> String? {
            if following {
                return "{\"following\":true}"
            }
            guard let anchorKey, !anchorKey.isEmpty else { return nil }
            let roundedOff = Int(anchorOff.rounded())
            let payload: [String: Any] = [
                "following": false,
                "anchor": ["key": anchorKey, "off": roundedOff]
            ]
            guard JSONSerialization.isValidJSONObject(payload),
                  let data = try? JSONSerialization.data(withJSONObject: payload, options: [.sortedKeys]) else {
                return nil
            }
            return String(decoding: data, as: UTF8.self)
        }
    }

    /// The canvas this controller draws in (`ZeroKitCanvasView` on the Mac, `ZeroKitIOSCanvasView` on touch).
    public weak var canvasHost: (any ZeroKitCanvasHost)?
    /// The views that would draw this chat: the newest live one's canvas is `canvasHost`.
    public private(set) lazy var canvasClaims = ZeroKitCanvasClaims(host: { [weak self] in self?.canvasHost = $0 },
                                                                    render: { [weak self] in self?.requestRender(immediateWake: true) })
    /// The pointer `preferredCursor(for:pointPt:)` gives where the pointer is, for the SwiftUI pointer style.
    public let pointer = ZeroKitPointerState()
#if os(macOS)
    public weak var composerTextView: NSTextView?
#endif
    public var isMediaModalOpen: Bool = false
    private var texturePool: TexturePool?

    // Scroll, layout & animations
    public var scroll = ScrollAxisState()
    public var isAutoFollow: Bool = true
    /// The view's motion to the end while it follows it (`ZeroKitEndRise`): up as an own send's bubble or a send's
    /// line is added there, down as the end shrinks. The rows the next hold of the end raises (laid out new while
    /// following; empty: no rise is due), and the row at the top of the view before a layout of new rows, with where it
    /// was on screen (an end that shrinks under it settles from there).
    var endRise: ZeroKitEndRise?
    private var risingRowIds: Set<String> = []
    /// The first row the running rise brought (nil: a settle): the rows from it on take the part of the rise the
    /// content's start holds back (`riseDrop`).
    private var riseRowsFrom: String?
    /// An own send was begun since the last layout of the rows: its bubble rises also as the conversation's first row
    /// (not a first batch of rows, which come in at once).
    private var ownSendToLayOut = false
    private var settleRef: (id: String, screenY: Float)?
    /// The working line a layout of new rows no longer has, with its place on screen and its height before it.
    private var departingLine: (row: ZeroKitChatTimeline.DisplayRow, screenY: Float, height: Float)?
    /// The working line the turn's end took while the view settles: the settle and the line's leaving are one motion.
    /// It stays drawn where it was, under the last row in the room the settle holds under the content, so it comes down
    /// with the rows, and fades out by the settle's curve over the settle's time (`fade`, from 1 to 0): the end never
    /// shows the line's place empty. Never part of the content's height, hit regions or text.
    private var leavingLine: LeavingLine?
    private struct LeavingLine {
        let row: ZeroKitChatTimeline.DisplayRow
        var docTop: Float
        let height: Float
        var fade: ZeroKitEndRise
    }
    /// Reduce Motion as the end's motion and the live rows read it (`motionReducedForTesting` stands for the system's setting).
    var motionReducedForTesting: Bool?
    var reducesEndMotion: Bool { motionReducedForTesting ?? Self.reducesMotion }
    public private(set) var maxAnchorDriftPt: Float = 0
    var lastScrollWasPrecise: Bool = true
    var isDirectTouchGestureActive: Bool = false
    var isMomentumScrollActive: Bool = false
    var lastMomentumEventTime: CFTimeInterval = 0
    /// The frame time the last `step` was for.
    var lastStepNow: CFTimeInterval = 0
    /// Frame pacing, written to the log while the frame rate is shown (Mac).
    let pacing = ZeroKitPacingRecorder(kind: .chat)
    private var wasScrollingInMotion: Bool = false
    private var lastRenderScale: Float = 2.0
    var suppressOutwardMomentum: Bool = false
    /// A row was opened or closed by a click and has not come to rest (`settleToggle`).
    var toggleMayRestoreAutoFollow: Bool = false
    /// The row opened by the last click while it grows: the view moves with it (`openingReveal`, `holdOpeningHead`).
    var openingRowID: String?
    /// Opened while the view followed the end: the highest its head goes on screen while the end is held (the readable
    /// band's top, or where the head was when it was already above it); nil: the opening began away from the end.
    private var openingHeadLimit: Float?
    /// Rows the timeline no longer has that stay drawn while they shrink to nothing (the steps of a fold just closed);
    /// cut once they get there (`cutLeftRows`).
    private var leavingRowIds: Set<String> = []
    private var scrollbarHoldRemaining: Float = 0
    public private(set) var scrollbarAlpha: Float = 0

    /// Space at the top and bottom of the view (the safe area on touch): the first row starts below the top one and
    /// the last ends above the bottom one; rows scroll under both.
    public var contentInsetTop: Float = 0
    public var contentInsetBottom: Float = 0
    /// Pointer or touch, set by the host. On touch the regions that act on a tap take taps over at least 44×44 pt
    /// (`ZeroKitTouchTargets`).
    public var inputIdiom: ZeroKitInputIdiom = .pointer
    /// On touch, the frame's hit regions until all are known (sized together at the end of `buildScene`).
    private var heldHitRegions: [HitRegion] = []
    /// On touch, the last frame's hit regions at their drawn sizes, before they were sized for a finger; empty with a
    /// pointer. The touch layout is its own (rows keep room for finger sized targets), so the drawn rects of a touch
    /// frame are known only from it.
    private(set) var touchHitRegionsAsDrawn: [HitRegion] = []
    /// On touch, the frame's links inside running text (`ZeroKitTouchTargets.sized`'s `inline`).
    private var heldInlineHitIDs: Set<String> = []

    public var isScrollingInMotion: Bool {
        isExternalScrollMoving || isDirectTouchGestureActive || isMomentumScrollActive || isDraggingScrollbar
            || scroll.isInMotion || !animatingRowIds.isEmpty || endRise != nil || liveOpening.isMoving
    }

    // Horizontal & nested vertical scroll zones (tables, code blocks, display math, long tool bodies)
    public struct NestedScrollZone: Equatable {
        public let id: String
        public let rectPt: CGRect
        public let maxOffsetY: Float
    }

    private var horizontalOffsets: [String: Float] = [:]
    private var horizontalMaxOffsets: [String: Float] = [:]
    /// The sideways zones drawn in the last frame, where they are.
    private(set) var horizontalZoneRects: [String: CGRect] = [:]
    public internal(set) var nestedVerticalOffsets: [String: Float] = [:]
    public private(set) var nestedVerticalZones: [NestedScrollZone] = []
    var activeNestedScrollZoneID: String?
    var lastPointerPt: CGPoint?
    private var lastShowMessageTimes: Bool = false
    private var lastShowCopyFinal: Bool = false
    private var toolLinesWrapCache: [String: [String]] = [:]
    private var toolHighlightedSpansCache: [String: [[ZeroKitCodeHighlighter.Span]]] = [:]
    /// The widest code row of a tool view, by its rows' key: how far the view scrolls sideways.
    private var toolViewWidthCache: [String: Float] = [:]
    private var mermaidHighlightedCache: [String: [[ZeroKitCodeHighlighter.Span]]] = [:]

    public struct LiveStepTransition: Equatable {
        public var current: ZeroKitChatTimeline.WorkFoldLiveStep
        public var previous: ZeroKitChatTimeline.WorkFoldLiveStep?
        public var progress: Float
    }
    public private(set) var liveStepTransitions: [String: LiveStepTransition] = [:]
    private var turnChangeOpenActions: [String: String] = [:]
    /// The turn and the path of each drawn file of a changes card, by its hit id: ids and paths may hold `:`, so the
    /// hit id is not taken apart.
    private var turnChangeFileActions: [String: (turnId: String, path: String)] = [:]

    private struct RowAnim {
        var measuredHeight: Float
        var animatedHeight: Float
        var alpha: Float
    }

    private struct RowMeasureKey: Hashable {
        let rowID: String
        let revision: String
        let contentSignature: Int
        let isLoading: Bool
        let widthInt: Int
        let zoomPercent: Int
        let isExpanded: Bool
        let isDark: Bool
        let mermaidToggleGen: UInt64
        let assetGen: UInt64
        /// The state outside the row's entry that its layout depends on (`rowStateTag`).
        let stateTag: String
    }

    private struct TableCacheKey: Hashable {
        let blockKey: String
        let widthInt: Int
        let zoomPercent: Int
        let isDark: Bool
        let assetGen: UInt64
        let headerCount: Int
        let rowCount: Int
    }

    private struct TextBlockWrapKey: Hashable {
        let blockKey: String
        let widthInt: Int
        let zoomPercent: Int
        let isDark: Bool
        let assetGen: UInt64
    }

    private struct InlineAtomsKey: Hashable {
        let blockKey: String
        let sizeTenths: Int
        let isDark: Bool
        let assetGen: UInt64
    }

    private struct CachedTextBlock {
        let heightPt: Float
        let lines: [WrappedInlineLine]
    }

    private struct CodeBlockCacheKey: Hashable {
        let zoneId: String
        let lineCount: Int
        let firstHash: Int
        let lastHash: Int
        let totalChars: Int
        let zoomPercent: Int
    }

    private struct CachedCodeBlock {
        let highlighted: [[ZeroKitCodeHighlighter.Span]]
        let maxLineW: Float
    }

    private var rowAnimById: [String: RowAnim] = [:]
    private var animatingRowIds: Set<String> = []
    /// A user bubble's width as drawn and as laid out, by row: while the row's height moves (a picture read in its
    /// placeholder's place), the width moves to the new one by the same curve in the same steps.
    private var bubbleWidths: [String: (drawn: Float, target: Float)] = [:]
    private var rowHeightCache: [RowMeasureKey: Float] = [:]
    private var userBubbleCache: [RowMeasureKey: UserBubbleLayout] = [:]
    private var tableLayoutCache: [TableCacheKey: TableLayout] = [:]
    private var textBlockWrapCache: [TextBlockWrapKey: CachedTextBlock] = [:]
    /// A text block's inline pieces and their widths, which do not depend on the width lines are broken at.
    private var inlineAtomsCache: [InlineAtomsKey: [InlineAtom]] = [:]
    private var codeBlockCache: [CodeBlockCacheKey: CachedCodeBlock] = [:]
    private var entryMetaCache: [String: (revision: String, contentSignature: Int, plain: String, markdown: String, timeLabel: String?)] = [:]
    private(set) var cachedRows: [ZeroKitChatTimeline.DisplayRow] = [] {
        didSet {
            rowsGeneration &+= 1
            rowIndexByID = nil
        }
    }
    /// Counts the changes of `cachedRows`; the touch selection checks its text again after one.
    private(set) var rowsGeneration = 0
    /// The rows' indices by id, built when first asked after a change of the rows.
    var rowIndexByID: [String: Int]?
    var rowTopY: [Float] = []
    private var rowHeights: [Float] = []
    private var rowAlphas: [Float] = []
    private var cachedPaletteEntry: (themeId: String, isLight: Bool, colors: ResolvedColors)?
    private var totalContentH: Float = 0
    /// Where what follows the rows (failed sends, the sign-in card, requests drawn in the transcript) starts.
    private var footerTopY: Float = 0
    private var lastLayoutWidth: Float = -1
    private var lastZoomPercent: Int = -1
    private var lastThemeID: String = ""
    private var lastTimelineRev: UInt64 = 0
    private var mermaidToggleGen: UInt64 = 0
    private var assetGeneration: UInt64 = 0
    private var pendingAssetNotifyWorkItem: DispatchWorkItem?
    private var deferredReflowWorkItem: DispatchWorkItem?
    private var pendingDeferredRowIds: Set<String> = []
    private var lastViewportPt: CGSize = CGSize(width: 480, height: 400)
    private var lastPaletteSnapshot: ResolvedColors?
    var lastViewportH: Float = 400
    var lastAtlas: GlyphAtlas?
    var anchoredRowID: String?
    private var anchoredRowScreenY: Float = 0
    private var pendingRestorePosition: SavedReadingPosition?
    private var lastSavedPositionJSON: String?
    private var positionSaveWorkItem: DispatchWorkItem?
    private var pulseTime: Float = 0
    /// What the last frame drew that changes with time (`ZeroKitLiveMotion`).
    var liveMotion = ZeroKitLiveMotion()
    /// The frame an elapsed-time label asks for at the next second, when nothing else keeps frames coming.
    private(set) var liveClockTick: DispatchWorkItem?
    public private(set) var lastSceneBuildMs: Double = 0

    // Selection & scrollbar
    public let textSelection = NativeTextSelection()
    var selectableTextZones: [CGRect] = []
    public private(set) var selectableLineRectsByBlockID: [String: [CGRect]] = [:]
    /// The lines of this frame drawn inside a sideways scroll (a wide code block): each line's rect, at the offset it
    /// is drawn at, and the part of the view its text shows in. Their parts of a selection are drawn only there.
    private(set) var clippedSelectableLines: [(line: CGRect, clip: CGRect)] = []
    /// One piece of inline text, a code chip, a formula or a list marker as the last frame drew it.
    struct DrawnInlinePiece {
        enum Kind { case text, code, math, marker }
        let blockID: String
        let line: Int
        let kind: Kind
        let text: String
        /// Text: its advance over the line; code: the chip; math: the drawn image; marker: its glyph box.
        let rectPt: CGRect
        /// The baseline the text is drawn on (text, code, marker, a formula's source); a formula image's baseline.
        let baselinePt: Float
        let lineRectPt: CGRect
        let image: CGImage?
    }
    /// The inline pieces of the last frame; recorded only while not nil.
    var drawnInlinePieces: [DrawnInlinePiece]?
    var selectionDragPoint: CGPoint?
    var isSelectingText = false
    var isDraggingScrollbar = false
    var scrollbarGrabOffsetY: CGFloat = 0
    var lastScrollbarTrack: CGRect = .zero
    var lastScrollbarThumb: CGRect = .zero
    /// The text a reader can select in one row: exactly the selectable characters the row draws, in reading
    /// order. A message's text is its blocks (`ZeroKitMarkdown.SelectionText`); any other row's text is the
    /// source lines of its open text areas joined by a newline (a line wrapped on screen stays one line).
    /// Selection offsets of the row index this text, and both copy variants read it.
    struct RowSelectionText {
        let text: String
        /// The start of each message block in `text`; drawing seeks to them. Empty for other rows.
        let pieceStarts: [Int]
        /// A message's blocks, for Markdown copy; nil for other rows, which copy their plain text.
        let blocks: ZeroKitMarkdown.SelectionText?
        /// What copying the whole row as Markdown gives: a message as written, else `text`.
        let wholeMarkdown: String

        init(lines: [String]) {
            text = lines.joined(separator: "\n")
            pieceStarts = []
            blocks = nil
            wholeMarkdown = text
        }

        init(blocks: ZeroKitMarkdown.SelectionText, markdown: String) {
            text = blocks.text
            pieceStarts = blocks.pieces.map(\.range.location)
            self.blocks = blocks
            wholeMarkdown = markdown.isEmpty ? blocks.text : markdown
        }

        /// Markdown for `range` of `text`: the whole row gives `wholeMarkdown`, part of a message keeps its
        /// marks, part of any other row is its plain text. `beyondRow`: the selection goes on into other rows.
        func markdown(in range: NSRange, beyondRow: Bool) -> String {
            let ns = text as NSString
            if range.location == 0 && range.length >= ns.length { return wholeMarkdown }
            return blocks?.markdown(in: range, beyondText: beyondRow) ?? ns.substring(with: range)
        }
    }
    private var selectionTextCache: [String: (version: String, text: RowSelectionText)] = [:]
    /// While a row draws: its selectable text and how far its lines have been placed in it. Every line of
    /// the row is placed in order (an undrawn line is passed over), so each registered line gets its exact
    /// offset in that text, whether or not earlier lines were drawn.
    private struct SelectionCursor {
        let text: NSString
        let pieceStarts: [Int]
        var position: Int
        /// True at the start of the text or of a piece, where no line separator precedes the next line.
        var atPieceStart: Bool
    }
    private var selectionCursor: SelectionCursor?
    /// The touch host's selection (`setTouchSelection`); nil on the Mac and while nothing is selected.
    var touchSelection: TouchSelection?
    /// Counts the changes of `touchSelection`, so the host sees one it did not make.
    var touchSelectionGeneration = 0
    /// The rows' change the touch selection's text was last checked at.
    var touchSelectionCheckedRows = 0
    /// The scroll offset the last frame drew the rows at: the registered lines are at their document y less it.
    private(set) var lastDrawnScrollOffset: Float = 0

    // Interactive targets registered per frame
    private(set) var actionLinks: [String: String] = [:]
    /// The line a file link opens at (a read's first line, a search file's first hit, an edit's first numbered line).
    private(set) var actionLinkLines: [String: Int] = [:]
    /// "Show more" bars of long diffs: hit id → the diff's key in `toolExtraRows`.
    private var toolMoreKeys: [String: String] = [:]
    /// Retry of a body's failed read: hit id → the body and whether it is read whole.
    private var contentRetries: [String: (ref: ZeroKitChatTimeline.ContentRef, whole: Bool)] = [:]
    /// Reads of bodies asked for by a drawn card, until they begin.
    private var contentReadsAsked: Set<String> = []
    /// A body's view and a plan's document as far as they are read, by the body and how much is read.
    private var contentViewCache: [String: ZeroKitChatTimeline.ToolView] = [:]
    private var contentBlocksCache: [String: [ZeroKitMarkdown.Block]] = [:]
    /// Reads a part of a body held by reference (`ref`, `offset`, `maxBytes`); nil: the session's `agent.content.read`.
    typealias ContentReader = @MainActor (ZeroKitChatTimeline.ContentRef, UInt64, UInt64) async throws -> (data: Data, nextOffset: UInt64, eof: Bool)
    var contentReader: ContentReader?
    /// Retry on a gap (`agent.reread` as JSON, nil when it could not be asked); nil: the session's.
    typealias Rereader = @MainActor (String) async -> String?
    var rereader: Rereader?
    /// Retry on a gap, by the gap's id: asked, recovered (until the reset replaces the gap), or recovered nothing.
    enum GapRetry: Equatable { case busy, recovered, failed(String) }
    private var gapRetries: [String: GapRetry] = [:]
    private var resolvedDiffCache: [String: ZeroKitChatTimeline.DiffFileEntry] = [:]
    private var markdownBlocksCache: [String: [ZeroKitMarkdown.Block]] = [:]
    private var actionHerdr: [String: String] = [:]
    /// Which written addresses a pane has, as decided for `HerdrAddressIndex.generation` from `herdrLinkPane`: kept
    /// while neither changes (no lookup at all then); after a change each address is looked up again when a row
    /// showing it is next drawn, so only the rows on screen are looked at, at once.
    private var herdrLinkGeneration = -1
    private var herdrLinkPane = ""
    private var herdrLinkWorkspace: String?
    private var herdrLinkNames: [String: Bool] = [:]
    /// Lookups in the index (tests count them).
    private(set) var herdrAddressLookups = 0
    /// The written paths of this pane's messages its machine said exist (`files.check`), by link as written, for
    /// `pathContext` (the pane's machine, workspace, terminal and conversation; `ZeroKitChatController+Paths`).
    var verifiedPaths: [String: CheckedPath] = [:]
    var pathContext = ""
    /// Per message row drawn: the links asked about while it stays drawn.
    var pathsAsked: [String: Set<String>] = [:]
    var pathLinksCache: [String: [String]] = [:]
    /// `files.check` requests sent (tests count them).
    var pathChecksSent = 0
    /// The "+N" tiles drawn: the first tile each hides (its viewer id when a picture, and its link).
    var pathMoreActions: [String: (mediaId: String?, link: String)] = [:]
    private var copyCodeBodies: [String: String] = [:]
    private var codeCollapseToggleKeys: [String: String] = [:]
    private var mermaidToggleKeys: [String: String] = [:]
    var latexCopyBodies: [String: String] = [:]
    var mediaAssetsByHitId: [String: ZeroKitRasterAsset] = [:]
    var mediaHitIds: Set<String> = []
    struct PendingMediaPress {
        let hitId: String
        let startPt: CGPoint
        var didDrag: Bool
    }
    var pendingMediaPress: PendingMediaPress?
    var messageCopyBodies: [String: (plain: String, markdown: String)] = [:]
    /// The inline request cards (touch): a press brings the request's form back.
    var pendingRequestCards: [String: String] = [:]
    var outboxActions: [String: (action: String, entry: OutboxEntryValue)] = [:]
    /// The outbox entries drawn at the transcript's end (`ZeroKitOutboxRows`), taken once per layout: the layout's
    /// height and the drawing use the same list.
    private var drawnOutbox: [OutboxEntryValue] = []
    /// `drawnOutbox` as last worked out: the timeline's revision, the sends and the messages waiting here it was
    /// worked out for.
    private var drawnOutboxKey: (revision: UInt64, sends: ZeroKitSends, waiting: [ZeroKitHeldMessage], signedIn: Bool)?
    /// This client's prompts: what each event says of them, and what is drawn of them (`ZeroKitSends`).
    private var sends = ZeroKitSends()
    /// The Mac message box holds text: a refused bubble's Edit (which puts its text there) is not offered.
    public var composerHasText = false
    /// The time the hand-over, the line's bound and a link label's wait are measured by.
    var clock: () -> Date = { Date() }
    private var handOverWake: DispatchWorkItem?
    /// When the sends' next change by time wakes the canvas (the waiting line's start or end, a bubble's wait for
    /// the record); nil: none due.
    private(set) var sendsWake: Date?
    private var userAttachmentPaths: [String: String] = [:]
    private var subagentActions: [String: (conversationId: String, title: String)] = [:]
    var interactiveHitIds: Set<String> = []
    var lastHoverID: String?
    private var copiedButtonID: String?
    /// The copy shortcut's presses on the selection and the pill they show (`ZeroKitCopyCycle`, `CopyPill`).
    var copyCycle = ZeroKitCopyCycle()
    var copyPill: CopyPill?
    var drawnCopyPill: (text: String, rectPt: CGRect, opacity: Float)?
    var copyPillWake: DispatchWorkItem?
    private var copiedButtonUntil: CFTimeInterval = 0
    /// The meta lines under messages (`ZeroKitChatController+MetaLine`): the message whose line the pointer shows in
    /// this frame, the lines drawn in the last frame, each line's fade, the area rows are drawn in, the region with
    /// keyboard focus, and the pointer's part paused by the window losing key status until the pointer moves again.
    var metaHoverRowID: String?
    var drawnMetaLines: [ZeroKitDrawnMetaLine] = []
    /// A line a folded work group drew under its header: a running step (its key, and whether it spins or asks), or
    /// the count of the running calls past three.
    struct DrawnFoldLiveLine: Equatable {
        let rowId: String
        let rect: CGRect
        let stepKey: String?
        let more: Int
        let spinner: Bool
    }
    /// The lines folded work groups drew under their headers in the last frame for their running calls.
    private(set) var drawnFoldLiveLines: [DrawnFoldLiveLine] = []
    var metaLineFades: [String: ZeroKitMetaLineFade] = [:]
    var metaHoverArea: CGRect = .zero
    var metaFocusedID: String?
    var metaHoverPaused = false

    public init(machineId: String, paneId: String, model: AppModel?) {
        self.machineId = machineId
        self.paneId = paneId
        self.model = model
        wireComposer()
        followLaunch()
        followHerdrAddresses()
        // Message times say the date only for other days: the local date changing (the app left open overnight)
        // labels them again.
        dayChangeObserver = NotificationCenter.default.addObserver(forName: .NSCalendarDayChanged, object: nil, queue: .main) { [weak self] _ in
            MainActor.assumeIsolated { self?.localDayChanged() }
        }
    }

    func handOver(to newPaneId: String) {
        model?.chats.handOverPane(machineId: machineId, from: paneId, to: newPaneId)
        self.paneId = newPaneId
    }

    /// The local date changed: message times are labelled again (redrawn now while they are shown).
    func localDayChanged() {
        entryMetaCache.removeAll(keepingCapacity: true)
        if showMessageTimes { requestRender() }
    }

    /// Settings › Appearance › Chat › "Dismiss finished tasks automatically", as the chat page does it: a finished
    /// task of the shown conversation is dismissed `ZeroKitTaskDismissal.autoDismissDelay` after this pane first saw
    /// it finished, each at its own time. Runs on every update the controller applies (mounted or not) and when the
    /// setting changes; nothing while a launch is shown, and the first-seen times are forgotten while it is off.
    func autoDismissFinishedTasks() {
        autoDismissWorkItem?.cancel()
        autoDismissWorkItem = nil
        nextAutoDismissAt = nil
        guard autoDismissTasks, launchJSON == nil, let model,
              let convId = session?.conversationId ?? conversationIdForTesting else {
            taskDoneSeen.removeAll()
            return
        }
        let current = now()
        let dismissed = Set(model.chats.dismissedTasks(machineId: machineId, conversationId: convId))
        let result = ZeroKitTaskDismissal.due(tasks: timeline.header.tasks, dismissed: dismissed, firstSeen: &taskDoneSeen, now: current)
        if !result.due.isEmpty {
            model.chats.dismissTasks(result.due, machineId: machineId, conversationId: convId)
            requestRender(immediateWake: true)
        }
        guard let next = result.next else { return }
        nextAutoDismissAt = next
        let item = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.autoDismissWorkItem = nil
            self.autoDismissFinishedTasks()
        }
        autoDismissWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + max(0, next.timeIntervalSince(current)), execute: item)
    }

    public func attach(session newSession: ChatSession?, launchJSON: String?) {
        let launchChanged = self.launchJSON != launchJSON
        // The binding replaces the launch in one catalog change: the held messages go to that conversation.
        let handedOver = launchChanged && launchJSON == nil && self.launchJSON != nil && newSession != nil && newSession !== session
        self.launchJSON = launchJSON
        if launchChanged {
            applyLaunch(ZeroKitLaunch.parse(launchJSON), handedOver: handedOver)
            autoDismissFinishedTasks()
            requestRender()
        }

        if newSession !== session {
            // Another conversation: the sends were this one's.
            if newSession?.conversationId != session?.conversationId { sends = ZeroKitSends() }
            if handedOver, let conv = newSession?.conversationId { carryLaunchDraft(to: conv) }
            else if launch == nil { keepHeld() }
            taskDoneSeen.removeAll()
            positionSaveWorkItem?.cancel()
            positionSaveWorkItem = nil
            if let old = session, let oid = observerId {
                old.removeObserver(oid)
            }
            observerId = nil
            session = newSession
            if !handedOver && launch == nil { launchCarried = false }
            composerSessionChanged()
            rowAnimById.removeAll()
            animatingRowIds.removeAll()
            leavingRowIds.removeAll()
            leavingLine = nil
            invalidateMeasureCaches()
            horizontalOffsets.removeAll()
            horizontalMaxOffsets.removeAll()
            textSelection.clear()
            dropTouchSelection()
            textSelectionDidChange()
            anchoredRowID = nil
            anchoredRowScreenY = 0
            if let s = newSession {
                let rawPos = model?.chats.position(machineId: machineId, conversationId: s.conversationId)
                lastSavedPositionJSON = rawPos
                pendingRestorePosition = SavedReadingPosition.decode(rawPos)
                isAutoFollow = pendingRestorePosition?.following ?? true
                scroll.snapTo(0)
                observerId = s.addObserver { [weak self] push in
                    self?.applyPush(push)
                }
            } else {
                lastSavedPositionJSON = nil
                pendingRestorePosition = nil
                isAutoFollow = true
                scroll.snapTo(0)
                timeline.apply(.reset)
                notifyComposer()
                requestRender()
            }
        }
    }

    /// A launch's hand-over: what was typed for the launch is the conversation's draft now, after the conversation's
    /// own saved draft (both kept, neither overwrites the other); the pane's own key keeps nothing.
    private func carryLaunchDraft(to conversationId: String) {
        guard let model else { return }
        let paneKey = "\(machineId)/\(paneId)", key = "\(machineId)/\(conversationId)"
        let typed = model.chats.draft(key: paneKey)
        guard !typed.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty else { return }
        let saved = model.chats.draft(key: key)
        let draft = saved.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty || saved == typed ? typed : saved + "\n" + typed
        model.chats.setDraft(draft, key: key)
        model.chats.setDraft("", key: paneKey)
        onComposerDraftMoved?(draft)
    }

    /// Another conversation: the messages still waiting here stay with the one they were typed for, as its saved
    /// draft (above what it holds); none of them is shown or sent here.
    private func keepHeld() {
        let held = heldMessages.filter { $0.state == nil }.map(\.text)
        heldMessages = []
        guard !held.isEmpty, let model else { return }
        let key = composerDraftKey, saved = model.chats.draft(key: key)
        model.chats.setDraft((held + [saved]).filter { !$0.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty }.joined(separator: "\n"), key: key)
    }

    public func detach() {
        positionSaveWorkItem?.cancel()
        positionSaveWorkItem = nil
        autoDismissWorkItem?.cancel()
        autoDismissWorkItem = nil
        if let o = dayChangeObserver { NotificationCenter.default.removeObserver(o); dayChangeObserver = nil }
        if let s = session, let oid = observerId {
            s.removeObserver(oid)
        }
        observerId = nil
        session = nil
        invalidateMeasureCaches()
    }

    public func applyPush(_ push: ChatPush) {
        // Near the end counts only with the rows at rest: a row opened or closed at the end holds its place
        // (`pinRowForToggle`) from the click until it rests, while the end moves away from the view or toward it.
        let wasNearBottom = isAutoFollow || (rowsAtRest && scroll.maxOffset - scroll.offset <= 24)
        captureScrollAnchor()
        timeline.apply(push)
        noteSends(push)
        if case .reset = push {
            // The rows keep their state: the refresh sends the same items again, and a row that stays must not
            // fade in again.
            invalidateMeasureCaches()
            horizontalOffsets.removeAll()
            textSelection.clear()
            dropTouchSelection()
            textSelectionDidChange()
            isAutoFollow = true
            taskDoneSeen.removeAll()
        } else if wasNearBottom {
            isAutoFollow = true
        }
        if case .apply = push { autoDismissFinishedTasks() }
        pumpLaunch()
        notifyComposer()
        requestRender(immediateWake: true)
    }

    private func invalidateMeasureCaches() {
        pendingAssetNotifyWorkItem?.cancel()
        pendingAssetNotifyWorkItem = nil
        deferredReflowWorkItem?.cancel()
        deferredReflowWorkItem = nil
        pendingDeferredRowIds.removeAll()
        rowHeightCache.removeAll()
        userBubbleCache.removeAll()
        tableLayoutCache.removeAll()
        textBlockWrapCache.removeAll()
        inlineAtomsCache.removeAll()
        codeBlockCache.removeAll()
        entryMetaCache.removeAll()
        toolLinesWrapCache.removeAll()
        toolHighlightedSpansCache.removeAll()
        mermaidHighlightedCache.removeAll()
        selectionTextCache.removeAll()
        cachedPaletteEntry = nil
    }

    public func snapToLatest() {
        isAutoFollow = true
        anchoredRowID = nil
        if isOffsetExternal { externalTarget = scroll.maxOffset } else { scroll.animateTo(scroll.maxOffset) }
        scheduleSaveReadingPosition(coalesceDuringScroll: false)
        requestRender(immediateWake: true)
    }

    public func scheduleSaveReadingPosition(coalesceDuringScroll: Bool = false) {
        guard pendingRestorePosition == nil,
              let convId = session?.conversationId,
              let model,
              !cachedRows.isEmpty else { return }
        if coalesceDuringScroll, positionSaveWorkItem != nil {
            return
        }
        positionSaveWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self, weak model] in
            guard let self, let model else { return }
            self.positionSaveWorkItem = nil
            guard self.session?.conversationId == convId else { return }
            self.saveReadingPositionNow(model: model, conversationId: convId)
        }
        positionSaveWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + (coalesceDuringScroll ? 0.35 : 0.25), execute: item)
    }

    public func saveReadingPositionNow(model: AppModel, conversationId: String) {
        let following = isAutoFollow
        var key: String?
        var off: Float = 0
        if !following, !cachedRows.isEmpty, rowTopY.count == cachedRows.count {
            let cur = scroll.offset
            let idx = firstRowIndexIntersecting(docY: cur + 4)
            if idx < cachedRows.count {
                let top = rowTopY[idx]
                let h = idx < rowHeights.count ? rowHeights[idx] : max(0, rowAnimById[cachedRows[idx].id]?.animatedHeight ?? 40)
                if top + h >= cur + 4 {
                    key = cachedRows[idx].id
                    off = cur - top
                }
            }
            if key == nil, let last = cachedRows.last {
                key = last.id
                off = cur - rowTopY[cachedRows.count - 1]
            }
        }
        guard let json = SavedReadingPosition.encode(following: following, anchorKey: key, anchorOff: off),
              json != lastSavedPositionJSON else { return }
        lastSavedPositionJSON = json
        model.chats.setPosition(json, machineId: machineId, conversationId: conversationId)
    }

    func flashScrollbar() {
        scrollbarHoldRemaining = 0.55
    }

    /// `rect`, a part of a selection on one drawn line, within where that line's text shows (a line in a sideways
    /// scroll shows only inside its block); null when none of it shows.
    func clipSelectionRect(_ rect: CGRect) -> CGRect {
        for (line, clip) in clippedSelectableLines
        where abs(line.minY - rect.minY) < 0.01 && abs(line.height - rect.height) < 0.01 && rect.minX >= line.minX - 0.5 && rect.maxX <= line.maxX + 0.5 {
            let shown = rect.intersection(clip)
            return shown.isEmpty ? .null : shown
        }
        return rect
    }

    /// Registers a drawn line at its offset in the selectable text of the row being drawn.
    private func registerSelectableLine(_ line: SelectableLine, addsIBeamZone: Bool = true) {
        let start = advanceSelectionCursor(over: line.text)
        let line = SelectableLine(blockID: line.blockID, blockIndex: line.blockIndex, lineOrdinal: line.lineOrdinal,
                                  blockUTF16Start: start, text: line.text, rectPt: line.rectPt, role: line.role,
                                  sizePt: line.sizePt, trailingJoin: line.trailingJoin, runs: line.runs)
        textSelection.register(line)
        selectableLineRectsByBlockID[line.blockID, default: []].append(line.rectPt)
        if addsIBeamZone {
            selectableTextZones.append(line.rectPt.insetBy(dx: -4, dy: -4))
        }
    }

    /// One I-beam zone for a whole text block (its lines, the space between them and the gap after it), so
    /// the cursor never changes while it moves inside the block.
    private func addTextBlockZone(_ rect: CGRect) {
        guard rect.width > 0, rect.height > 0 else { return }
        selectableTextZones.append(rect)
    }

    /// Places a line of the row being drawn in the row's selectable text and returns its offset there.
    @discardableResult
    private func advanceSelectionCursor(over lineText: String) -> Int {
        guard var cur = selectionCursor else { return 0 }
        let len = (lineText as NSString).length
        var start = cur.position
        if len > 0 {
            let found = cur.text.range(of: lineText, options: [.literal],
                                       range: NSRange(location: cur.position, length: cur.text.length - cur.position))
            if found.location != NSNotFound { start = found.location }
        } else if !cur.atPieceStart, start < cur.text.length, cur.text.character(at: start) == 10 {
            start += 1
        }
        cur.position = min(cur.text.length, start + len)
        cur.atPieceStart = false
        selectionCursor = cur
        return start
    }

    /// Moves the cursor to the start of block `index` of the current message (blocks before it may be undrawn).
    private func seekSelectionCursor(toBlock index: Int) {
        guard var cur = selectionCursor, index >= 0, index < cur.pieceStarts.count else { return }
        cur.position = cur.pieceStarts[index]
        cur.atPieceStart = true
        selectionCursor = cur
    }

    /// The selectable text of a row in its current state (which parts are open).
    func rowSelectionText(_ row: ZeroKitChatTimeline.DisplayRow) -> RowSelectionText {
        let entry = row.entry
        let version = "\(entry.revision)|\(entry.contentSignature)|\(row.isExpanded)|\(rowStateTag(row))"
        if let cached = selectionTextCache[entry.id], cached.version == version {
            return cached.text
        }
        let built: RowSelectionText
        switch entry.kind {
        case .assistantMessage(_, _, _, _, let ending) where Self.answerFolded(ending: ending, row: row):
            built = RowSelectionText(lines: [])
        case .userMessage(let blocks, _, _, _, _), .assistantMessage(let blocks, _, _, _, _):
            built = RowSelectionText(blocks: ZeroKitMarkdown.SelectionText(blocks: selectableBlocks(blocks)), markdown: cachedEntryMeta(entry).markdown)
        case .turnStatus(let line):
            built = RowSelectionText(lines: line.details.map { [$0] } ?? [])
        case .toolCall(let tc):
            let shown = row.isExpanded && itemDetailWait(row) == nil
            built = RowSelectionText(lines: shown ? toolSelectionLines(tc, entryId: entry.id) : [])
        case .reasoning(_, _, let lines, _, _, _):
            built = RowSelectionText(lines: row.isExpanded && itemDetailWait(row) == nil ? lines : [])
        case .turnChanges(let chg):
            built = RowSelectionText(lines: row.isExpanded ? openTurnChangeFiles(chg).flatMap(turnChangeDiffLines) : [])
        case .statusEvent(let ev) where ev.aside != nil:
            built = RowSelectionText(lines: ev.aside.map(asideSelectionLines) ?? [])
        default:
            built = RowSelectionText(lines: [])
        }
        selectionTextCache[entry.id] = (version, built)
        return built
    }

    /// The selectable text of row `index`, which the selection offsets in that row refer to.
    func rowSelectionText(at index: Int) -> RowSelectionText? {
        guard index >= 0, index < cachedRows.count else { return nil }
        return rowSelectionText(cachedRows[index])
    }

    private func notifyComposer() {
        onComposerEvent?(timeline.header, timeline.outbox, timeline.composer)
        requests.update(timeline.header, box: timeline.composer) { [timeline] id in
            if case .toolCall(let t)? = timeline.itemsById[id]?.kind { return t.planBody }
            return nil
        }
        // The composer model takes the conversation once per turn of the main queue: pushes come in bursts.
        guard !composerDue else { return }
        composerDue = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.composerDue = false
            self.composer.update(header: self.timeline.header, outbox: self.timeline.outbox, composer: self.timeline.composer)
        }
    }

    /// The composer model is to take the conversation's latest state.
    private var composerDue = false

    /// What a push says of the sends: the outbox as pushed (a reset's empty one is not: the refresh sends it again),
    /// and the live state of a pushed header.
    private func noteSends(_ push: ChatPush) {
        switch push {
        case .outbox(let entries):
            sends.outbox(entries, working: timeline.header.isWorking, last: timeline.orderedEntries.last?.positionKey,
                         now: clock(), at: Self.isoNow())
        case .apply:
            sends.live(working: timeline.header.isWorking)
        default:
            break
        }
    }

    static func isoNow() -> String {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f.string(from: Date())
    }

    /// A message box sent a prompt (`ZeroKitPromptSend`): its bubble is drawn from this frame on, in its final place,
    /// with the conversation at its end. The send's id.
    @discardableResult
    public func beginSend(_ text: String, attachments: [SentAttachment]) -> String {
        let id = sends.begin(text, attachments: attachments, at: Self.isoNow(),
                             working: timeline.header.isWorking, outbox: timeline.outbox, last: timeline.orderedEntries.last?.positionKey)
        #if DEBUG
        sendBegunAt = CACurrentMediaTime()
        sendRow = id
        #endif
        showOwnSend()
        return id
    }

    /// The user's own send: the conversation is at its end in the frame its bubble appears (no motion after it), and
    /// follows it. Messages of other origin do not move it.
    func showOwnSend() {
        isAutoFollow = true
        anchoredRowID = nil
        ownSendToLayOut = true
        // Away from the end: placed at the end as it is, at once; the bubble rises from there.
        if endRise == nil { scroll.snapTo(scroll.maxOffset) }
        timeline.bumpLayoutRevision()
        scheduleSaveReadingPosition(coalesceDuringScroll: false)
        requestRender(immediateWake: true)
    }

    /// A send's receipt: it names the send's command. Refused with `withdraw` (its text went back into the box), or
    /// refused before any command, the bubble is withdrawn (`ZeroKitPromptSend` lets the entry go).
    public func endSend(_ id: String, receipt: SendReceipt, withdraw: Bool) {
        sends.receipt(id, receipt, withdraw: withdraw, outbox: timeline.outbox, last: timeline.orderedEntries.last?.positionKey,
                      now: clock())
        requestRender(immediateWake: true)
    }

    /// Works out `drawnOutbox` and what is drawn of the sends for this layout (again only when the timeline, the sends
    /// or the messages waiting here changed, or a send's time is up).
    private func refreshDrawnOutbox() {
        let waiting = launch == nil ? heldMessages : []
        let signedIn = canSendHeld
        if let k = drawnOutboxKey, k.revision == timeline.revisionCounter, k.sends == sends, k.waiting == waiting,
           k.signedIn == signedIn { return }
        let withdrawn = sends.withdrawn
        let outbox = timeline.outbox.filter { !withdrawn.contains($0.commandId) }
        drawnOutbox = ZeroKitOutboxRows.rows(outbox)
        let now = clock()
        let turn = { [timeline] (id: String) in timeline.itemsById[id]?.turnId.flatMap { timeline.turnsById[$0] }?.state }
        let drawn = sends.drawn(entries: timeline.orderedEntries, turn: turn, now: now)
        var bubbles = drawn.bubbles + ZeroKitOutboxRows.queued(timeline.header.queue, outbox: outbox)
        // Messages waiting here for the launch or the sign-in: the same bubble, with their words and actions.
        bubbles += waiting.map { m in
            ZeroKitSentBubble(id: "sent:held:\(m.id)", text: m.text, attachments: [], sentAt: nil, mark: .waiting, held: true,
                              waiting: m, note: m.badge(signedIn: m.until == .signIn && signedIn))
        }
        timeline.setSent(bubbles, replaced: drawn.replaced, line: drawn.line)
        #if DEBUG
        if let row = sendRow, let m = drawn.replaced.first(where: { $0.value == row })?.key { sendRow = m }
        #endif
        drawnOutboxKey = (timeline.revisionCounter, sends, waiting, signedIn)
        wake(at: drawn.wake, now: now)
    }

    /// A layout again, the canvas woken, when a send's bubble or line changes by time (`sendsWake`: when).
    private func wake(at next: Date?, now: Date) {
        handOverWake?.cancel()
        handOverWake = nil
        sendsWake = next
        guard let next else { return }
        let item = DispatchWorkItem { [weak self] in
            self?.timeline.bumpLayoutRevision()
            self?.requestRender(immediateWake: true)
        }
        handOverWake = item
        DispatchQueue.main.asyncAfter(deadline: .now() + max(0.05, next.timeIntervalSince(now)), execute: item)
    }

    /// The draft's key: the conversation's, else the pane's.
    private var composerDraftKey: String { "\(machineId)/\(session?.conversationId ?? paneId)" }

    /// An appearance rule hides the touch message box (`Preferences.automaticallyHidesInput`), apart from Show or
    /// Hide Composer: a focus request waiting for it is dropped, its draft stays.
    func setAutomaticallyHidden(_ hidden: Bool) {
        guard composerLink.automaticallyHidden != hidden else { return }
        composerLink.automaticallyHidden = hidden
        if hidden { composerLink.focusPending = false }
    }

    /// The composer model behind the touch message box: its state goes to the box, its effects to the app.
    private func wireComposer() {
        composerLink.backend = ZeroKitComposerBackend(
            model: composer,
            pane: { [weak self] in self.map { ($0.machineId, $0.paneId) } },
            hidden: { [weak self] in
                guard let self, let model = self.model else { return false }
                return model.chats.composerHidden(machineId: self.machineId, paneId: self.paneId)
            })
        composer.onState = { [weak self] json in self?.composerLink.update(json) }
        composer.bubbles = self
        requests.send = { [weak self] a in
            guard let session = self?.session else { return ("refused", "no_session", nil, nil) }
            let r = await session.answer(requestId: a.requestId, optionId: a.optionId, text: a.text, answers: a.answers)
            return (r.receipt, r.reason, r.message, r.commandId)
        }
        composer.line = { [weak self] box in self?.requests.line(box) ?? box }
        requests.readText = { [weak self] ref in
            guard let session = self?.session else { throw ChatSendError(code: "no_session", message: "") }
            var data = Data()
            var offset: UInt64 = 0
            while true {
                let r = try await session.readContent(id: ref.id, version: ref.version, size: ref.size, offset: offset,
                                                      maxBytes: ref.size > offset ? ref.size - offset : 1)
                data.append(r.data)
                // Longer than one read: the rest from where this one stopped.
                guard !r.eof, r.nextOffset > offset, r.nextOffset < ref.size else { break }
                offset = r.nextOffset
            }
            return String(decoding: data, as: UTF8.self)
        }
        requests.onTerminal = { [weak self] in self?.composer.onOpenTerminal?() }
        requests.onOpenURL = { [weak self] url in self?.composer.onOpenLink?(url) }
        composer.onDraft = { [weak self] text in
            guard let self, let model = self.model else { return }
            model.chats.setDraft(text, key: self.composerDraftKey)
        }
        composer.onHold = { [weak self] text, until in self?.hold(text, until: until) ?? false }
        composer.onLaunchAnyway = { [weak self] text in self?.sendLaunchAnyway(text) ?? false }
        composer.onSendHeld = { [weak self] id, force in self?.sendHeld(id, force: force) }
        composer.onOpenTerminal = { [weak self] in
            guard let self, let model = self.model else { return }
            model.showTerminal(self.machineId, self.paneId)
        }
        composer.onOpenLink = { [weak self] raw in
            guard let self, let model = self.model else { return }
            let pane = model.catalog.catalog(self.machineId)?.pane(self.paneId)
            let source = LinkSource(machineId: self.machineId, workspaceId: pane?.workspaceId, terminalId: pane?.terminalId,
                                    conversationId: self.session?.conversationId)
            Task { @MainActor in await model.openLink(raw, from: source) }
        }
        composer.onPicker = { [weak self] command in
            guard let self, let session = self.session else { return }
            Task { @MainActor [weak self] in
                let r = await session.sendCommand(command)
                guard let self, r.receipt != "refused", let model = self.model else { return }
                model.showTerminal(self.machineId, self.paneId)
            }
        }
        composer.onSent = { [weak self] in self?.showOwnSend() }
    }

    /// A new conversation for the composer: its draft, its commands and setting choices.
    private func composerSessionChanged() {
        composer.session = session
        composer.readOnly = session?.viewOnly ?? false
        composer.reset(draft: model?.chats.draft(key: composerDraftKey) ?? "")
        composer.setCatalog(nil)
        guard let s = session else { return }
        Task { @MainActor [weak self, weak s] in
            guard let s else { return }
            let raw = await s.commandsJSON()
            guard let self, self.session === s else { return }
            self.composer.setCatalog(ZeroKitCommandCatalog.parse(raw))
        }
    }

    /// A written address (`ZeroKitMarkdown.InlineTarget.herdr`) is a link while a pane has it, read from this
    /// controller's pane.
    func herdrAddressNamesAPane(_ address: String) -> Bool {
        guard let model else { return false }
        let index = model.catalog.herdrAddresses
        if index.generation != herdrLinkGeneration || paneId != herdrLinkPane {
            herdrLinkGeneration = index.generation
            herdrLinkPane = paneId
            herdrLinkWorkspace = model.herdrAddressWorkspace(machineId: machineId, paneId: paneId)
            herdrLinkNames.removeAll(keepingCapacity: true)
        }
        if let known = herdrLinkNames[address] { return known }
        herdrAddressLookups += 1
        let names = index.names(address, machineId: machineId, workspaceId: herdrLinkWorkspace)
        herdrLinkNames[address] = names
        return names
    }

    /// The set of pane addresses changed (a machine came or went, a pane opened or closed): the rows on screen are
    /// drawn again now, and their addresses looked up again as they are.
    private func followHerdrAddresses() {
        guard let model else { return }
        withObservationTracking {
            _ = model.catalog.herdrAddressGeneration
        } onChange: { [weak self] in
            Task { @MainActor [weak self] in
                guard let self else { return }
                self.requestRender(immediateWake: true)
                self.followHerdrAddresses()
            }
        }
    }

    public func requestRender(immediateWake: Bool = false) {
        canvasHost?.requestRender(immediateWake: immediateWake)
    }

    private func resolveTexturePool() -> TexturePool? {
        if let existing = texturePool { return existing }
        guard let comp = canvasHost?.compositor else { return nil }
        let pool = TexturePool(device: comp.device, commandQueue: comp.commandQueue, maxBudgetMB: 128)
        texturePool = pool
        return pool
    }

    private func texture(forKey key: String, asset: ZeroKitRasterAsset) -> MTLTexture? {
        guard let pool = resolveTexturePool() else { return nil }
        if let existing = pool.texture(forKey: key) { return existing }
        return pool.uploadCGImage(asset.cgImage, forKey: key, generateMipmaps: true)
    }

    // MARK: - ZeroKitPageController

    public func step(dt: Float, viewportPt: CGSize, now: CFTimeInterval) -> Bool {
        var active = false
        lastStepNow = now
        if isMomentumScrollActive && (now - lastMomentumEventTime) > 0.10 {
            isMomentumScrollActive = false
        }
#if os(macOS)
        pacing.stepBegan(enabled: showFrameRate, target: now, momentum: isMomentumScrollActive)
#endif
        if isOffsetExternal {
            // The host's scroll view moves the offset (`setExternalOffset`): frames while it moves.
            if isExternalScrollMoving { active = true }
        } else if scroll.step(dt: dt) {
            active = true
            clampScrollOverscroll()
            checkLoadEarlier()
            if !isAutoFollow && scroll.maxOffset > 0 && scroll.velocity > 0 && scroll.offset >= scroll.maxOffset - 4.0 {
                isAutoFollow = true
                anchoredRowID = nil
            }
        } else {
            clampScrollOverscroll()
        }

#if os(macOS)
        if stepSelectionScroll(dt: dt, viewport: viewportPt) { active = true }
#endif

        if scrollbarHoldRemaining > 0 {
            scrollbarHoldRemaining = max(0, scrollbarHoldRemaining - max(0, dt))
        }
        let wantScrollbar: Float = (isDraggingScrollbar || scrollbarHoldRemaining > 0) && scroll.maxOffset > 2 ? 1.0 : 0.0
        if scrollbarHoldRemaining > 0 {
            active = true
        }
        if abs(scrollbarAlpha - wantScrollbar) > 0.008 {
            let rate: Float = wantScrollbar > scrollbarAlpha ? 24.0 : 6.5
            let k = 1.0 - expf(-max(0.001, dt) * rate)
            scrollbarAlpha += (wantScrollbar - scrollbarAlpha) * k
            if abs(scrollbarAlpha - wantScrollbar) <= 0.008 {
                scrollbarAlpha = wantScrollbar
            } else {
                active = true
            }
        } else {
            scrollbarAlpha = wantScrollbar
        }

        if !animatingRowIds.isEmpty {
            let alphaK = 1.0 - expf(-max(0.001, dt) * 18.0)
            var heightMoved = false
            var alphaMoved = false
            for id in Array(animatingRowIds) {
                guard var st = rowAnimById[id] else {
                    animatingRowIds.remove(id)
                    continue
                }
                // A leaving row shrinks to nothing and fades out as it came in.
                let leaving = leavingRowIds.contains(id)
                let targetH = leaving ? 0 : st.measuredHeight
                if st.animatedHeight < 0 {
                    st.animatedHeight = targetH
                    st.alpha = 1.0
                    rowAnimById[id] = st
                    animatingRowIds.remove(id)
                    heightMoved = true
                    continue
                }
                let grown = ZeroKitRowGrowth.next(st.animatedHeight, to: targetH, dt: dt)
                if grown != st.animatedHeight {
                    st.animatedHeight = grown
                    heightMoved = true
                }
                if var bw = bubbleWidths[id], bw.drawn != bw.target {
                    bw.drawn = st.animatedHeight == targetH ? bw.target : ZeroKitRowGrowth.next(bw.drawn, to: bw.target, dt: dt)
                    bubbleWidths[id] = bw
                    heightMoved = true
                }
                if leaving {
                    st.alpha -= st.alpha * alphaK
                    alphaMoved = true
                } else if st.alpha < 0.995 {
                    st.alpha += (1.0 - st.alpha) * alphaK
                    alphaMoved = true
                } else if st.alpha != 1.0 {
                    st.alpha = 1.0
                    alphaMoved = true
                }
                rowAnimById[id] = st
                if st.animatedHeight == targetH && (leaving || st.alpha >= 1.0) {
                    animatingRowIds.remove(id)
                }
            }
            cutLeftRows()

            if heightMoved && lastLayoutWidth > 60 {
                updateAnimatedLayout(viewportPt: viewportPt)
                active = true
            } else if alphaMoved {
                active = true
            }
            settleToggle()
        }
        // The live rows open and close by the same curve; the rows above them and the end move in the same step.
        if liveOpening.step(dt: dt) {
            if lastLayoutWidth > 60 { updateAnimatedLayout(viewportPt: viewportPt) }
            active = true
        }
        // Its first step is one frame into it: the frame that laid out its rows showed its start.
        let motionBegan = now - min(Double(max(0, dt)), 1.0 / 60.0)
        if var leaving = leavingLine {
            // Begun at the same step as the settle it leaves with.
            leaving.fade = leaving.fade.begun(at: motionBegan)
            leavingLine = leaving.fade.ended(at: now) ? nil : leaving
            active = true
        }
        if let made = endRise {
            let rise = made.begun(at: motionBegan)
            let done = rise.ended(at: now)
            endRise = done ? nil : rise
            if rise.movesView { showEnd(at: done ? contentEnd : rise.offset(at: now)) }
            active = true
        } else if isAutoFollow && !isOffsetExternal && abs(scroll.maxOffset - scroll.offset) > 0.4 {
            let k = 1.0 - expf(-max(0.001, dt) * 16.0)
            let next = scroll.offset + (scroll.maxOffset - scroll.offset) * k
            scroll.snapTo(abs(scroll.maxOffset - next) < 0.4 ? scroll.maxOffset : next)
            active = true
        }

        // Spinners, waiting dots and the streaming cursor move only while the last frame drew one where it can be seen.
        let onScreen = canvasHost?.isOnScreen ?? true
        if onScreen && liveMotion.shown.everyFrame {
            pulseTime += dt
            active = true
        }

        if !liveStepTransitions.isEmpty {
            let deltaProg = max(0.001, dt) / 0.26
            for key in Array(liveStepTransitions.keys) {
                guard var tr = liveStepTransitions[key], tr.progress < 1.0 else { continue }
                let seen = onScreen && liveMotion.shown.liveStepRows.contains(key)
                tr.progress = seen ? min(1.0, tr.progress + deltaProg) : 1.0
                if tr.progress >= 1.0 {
                    tr.previous = nil
                }
                liveStepTransitions[key] = tr
                if seen { active = true }
            }
        }

        if copiedButtonID != nil {
            if now >= copiedButtonUntil {
                copiedButtonID = nil
                active = true
            } else {
                active = true
            }
        }
        if metaLinesFading { active = true }
        if copyPillFading { active = true }

        if wasScrollingInMotion && !isScrollingInMotion {
            let s = max(1.0, lastRenderScale)
            if !isOffsetExternal && scroll.offset >= 0 && scroll.offset <= scroll.maxOffset {
                scroll.offset = max(0, min(scroll.maxOffset, (scroll.offset * s).rounded() / s))
            }
            active = true
        }
        wasScrollingInMotion = isScrollingInMotion

        return pacing.stepEnded(active)
    }

    public func buildScene(
        ctx: RenderContext,
        viewportPt: CGSize,
        scale: Float,
        isLightMode: Bool,
        hoveredID: String?,
        focusedID: String?,
        pointerPt: CGPoint?
    ) {
        let buildStart = CACurrentMediaTime()
        lastAtlas = ctx.atlas
        lastViewportPt = viewportPt
        lastViewportH = max(40, Float(viewportPt.height))
        lastRenderScale = max(1.0, scale)
        textSelection.beginFrame()
        liveMotion.beginFrame()
        selectableTextZones.removeAll(keepingCapacity: true)
        selectableLineRectsByBlockID.removeAll(keepingCapacity: true)
        clippedSelectableLines.removeAll(keepingCapacity: true)
        if drawnInlinePieces != nil { drawnInlinePieces = [] }
        actionLinks.removeAll(keepingCapacity: true)
        actionLinkLines.removeAll(keepingCapacity: true)
        toolMoreKeys.removeAll(keepingCapacity: true)
        contentRetries.removeAll(keepingCapacity: true)
        actionHerdr.removeAll(keepingCapacity: true)
        pathMoreActions.removeAll(keepingCapacity: true)
        copyCodeBodies.removeAll(keepingCapacity: true)
        mermaidToggleKeys.removeAll(keepingCapacity: true)
        latexCopyBodies.removeAll(keepingCapacity: true)
        mediaAssetsByHitId.removeAll(keepingCapacity: true)
        mediaHitIds.removeAll(keepingCapacity: true)
        messageCopyBodies.removeAll(keepingCapacity: true)
        pendingRequestCards.removeAll(keepingCapacity: true)
        outboxActions.removeAll(keepingCapacity: true)
        sessionActions.removeAll(keepingCapacity: true)
        userAttachmentPaths.removeAll(keepingCapacity: true)
        subagentActions.removeAll(keepingCapacity: true)
        codeCollapseToggleKeys.removeAll(keepingCapacity: true)
        turnChangeOpenActions.removeAll(keepingCapacity: true)
        turnChangeFileActions.removeAll(keepingCapacity: true)
        interactiveHitIds.removeAll(keepingCapacity: true)
        horizontalMaxOffsets.removeAll(keepingCapacity: true)
        horizontalZoneRects.removeAll(keepingCapacity: true)
        nestedVerticalZones.removeAll(keepingCapacity: true)
        if let pointerPt { lastPointerPt = pointerPt }
        beginMetaLineFrame(focusedID: focusedID)
        drawnFoldLiveLines.removeAll(keepingCapacity: true)

        ctx.withoutStyleTransform {
            ctx.setBackdropAlpha(0.0)
            ctx.subpixelVerticalPositioning = isScrollingInMotion
            let vpRect = CGRect(origin: .zero, size: viewportPt)
            let colRect = columnRect(in: vpRect)
            let layoutWidth = Float(colRect.width)
            let isLight = (theme.appearance == .light)
            let palette: ResolvedColors
            if let cached = cachedPaletteEntry, cached.themeId == theme.id, cached.isLight == isLight {
                palette = cached.colors
            } else {
                let resolved = ResolvedColors(theme: theme, isLight: isLight)
                cachedPaletteEntry = (theme.id, isLight, resolved)
                palette = resolved
            }
            lastPaletteSnapshot = palette
            let zoom = Float(max(70, min(200, zoomPercent))) / 100.0

            // The live rows came, went or opened: the rows are laid out again above them in this frame. A row that
            // opens or closes moves there by the steps (`liveOpening`); one that came or went is there at once.
            aimLiveOpening(width: colRect.width, zoom: zoom)
            if liveDockSpace(widthPt: lastLayoutWidth) != liveSpaceAtLayout { timeline.bumpLayoutRevision() }
            recomputeLayoutIfNeeded(widthPt: layoutWidth, viewportPt: viewportPt, palette: palette, atlas: ctx.atlas)
            applyPendingLiveJump()
            resolveTouchSelection()

            let clip = vpRect
            if let launch {
                drawLaunch(launch, ctx: ctx, vpRect: vpRect, colRect: colRect, palette: palette, zoom: zoom, hoveredID: hoveredID)
            } else if cachedRows.isEmpty && drawnOutbox.isEmpty && timeline.header.requests.isEmpty && sessionFooterHeight(widthPt: Float(colRect.width)) == 0 {
                drawEmptyState(ctx: ctx, colRect: colRect, palette: palette, zoom: zoom, clip: clip)
            } else {
                drawTimeline(
                    ctx: ctx,
                    vpRect: vpRect,
                    colRect: colRect,
                    palette: palette,
                    zoom: zoom,
                    hoveredID: hoveredID
                )
            }
            if launch == nil { drawBanner(ctx: ctx, vpRect: vpRect, colRect: colRect, palette: palette, zoom: zoom) }
            liveActions.removeAll(keepingCapacity: true)
            drawLiveDock(ctx: ctx, vpRect: vpRect, colRect: colRect, palette: palette, zoom: zoom, hoveredID: hoveredID)

            if showFrameRate { drawTopStatusBadge(ctx: ctx, vpRect: vpRect, palette: palette) }
            drawLatestPillIfNeeded(ctx: ctx, vpRect: vpRect, palette: palette, hoveredID: hoveredID)
            drawCopyPill(ctx: ctx, vpRect: vpRect, palette: palette)
            drawScrollbarIfNeeded(ctx: ctx, vpRect: vpRect, palette: palette)
            drawHoverTip(ctx: ctx, vpRect: vpRect, palette: palette, zoom: zoom)
            metaHoverArea = hoverTipArea(vpRect)
        }
        swap(&heldHitRegions, &touchHitRegionsAsDrawn)
        heldHitRegions.removeAll(keepingCapacity: true)
        if !touchHitRegionsAsDrawn.isEmpty {
            for region in ZeroKitTouchTargets.sized(touchHitRegionsAsDrawn, inline: heldInlineHitIDs) { ctx.registerHit(region) }
        }
        heldInlineHitIDs.removeAll(keepingCapacity: true)
        // Content that moved under a resting pointer changes what is under it.
        updatePointer(at: lastPointerPt, hoveredID: lastPointerPt.flatMap { ctx.currentHitID(at: $0) })
        endMetaLineFrame()
        liveMotion.endFrame()
        settleUndrawnRowAnimations(viewportPt: viewportPt)
        scheduleLiveClockTickIfNeeded()
        lastSceneBuildMs = (CACurrentMediaTime() - buildStart) * 1000.0
    }

    /// Registers `hit` with its drawn rect: at once with a pointer; on touch at the end of the frame, sized for a finger.
    func registerHit(_ ctx: RenderContext, _ hit: HitRegion) {
        if inputIdiom == .touch {
            heldHitRegions.append(hit)
        } else {
            ctx.registerHit(hit)
        }
    }

    /// `registerHit` for a control drawn as a shape, with its pressed look (`RenderContext.registerButton`).
    func registerButton(_ ctx: RenderContext, _ hit: HitRegion, radiusPt: Float, ink: SIMD4<Float>, opacity: Float = 1,
                        continuous: Bool = false, layer: RenderLayer = .cards) {
        registerHit(ctx, hit)
        ctx.drawPressedLook(hit, radiusPt: radiusPt, ink: ink, opacity: opacity, continuous: continuous, layer: layer)
    }

    /// Rows this frame did not draw end their grow and fade-in at once instead of asking for frames nobody sees. What
    /// is on screen stays where it is (`updateAnimatedLayout` holds the bottom or the anchored row).
    private func settleUndrawnRowAnimations(viewportPt: CGSize) {
        guard !animatingRowIds.isEmpty, lastLayoutWidth > 60 else { return }
        var drawnIds = Set<String>()
        if let rows = liveMotion.shown.rows, !cachedRows.isEmpty {
            for i in rows.clamped(to: 0...(cachedRows.count - 1)) { drawnIds.insert(cachedRows[i].id) }
        }
        var settled = false
        for id in Array(animatingRowIds) where !drawnIds.contains(id) {
            if var st = rowAnimById[id] {
                let leaving = leavingRowIds.contains(id)
                st.animatedHeight = leaving ? 0 : st.measuredHeight
                st.alpha = leaving ? 0 : 1.0
                rowAnimById[id] = st
            }
            animatingRowIds.remove(id)
            settled = true
        }
        cutLeftRows()
        if settled { updateAnimatedLayout(viewportPt: viewportPt) }
    }

    /// Cuts the leaving rows that are no longer moving (shrunk to nothing). The layout loses them at the same places,
    /// so every other row stays where it was laid out: a row of no height adds no gap either (`layoutRowOffsets`).
    private func cutLeftRows() {
        let gone = leavingRowIds.subtracting(animatingRowIds)
        guard !gone.isEmpty else { return }
        leavingRowIds.subtract(gone)
        let kept = cachedRows.indices.filter { !gone.contains(cachedRows[$0].id) }
        if rowTopY.count == cachedRows.count && rowHeights.count == cachedRows.count && rowAlphas.count == cachedRows.count {
            rowTopY = kept.map { rowTopY[$0] }
            rowHeights = kept.map { rowHeights[$0] }
            rowAlphas = kept.map { rowAlphas[$0] }
        }
        cachedRows = kept.map { cachedRows[$0] }
        for id in gone { rowAnimById[id] = nil }
    }

    /// An elapsed-time label on screen with nothing else moving: one frame at the next second.
    private func scheduleLiveClockTickIfNeeded() {
        guard liveMotion.shown.everySecond, !liveMotion.shown.everyFrame, liveClockTick == nil else { return }
        let t = now().timeIntervalSince1970
        let delay = max(0.02, t.rounded(.up) - t + 0.005)
        let item = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.liveClockTick = nil
            if self.liveMotion.shown.everySecond && (self.canvasHost?.isOnScreen ?? true) {
                self.requestRender()
            }
        }
        liveClockTick = item
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: item)
    }

    func updatePointer(at pointPt: CGPoint?, hoveredID: String?) {
        guard let pointPt else {
            pointer.update(.plain)
            return
        }
        pointer.update(pointerKind(for: hoveredID, pointPt: pointPt))
    }

    // MARK: - Pointer, Scroll & Actions

    public func handleAction(id: String, pointPt: CGPoint, modifiers: KeyModifiers, clickCount: Int) {
        if id == "latest-pill" {
            snapToLatest()
            return
        }
        if id == "load-earlier" {
            session?.loadEarlier()
            requestRender(immediateWake: true)
            return
        }
        if let url = actionLinks[id] {
            openLink(url, line: actionLinkLines[id])
            return
        }
        if let more = pathMoreActions[id] {
            openHiddenPathTile(more)
            return
        }
        if let retry = contentRetries[id] {
            readContent(retry.ref, whole: retry.whole)
            requestRender(immediateWake: true)
            return
        }
        if let key = toolMoreKeys[id] {
            pinRowForToggle(rowIdFromBlockKey(key), collapsing: false)
            timeline.showMoreToolRows(key)
            requestRender(immediateWake: true)
            return
        }
        if let addr = actionHerdr[id] {
            model?.openHerdrAddress(addr, machineId: machineId, paneId: paneId)
            return
        }
        if let code = copyCodeBodies[id] {
            YahuiPasteboard.copy(code)
            copiedButtonID = id
            copiedButtonUntil = CACurrentMediaTime() + 1.2
            requestRender(immediateWake: true)
            return
        }
        if let codeZone = codeCollapseToggleKeys[id] {
            pinRowForToggle(rowIdFromBlockKey(codeZone, strippingPrefix: "code:"),
                            collapsing: timeline.expandedCodeBlockKeys.contains(codeZone))
            mermaidToggleGen &+= 1
            _ = timeline.toggleCodeBlockExpanded(codeZone)
            requestRender(immediateWake: true)
            return
        }
        if let mmdKey = mermaidToggleKeys[id] {
            pinRowForToggle(rowIdFromBlockKey(mmdKey),
                            collapsing: timeline.mermaidShowSourceIds.contains(mmdKey))
            mermaidToggleGen &+= 1
            timeline.toggleMermaidSource(mmdKey)
            requestRender(immediateWake: true)
            return
        }
        if let sub = subagentActions[id] {
            onOpenSubagent?(sub.conversationId, sub.title)
            return
        }
        if id.hasPrefix("user-more:") || id.hasPrefix("sup:") {
            let itemId = String(id.drop(while: { $0 != ":" }).dropFirst())
            pinRowForToggle(itemId, collapsing: timeline.expandedItemIds.contains(itemId))
            _ = timeline.toggleItemExpanded(itemId)
            requestRender(immediateWake: true)
            return
        }
        if mediaHitIds.contains(id) {
            openMediaModal(hitId: id)
            return
        }
        if let path = userAttachmentPaths[id] {
            if let model {
                let pane = model.catalog.catalog(machineId)?.pane(paneId)
                model.filePanel.open(
                    FileRef(
                        machineId: machineId,
                        scope: .link(terminalId: pane?.terminalId, conversationId: session?.conversationId),
                        path: path,
                        absolute: path
                    ),
                    preview: false
                )
            }
            return
        }
        if let act = outboxActions[id] {
            handleOutboxAction(act.action, entry: act.entry)
            return
        }
        if let act = sessionActions[id] {
            handleSessionAction(act, id: id)
            return
        }
        if let act = liveActions[id] {
            handleLiveAction(act)
            return
        }
        if let req = pendingRequestCards[id] {
            requests.collapsed = false
            if requests.sheet != nil { requests.sheet = req }
            return
        }
        if id.hasPrefix("work:") {
            let workId = String(id.dropFirst("work:".count))
            let wasExpanded = timeline.expandedWorkIds.contains(workId)
            pinRowForToggle(workId, collapsing: wasExpanded)
            let matchingRuns = cachedRows.first(where: { $0.id == workId })?.workRunIds ?? []
            let runsToLoad = !matchingRuns.isEmpty ? matchingRuns : (workId.hasPrefix("w:") ? [workId] : [])
            if timeline.toggleWorkExpanded(workId) {
                readOnOpen(runsToLoad, runs: true)
            }
            requestRender(immediateWake: true)
            return
        }
        if id.hasPrefix("chg:") {
            let turnId = String(id.dropFirst("chg:".count))
            let wasOpen = timeline.expandedTurnChangesIds.contains(turnId)
            pinRowForToggle("changes:\(turnId)", collapsing: wasOpen)
            let nowOpen = timeline.toggleTurnChangesExpanded(turnId)
            if nowOpen {
                loadTurnChangesNeeds(turnId: turnId)
            }
            requestRender(immediateWake: true)
            return
        }
        if let action = turnChangeFileActions[id] {
            let turnId = action.turnId
            let path = action.path
            let key = Self.turnChangeFileKey(turnId: turnId, path: path)
            let wasOpen = timeline.expandedTurnChangeFileKeys.contains(key)
            pinRowForToggle("changes:\(turnId)", collapsing: wasOpen)
            let nowOpen = timeline.toggleTurnChangeFileExpanded(key)
            if nowOpen {
                loadTurnChangesNeeds(turnId: turnId, filePath: path)
            }
            requestRender(immediateWake: true)
            return
        }
        if id.hasPrefix("chg-retry:") {
            let turnId = String(id.dropFirst("chg-retry:".count))
            loadTurnChangesNeeds(turnId: turnId, retryAllOpenFiles: true)
            requestRender(immediateWake: true)
            return
        }
        if let path = turnChangeOpenActions[id] {
            guard let model else { return }
            let pane = model.catalog.catalog(machineId)?.pane(paneId)
            let mid = machineId
            let convId = session?.conversationId
            Task { @MainActor in
                await model.showChanges(
                    machineId: mid,
                    link: path,
                    workspaceId: pane?.workspaceId,
                    terminalId: pane?.terminalId,
                    conversationId: convId,
                    line: nil
                )
            }
            return
        }
        if id.hasPrefix("ev:") {
            // An event row opened or closed: its output, a peer message's payload, a run's earlier notices, a whole recap.
            let rowId = String(id.dropFirst("ev:".count))
            pinRowForToggle(rowId, collapsing: timeline.expandedItemIds.contains(rowId))
            _ = timeline.toggleItemExpanded(rowId)
            requestRender(immediateWake: true)
            return
        }
        if id.hasPrefix("gap-retry:") {
            retryGap(String(id.dropFirst("gap-retry:".count)))
            return
        }
        if id.hasPrefix("tool:") || id.hasPrefix("reason:") {
            let itemId = id.hasPrefix("tool:") ? String(id.dropFirst("tool:".count)) : String(id.dropFirst("reason:".count))
            let wasExpanded = timeline.expandedItemIds.contains(itemId)
            pinRowForToggle(itemId, collapsing: wasExpanded)
            let nowExpanded = timeline.toggleItemExpanded(itemId)
            if nowExpanded, let entry = timeline.itemsById[itemId], isHeadItem(entry) {
                readOnOpen([itemId])
            }
            requestRender(immediateWake: true)
            return
        }
        if id.hasPrefix("fold-retry:") {
            let workId = String(id.dropFirst("fold-retry:".count))
            if let row = cachedRows.first(where: { $0.id == workId }), row.isExpanded {
                readOnOpen(row.workRunIds, runs: true)
            }
            requestRender(immediateWake: true)
            return
        }
        if id.hasPrefix("head-retry:") {
            let itemId = String(id.dropFirst("head-retry:".count))
            if let entry = timeline.itemsById[itemId], isHeadItem(entry) {
                readOnOpen([itemId])
            }
            requestRender(immediateWake: true)
            return
        }
    }

    private func handleOutboxAction(_ action: String, entry: OutboxEntryValue) {
        guard let session else { return }
        switch action {
        case "steer":
            Task { @MainActor in _ = await session.steer() }
        case "edit":
            if entry.receipt == "refused" {
                session.dismiss(entry.commandId)
                let ids = sends.attachmentIds(ofCommand: entry.commandId)
                if let text = entry.text, !text.isEmpty || !ids.isEmpty {
                    takeBackToComposer([text], ids)
                }
            } else if let text = entry.text {
                Task { @MainActor [weak self] in
                    let r = await session.editQueued(text)
                    guard let self, r.receipt != "refused" else { return }
                    let texts = r.taken.map(\.text)
                    let attIds = r.taken.flatMap(\.attachmentIds)
                    self.takeBackToComposer(texts, attIds)
                }
            }
        case "anyway":
            Task { @MainActor in _ = await session.sendAnyway(entry.commandId) }
        case "retry":
            Task { @MainActor in _ = await session.retry(entry.commandId) }
        case "check":
            Task { @MainActor in await session.check(entry.commandId) }
        case "resolve":
            Task { @MainActor in _ = await session.resolve(entry.commandId) }
        case "dismiss":
            session.dismiss(entry.commandId)
        case "terminal":
            model?.showTerminal(machineId, paneId)
        default:
            break
        }
    }

    /// Messages back into the composer (Edit of a refused or held one): the Mac's view takes them when it is there,
    /// else the composer model (the touch message box).
    func takeBackToComposer(_ texts: [String], _ attachmentIds: [String]) {
        // A held bubble that left the outbox because the box takes it back is not waiting for the record.
        sends.takenBack(texts)
        if !texts.isEmpty { timeline.bumpLayoutRevision(); requestRender(immediateWake: true) }
        if let cb = onTakeBackToComposer { cb(texts, attachmentIds) } else { composer.takeBack(texts) }
    }

    private func isHeadItem(_ entry: ZeroKitChatTimeline.Entry) -> Bool {
        switch entry.kind {
        case .toolCall(let tc): return tc.head
        case .reasoning(_, _, _, _, _, let head): return head
        default: return false
        }
    }

    /// Reads what an opened row needs: whole items (`ids`), or the members of runs as heads (`runs`). Ids a read in
    /// flight already asks for are left to that read. Each read is tracked from its start to its end: the row says
    /// Loading… while it is in flight, and anything still missing after it ended offers Retry.
    private func readOnOpen(_ ids: [String], runs: Bool = false) {
        guard let session else { return }
        let ids = ids.filter { !timeline.loadingItemIds.contains($0) }
        guard !ids.isEmpty else { return }
        let read = timeline.beginRead(ids)
        Task { @MainActor [weak self] in
            let err = await session.loadItems(ids: runs ? [] : ids, runs: runs ? ids : [], head: runs, since: nil)
            guard let self else { return }
            self.timeline.endRead(read, failed: err != nil)
            self.requestRender(immediateWake: true)
        }
    }

    /// Retry on a gap: the source reads the record again (`agent.reread`). Recovered, the reset that follows replaces
    /// the gap, so it stays Loading until then; otherwise Retry comes back with the reason in words.
    private func retryGap(_ itemId: String) {
        guard gapRetries[itemId] != .busy, gapRetries[itemId] != .recovered else { return }
        gapRetries[itemId] = .busy
        requestRender(immediateWake: true)
        let reread: Rereader = rereader ?? { [weak self] id in await self?.session?.rereadJSON(itemId: id) }
        Task { @MainActor [weak self] in
            let json = await reread(itemId)
            guard let self else { return }
            let obj = json.flatMap { $0.data(using: .utf8) }.flatMap { try? JSONSerialization.jsonObject(with: $0) } as? [String: Any]
            if obj?["outcome"] as? String == "recovered" {
                self.gapRetries[itemId] = .recovered
            } else {
                self.gapRetries[itemId] = .failed(ZeroKitChatTimeline.rereadWords(json == nil ? nil : (obj?["reason"] as? String ?? "")))
            }
            self.requestRender(immediateWake: true)
        }
    }

    /// Reads the next part of a body held by reference, from where what is read of it ends; `whole`: on to its end (a
    /// body drawn at once, a plan's document). Tracked like an item's read: Loading while it is in flight, Retry after
    /// it failed. A read in flight is left to itself; a row reads at most `contentRowLimit` of a body.
    private func readContent(_ ref: ZeroKitChatTimeline.ContentRef, whole: Bool) {
        let id = ZeroKitChatTimeline.contentReadId(ref)
        let loaded = timeline.loadedContent[ref.key]
        let offset = loaded?.bytes ?? 0
        guard !timeline.loadingItemIds.contains(id), loaded?.eof != true, offset < ZeroKitChatTimeline.contentRowLimit else { return }
        let reader: ContentReader = contentReader ?? { [weak self] ref, offset, maxBytes in
            guard let session = self?.session else { throw ChatSendError(code: "no_session", message: "") }
            let r = try await session.readContent(id: ref.id, version: ref.version, size: ref.size, offset: offset, maxBytes: maxBytes)
            return (r.data, r.nextOffset, r.eof)
        }
        let chunk = ZeroKitChatTimeline.contentChunkBytes
        let maxBytes = ref.size > offset ? min(chunk, ref.size - offset) : chunk
        let read = timeline.beginRead([id])
        Task { @MainActor [weak self] in
            var failed = false
            do {
                let r = try await reader(ref, offset, maxBytes)
                self?.timeline.storeContent(ref, offset: offset, data: r.data, nextOffset: r.nextOffset, eof: r.eof)
            } catch {
                failed = true
            }
            guard let self else { return }
            self.timeline.endRead(read, failed: failed)
            self.requestRender(immediateWake: true)
            if whole && !failed { self.readContent(ref, whole: true) }
        }
    }

    /// A drawn card asks for the body it shows: its first part when none is read, the next as the reader reaches the
    /// end of what is read (`atEnd`), all of it for a body drawn at once (`whole`). After a failed read it waits for Retry.
    private func wantContent(_ ref: ZeroKitChatTimeline.ContentRef, whole: Bool, atEnd: Bool) {
        let id = ZeroKitChatTimeline.contentReadId(ref)
        guard !timeline.loadingItemIds.contains(id), !timeline.failedLoadIds.contains(id), !contentReadsAsked.contains(ref.key) else { return }
        if let loaded = timeline.loadedContent[ref.key] {
            guard !loaded.eof, whole || atEnd, loaded.bytes < ZeroKitChatTimeline.contentRowLimit else { return }
        }
        // Begun after the frame: a read changes the rows being drawn.
        contentReadsAsked.insert(ref.key)
        Task { @MainActor [weak self] in
            self?.contentReadsAsked.remove(ref.key)
            self?.readContent(ref, whole: whole)
        }
    }

    /// A view as far as its body held by reference is read: a body's rows and facts, and its copy once it is whole;
    /// a plan's copy once its document is read. Any other view as it is.
    private func resolvedView(_ view: ZeroKitChatTimeline.ToolView) -> ZeroKitChatTimeline.ToolView {
        guard let body = view.content else { return view }
        let loaded = timeline.loadedContent[body.content.key]
        let key = "\(view.kind)#\(body.content.key)#\(loaded?.bytes ?? 0)#\(loaded?.eof == true)#\(view.line ?? 1)"
        if let v = contentViewCache[key] { return v }
        var v = view
        if view.kind == .content {
            v.rows = ZeroKitChatTimeline.contentRows(loaded, preview: body.preview, startLine: view.line)
            v.count = ZeroKitChatTimeline.contentFacts(loaded, size: body.content.size)
        }
        if let loaded, loaded.eof { v.copyText = loaded.text }
        if contentViewCache.count > 64 { contentViewCache.removeAll(keepingCapacity: true) }
        contentViewCache[key] = v
        return v
    }

    /// A plan's document: its Markdown as carried, else as read of its reference once it is read whole.
    private func planBlocks(_ view: ZeroKitChatTimeline.ToolView, _ tc: ZeroKitChatTimeline.ToolCallData?) -> [ZeroKitMarkdown.Block] {
        guard let body = view.content else {
            guard let md = view.markdown else { return tc?.planBlocks ?? [] }
            let key = "\(md.count)#\(md.hashValue)"
            if let b = markdownBlocksCache[key] { return b }
            let b = ZeroKitMarkdown.parse(md, allowHerdr: true)
            if markdownBlocksCache.count > 32 { markdownBlocksCache.removeAll(keepingCapacity: true) }
            markdownBlocksCache[key] = b
            return b
        }
        guard let loaded = timeline.loadedContent[body.content.key], loaded.eof else { return [] }
        let key = "\(body.content.key)#\(loaded.bytes)"
        if let b = contentBlocksCache[key] { return b }
        let b = ZeroKitMarkdown.parse(loaded.text, allowHerdr: true)
        if contentBlocksCache.count > 32 { contentBlocksCache.removeAll(keepingCapacity: true) }
        contentBlocksCache[key] = b
        return b
    }

    /// A diff as far as its text held by reference is read: its preview's rows until it is read whole, then the
    /// whole diff's.
    private func resolvedDiff(_ df: ZeroKitChatTimeline.DiffFileEntry) -> ZeroKitChatTimeline.DiffFileEntry {
        guard let body = df.content, let loaded = timeline.loadedContent[body.content.key], loaded.eof else { return df }
        let key = "\(body.content.key)#\(loaded.bytes)#\(df.op)"
        if let d = resolvedDiffCache[key] { return d }
        let d = ZeroKitChatTimeline.DiffFileEntry(path: df.path, op: df.op, added: df.added, removed: df.removed,
                                                  diffLines: loaded.text.components(separatedBy: "\n"), moveTo: df.moveTo,
                                                  rows: ZeroKitChatTimeline.diffRows(loaded.text, op: df.op), content: body)
        if resolvedDiffCache.count > 32 { resolvedDiffCache.removeAll(keepingCapacity: true) }
        resolvedDiffCache[key] = d
        return d
    }

    /// The tail line under a diff held by reference while it is not read whole.
    private func diffTailH(_ df: ZeroKitChatTimeline.DiffFileEntry) -> Float {
        guard let body = df.content, timeline.contentTail(body.content) != nil else { return 0 }
        return readWaitLineH + 2
    }

    /// A message's blocks as selecting them copies: a body held by reference as the lines its card shows.
    private func selectableBlocks(_ blocks: [ZeroKitMarkdown.Block]) -> [ZeroKitMarkdown.Block] {
        blocks.map { b in
            guard case .referenced(let body) = b else { return b }
            let rows = resolvedView(Self.messageContentView(body)).rows.filter(\.isSelectable)
            return .codeBlock(language: nil, lines: rows.map(\.text), isClosed: true)
        }
    }

    /// A message's text or pasted block held by reference, as a card of its own.
    private static func messageContentView(_ body: ZeroKitChatTimeline.ContentBody) -> ZeroKitChatTimeline.ToolView {
        ZeroKitChatTimeline.ToolView(kind: .content, rows: [], content: body)
    }

    private func loadTurnChangesNeeds(turnId: String, filePath: String? = nil, retryAllOpenFiles: Bool = false) {
        guard let row = cachedRows.first(where: { $0.id == "changes:\(turnId)" }),
              case .turnChanges(let chg) = row.entry.kind else { return }

        if filePath == nil || retryAllOpenFiles {
            readOnOpen(chg.editWorkRunIds, runs: true)
        }

        let targetFiles: [ZeroKitChatTimeline.TurnChangesFile]
        if let filePath {
            targetFiles = chg.files.filter { $0.path == filePath }
        } else if retryAllOpenFiles {
            targetFiles = openTurnChangeFiles(chg)
        } else {
            targetFiles = []
        }

        var headIds: [String] = []
        var seen: Set<String> = []
        for f in targetFiles {
            for p in f.parts where !seen.contains(p.itemId) {
                if let item = timeline.itemsById[p.itemId] {
                    if isHeadItem(item) {
                        seen.insert(p.itemId)
                        headIds.append(p.itemId)
                    }
                } else {
                    seen.insert(p.itemId)
                    headIds.append(p.itemId)
                }
            }
        }
        readOnOpen(headIds)
    }

    func openLink(_ raw: String, line: Int? = nil) {
        guard let model else { return }
        let pane = model.catalog.catalog(machineId)?.pane(paneId)
        let source = LinkSource(machineId: machineId, workspaceId: pane?.workspaceId,
                                terminalId: pane?.terminalId, conversationId: session?.conversationId)
        Task { @MainActor in
            await model.openLink(raw, from: source, line: line)
        }
    }

    // MARK: - Touch

    // MARK: Externally driven offset

    /// On touch a scroll view in the host owns the conversation's vertical offset and its motion (the finger,
    /// deceleration, rubber band, scroll to the top): `setExternalOffset` gives the controller every offset it shows,
    /// past an end too, and the controller runs no scroll physics of its own. It still lays out; when a layout moves
    /// the content under the reader (rows measured or loaded above the view, a row opened or closed, the end held
    /// while following), it moves its offset with the content, and the host takes that move and the content's height
    /// (`takeExternalScrollChange`) and applies both to its scroll view.
    public var isOffsetExternal: Bool { inputIdiom == .touch }

    /// The host's scroll view moves (a finger on it, decelerating, bouncing back or animating). When it comes to rest
    /// the reading position is saved, and while following, off the end (short of it, or past it where the reader
    /// stopped a settle), it is sent on to the end.
    public var isExternalScrollMoving = false {
        didSet {
            guard oldValue, !isExternalScrollMoving else { return }
            if isAutoFollow && abs(scroll.offset - scroll.maxOffset) > 0.5 { externalTarget = scroll.maxOffset }
            scheduleSaveReadingPosition()
            requestRender(immediateWake: true)
        }
    }

    /// What the host's scroll view is to do: show `offset` (it moved by `shift` with the content since the host last
    /// set or took it), with a content of `contentHeight`, end its own motion there (`stopsMotion`), and then go to
    /// `animateTo` by its own animation.
    public struct ExternalScrollChange: Equatable, Sendable {
        public let contentHeight: Float
        public let offset: Float
        public let shift: Float
        public let stopsMotion: Bool
        public let animateTo: Float?
    }

    /// The offset the host's scroll view showed when it last set or took it.
    private var externalOffset: Float = 0
    /// The content's height the host last took (-1: none yet).
    private var externalContentHeight: Float = -1
    /// Where the host's scroll view is to go by its own animation (the Latest pill, or the end while following).
    var externalTarget: Float?
    /// The host's scroll view is to end its motion (a deceleration, a bounce, an animation) where it is: a find step
    /// shows its match, and a motion running on would carry the match away.
    private var externalStopsMotion = false
    /// The end (`scroll.maxOffset`) before the last layout: how far the end moved, for `holdBottom`.
    private var endBeforeLayout: Float = 0
    /// The bottom inset the last layout had: following, the end stays on screen as it changes (the keyboard moving).
    private var insetBottomAtLayout: Float = 0

    /// The host's scroll view shows `y`. A move the controller has made since the host last took one and the host
    /// has not applied yet stays on top of it. `byUser`: the finger or the system's motion moved it (not the host
    /// applying a change): scrolling toward the start, short of the end, leaves following the latest message;
    /// toward the end, within 8 pt of it, follows it again.
    public func setExternalOffset(_ y: Float, byUser: Bool) {
        let moved = y - externalOffset
        guard moved != 0 else { return }
        let pending = scroll.offset - externalOffset
        externalOffset = y
        scroll.offset = y + pending
        if byUser {
            stopEndRise()
            if moved < 0 && scroll.offset < scroll.maxOffset - 0.5 {
                isAutoFollow = false
            } else if moved > 0 && scroll.offset >= scroll.maxOffset - 8 {
                isAutoFollow = true
            }
            captureScrollAnchor()
            checkLoadEarlier()
            scheduleSaveReadingPosition(coalesceDuringScroll: true)
        }
        requestRender(immediateWake: true)
    }

    /// What the host's scroll view is to do since the host last asked; nil: nothing. Asked after each frame.
    public func takeExternalScrollChange() -> ExternalScrollChange? {
        let shift = scroll.offset - externalOffset
        guard shift != 0 || scroll.contentExtent != externalContentHeight || externalTarget != nil || externalStopsMotion else { return nil }
        let change = ExternalScrollChange(contentHeight: scroll.contentExtent, offset: scroll.offset, shift: shift,
                                          stopsMotion: externalStopsMotion, animateTo: externalTarget)
        externalOffset = scroll.offset
        externalContentHeight = scroll.contentExtent
        externalTarget = nil
        externalStopsMotion = false
        return change
    }

    /// A new host's scroll view starts from nothing: the next `takeExternalScrollChange` reports everything.
    public func resetExternalScroll(to y: Float) {
        externalOffset = y
        externalContentHeight = -1
        externalTarget = nil
        externalStopsMotion = false
    }

    /// The row at `y` on screen and its top on screen (nil: nothing laid out).
    public func rowOnScreen(atY y: Float) -> (id: String, top: Float)? {
        guard !cachedRows.isEmpty, rowTopY.count == cachedRows.count else { return nil }
        let i = firstRowIndexIntersecting(docY: scroll.offset + y)
        return (cachedRows[i].id, rowTopY[i] - scroll.offset)
    }

    /// Row `id`'s top on screen (nil: not laid out).
    public func screenTop(ofRow id: String) -> Float? {
        guard rowTopY.count == cachedRows.count, let i = cachedRows.firstIndex(where: { $0.id == id }) else { return nil }
        return rowTopY[i] - scroll.offset
    }

    /// The host's scroll view over a sideways zone (a wide code block, table or formula) shows `x`, or the one over a
    /// box that scrolls inside the conversation shows `y`.
    public func setExternalZoneOffset(_ id: String, x: Float) {
        guard horizontalOffsets[id] != x else { return }
        horizontalOffsets[id] = x
        requestRender(immediateWake: true)
    }

    public func setExternalBoxOffset(_ id: String, y: Float) {
        guard nestedVerticalOffsets[id] != y else { return }
        nestedVerticalOffsets[id] = y
        requestRender(immediateWake: true)
    }

    /// A sideways zone of `maxOffset` drawn at `rect`.
    func registerHorizontalZone(_ ctx: RenderContext, _ id: String, rect: CGRect, maxOffset: Float) {
        horizontalMaxOffsets[id] = maxOffset
        horizontalZoneRects[id] = rect
        ctx.registerScrollZone(id: id, rectPt: rect, isHorizontal: true)
    }

    /// The sideways zones drawn in the last frame: where, and how far each scrolls.
    public var horizontalZones: [(id: String, rect: CGRect, maxOffset: Float)] {
        horizontalZoneRects.map { ($0.key, $0.value, horizontalMaxOffsets[$0.key] ?? 0) }
    }

    /// A sideways zone's offset to draw: within the ends, but on touch where the host's scroll view has it (past an
    /// end while it rubber-bands).
    func horizontalDrawOffset(_ id: String, maxOffset: Float) -> Float {
        let stored = horizontalOffsets[id] ?? 0
        return isOffsetExternal ? stored : min(maxOffset, stored)
    }

    /// A box's offset to draw: within its ends, but on touch where the host's scroll view has it.
    func nestedDrawOffset(_ id: String, maxOffset: Float) -> Float {
        if isOffsetExternal { return nestedVerticalOffsets[id] ?? 0 }
        let cur = max(0, min(maxOffset, nestedVerticalOffsets[id] ?? 0))
        nestedVerticalOffsets[id] = cur
        return cur
    }

    public func setPointerLocationForTesting(_ pt: CGPoint?) {
        lastPointerPt = pt
    }

    public func horizontalScrollOffset(for zoneID: String) -> Float {
        horizontalOffsets[zoneID] ?? 0
    }

    func clampScrollOverscroll() {
        if !lastScrollWasPrecise {
            scroll.velocity = max(-2200, min(2200, scroll.velocity))
            if scroll.offset <= 0 {
                scroll.offset = 0
                if scroll.velocity < 0 { scroll.velocity = 0 }
            }
            if scroll.offset >= scroll.maxOffset {
                scroll.offset = scroll.maxOffset
                if scroll.velocity > 0 { scroll.velocity = 0 }
            }
        } else {
            let maxElastic: Float = 44
            if scroll.offset < -maxElastic {
                scroll.offset = -maxElastic
                if scroll.velocity < 0 { scroll.velocity = 0 }
            } else if scroll.offset > scroll.maxOffset + maxElastic {
                scroll.offset = scroll.maxOffset + maxElastic
                if scroll.velocity > 0 { scroll.velocity = 0 }
            }
        }
    }

    public func handleHorizontalScroll(
        zoneID: String,
        deltaX: Float,
        isPrecise: Bool,
        began: Bool,
        ended: Bool,
        isMomentum: Bool,
        cancelled: Bool,
        viewportPt: CGSize
    ) {
        hideHoverTip()
        guard !cancelled else { return }
        let maxX = horizontalMaxOffsets[zoneID] ?? 0
        guard maxX > 1 else { return }
        let cur = horizontalOffsets[zoneID] ?? 0
        let next = max(0, min(maxX, cur + deltaX))
        if abs(next - cur) > 0.1 {
            horizontalOffsets[zoneID] = next
            requestRender()
        }
    }

    func checkLoadEarlier() {
        if timeline.header.hasMore && !timeline.isLoadingEarlier && scroll.offset < 220 {
            session?.loadEarlier()
        }
    }

    /// What the pointer shows where it is: an I-beam over selectable text, a hand over something clickable.
    func pointerKind(for hoveredID: String?, pointPt: CGPoint) -> ZeroKitPointerKind {
        if isDraggingScrollbar { return .plain }
        if isSelectingText { return .text }
        if let hoveredID, interactiveHitIds.contains(hoveredID) { return .link }
        if selectableTextZones.contains(where: { $0.contains(pointPt) }) { return .text }
        return .plain
    }

    /// The pictures of the conversation a viewer pages through, in the conversation's order: the images of the
    /// messages (loaded or not) and of opened tool calls, and the Mermaid diagrams with their drawn preview.
    func mediaEntries() -> [ZeroKitMediaEntry] {
        var entries: [ZeroKitMediaEntry] = []
        let isDark = theme.appearance != .light
        for row in cachedRows {
            let entry = row.entry
            switch entry.kind {
            case .userMessage(let blocks, _, _, _, _), .assistantMessage(let blocks, _, _, _, _):
                for (bIdx, b) in blocks.enumerated() {
                    switch b {
                    case .image(let source, let alt):
                        if case .remoteURL = source { continue }
                        entries.append(ZeroKitMediaEntry(id: "img:\(entry.id):\(bIdx)", title: alt, kind: .image(source)))
                    case .pathTiles(let tiles):
                        for (i, t) in tiles.enumerated() where !t.isVideo {
                            entries.append(ZeroKitMediaEntry(id: "img:\(entry.id):\(bIdx):\(i)", title: t.title, kind: .image(Self.pathTileSource(t))))
                        }
                    case .mermaid(let source):
                        let mmdState = ZeroKitRichBlockRasterizer.shared.mermaidState(
                            source: source, isDark: isDark, maxWidthPt: max(200, lastLayoutWidth - 24), onReady: {}
                        )
                        var preview: ZeroKitRasterAsset?
                        if case .ready(let asset) = mmdState {
                            preview = asset
                        }
                        entries.append(ZeroKitMediaEntry(id: "mmd-zoom:\(entry.id):\(bIdx)", title: "Mermaid Diagram",
                                                         kind: .mermaid(source: source, preview: preview, isDark: isDark)))
                    default:
                        break
                    }
                }
            case .toolCall(let tc):
                guard row.isExpanded else { continue }
                for (imgIdx, source) in tc.images.enumerated() {
                    if case .remoteURL = source { continue }
                    entries.append(ZeroKitMediaEntry(id: "tool-img:\(entry.id):\(imgIdx)", title: "", kind: .image(source)))
                }
            default:
                break
            }
        }
        return entries
    }

    /// The Mac's viewer's items: the pictures that can be shown now (the loaded images, the diagrams).
    private func collectMediaModalItems() -> [ZeroKitMediaModalItem] {
        mediaEntries().compactMap { e in
            switch e.kind {
            case .image(let source):
                guard case .ready(let asset) = imageState(source, onReady: {}) else { return nil }
                return .image(id: e.id, asset: asset, title: e.title.isEmpty ? asset.suggestedName : e.title)
            case .mermaid(let source, let preview, let isDark):
                return .mermaid(id: e.id, source: source, previewAsset: preview, isDark: isDark, title: e.title)
            }
        }
    }

    /// An image's load (`ZeroKitImageStore`), started if none ran; `onReady` once a running load ends, which also
    /// lays the conversation out again with the image.
    public func imageState(_ source: ZeroKitMarkdown.ImageSource, onReady: @escaping () -> Void) -> ZeroKitImageStore.State {
        ZeroKitImageStore.shared.state(for: source, machineId: machineId, paneId: paneId, session: session, model: model) { [weak self] in
            self?.notifyAsyncAssetResolved()
            onReady()
        }
    }

    /// Loads an image that failed to load again.
    public func retryImage(_ source: ZeroKitMarkdown.ImageSource, onReady: @escaping () -> Void) -> ZeroKitImageStore.State {
        ZeroKitImageStore.shared.forgetFailure(of: source, machineId: machineId, conversationId: session?.conversationId)
        return imageState(source, onReady: onReady)
    }

    /// A picture tapped: the touch viewer gets every picture of the conversation (`onPresentMedia`), the Mac's
    /// those that can be shown now.
    public func openMediaModal(hitId: String) {
        if let onPresentMedia {
            let entries = mediaEntries()
            guard !entries.isEmpty else { return }
            onPresentMedia(entries, entries.firstIndex(where: { $0.id == hitId }) ?? 0)
            return
        }
        let items = collectMediaModalItems()
        guard !items.isEmpty else { return }
        let idx = items.firstIndex(where: { $0.id == hitId }) ?? 0
        onPresentMediaModal?(items, idx)
    }

    public func canCopyReadOnlySelection() -> Bool {
        textSelection.hasSelection
    }

    @discardableResult
    public func copySelectionAsPlainText() -> Bool {
        guard textSelection.hasSelection else { return false }
        let txt = textSelection.selectedText { [weak self] idx in
            self?.rowSelectionText(at: idx)?.text
        }
        guard !txt.isEmpty else { return false }
        YahuiPasteboard.copy(txt)
        return true
    }

    /// Settings › Chat › copy as Markdown: what Copy puts first.
    var copiesMarkdown: Bool { model?.preferences.copyMarkdown ?? true }

    /// The copy shortcut: the selection in the format the selection's presses so far give (`ZeroKitCopyCycle`), and
    /// from the second press the pill that says which.
    @discardableResult
    public func copyReadOnlySelection() -> Bool {
        guard textSelection.hasSelection else { return false }
        let press = copyCycle.press(preferMarkdown: copiesMarkdown)
        guard copySelection(markdown: press.markdown) else { return false }
        if press.announce { announceCopy(markdown: press.markdown) }
        return true
    }

    /// Copy: the selection as Markdown or as plain text, with its Markdown as HTML beside it for editors that keep
    /// formatting (`ZeroKitRichCopy`).
    @discardableResult
    func copySelection(markdown useMarkdown: Bool) -> Bool {
        guard textSelection.hasSelection,
              let a = textSelection.anchor,
              let h = textSelection.head else { return false }
        let lo = min(a, h)
        let hi = max(a, h)
        var pieces: [String] = []
        for bIdx in lo.blockIndex...hi.blockIndex {
            guard let selText = rowSelectionText(at: bIdx) else { continue }
            let plain = selText.text as NSString
            let s = (bIdx == lo.blockIndex) ? max(0, min(plain.length, lo.utf16Offset)) : 0
            let e = (bIdx == hi.blockIndex) ? max(0, min(plain.length, hi.utf16Offset)) : plain.length
            guard e > s else { continue }
            pieces.append(selText.markdown(in: NSRange(location: s, length: e - s), beyondRow: lo.blockIndex != hi.blockIndex))
        }
        let markdown = pieces.joined(separator: "\n\n")
        let text: String
        if useMarkdown && !markdown.isEmpty {
            text = markdown
        } else {
            text = textSelection.selectedText { [weak self] idx in self?.rowSelectionText(at: idx)?.text }
        }
        guard !text.isEmpty else { return false }
        if markdown.isEmpty {
            YahuiPasteboard.copy(text)
        } else {
            YahuiPasteboard.copy(text, html: ZeroKitRichCopy.html(fromMarkdown: markdown))
        }
        return true
    }

    public func updateSearchQuery(_ query: String, jumpToFirst: Bool = true) {
        searchQuery = query
        textSelection.searchQuery = query
        let trimmed = query
        guard !trimmed.isEmpty else {
            searchMatches = []
            currentSearchMatchIndex = 0
            onSearchStateChanged?(0, 0)
            requestRender(immediateWake: true)
            return
        }

        let rows = cachedRows.isEmpty ? timeline.visibleRows() : cachedRows
        var matches: [SearchMatch] = []
        for row in rows {
            let plain = cachedEntryMeta(row.entry).plain
            guard !plain.isEmpty else { continue }
            let ns = plain as NSString
            var range = NSRange(location: 0, length: ns.length)
            var occ = 0
            while range.length > 0 {
                let found = ns.range(of: trimmed, options: [.caseInsensitive], range: range)
                if found.location == NSNotFound { break }
                matches.append(SearchMatch(rowId: row.id, occurrenceInRow: occ))
                occ += 1
                let nextLoc = found.location + max(1, found.length)
                range = NSRange(location: nextLoc, length: max(0, ns.length - nextLoc))
            }
        }
        searchMatches = matches
        if matches.isEmpty {
            currentSearchMatchIndex = 0
            onSearchStateChanged?(0, 0)
        } else {
            if jumpToFirst {
                currentSearchMatchIndex = 0
                revealCurrentSearchMatch(immediate: false)
            } else {
                currentSearchMatchIndex = min(currentSearchMatchIndex, matches.count - 1)
            }
            onSearchStateChanged?(currentSearchMatchIndex + 1, matches.count)
        }
        requestRender(immediateWake: true)
    }

    /// The next or previous match (they wrap), shown. On touch the host's scroll view ends its motion first: a
    /// deceleration running on from the match would carry it off the screen.
    public func stepSearchMatch(delta: Int) {
        guard !searchMatches.isEmpty else { return }
        currentSearchMatchIndex = (currentSearchMatchIndex + delta + searchMatches.count * 4) % searchMatches.count
        if isOffsetExternal { externalStopsMotion = true }
        revealCurrentSearchMatch(immediate: true)
        onSearchStateChanged?(currentSearchMatchIndex + 1, searchMatches.count)
        requestRender(immediateWake: true)
    }

    /// Typing moves to the first match with an animation; a step, and touch (whose scroll view owns its motion),
    /// without.
    private func revealCurrentSearchMatch(immediate: Bool) {
        revealSearchMatch(animated: !immediate && !isOffsetExternal)
    }

    /// Brings the current match into the reading band (`searchReadingBand`) when it is not in it: a quarter down
    /// the band. A match on a drawn line goes by its line. One whose line is not drawn (its row off screen, or a
    /// long row's part off screen) goes by where its text is in its row's text, as a share of the row's height,
    /// and again, by its line once drawn, in the next frames (`pendingSearchReveal`: how many more). On touch an
    /// animated move is the host scroll view's own.
    public func revealSearchMatch(animated: Bool) {
        revealSearchMatch(animated: animated, passesLeft: 2)
    }

    private func revealSearchMatch(animated: Bool, passesLeft: Int) {
        guard currentSearchMatchIndex >= 0 && currentSearchMatchIndex < searchMatches.count else { return }
        let target = searchMatches[currentSearchMatchIndex]
        let span: (top: Float, bottom: Float)
        if let line = drawnSearchOccurrence(target) {
            span = (Float(line.minY) + lastDrawnScrollOffset, Float(line.maxY) + lastDrawnScrollOffset)
            pendingSearchReveal = 0
        } else {
            guard let idx = cachedRows.firstIndex(where: { $0.id == target.rowId }), idx < rowTopY.count else { return }
            let top = rowTopY[idx]
            let height = idx + 1 < rowTopY.count ? rowTopY[idx + 1] - top : max(0, rowAnimById[target.rowId]?.animatedHeight ?? 40)
            let y = top + height * searchMatchShare(target, in: cachedRows[idx].entry)
            span = (max(top, y - 20), y + 20)
            pendingSearchReveal = animated ? 0 : passesLeft
        }
        let band = searchReadingBand
        let cur = scroll.offset
        guard span.top < cur + band.top || span.bottom > cur + band.bottom else { return }
        isAutoFollow = false
        anchoredRowID = nil
        let desired = max(0, min(scroll.maxOffset, span.top - band.top - (band.bottom - band.top) * 0.25))
        if !animated {
            scroll.snapTo(desired)
        } else if isOffsetExternal {
            externalTarget = desired
        } else {
            scroll.animateTo(desired)
        }
        scheduleSaveReadingPosition()
        requestRender(immediateWake: true)
    }

    /// The part of the view the conversation is read in (viewport points from its top): below what lies over the
    /// top (bars, the banner) and above what lies over the bottom (the message box or the find bar, the keyboard).
    /// Notes, after a frame drew the current match, whether it is whole between what lies over the top and over the
    /// bottom; at the first frame of a change of that band (the keyboard coming or going, the screen turning), whether
    /// it was before the change.
    private func noteSearchBand() {
        let top = contentInsetTop + bannerSpaceAtLayout, bottom = lastViewportH - contentInsetBottom
        let band = SIMD3<Float>(top, bottom, Float(lastLayoutWidth))
        if let last = lastSearchBand, last != band, searchMatchInBandBeforeChange == nil {
            searchMatchInBandBeforeChange = searchMatchInBand
        }
        lastSearchBand = band
        searchMatchInBand = drawnSearchMatchRect.map { Float($0.minY) >= top - 1 && Float($0.maxY) <= bottom + 1 } ?? false
    }

    /// The band the chat is read in has come to rest after a change (the keyboard came or went, the screen turned):
    /// the current match is brought back into it only if it was in it before the change. A reader who had scrolled
    /// away from it stays where they are.
    public func searchBandSettled(animated: Bool = true) {
        defer { searchMatchInBandBeforeChange = nil }
        guard searchMatchInBandBeforeChange == true else { return }
        revealSearchMatch(animated: animated)
    }

    /// The reader moved the chat by hand: where the match was before a change of the band no longer counts (a band
    /// change that has not settled yet, or one whose end was never told, does not bring it back after that).
    public func searchReaderScrolled() { searchMatchInBandBeforeChange = nil }

    /// The band the current match is brought into: below what lies over the top, above what lies over the bottom and
    /// the Latest pill there (`drawLatestPillIfNeeded`: 28 tall, 10 above the bottom), which a find away from the end
    /// shows.
    private var searchReadingBand: (top: Float, bottom: Float) {
        let top = contentInsetTop + bannerSpaceAtLayout + 12
        return (top, max(top + 40, lastViewportH - contentInsetBottom - liveSpaceAtLayout - 28 - 10 - 8))
    }

    /// How far into its row's text `match` is (0 at its start, 1 at its end).
    private func searchMatchShare(_ match: SearchMatch, in entry: ZeroKitChatTimeline.Entry) -> Float {
        let ns = cachedEntryMeta(entry).plain as NSString
        guard ns.length > 0 else { return 0 }
        var range = NSRange(location: 0, length: ns.length)
        var occ = 0
        while range.length > 0 {
            let found = ns.range(of: searchQuery, options: [.caseInsensitive], range: range)
            if found.location == NSNotFound { break }
            if occ == match.occurrenceInRow { return Float(found.location) / Float(ns.length) }
            occ += 1
            let nextLoc = found.location + max(1, found.length)
            range = NSRange(location: nextLoc, length: max(0, ns.length - nextLoc))
        }
        return 0
    }

    /// The query's occurrences on the lines of `rowId` the last frame drew, in order.
    private func drawnSearchOccurrences(inRow rowId: String) -> [(line: SelectableLine, range: NSRange)] {
        var out: [(line: SelectableLine, range: NSRange)] = []
        guard !searchQuery.isEmpty else { return out }
        for line in textSelection.lines where line.blockID == rowId {
            let ns = line.text as NSString
            var range = NSRange(location: 0, length: ns.length)
            while range.length > 0 {
                let found = ns.range(of: searchQuery, options: [.caseInsensitive], range: range)
                if found.location == NSNotFound { break }
                out.append((line, found))
                let nextLoc = found.location + max(1, found.length)
                range = NSRange(location: nextLoc, length: max(0, ns.length - nextLoc))
            }
        }
        return out
    }

    /// The line `match` is drawn on (viewport points; the row's last drawn occurrence when its text has more than
    /// its drawn lines show, as the highlight takes it); nil: its row is not drawn.
    private func drawnSearchOccurrence(_ match: SearchMatch) -> CGRect? {
        let found = drawnSearchOccurrences(inRow: match.rowId)
        guard !found.isEmpty else { return nil }
        return found[min(match.occurrenceInRow, found.count - 1)].line.rectPt
    }

#if os(macOS)
    lazy var menuTarget = ZeroKitChatMenuTarget(controller: self)
    /// The key monitor that hides a link's label (`watchKeysForHoverTip`), while one waits or shows.
    var hoverTipKeyMonitor: Any?
#endif
    /// The label of the link the pointer rests on (`ZeroKitChatController+HoverTip`), from the pointer coming onto it.
    var hoverTip: ZeroKitHoverTip?
    /// The label as the last frame drew it: its text and frame; nil: none drawn.
    var drawnHoverTip: (text: String, rectPt: CGRect)?
    var hoverTipWake: DispatchWorkItem?
    /// Whether a link's file is in its workspace's Changes (a file link's Show Changes); nil: the model answers.
    var linkHasChange: (@MainActor (String) async -> Bool)?

    // MARK: - Layout & Scroll Anchor

    /// The column's text width at most: the Message width's measure at the chat zoom, less the gutters (nil: Full).
    /// The touch message box is as wide at most, centred under it.
    public var columnTextMaxWidth: CGFloat? {
        let zoom = CGFloat(max(70, min(200, zoomPercent))) / 100.0
        return ChatColumn.maxWidth(messageWidth).map { $0 * zoom - 2 * DesignTokens.Spacing.chatContentGutter }
    }

    private func columnRect(in vpRect: CGRect) -> CGRect {
        let gutter = DesignTokens.Spacing.chatContentGutter
        let innerW = max(180, min(vpRect.width - 2 * gutter, columnTextMaxWidth ?? .infinity))
        let x = vpRect.minX + (vpRect.width - innerW) * 0.5
        return CGRect(x: x, y: vpRect.minY, width: innerW, height: vpRect.height)
    }

    private func firstRowIndexIntersecting(docY targetY: Float) -> Int {
        guard !cachedRows.isEmpty, rowTopY.count == cachedRows.count else { return 0 }
        var lo = 0
        var hi = cachedRows.count - 1
        while lo < hi {
            let mid = (lo + hi) / 2
            let h = mid < rowHeights.count ? rowHeights[mid] : 40
            if rowTopY[mid] + h < targetY {
                lo = mid + 1
            } else {
                hi = mid
            }
        }
        return lo
    }

    public func captureScrollAnchor() {
        guard !isAutoFollow, !cachedRows.isEmpty, rowTopY.count == cachedRows.count else {
            anchoredRowID = nil
            return
        }
        let cur = scroll.offset
        let i = firstRowIndexIntersecting(docY: cur + 4)
        let top = rowTopY[i]
        let h = i < rowHeights.count ? rowHeights[i] : max(0, rowAnimById[cachedRows[i].id]?.animatedHeight ?? 40)
        if top + h >= cur + 4 {
            anchoredRowID = cachedRows[i].id
            anchoredRowScreenY = top - cur
        } else {
            anchoredRowID = cachedRows[cachedRows.count - 1].id
            anchoredRowScreenY = rowTopY[cachedRows.count - 1] - cur
        }
    }

    private func rowIdFromBlockKey(_ key: String, strippingPrefix prefix: String? = nil) -> String {
        var trimmed = key
        if let prefix, trimmed.hasPrefix(prefix) {
            trimmed = String(trimmed.dropFirst(prefix.count))
        }
        if let lastColon = trimmed.lastIndex(of: ":") {
            return String(trimmed[..<lastColon])
        }
        return trimmed
    }

    /// A row opened or closed by a click, whichever row it is. With the view at the end it keeps following: the end
    /// stays over the message box, and the row's head and what is above it move by the growth or the shrink, an
    /// opening one until its head reaches the readable band's top (`holdOpeningHead`). Away from the end the head
    /// holds, and an opening row near the message box brings its bottom into view (`openingReveal`).
    private func pinRowForToggle(_ rowID: String, collapsing: Bool) {
        let following = isAutoFollow || (rowsAtRest && scroll.maxOffset - scroll.offset <= 1)
        isAutoFollow = following
        toggleMayRestoreAutoFollow = !following
        openingRowID = collapsing ? nil : rowID
        openingHeadLimit = nil
        if let idx = cachedRows.firstIndex(where: { $0.id == rowID }), idx < rowTopY.count {
            anchoredRowID = rowID
            anchoredRowScreenY = rowTopY[idx] - scroll.offset
            if following && !collapsing { openingHeadLimit = min(readableBand.top, anchoredRowScreenY) }
        } else {
            captureScrollAnchor()
        }
    }

    /// While a row opened at the end grows, the end is held only as far as the row's head stays at or below its limit
    /// (`openingHeadLimit`): there the head stops, following goes off, and the rest of the row and the rows after it
    /// go under the message box. The reader's place is now the opened row.
    private func holdOpeningHead() {
        guard let limit = openingHeadLimit, let id = openingRowID, endRise == nil, !readerMovesView,
              rowTopY.count == cachedRows.count, let i = cachedRows.firstIndex(where: { $0.id == id }),
              rowTopY[i] - scroll.offset < limit - 0.01 else { return }
        isAutoFollow = false
        toggleMayRestoreAutoFollow = true
        scroll.snapTo(max(0, rowTopY[i] - limit))
        anchoredRowID = id
        anchoredRowScreenY = rowTopY[i] - scroll.offset
    }

    /// A row closing away from the end (its head held) that brings the content's end up to the view at `desired`: from
    /// there the view follows the end, and the head comes down by the rest of the shrink.
    private func closingReachesEnd(_ desired: Float) -> Bool {
        toggleMayRestoreAutoFollow && openingRowID == nil && !readerMovesView && contentEnd > 0 && desired >= contentEnd - 0.5
    }

    /// The rows are where the last layout put them: no change waits for a layout (a row just opened or closed), and no
    /// row's height is on its way to its measure.
    private var rowsAtRest: Bool {
        timeline.revisionCounter == lastTimelineRev && !animatingRowIds.contains { id in
            rowAnimById[id].map { $0.animatedHeight >= 0 && abs($0.animatedHeight - $0.measuredHeight) > 0.3 } ?? false
        }
    }

    /// A row opened or closed by a click came to rest (laid out, nothing moving, and the read its opening asked for
    /// ended: what that read brings is part of the opening): with the view at the end then (a row opened near the end
    /// and brought into view, or closed there), the chat follows its end again.
    private func settleToggle() {
        guard toggleMayRestoreAutoFollow || openingRowID != nil, animatingRowIds.isEmpty,
              timeline.revisionCounter == lastTimelineRev,
              openingRowID.flatMap({ id in cachedRows.first { $0.id == id } })?.isLoading != true else { return }
        openingRowID = nil
        openingHeadLimit = nil
        guard toggleMayRestoreAutoFollow else { return }
        toggleMayRestoreAutoFollow = false
        if scroll.maxOffset > 0 && scroll.offset >= scroll.maxOffset - 1.0 {
            isAutoFollow = true
        }
    }

    /// The part of the view the rows are read in, from the view's top: under what lies over its top, above the message
    /// box and the live rows over its bottom, by the gaps the content keeps at its start and its end.
    private var readableBand: (top: Float, bottom: Float) {
        (contentInsetTop + 16, scroll.viewportExtent - contentInsetBottom - liveSpaceAtLayout - entryEndGap)
    }

    /// The bottom of row `i` with the indented rows under it (a fold's steps); an indented row alone.
    private func rowGroupBottom(_ i: Int) -> Float {
        var j = i
        if !cachedRows[i].indented {
            while j + 1 < cachedRows.count && cachedRows[j + 1].indented { j += 1 }
        }
        return rowTopY[j] + rowHeights[j]
    }

    /// The opening row (`openingRowID`): its index and the height from its top to its group's bottom (nil: none).
    private func openingSpan() -> (index: Int, height: Float)? {
        guard let id = openingRowID, rowTopY.count == cachedRows.count, rowHeights.count == cachedRows.count,
              let i = cachedRows.firstIndex(where: { $0.id == id }) else { return nil }
        return (i, rowGroupBottom(i) - rowTopY[i])
    }

    /// How much further down the view moves at `desired` (the rows held where they were) in a step of the opening row's
    /// growth from `before`: as far as its bottom passed the readable band's bottom, at most what it grew in the step, and
    /// never so far that its top leaves the band's top. With room below, nothing; at the end, the growth itself, so the
    /// view moves in the same steps and by the same curve as the row. The reader's own scroll keeps the view.
    private func openingReveal(grownFrom before: (index: Int, height: Float)?, desired: Float) -> Float {
        guard let before, !readerMovesView, let now = openingSpan(), now.index == before.index else { return 0 }
        let grew = now.height - before.height
        guard grew > 0 else { return 0 }
        let band = readableBand
        let top = rowTopY[now.index] - desired
        return max(0, min(top + now.height - band.bottom, grew, top - band.top))
    }

    /// The part of the view the rows are read in (`readableBand`), from the view's top.
    func readableBandForTesting() -> (top: Float, bottom: Float) { readableBand }

    /// Row `id` with the indented rows under it (a fold's steps) as the last layout placed them: its top and bottom on
    /// screen (nil: not laid out).
    func rowGroupReadingForTesting(_ id: String) -> (top: Float, bottom: Float)? {
        guard rowTopY.count == cachedRows.count, rowHeights.count == cachedRows.count,
              let i = cachedRows.firstIndex(where: { $0.id == id }) else { return nil }
        return (rowTopY[i] - scroll.offset, rowGroupBottom(i) - scroll.offset)
    }

    private func rowCacheKey(for row: ZeroKitChatTimeline.DisplayRow, widthInt: Int, isDark: Bool) -> RowMeasureKey {
        RowMeasureKey(
            rowID: row.id,
            revision: row.entry.revision,
            contentSignature: row.entry.contentSignature,
            isLoading: row.isLoading,
            widthInt: widthInt,
            zoomPercent: zoomPercent,
            isExpanded: row.isExpanded,
            isDark: isDark,
            mermaidToggleGen: mermaidToggleGen,
            assetGen: assetGeneration,
            stateTag: rowStateTag(row)
        )
    }

    private func isCheapFixedHeightRow(_ row: ZeroKitChatTimeline.DisplayRow) -> Bool {
        switch row.entry.kind {
        case .workRun, .workingStatus:
            return true
        case .statusEvent(let ev):
            return ev.recap == nil && ev.aside == nil && !row.isExpanded
        case .toolCall, .reasoning, .turnChanges:
            return !row.isExpanded
        case .turnStatus(let line):
            return line.details == nil
        case .userMessage, .assistantMessage:
            return false
        }
    }

    /// Moves the offset to `desired` (the anchored row's new place) keeping a running motion: a touch motion moves
    /// with the content, past an end too; otherwise the offset stays within the ends.
    private func shiftScrollPreservingMomentum(to desired: Float) {
        if isOffsetExternal {
            // The host's scroll view takes the same move (`takeExternalScrollChange`), past an end too.
            scroll.offset = desired
            return
        }
        scroll.shiftPreservingMotion(to: desired)
    }

    /// Keeps the end of the content on screen: at once, or, while the host's scroll view moves, by moving the offset
    /// as far as the end moved since the layout before (its motion runs on, as far from the end as it was).
    /// A rise begins where the end was before its rows, in this layout: the new end less the height they add. Rows
    /// above measured again in the same layout (estimates after a long load) move the end too, and are not part of it:
    /// the frame that lays the rows out shows the content as it was, and only the new rows come up. An end that shrank
    /// under the row at the top of the view (the turn's line left) settles: the frame shows that row where it was, and
    /// the view comes down to the new end the same way. Rows as tall or taller in the place of what left, or rows above
    /// the view measured again, move nothing on screen and need no motion. Reduce Motion: the end is held at once.
    /// Content shorter than the view (before the new rows, or after them too) has less offset to move than the rows
    /// add: the rise starts above the content's start, and that part lowers the new rows (`riseDrop`), so they come up
    /// by their height into the space under the last row while the rows above move only as far as the end does.
    /// The working line that left with a settle stays in its place on screen in that frame and leaves with the settle
    /// (`leavingLine`); without a settle (Reduce Motion, nothing to move) it goes with the layout, and the frame that
    /// lays the rows out shows them at the new end.
    private func holdBottom() {
        let ref = settleRef
        settleRef = nil
        let departing = departingLine
        departingLine = nil
        let end = contentEnd
        if endRise == nil && !reducesEndMotion {
            if !risingRowIds.isEmpty && rowTopY.count == cachedRows.count && rowHeights.count == cachedRows.count {
                var added: Float = 0
                var first: String?
                for (i, row) in cachedRows.enumerated() where risingRowIds.contains(row.id) {
                    let rowEnd = rowTopY[i] + rowHeights[i]
                    added += rowEnd - (i > 0 ? rowTopY[i - 1] + rowHeights[i - 1] : rowTopY[i])
                    if first == nil { first = row.id }
                }
                if added > 0.5 {
                    endRise = ZeroKitEndRise(from: end - added, to: end)
                    riseRowsFrom = first
                }
            } else if let ref, !readerMovesView, rowTopY.count == cachedRows.count,
                      let i = cachedRows.firstIndex(where: { $0.id == ref.id }) {
                let from = rowTopY[i] - ref.screenY
                if from - end > 0.5 {
                    endRise = ZeroKitEndRise(from: from, to: end)
                    riseRowsFrom = nil
                    if let departing {
                        leavingLine = LeavingLine(row: departing.row, docTop: from + departing.screenY, height: departing.height,
                                                  fade: ZeroKitEndRise(from: 1, to: 0))
                        placeLeavingLine()
                    }
                }
            }
        }
        risingRowIds.removeAll()
        if let rise = endRise, rise.movesView {
            endRise = rise.retargeted(end, now: lastStepNow)
            showEnd(at: endRise?.offset(at: lastStepNow) ?? end)
        } else if isOffsetExternal && isExternalScrollMoving {
            scroll.offset += scroll.maxOffset - endBeforeLayout
        } else {
            scroll.snapTo(scroll.maxOffset)
        }
        endBeforeLayout = scroll.maxOffset
        holdOpeningHead()
    }

    /// The end of the content (`scroll.maxOffset` takes in the room the end's motion holds under it too).
    private var contentEnd: Float { max(0, totalContentH - scroll.viewportExtent) }

    /// The end's motion shows `y`, and the scroll's range reaches it: a settle's place lies past the content's end until
    /// it arrives, so the range holds that room under the content (the host's scroll view takes the same range), and
    /// neither keeps the offset within the content meanwhile. A rise's place above the content's start shows the start
    /// (the rows it brought take the rest, `riseDrop`).
    private func showEnd(at motion: Float) {
        let y = max(0, motion)
        scroll.updateExtents(content: totalContentH + max(0, y - contentEnd), viewport: scroll.viewportExtent)
        if isOffsetExternal { scroll.offset = y } else { scroll.snapTo(y) }
    }

    /// The leaving line under the last row at least (a row that grew into its place pushes it down, so nothing is drawn
    /// over another).
    private func placeLeavingLine() {
        guard var leaving = leavingLine, let last = cachedRows.last,
              rowTopY.count == cachedRows.count, rowHeights.count == cachedRows.count else { return }
        let under = rowTopY[rowTopY.count - 1] + rowHeights[rowHeights.count - 1] + entryGap(after: last, before: leaving.row)
        leaving.docTop = max(leaving.docTop, under)
        leavingLine = leaving
    }

    /// The leaving line's place on screen and the opacity it is drawn at (nil: none).
    func leavingLineForTesting() -> (top: Float, bottom: Float, alpha: Float)? {
        leavingLine.map { ($0.docTop - scroll.offset, $0.docTop + $0.height - scroll.offset, $0.fade.offset(at: lastStepNow)) }
    }

    /// The part of the running rise above the content's start, which the scroll cannot show: the rows from the first one
    /// it brought on are drawn that much lower (nil: none). Zero once the content fills the view.
    private var riseDrop: (from: Int, by: Float)? {
        guard let rise = endRise, let id = riseRowsFrom else { return nil }
        let by = -rise.offset(at: lastStepNow)
        guard by > 0, let i = cachedRows.firstIndex(where: { $0.id == id }) else { return nil }
        return (i, by)
    }

    /// How much lower than its place row `index` is drawn (`riseDrop`).
    private func dropOfRow(_ index: Int) -> Float {
        riseDrop.map { index >= $0.from ? $0.by : 0 } ?? 0
    }

    /// The reader's finger or scroll moves the view (a settle does not begin under it).
    private var readerMovesView: Bool {
        isDirectTouchGestureActive || isMomentumScrollActive || (isOffsetExternal && isExternalScrollMoving)
    }

    /// The row at the top of the view and its place on screen (nil: none laid out).
    private func topRowOnScreen() -> (id: String, screenY: Float)? {
        guard !cachedRows.isEmpty, rowTopY.count == cachedRows.count else { return nil }
        let i = firstRowIndexIntersecting(docY: scroll.offset + 4)
        return (cachedRows[i].id, rowTopY[i] - scroll.offset)
    }

    /// The reader's own touch or scroll during the end's motion: it stops where it is. Short of the end, the view
    /// follows the end again only from the end; past the content's end (a settle), the room under the content goes,
    /// and the scroll's own return from past an end brings the view to it. Rows the rise brought that are still below
    /// their place (content shorter than the view) go on to it by the rest of the curve (`ZeroKitEndRise.rowsOnly`).
    public func stopEndRise() {
        risingRowIds.removeAll()
        guard let rise = endRise, rise.movesView else { return }
        endRise = rise.rowsOnly(at: lastStepNow)
        let y = scroll.offset
        scroll.updateExtents(content: totalContentH, viewport: scroll.viewportExtent)
        scroll.offset = y
        if contentEnd - y > 0.5 {
            isAutoFollow = false
            captureScrollAnchor()
        }
    }

    /// The timeline's rows with the steps of a fold that closed kept under it (`leavingRowIds`), as they were laid out:
    /// they shrink to nothing by the rows' curve and are cut there, so a closing moves the rows around it as the
    /// opening did. A step that was not drawn yet goes at once; so does every one when `cutAll` (the layout's width or
    /// style changed, and every height is taken at once).
    private func keepingLeavingRows(_ next: [ZeroKitChatTimeline.DisplayRow], cutAll: Bool) -> [ZeroKitChatTimeline.DisplayRow] {
        guard !cutAll, !cachedRows.isEmpty else {
            leavingRowIds.removeAll()
            return next
        }
        let nextIds = Set(next.map(\.id))
        var under: [String: [ZeroKitChatTimeline.DisplayRow]] = [:]
        var fold: String?
        for row in cachedRows {
            guard row.indented else { fold = row.id; continue }
            guard let fold, nextIds.contains(fold), !nextIds.contains(row.id), !pendingDeferredRowIds.contains(row.id),
                  (rowAnimById[row.id]?.animatedHeight ?? 0) > 0.3 else { continue }
            under[fold, default: []].append(row)
        }
        leavingRowIds.removeAll()
        guard !under.isEmpty else { return next }
        var out: [ZeroKitChatTimeline.DisplayRow] = []
        out.reserveCapacity(next.count + under.values.reduce(0) { $0 + $1.count })
        for (i, row) in next.enumerated() {
            out.append(row)
            // Only under a fold that closed: one still open shows the steps it has.
            if let rows = under[row.id], !(i + 1 < next.count && next[i + 1].indented) {
                out += rows
                leavingRowIds.formUnion(rows.map(\.id))
            }
        }
        return out
    }

    private func recomputeLayoutIfNeeded(widthPt: Float, viewportPt: CGSize, palette: ResolvedColors, atlas: GlyphAtlas?) {
        let widthInt = max(180, Int(widthPt.rounded()))
        let quantizedW = Float(widthInt)
        refreshDrawnOutbox()
        let widthChanged = quantizedW != lastLayoutWidth
        let styleChanged = zoomPercent != lastZoomPercent
            || theme.id != lastThemeID
            || showMessageTimes != lastShowMessageTimes
            || showCopyFinal != lastShowCopyFinal
        let timelineChanged = timeline.revisionCounter != lastTimelineRev
        let needsMeasure = widthChanged || styleChanged || timelineChanged

        if needsMeasure {
            let prevWidth = lastLayoutWidth
            lastLayoutWidth = quantizedW
            lastZoomPercent = zoomPercent
            lastThemeID = theme.id
            lastShowMessageTimes = showMessageTimes
            lastShowCopyFinal = showCopyFinal
            lastTimelineRev = timeline.revisionCounter

            if styleChanged {
                rowHeightCache.removeAll(keepingCapacity: true)
                userBubbleCache.removeAll(keepingCapacity: true)
            }
            if rowHeightCache.count > 3000 { rowHeightCache.removeAll(keepingCapacity: true) }
            if userBubbleCache.count > 1000 { userBubbleCache.removeAll(keepingCapacity: true) }
            if tableLayoutCache.count > 600 { tableLayoutCache.removeAll(keepingCapacity: true) }
            if textBlockWrapCache.count > 4000 { textBlockWrapCache.removeAll(keepingCapacity: true) }
            if inlineAtomsCache.count > 2000 { inlineAtomsCache.removeAll(keepingCapacity: true) }
            if codeBlockCache.count > 600 { codeBlockCache.removeAll(keepingCapacity: true) }
            if entryMetaCache.count > 1000 { entryMetaCache.removeAll(keepingCapacity: true) }
            if selectionTextCache.count > 1000 { selectionTextCache.removeAll(keepingCapacity: true) }
            if toolLinesWrapCache.count > 512 { toolLinesWrapCache.removeAll(keepingCapacity: true) }
            if toolHighlightedSpansCache.count > 512 { toolHighlightedSpansCache.removeAll(keepingCapacity: true) }
            if mermaidHighlightedCache.count > 256 { mermaidHighlightedCache.removeAll(keepingCapacity: true) }

            let oldAnchorID = anchoredRowID
            let oldAnchorIdx = oldAnchorID.flatMap { aid in cachedRows.firstIndex(where: { $0.id == aid }) }
            let oldScreenY = oldAnchorIdx.flatMap { idx in idx < rowTopY.count ? (rowTopY[idx] - scroll.offset) : nil }

            let previousRowCount = cachedRows.count
            let snapExistingHeights = widthChanged || styleChanged
            let nextRows = withPathTiles(keepingLeavingRows(timeline.visibleRows(), cutAll: snapExistingHeights))
            let replaced = timeline.sentReplaced
            // A recorded message that takes a rising bubble's place rises in its place.
            if let from = riseRowsFrom, let taken = replaced.first(where: { $0.value == from })?.key { riseRowsFrom = taken }
            // Steps that come under a fold already laid out (read when it opened, however long the read took) grow in
            // as the steps known at the click do: they are not a bulk load.
            var stepsRead = 0
            var fold: String?
            for row in nextRows {
                if !row.indented { fold = row.id } else if rowAnimById[row.id] == nil, let fold, rowAnimById[fold] != nil { stepsRead += 1 }
            }
            let addedCount = max(0, nextRows.count - previousRowCount - stepsRead)
            let isBulkBatch = (previousRowCount == 0 && !ownSendToLayOut) || addedCount > 12
            ownSendToLayOut = false
            let zoom = Float(max(70, min(200, zoomPercent))) / 100.0
            let isDark = !palette.isLight
            settleRef = isAutoFollow && !snapExistingHeights ? topRowOnScreen() : nil
            departingLine = nil
            if nextRows.contains(where: { $0.entry.id == "working" }) {
                // A line at the end again: the one leaving goes with this layout.
                leavingLine = nil
            } else if settleRef != nil, let i = cachedRows.firstIndex(where: { $0.entry.id == "working" }),
                      i < rowTopY.count, i < rowHeights.count {
                departingLine = (cachedRows[i], rowTopY[i] - scroll.offset, rowHeights[i])
            }

            // During resize/zoom/theme change or a bulk history load (e.g. loadEarlier) on large timelines, rows start
            // with an estimated height; `layoutMeasuringDrawnRows` then measures every estimated row the frame draws,
            // and the rest are measured later off screen.
            let deferOffscreen = (snapExistingHeights || isBulkBatch) && nextRows.count > 22

            cachedRows = nextRows
            var activeFoldIds: Set<String> = []
            for row in nextRows {
                // A lone line rolls to its next step; several lines keep their places.
                if let steps = row.workStatus?.liveSteps, steps.count == 1, let step = steps.first {
                    activeFoldIds.insert(row.id)
                    if var existing = liveStepTransitions[row.id] {
                        if existing.current.stepKey != step.stepKey {
                            liveStepTransitions[row.id] = LiveStepTransition(current: step, previous: existing.current, progress: 0.0)
                        } else {
                            existing.current = step
                            liveStepTransitions[row.id] = existing
                        }
                    } else {
                        liveStepTransitions[row.id] = LiveStepTransition(current: step, previous: nil, progress: 1.0)
                    }
                }
            }
            for key in Array(liveStepTransitions.keys) where !activeFoldIds.contains(key) {
                liveStepTransitions.removeValue(forKey: key)
            }
            var nextAnims: [String: RowAnim] = [:]
            nextAnims.reserveCapacity(nextRows.count)
            var nextPendingIds: Set<String> = []
            var nextAnimatingIds: Set<String> = []

            for row in nextRows {
                let key = rowCacheKey(for: row, widthInt: widthInt, isDark: isDark)
                let measured: Float
                if let cachedH = rowHeightCache[key] {
                    measured = cachedH
                } else if !deferOffscreen || isCheapFixedHeightRow(row) {
                    let h = measureRowHeight(row, widthPt: quantizedW, zoom: zoom, palette: palette, atlas: atlas)
                    rowHeightCache[key] = h
                    measured = h
                } else {
                    let prevH = rowAnimById[row.id]?.measuredHeight ?? 48
                    let ratio = (prevWidth > 60 && quantizedW > 60) ? (prevWidth / quantizedW) : 1.0
                    measured = max(26, min(6000, prevH * ratio))
                    nextPendingIds.insert(row.id)
                }

                // A recorded message that took a bubble's place keeps the bubble's frame: no fade, no move.
                if let prev = rowAnimById[row.id] ?? replaced[row.id].flatMap({ rowAnimById[$0] }) {
                    // A row that had only an estimate (never drawn with it) takes its measured height at once: its
                    // change is not a motion anyone saw, and a rise to the end goes on over it.
                    let animH = snapExistingHeights || pendingDeferredRowIds.contains(row.id) ? measured : prev.animatedHeight
                    let alphaVal: Float = (snapExistingHeights || isBulkBatch) ? 1.0 : prev.alpha
                    nextAnims[row.id] = RowAnim(measuredHeight: measured, animatedHeight: animH, alpha: alphaVal)
                    if abs(animH - measured) > 0.3 || alphaVal < 0.995 || leavingRowIds.contains(row.id) {
                        nextAnimatingIds.insert(row.id)
                    }
                } else if row.indented && !snapExistingHeights && !isBulkBatch {
                    nextAnims[row.id] = RowAnim(measuredHeight: measured, animatedHeight: 0, alpha: 0.0)
                    nextAnimatingIds.insert(row.id)
                } else if !snapExistingHeights && !isBulkBatch && (row.sent != nil || row.entry.id == "working") {
                    // A send's bubble and its line come in their own look and rise with the view (`ZeroKitEndRise`).
                    nextAnims[row.id] = RowAnim(measuredHeight: measured, animatedHeight: measured, alpha: 1.0)
                    if isAutoFollow { risingRowIds.insert(row.id) }
                } else {
                    let initialAlpha: Float = (snapExistingHeights || isBulkBatch) ? 1.0 : 0.15
                    nextAnims[row.id] = RowAnim(measuredHeight: measured, animatedHeight: measured, alpha: initialAlpha)
                    if initialAlpha < 0.995 {
                        nextAnimatingIds.insert(row.id)
                    }
                }
            }
            rowAnimById = nextAnims
            animatingRowIds = nextAnimatingIds
            bubbleWidths = bubbleWidths.filter { nextAnims[$0.key] != nil }
            pendingDeferredRowIds = nextPendingIds

            var hold = LayoutHold.none
            if let restore = pendingRestorePosition, !cachedRows.isEmpty {
                pendingRestorePosition = nil
                if !restore.following, let key = restore.anchorKey,
                   let idx = cachedRows.firstIndex(where: { $0.id == key }) {
                    isAutoFollow = false
                    anchoredRowID = key
                    anchoredRowScreenY = -restore.anchorOff
                    hold = .row(index: idx, screenY: -restore.anchorOff, keepsMotion: false)
                } else {
                    isAutoFollow = true
                    hold = .bottom
                }
            } else if isAutoFollow {
                hold = .bottom
            } else if bannerSpace != bannerSpaceAtLayout && scroll.offset <= 0.5 {
                // At the very start the banner takes its space above the first row: the rows move down.
                hold = .none
            } else if let aid = oldAnchorID, let prevY = oldScreenY,
                      let newIdx = cachedRows.firstIndex(where: { $0.id == aid }) {
                hold = .row(index: newIdx, screenY: prevY, keepsMotion: true)
            }
            layoutMeasuringDrawnRows(viewportPt: viewportPt, palette: palette, atlas: atlas, hold: hold)
            if case .row(let idx, let prevY, true) = hold, idx < rowTopY.count, closingReachesEnd(rowTopY[idx] - prevY) {
                isAutoFollow = true
                holdBottom()
            }
            settleRef = nil
            departingLine = nil

            settleToggle()
            if case .row(let newIdx, let prevY, true) = hold {
                let drift = abs((rowTopY[newIdx] - scroll.offset) - prevY)
                maxAnchorDriftPt = max(maxAnchorDriftPt, drift)
            }
            if !pendingDeferredRowIds.isEmpty {
                scheduleDeferredReflow()
            } else {
                deferredReflowWorkItem?.cancel()
                deferredReflowWorkItem = nil
            }
        } else {
            layoutRowOffsets(viewportPt: viewportPt)
            if !pendingDeferredRowIds.isEmpty, !cachedRows.isEmpty {
                // Rows still estimated after a width change may scroll into view before the deferred pass reaches
                // them: measure them now, holding the bottom when following, else the top row on screen.
                let hold: LayoutHold
                if isAutoFollow && scroll.offset >= scroll.maxOffset - 0.5 {
                    hold = .bottom
                } else {
                    let top = firstRowIndexIntersecting(docY: scroll.offset)
                    hold = .row(index: top, screenY: rowTopY[top] - scroll.offset, keepsMotion: true)
                }
                if measureEstimatedDrawnRows(viewportPt: viewportPt, palette: palette, atlas: atlas) {
                    layoutMeasuringDrawnRows(viewportPt: viewportPt, palette: palette, atlas: atlas, hold: hold)
                }
            }
        }
    }

    /// What stays fixed on screen while row heights change: nothing, the bottom of the content, or one row at a
    /// screen y (`keepsMotion` shifts a running scroll animation along with it instead of stopping it).
    private enum LayoutHold {
        case none
        case bottom
        case row(index: Int, screenY: Float, keepsMotion: Bool)
    }

    /// Rows that start or end within this distance of the viewport are drawn (`drawTimeline` culls the rest).
    private static let drawCullMarginPt: Float = 80

    /// Lays the rows out and places the scroll position per `hold`, measures every row the frame will draw that still
    /// has an estimated height, and repeats until none is left, so rows on screen are never placed with an estimate.
    /// Each repeat measures at least one row, so the loop ends.
    private func layoutMeasuringDrawnRows(viewportPt: CGSize, palette: ResolvedColors, atlas: GlyphAtlas?, hold: LayoutHold) {
        repeat {
            layoutRowOffsets(viewportPt: viewportPt)
            switch hold {
            case .none:
                break
            case .bottom:
                holdBottom()
            case .row(let idx, let screenY, let keepsMotion):
                guard idx < rowTopY.count else { break }
                let desired = rowTopY[idx] - screenY
                if keepsMotion {
                    shiftScrollPreservingMomentum(to: desired)
                } else {
                    scroll.snapTo(max(0, min(scroll.maxOffset, desired)))
                }
                if cachedRows[idx].id == anchoredRowID && keepsMotion {
                    anchoredRowScreenY = rowTopY[idx] - scroll.offset
                }
            }
        } while measureEstimatedDrawnRows(viewportPt: viewportPt, palette: palette, atlas: atlas)
    }

    /// Measures at the layout width every row in the current layout's draw range whose height is still an estimate.
    /// Returns whether any row was measured (the layout is then stale).
    private func measureEstimatedDrawnRows(viewportPt: CGSize, palette: ResolvedColors, atlas: GlyphAtlas?) -> Bool {
        guard !pendingDeferredRowIds.isEmpty, !cachedRows.isEmpty, rowTopY.count == cachedRows.count else { return false }
        let widthInt = max(180, Int(lastLayoutWidth.rounded()))
        let layoutW = Float(widthInt)
        let zoom = Float(max(70, min(200, zoomPercent))) / 100.0
        let isDark = !palette.isLight
        let drawTop = scroll.offset - Self.drawCullMarginPt
        let drawBottom = scroll.offset + Float(viewportPt.height) + Self.drawCullMarginPt
        var measuredAny = false
        var i = firstRowIndexIntersecting(docY: drawTop)
        while i < cachedRows.count && rowTopY[i] <= drawBottom {
            let row = cachedRows[i]
            if rowTopY[i] + rowHeights[i] >= drawTop && pendingDeferredRowIds.contains(row.id) {
                let key = rowCacheKey(for: row, widthInt: widthInt, isDark: isDark)
                let exactH: Float
                if let cachedH = rowHeightCache[key] {
                    exactH = cachedH
                } else {
                    exactH = measureRowHeight(row, widthPt: layoutW, zoom: zoom, palette: palette, atlas: atlas)
                    rowHeightCache[key] = exactH
                }
                rowAnimById[row.id] = RowAnim(measuredHeight: exactH, animatedHeight: exactH, alpha: rowAnimById[row.id]?.alpha ?? 1.0)
                pendingDeferredRowIds.remove(row.id)
                measuredAny = true
            }
            i += 1
        }
        return measuredAny
    }

    private func scheduleDeferredReflow(delay: TimeInterval = 0.12) {
        deferredReflowWorkItem?.cancel()
        let item = DispatchWorkItem { [weak self] in
            self?.completeDeferredReflow()
        }
        deferredReflowWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + delay, execute: item)
    }

    private func completeDeferredReflow() {
        deferredReflowWorkItem = nil
        guard !pendingDeferredRowIds.isEmpty,
              let palette = lastPaletteSnapshot,
              lastLayoutWidth > 60 else { return }

        if isScrollingInMotion && (isDirectTouchGestureActive || isMomentumScrollActive || abs(scroll.velocity) > 80) {
            scheduleDeferredReflow(delay: 0.08)
            return
        }

        let atlas = lastAtlas
        let widthInt = max(180, Int(lastLayoutWidth.rounded()))
        let quantizedW = Float(widthInt)
        let zoom = Float(max(70, min(200, zoomPercent))) / 100.0
        let isDark = !palette.isLight

        captureScrollAnchor()
        let oldAnchorID = anchoredRowID
        let oldAnchorIdx = oldAnchorID.flatMap { aid in cachedRows.firstIndex(where: { $0.id == aid }) }
        let oldScreenY = oldAnchorIdx.flatMap { idx in idx < rowTopY.count ? (rowTopY[idx] - scroll.offset) : nil }

        let deadline = CACurrentMediaTime() + 0.0018
        var anyChanged = false
        for row in cachedRows where pendingDeferredRowIds.contains(row.id) {
            let key = rowCacheKey(for: row, widthInt: widthInt, isDark: isDark)
            let exactH: Float
            if let cachedH = rowHeightCache[key] {
                exactH = cachedH
            } else {
                let h = measureRowHeight(row, widthPt: quantizedW, zoom: zoom, palette: palette, atlas: atlas)
                rowHeightCache[key] = h
                exactH = h
            }
            if let prev = rowAnimById[row.id], abs(prev.measuredHeight - exactH) > 0.5 || abs(prev.animatedHeight - exactH) > 0.5 {
                rowAnimById[row.id] = RowAnim(measuredHeight: exactH, animatedHeight: exactH, alpha: 1.0)
                anyChanged = true
            }
            pendingDeferredRowIds.remove(row.id)
            if CACurrentMediaTime() >= deadline {
                break
            }
        }
        if !pendingDeferredRowIds.isEmpty {
            scheduleDeferredReflow(delay: 0.03)
        }

        if anyChanged {
            layoutRowOffsets(viewportPt: lastViewportPt)
            if isAutoFollow {
                holdBottom()
            } else if let aid = oldAnchorID, let prevY = oldScreenY,
                      let newIdx = cachedRows.firstIndex(where: { $0.id == aid }) {
                let desired = rowTopY[newIdx] - prevY
                shiftScrollPreservingMomentum(to: desired)
                anchoredRowScreenY = rowTopY[newIdx] - scroll.offset
            }
            requestRender()
        }
    }

    /// The opacity row `index` is drawn at: its fade-in, greyed when it comes before the newest compaction
    /// (`DisplayRow.dimmed`) and "Grey out compacted messages" is on.
    /// A sent message not delivered yet is drawn slightly dim.
    private func rowDrawAlpha(_ index: Int) -> Float {
        let a = rowBaseAlpha(index)
        return index < cachedRows.count && cachedRows[index].sent?.mark == .pending ? a * 0.55 : a
    }

    private func rowBaseAlpha(_ index: Int) -> Float {
        let row = cachedRows[index]
        let alpha = index < rowAlphas.count ? rowAlphas[index] : (rowAnimById[row.id]?.alpha ?? 1.0)
        return row.dimmed && dimCompacted ? alpha * Float(DesignTokens.Opacity.compactedContext) : alpha
    }

    struct RowPlacementProbe {
        let id: String
        let screenTop: Float
        let height: Float
        /// The row measured from scratch (no layout cache) at the width the column is drawn at.
        let freshHeight: Float
        /// The opacity the row is drawn at.
        let alpha: Float
    }

    /// The width the rows were last laid out for (the column's, in whole points).
    var layoutWidthForTesting: Float { lastLayoutWidth }

    /// The rows intersecting the viewport as the last layout placed them.
    func rowsOnScreenForTesting() -> [RowPlacementProbe] {
        guard let palette = lastPaletteSnapshot, rowTopY.count == cachedRows.count, rowHeights.count == cachedRows.count else { return [] }
        let saved = (textBlockWrapCache, userBubbleCache, tableLayoutCache, codeBlockCache, toolLinesWrapCache, inlineAtomsCache)
        textBlockWrapCache = [:]
        inlineAtomsCache = [:]
        userBubbleCache = [:]
        tableLayoutCache = [:]
        codeBlockCache = [:]
        toolLinesWrapCache = [:]
        defer { (textBlockWrapCache, userBubbleCache, tableLayoutCache, codeBlockCache, toolLinesWrapCache, inlineAtomsCache) = saved }
        let drawnWidth = Float(columnRect(in: CGRect(origin: .zero, size: lastViewportPt)).width)
        let zoom = Float(max(70, min(200, zoomPercent))) / 100.0
        let top = scroll.offset
        let bottom = scroll.offset + Float(lastViewportPt.height)
        var probes: [RowPlacementProbe] = []
        for (i, row) in cachedRows.enumerated() where rowTopY[i] < bottom && rowTopY[i] + rowHeights[i] > top {
            let fresh = measureRowHeight(row, widthPt: drawnWidth, zoom: zoom, palette: palette, atlas: lastAtlas)
            probes.append(RowPlacementProbe(id: row.id, screenTop: rowTopY[i] - top, height: rowHeights[i], freshHeight: fresh,
                                            alpha: rowDrawAlpha(i)))
        }
        return probes
    }

    /// Row `id` as the last layout placed it: its top and bottom on screen and the opacity it is drawn at (nil: not
    /// laid out).
    func rowReadingForTesting(_ id: String) -> (top: Float, bottom: Float, alpha: Float)? {
        guard rowTopY.count == cachedRows.count, rowHeights.count == cachedRows.count,
              let i = cachedRows.firstIndex(where: { $0.id == id }) else { return nil }
        return (rowTopY[i] - scroll.offset, rowTopY[i] + rowHeights[i] - scroll.offset, rowDrawAlpha(i))
    }

    /// Row `id` where the frame draws it: its place (`rowReadingForTesting`) lowered by the part of a rise the
    /// content's start holds back (`riseDrop`).
    func rowDrawnForTesting(_ id: String) -> (top: Float, bottom: Float, alpha: Float)? {
        guard let r = rowReadingForTesting(id), let i = cachedRows.firstIndex(where: { $0.id == id }) else { return nil }
        let drop = dropOfRow(i)
        return (r.top + drop, r.bottom + drop, r.alpha)
    }

    /// The time label a drawn message row shows with its message (nil: none).
    func messageTimeLabelForTesting(_ rowId: String) -> String? {
        entryMetaCache[rowId]?.timeLabel
    }

    /// Runs the deferred measurement passes that follow a width change to the end, as the idle main queue would.
    func finishDeferredMeasurementForTesting() {
        var passes = 0
        while !pendingDeferredRowIds.isEmpty && passes < 10_000 {
            completeDeferredReflow()
            passes += 1
        }
        deferredReflowWorkItem?.cancel()
        deferredReflowWorkItem = nil
    }

    private func updateAnimatedLayout(viewportPt: CGSize) {
        let oldAnchorID = anchoredRowID
        let oldAnchorIdx = oldAnchorID.flatMap { aid in cachedRows.firstIndex(where: { $0.id == aid }) }
        let oldScreenY = oldAnchorIdx.flatMap { idx in idx < rowTopY.count ? (rowTopY[idx] - scroll.offset) : nil }
        let opening = openingSpan()

        layoutRowOffsets(viewportPt: viewportPt)
        if isAutoFollow {
            holdBottom()
        } else if let idx = oldAnchorIdx, let prevY = oldScreenY {
            let desired = rowTopY[idx] - prevY
            if closingReachesEnd(desired) {
                isAutoFollow = true
                holdBottom()
            } else {
                shiftScrollPreservingMomentum(to: desired + openingReveal(grownFrom: opening, desired: desired))
            }
            anchoredRowScreenY = rowTopY[idx] - scroll.offset
        }
    }

    /// The space between two entries. An entry ends where its content ends, or where the meta line it keeps under it
    /// ends (`answerMetaLineBand`, the line under a user's bubble): that line is the space under it, and one gap of the
    /// same size follows whatever the entries are; a new turn's message keeps a little more, so turns read as units.
    /// A fold's steps sit close under it. Touch shows every line and keeps finger sized targets: its own gaps.
    private func entryGap(after prev: ZeroKitChatTimeline.DisplayRow, before next: ZeroKitChatTimeline.DisplayRow) -> Float {
        if next.indented { return 2 }
        if case .userMessage = next.entry.kind {
            if case .userMessage = prev.entry.kind { return entryGapInTurn }
            return Float(inputIdiom == .touch ? DesignTokens.Spacing.entryTurnGapTouch : DesignTokens.Spacing.entryTurnGap)
        }
        return entryGapInTurn
    }

    private var entryGapInTurn: Float {
        Float(inputIdiom == .touch ? DesignTokens.Spacing.entryGapTouch : DesignTokens.Spacing.entryGap)
    }

    /// Under the last entry, over the message box (or what lies over the view's bottom) or the live rows.
    private var entryEndGap: Float {
        Float(inputIdiom == .touch ? DesignTokens.Spacing.entryEndGapTouch : DesignTokens.Spacing.entryEndGap)
    }

    private func layoutRowOffsets(viewportPt: CGSize) {
        let bannerSpace = bannerSpace
        let bannerDelta = bannerSpace - bannerSpaceAtLayout
        bannerSpaceAtLayout = bannerSpace
        var curY: Float = 16 + contentInsetTop + bannerSpace
        rowTopY = Array(repeating: 0, count: cachedRows.count)
        rowHeights = Array(repeating: 40, count: cachedRows.count)
        rowAlphas = Array(repeating: 1, count: cachedRows.count)
        for (i, row) in cachedRows.enumerated() {
            let anim = rowAnimById[row.id]
            let h = max(0, anim?.animatedHeight ?? 40)
            // A fold's step comes and goes with the gap over it: the gap is never more than the step's height.
            if i > 0 { curY += row.indented ? min(h, entryGap(after: cachedRows[i - 1], before: row)) : entryGap(after: cachedRows[i - 1], before: row) }
            rowTopY[i] = curY
            rowHeights[i] = h
            rowAlphas[i] = anim?.alpha ?? 1.0
            curY += h
        }
        placeLeavingLine()
        var footerH: Float = 0
        if !drawnOutbox.isEmpty {
            footerH += Float(drawnOutbox.count) * 48 + 8
        }
        footerH += sessionFooterHeight(widthPt: lastLayoutWidth)
        if !showsRequestsInNativeDock && !timeline.header.requests.isEmpty {
            footerH += Float(timeline.header.requests.count) * 76 + 12
        }
        footerTopY = curY + (footerH > 0 && !cachedRows.isEmpty ? entryGapInTurn : 0)
        if footerH > 0 { curY = footerTopY + footerH }
        let liveSpace = liveDockSpace(widthPt: lastLayoutWidth)
        liveSpaceAtLayout = liveSpace
        totalContentH = curY + entryEndGap + contentInsetBottom + liveSpace
        let viewportH = max(40, Float(viewportPt.height))
        let heightChanged = abs(viewportH - scroll.viewportExtent) > 0.5
        let held = scroll.offset
        endBeforeLayout = scroll.maxOffset
        // A running motion of the end keeps the room it needs under the content (`showEnd`).
        let room = endRise.map { max(0, $0.offset(at: lastStepNow) - max(0, totalContentH - viewportH)) } ?? 0
        scroll.updateExtents(content: totalContentH + room, viewport: viewportH)
        // The host's scroll view owns the offset, past an end too (`updateExtents` keeps it within the ends).
        if isOffsetExternal { scroll.offset = held }
        // The banner came or went while reading below the start: what is read stays where it is on screen, in this
        // frame. On touch the host takes the move as a shift of its offset (a deceleration runs on from there).
        if bannerDelta != 0 && !isAutoFollow && held > 0.5 {
            scroll.offset = isOffsetExternal ? max(0, held + bannerDelta) : min(scroll.maxOffset, max(0, held + bannerDelta))
        }
        // Following, the end stays on screen in the same frame as the view's height or its bottom inset changes (held
        // at once, not settled).
        let insetChanged = contentInsetBottom + liveSpace != insetBottomAtLayout
        insetBottomAtLayout = contentInsetBottom + liveSpace
        if heightChanged || insetChanged {
            settleRef = nil
            if isAutoFollow { holdBottom() }
        }
    }

    // MARK: - Measurement

    func notifyAsyncAssetResolved() {
        guard pendingAssetNotifyWorkItem == nil else { return }
        let item = DispatchWorkItem { [weak self] in
            guard let self else { return }
            self.pendingAssetNotifyWorkItem = nil
            self.assetGeneration &+= 1
            self.captureScrollAnchor()
            self.timeline.bumpLayoutRevision()
            self.requestRender(immediateWake: true)
        }
        pendingAssetNotifyWorkItem = item
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.032, execute: item)
    }

    private struct UserAttachmentLayout: Equatable {
        let name: String
        let path: String?
        let xOffset: Float
        let yOffset: Float
        let width: Float
    }

    private struct UserBubbleLayout {
        let bubbleWidth: Float
        let bubbleHeight: Float
        let wrapWidthPt: Float
        let effectiveBlocks: [ZeroKitMarkdown.Block]
        let collapsedLines: [WrappedInlineLine]?
        let wrappedParagraphs: [[WrappedInlineLine]]?
        let toggleLabel: String?
        let attachmentLayouts: [UserAttachmentLayout]
    }

    private func computeUserBubbleLayout(
        entryId: String,
        revision: String,
        blocks: [ZeroKitMarkdown.Block],
        previewBlocks: [ZeroKitMarkdown.Block]?,
        totalLines: Int,
        attachments: [ZeroKitChatTimeline.UserAttachment],
        isExpanded: Bool,
        colWidth: Float,
        zoom: Float,
        palette: ResolvedColors,
        atlas: GlyphAtlas?
    ) -> UserBubbleLayout {
        let widthInt = max(180, Int(colWidth.rounded()))
        let cacheKey = RowMeasureKey(
            rowID: entryId,
            revision: revision,
            contentSignature: (blocks.count << 16) ^ (totalLines << 4) ^ attachments.count,
            isLoading: false,
            widthInt: widthInt,
            zoomPercent: zoomPercent,
            isExpanded: isExpanded,
            isDark: !palette.isLight,
            mermaidToggleGen: mermaidToggleGen,
            assetGen: assetGeneration,
            stateTag: timeline.contentStateTag(ZeroKitChatTimeline.referencedBodies(blocks))
                + "|" + blocks.indices.filter { timeline.expandedCodeBlockKeys.contains("code:\(entryId):\($0)") }.map(String.init).joined(separator: ",")
        )
        if let cached = userBubbleCache[cacheKey] {
            return cached
        }

        let maxOuterW = max(180, colWidth - 64)
        let maxTextW = max(120, maxOuterW - 32)
        let sz = CGFloat(13.5 * zoom)
        let lineH = 19.5 * zoom

        // Mirror Web Chat: collapse when logical lines > 20, or when soft-wrapped visual lines > 14.
        var paraWrapped: [[WrappedInlineLine]] = []
        var totalVisualLines = 0
        let allParagraphsOnly = blocks.allSatisfy { if case .paragraph = $0 { return true }; return false }
        if allParagraphsOnly {
            paraWrapped.reserveCapacity(blocks.count)
            for b in blocks {
                if case .paragraph(let inlines) = b {
                    let wl = wrapInlineNodes(inlines, widthPt: maxTextW, sizePt: sz, palette: palette, atlas: atlas, lineHeight: lineH)
                    totalVisualLines += wl.count
                    paraWrapped.append(wl)
                }
            }
        }

        let effectiveBlocks: [ZeroKitMarkdown.Block]
        let collapsedLines: [WrappedInlineLine]?
        let wrappedParagraphs: [[WrappedInlineLine]]?
        let toggleLabel: String?

        if previewBlocks != nil, totalLines > ZeroKitChatTimeline.userLongLines {
            if isExpanded {
                effectiveBlocks = blocks
                collapsedLines = nil
                wrappedParagraphs = allParagraphsOnly ? paraWrapped : nil
                toggleLabel = "Show less"
            } else {
                let eff = previewBlocks ?? blocks
                effectiveBlocks = eff
                collapsedLines = nil
                if eff.allSatisfy({ if case .paragraph = $0 { return true }; return false }) {
                    wrappedParagraphs = eff.compactMap { b -> [WrappedInlineLine]? in
                        guard case .paragraph(let inlines) = b else { return nil }
                        return wrapInlineNodes(inlines, widthPt: maxTextW, sizePt: sz, palette: palette, atlas: atlas, lineHeight: lineH)
                    }
                } else {
                    wrappedParagraphs = nil
                }
                let countStr = NumberFormatter.localizedString(from: NSNumber(value: totalLines), number: .decimal)
                toggleLabel = "Show all \(countStr) lines"
            }
        } else if allParagraphsOnly && totalVisualLines > 14 {
            if isExpanded {
                effectiveBlocks = blocks
                collapsedLines = nil
                wrappedParagraphs = paraWrapped
                toggleLabel = "Show less"
            } else {
                effectiveBlocks = blocks
                var flatPrefix: [WrappedInlineLine] = []
                flatPrefix.reserveCapacity(ZeroKitChatTimeline.userPreviewLines)
                outer: for wl in paraWrapped {
                    for line in wl {
                        flatPrefix.append(line)
                        if flatPrefix.count >= ZeroKitChatTimeline.userPreviewLines {
                            break outer
                        }
                    }
                }
                collapsedLines = flatPrefix
                wrappedParagraphs = nil
                toggleLabel = "Show more"
            }
        } else {
            effectiveBlocks = blocks
            collapsedLines = nil
            wrappedParagraphs = allParagraphsOnly ? paraWrapped : nil
            toggleLabel = nil
        }

        var usedW: Float = 0
        var contentH: Float = 0

        if let collapsedLines {
            for line in collapsedLines {
                usedW = max(usedW, line.widthPt)
                contentH += line.heightPt
            }
        } else if let wrappedParagraphs {
            for (bIdx, pLines) in wrappedParagraphs.enumerated() {
                var ph: Float = 3
                for line in pLines {
                    usedW = max(usedW, line.widthPt)
                    ph += line.heightPt
                }
                contentH += ph
                if bIdx + 1 < wrappedParagraphs.count { contentH += 2 }
            }
        } else {
            for (bIdx, b) in effectiveBlocks.enumerated() {
                contentH += measureMarkdownBlock(b, blockKey: "\(entryId):\(bIdx)", revision: revision, widthPt: maxTextW, zoom: zoom, palette: palette, atlas: atlas)
                usedW = max(usedW, measureBlockNaturalWidth(b, maxWidthPt: maxTextW, zoom: zoom, palette: palette, atlas: atlas))
                if bIdx + 1 < effectiveBlocks.count { contentH += 2 }
            }
        }

        if let toggleLabel {
            let tw = Float(atlas?.measureWidth(text: toggleLabel, role: .medium, sizePt: CGFloat(12 * zoom)) ?? CGFloat(toggleLabel.count) * 7)
            usedW = max(usedW, tw)
            contentH += 20 * zoom
        }
        var attachmentLayouts: [UserAttachmentLayout] = []
        if !attachments.isEmpty {
            var ax: Float = 0
            var ay: Float = 2
            let chipH: Float = 20
            let gapX: Float = 6
            let gapY: Float = 5
            var maxLineRight: Float = 0
            for att in attachments {
                let title = "📎 " + att.name
                let rawW = Float(atlas?.measureWidth(text: title, role: .regular, sizePt: CGFloat(11.5 * zoom)) ?? CGFloat(title.count) * 7) + 14
                let chipW = min(maxTextW, max(44, rawW))
                if ax > 0 && ax + chipW > maxTextW {
                    ax = 0
                    ay += chipH + gapY
                }
                attachmentLayouts.append(UserAttachmentLayout(name: att.name, path: att.path, xOffset: ax, yOffset: ay, width: chipW))
                ax += chipW + gapX
                maxLineRight = max(maxLineRight, ax - gapX)
            }
            usedW = max(usedW, min(maxTextW, maxLineRight))
            contentH += ay + chipH + 6
        }

        let paddedUsedW = ceilf(usedW) + 4
        let bubbleW = min(maxOuterW, max(56, min(maxTextW, paddedUsedW) + 32))
        let bubbleH = max(38, contentH + 20)
        let result = UserBubbleLayout(
            bubbleWidth: bubbleW,
            bubbleHeight: bubbleH,
            wrapWidthPt: maxTextW,
            effectiveBlocks: effectiveBlocks,
            collapsedLines: collapsedLines,
            wrappedParagraphs: wrappedParagraphs,
            toggleLabel: toggleLabel,
            attachmentLayouts: attachmentLayouts
        )
        userBubbleCache[cacheKey] = result
        return result
    }

    private func measureBlockNaturalWidth(
        _ block: ZeroKitMarkdown.Block,
        maxWidthPt: Float,
        zoom: Float,
        palette: ResolvedColors,
        atlas: GlyphAtlas?
    ) -> Float {
        switch block {
        case .heading(let lvl, let inlines):
            let base: Float = switch lvl {
            case 1: 18.5
            case 2: 16.0
            case 3: 14.5
            default: 13.5
            }
            let sz = CGFloat(base * zoom)
            let styled = inlines.map { node -> ZeroKitMarkdown.InlineNode in
                if case .text(let s, var st) = node {
                    st.isBold = true
                    return .text(s, st)
                }
                return node
            }
            let lines = wrapInlineNodes(styled, widthPt: maxWidthPt, sizePt: sz, palette: palette, atlas: atlas, lineHeight: Float(sz) * 1.42)
            return lines.map(\.widthPt).max() ?? 40
        case .paragraph(let inlines):
            let sz = CGFloat(13.5 * zoom)
            let lines = wrapInlineNodes(inlines, widthPt: maxWidthPt, sizePt: sz, palette: palette, atlas: atlas, lineHeight: 19.5 * zoom)
            return lines.map(\.widthPt).max() ?? 40
        case .listItem(let indent, let marker, _, let inlines, let column):
            let sz = CGFloat(13.5 * zoom)
            let ind = listItemLayout(indent: indent, marker: marker, column: column, sizePt: sz, atlas: atlas).text
            let lines = wrapInlineNodes(inlines, widthPt: max(100, maxWidthPt - ind), sizePt: sz, palette: palette, atlas: atlas, lineHeight: 19.5 * zoom)
            return min(maxWidthPt, (lines.map(\.widthPt).max() ?? 40) + ind)
        case .quote(let depth, let inlines):
            let sz = CGFloat(13.0 * zoom)
            let ind = Float(max(1, min(4, depth))) * 14
            let lines = wrapInlineNodes(inlines, widthPt: max(100, maxWidthPt - ind), sizePt: sz, palette: palette, atlas: atlas, lineHeight: 18.5 * zoom)
            return min(maxWidthPt, (lines.map(\.widthPt).max() ?? 40) + ind)
        case .codeBlock(_, let lines, _):
            let codeSz = CGFloat(12.0 * zoom)
            var mw: Float = 80
            for l in lines {
                let w = Float(atlas?.measureWidth(text: l, role: .mono, sizePt: codeSz) ?? CGFloat(l.count) * 7.2) + 28
                mw = max(mw, w)
            }
            return min(maxWidthPt, mw)
        case .image(let source, let alt):
            return imageDrawnWidth(source, alt: alt, maxWidthPt: maxWidthPt, atlas: atlas)
        case .pathTiles(let tiles):
            return min(maxWidthPt, Self.pathTilesLayout(tiles, widthPt: maxWidthPt, zoom: zoom, atlas: atlas).widthPt)
        case .table, .mermaid, .mathBlock, .referenced:
            return maxWidthPt
        case .thematicBreak:
            return 80
        }
    }

    /// The width a picture block is drawn at (`drawImageBlock`): the picture fitted to the width and its height
    /// limit; until it is read, its placeholder's; when it cannot be, its failure box's; a remote picture's pill.
    private func imageDrawnWidth(_ source: ZeroKitMarkdown.ImageSource, alt: String, maxWidthPt: Float, atlas: GlyphAtlas?) -> Float {
        if case .remoteURL(let url, let host, _) = source {
            let label = "Image: \(host.isEmpty ? url : host)"
            return min(maxWidthPt, Float(atlas?.measureWidth(text: label, role: .medium, sizePt: 12) ?? CGFloat(label.count) * 7) + 26)
        }
        let st = ZeroKitImageStore.shared.state(for: source, machineId: machineId, paneId: paneId, session: session, model: model) { [weak self] in
            self?.notifyAsyncAssetResolved()
        }
        switch st {
        case .loading:
            return min(Self.imagePlaceholderW, maxWidthPt)
        case .failed(let reason):
            return Self.imageFailureLine(alt: alt, reason: reason, maxWidthPt: maxWidthPt, atlas: atlas).boxW
        case .ready(let asset):
            return Float(fittedImageSize(asset.pointSize, maxWidthPt: maxWidthPt, maxHeightPt: 320).width)
        }
    }

    /// The width of a picture's placeholder while it is read, and the least width of its failure box.
    static let imagePlaceholderW: Float = 280

    /// The one line of a picture's failure box: its alt text (or "Image"), then " · " and why. The box is as wide as
    /// the line, from `imagePlaceholderW` up to the width it has; when the line does not fit, the alt text is
    /// shortened and the reason stays whole. `nameW`: the width the alt text may take.
    static func imageFailureLine(alt: String, reason: String, maxWidthPt: Float,
                                 atlas: GlyphAtlas?) -> (name: String, tail: String, boxW: Float, nameW: Float) {
        let name = alt.isEmpty ? "Image" : alt, tail = " · \(reason)"
        func width(_ s: String) -> Float { Float(atlas?.measureWidth(text: s, role: .regular, sizePt: 11.5) ?? CGFloat(s.count) * 6.5) }
        let tailW = width(tail), fullW = width(name)
        let boxW = min(maxWidthPt, max(Self.imagePlaceholderW, fullW + tailW + 20))
        return (name, tail, boxW, max(0, min(fullW, boxW - 20 - tailW)))
    }

    private func measureRowHeight(
        _ row: ZeroKitChatTimeline.DisplayRow,
        widthPt: Float,
        zoom: Float,
        palette: ResolvedColors,
        atlas: GlyphAtlas?
    ) -> Float {
        let innerW = row.indented ? max(160, widthPt - 16) : widthPt
        switch row.entry.kind {
        case .userMessage(let blocks, let previewBlocks, let totalLines, let attachments, let delivery):
            let layout = computeUserBubbleLayout(
                entryId: row.entry.id,
                revision: row.entry.revision,
                blocks: blocks,
                previewBlocks: previewBlocks,
                totalLines: totalLines,
                attachments: attachments,
                isExpanded: row.isExpanded,
                colWidth: innerW,
                zoom: zoom,
                palette: palette,
                atlas: atlas
            )
            // A sent message's mark and a recorded message's tag sit where the time line does. A bubble drawn after the
            // working line (sent while the agent works, or held) has that line from the click, empty until its tag
            // comes, so the tag's arrival moves nothing.
            let lines = underBubble(row, delivery: delivery, palette: palette).map { underBubbleLines($0, width: innerW, zoom: zoom, atlas: atlas) }
                ?? (row.sent?.held == true || showMessageTimes && cachedEntryMeta(row.entry).timeLabel != nil ? 1 : 0)
            return layout.bubbleHeight + Float(lines) * Self.metaLineH(zoom)

        case .assistantMessage(let blocks, _, let streaming, let author, let ending):
            var h = Self.answerTopPad
            if author != nil {
                h += 16
            }
            if !Self.answerFolded(ending: ending, row: row) {
                for (bIdx, b) in blocks.enumerated() {
                    h += measureMarkdownBlock(b, blockKey: "\(row.entry.id):\(bIdx)", revision: row.entry.revision, widthPt: innerW, zoom: zoom, palette: palette, atlas: atlas)
                    if bIdx + 1 < blocks.count { h += 6 }
                }
            }
            if Self.answerEnding(ending) != nil {
                h += Self.answerEndingH * zoom
            }
            if streaming || answerHasMetaLine(row, ending: ending, timeLabel: cachedEntryMeta(row.entry).timeLabel) {
                h += answerMetaLineBand(zoom)
            }
            return max(Self.answerMinH, h)

        case .turnStatus(let line):
            guard line.details != nil else { return Self.turnStatusLineH(zoom) }
            let n = turnStatusDetailLines(line, widthPt: Self.turnFailureDetailWidth(innerW), zoom: zoom, atlas: atlas).count
            return 24 * max(1, zoom) + Float(n) * Self.turnFailureDetailLineH(zoom) + 10

        case .workRun:
            var h = Self.foldHeaderH
            if foldWait(row) != nil {
                h += readWaitLineH + 4
            } else {
                let lines = foldLiveLines(row)
                h += Float(lines.steps.count) * Self.foldStepLineH
                if lines.more > 0 { h += Self.foldMoreLineH }
            }
            return h

        case .workingStatus:
            return 28

        case .turnChanges(let chg):
            return measureTurnChangesHeight(chg, isExpanded: row.isExpanded, widthPt: innerW, zoom: zoom, atlas: atlas)

        case .toolCall(let tc):
            var h: Float = 26
            if itemDetailWait(row) != nil {
                h += 3 + readWaitLineH + 4
            } else if row.isExpanded {
                let detailW = max(120, innerW - 19)
                h += 3 + measureToolDetailHeight(tc, entryId: row.entry.id, revision: row.entry.revision, signature: row.entry.contentSignature, detailW: detailW, zoom: zoom, palette: palette, atlas: atlas) + 6
            }
            return h

        case .reasoning(_, _, let lines, _, _, _):
            var h: Float = 24
            if itemDetailWait(row) != nil {
                h += 2 + readWaitLineH + 4
            } else if row.isExpanded && !lines.isEmpty {
                let textW = max(120, innerW - 22)
                let wrapped = wrappedToolLines(
                    cacheKey: "reason:\(row.entry.id)#\(row.entry.revision)#\(row.entry.contentSignature)#\(Int(textW.rounded()))#\(zoomPercent)",
                    rawLines: lines,
                    widthPt: textW,
                    role: .regular,
                    sizePt: CGFloat(12.5 * zoom),
                    atlas: atlas
                )
                let lineH = 17.5 * zoom
                let contentH = Float(wrapped.count) * lineH + 6
                let visibleH = min(contentH, 180 * zoom)
                h += visibleH + 6
            }
            return h

        case .statusEvent(let ev):
            return eventRowHeight(row, ev, widthPt: innerW, zoom: zoom, palette: palette, atlas: atlas)
        }
    }

    private func measureToolDetailHeight(
        _ tc: ZeroKitChatTimeline.ToolCallData,
        entryId: String,
        revision: String,
        signature: Int,
        detailW: Float,
        zoom: Float,
        palette: ResolvedColors,
        atlas: GlyphAtlas?
    ) -> Float {
        var h: Float = 0
        let monoSz = CGFloat(11.5 * zoom)
        let lineH = 16.5 * zoom
        let bodyW = max(80, detailW - 20)
        let widthInt = Int(bodyW.rounded())

        if tc.sections.count == 1 && tc.sections[0].style == .terminal {
            let sec = tc.sections[0]
            h += 28
            if !sec.lines.isEmpty {
                let wrapped = wrappedToolLines(
                    cacheKey: "tool:\(entryId):\(sec.key)#\(revision)#\(signature)#\(widthInt)#\(zoomPercent)",
                    rawLines: sec.lines,
                    widthPt: bodyW,
                    role: .mono,
                    sizePt: monoSz,
                    atlas: atlas
                )
                let contentH = Float(wrapped.count) * lineH + 14
                h += min(contentH, 175 * zoom)
            }
        } else if !tc.sections.isEmpty {
            for sec in tc.sections {
                h += 24
                let wrapped = wrappedToolLines(
                    cacheKey: "tool:\(entryId):\(sec.key)#\(revision)#\(signature)#\(widthInt)#\(zoomPercent)",
                    rawLines: sec.lines,
                    widthPt: bodyW,
                    role: .mono,
                    sizePt: monoSz,
                    atlas: atlas
                )
                let contentH = Float(max(1, wrapped.count)) * lineH + 12
                h += min(contentH, 185 * zoom)
            }
        }

        if let view = tc.view {
            h += toolViewCardHeight(view, tc, entryId: entryId, revision: revision, widthPt: detailW, zoom: zoom, palette: palette, atlas: atlas)
            if !tc.sections.isEmpty { h += Self.toolCardGap }
        }

        for cv in tc.contentViews {
            if h > 0 { h += Self.toolCardGap }
            h += toolViewCardHeight(cv, tc, entryId: entryId, revision: revision, widthPt: detailW, zoom: zoom, palette: palette, atlas: atlas)
        }

        if !tc.diffFiles.isEmpty {
            for (fIdx, raw) in tc.diffFiles.enumerated() {
                let df = resolvedDiff(raw)
                if fIdx > 0 { h += 6 }
                h += 26 + diffTailH(df)
                h += df.rows.isEmpty ? 22 : diffBodyHeight(df, key: "\(entryId):\(fIdx)", zoom: zoom)
            }
        }

        if !tc.todoSteps.isEmpty {
            h += 12 + Float(tc.todoSteps.count) * (20 * zoom)
        }

        for imgSrc in tc.images {
            h += measureImageHeight(source: imgSrc, maxWidthPt: detailW - 12) + 8
        }

        if let extra = tc.extraView {
            if h > 0 { h += Self.toolCardGap }
            h += toolViewCardHeight(extra, tc, entryId: entryId, revision: revision, widthPt: detailW, zoom: zoom, palette: palette, atlas: atlas)
        }

        if tc.sections.isEmpty && tc.diffFiles.isEmpty && tc.todoSteps.isEmpty && tc.images.isEmpty && tc.view == nil && tc.contentViews.isEmpty,
           tc.error?.isEmpty == false {
            h += 30
        }
        return max(26, h)
    }

    private func wrappedToolLines(
        cacheKey: String,
        rawLines: [String],
        widthPt: Float,
        role: FontRole,
        sizePt: CGFloat,
        atlas: GlyphAtlas?
    ) -> [String] {
        if let cached = toolLinesWrapCache[cacheKey] {
            return cached
        }
        var out: [String] = []
        out.reserveCapacity(rawLines.count)
        for line in rawLines {
            if line.isEmpty {
                out.append("")
            } else {
                out.append(contentsOf: wrapLines(line, role: role, sizePt: sizePt, maxWidthPt: widthPt, atlas: atlas))
            }
        }
        toolLinesWrapCache[cacheKey] = out
        return out
    }

    private func measureImageHeight(source: ZeroKitMarkdown.ImageSource, maxWidthPt: Float) -> Float {
        if case .remoteURL = source { return 30 }
        let st = ZeroKitImageStore.shared.state(for: source, machineId: machineId, paneId: paneId, session: session, model: model) { [weak self] in
            self?.notifyAsyncAssetResolved()
        }
        switch st {
        case .loading:
            return 140
        case .failed:
            return 34
        case .ready(let asset):
            return Float(fittedImageSize(asset.pointSize, maxWidthPt: maxWidthPt, maxHeightPt: 320).height)
        }
    }

    private func fittedImageSize(_ ptSize: CGSize, maxWidthPt: Float, maxHeightPt: Float) -> CGSize {
        let maxW = max(80.0, CGFloat(maxWidthPt))
        let maxH = max(40.0, CGFloat(maxHeightPt))
        let srcW = max(1.0, ptSize.width)
        let srcH = max(1.0, ptSize.height)
        let scale = min(1.0, min(maxW / srcW, maxH / srcH))
        return CGSize(width: (srcW * scale).rounded(), height: (srcH * scale).rounded())
    }

    /// A list item's marker edge and text edge at size `sizePt`, in its marker's face.
    private func listItemLayout(indent: Int, marker: String, column: [String], sizePt: CGFloat, atlas: GlyphAtlas?) -> (markerRight: Float, text: Float) {
        ZeroKitMarkdown.listLayout(indent: indent, marker: marker, column: column) {
            Float(atlas?.measureWidth(text: $0, role: .semibold, sizePt: sizePt) ?? CGFloat($0.count) * sizePt * 0.55)
        }
    }

    private func wrappedTextBlock(
        _ inlines: [ZeroKitMarkdown.InlineNode],
        blockCacheKey: String,
        widthPt: Float,
        sizePt: CGFloat,
        lineHeight: Float,
        extraHeight: Float,
        palette: ResolvedColors,
        atlas: GlyphAtlas?
    ) -> CachedTextBlock {
        let effW = max(80, widthPt)
        let key = TextBlockWrapKey(
            blockKey: blockCacheKey,
            widthInt: Int(effW.rounded()),
            zoomPercent: zoomPercent,
            isDark: !palette.isLight,
            assetGen: assetGeneration
        )
        if let cached = textBlockWrapCache[key] {
            return cached
        }
        let atomsKey = InlineAtomsKey(blockKey: blockCacheKey, sizeTenths: Int((sizePt * 10).rounded()),
                                      isDark: !palette.isLight, assetGen: assetGeneration)
        let atoms: [InlineAtom]
        if let cachedAtoms = inlineAtomsCache[atomsKey] {
            atoms = cachedAtoms
        } else {
            atoms = inlineAtoms(inlines, sizePt: sizePt, palette: palette, atlas: atlas)
            inlineAtomsCache[atomsKey] = atoms
        }
        let lines = wrapInlineAtoms(atoms, widthPt: effW, sizePt: sizePt, atlas: atlas, lineHeight: lineHeight)
        let h = lines.reduce(Float(0)) { $0 + $1.heightPt } + extraHeight
        let result = CachedTextBlock(heightPt: h, lines: lines)
        textBlockWrapCache[key] = result
        return result
    }

    private func cachedEntryMeta(_ entry: ZeroKitChatTimeline.Entry) -> (plain: String, markdown: String, timeLabel: String?) {
        if let cached = entryMetaCache[entry.id],
           cached.revision == entry.revision,
           cached.contentSignature == entry.contentSignature {
            return (cached.plain, cached.markdown, cached.timeLabel)
        }
        let plain = ZeroKitChatTimeline.plainText(for: entry)
        let markdown: String
        if let raw = entry.rawMarkdown, !raw.isEmpty {
            markdown = raw
        } else {
            switch entry.kind {
            case .userMessage(let blocks, _, _, _, _), .assistantMessage(let blocks, _, _, _, _):
                markdown = blocks.map(\.markdownText).joined(separator: "\n\n")
            default:
                markdown = plain
            }
        }
        let timeLabel = MessageTimeText.label(entry.createdAt, now: now())
        entryMetaCache[entry.id] = (entry.revision, entry.contentSignature, plain, markdown, timeLabel)
        return (plain, markdown, timeLabel)
    }

    private func measureMarkdownBlock(
        _ block: ZeroKitMarkdown.Block,
        blockKey: String,
        revision: String,
        widthPt: Float,
        zoom: Float,
        palette: ResolvedColors,
        atlas: GlyphAtlas?
    ) -> Float {
        let cacheKey = "\(blockKey)#\(revision)"
        switch block {
        case .heading(let lvl, let inlines):
            let base: Float = switch lvl {
            case 1: 18.5
            case 2: 16.0
            case 3: 14.5
            default: 13.5
            }
            let sz = CGFloat(base * zoom)
            let styledInlines = inlines.map { node -> ZeroKitMarkdown.InlineNode in
                if case .text(let s, var st) = node {
                    st.isBold = true
                    return .text(s, st)
                }
                return node
            }
            return wrappedTextBlock(styledInlines, blockCacheKey: cacheKey, widthPt: widthPt, sizePt: sz,
                                    lineHeight: Float(sz) * 1.42, extraHeight: 6, palette: palette, atlas: atlas).heightPt

        case .paragraph(let inlines):
            let sz = CGFloat(13.5 * zoom)
            return wrappedTextBlock(inlines, blockCacheKey: cacheKey, widthPt: widthPt, sizePt: sz,
                                    lineHeight: 19.5 * zoom, extraHeight: 3, palette: palette, atlas: atlas).heightPt

        case .listItem(let indent, let marker, _, let inlines, let column):
            let sz = CGFloat(13.5 * zoom)
            let ind = listItemLayout(indent: indent, marker: marker, column: column, sizePt: sz, atlas: atlas).text
            return wrappedTextBlock(inlines, blockCacheKey: cacheKey, widthPt: max(100, widthPt - ind), sizePt: sz,
                                    lineHeight: 19.5 * zoom, extraHeight: 3, palette: palette, atlas: atlas).heightPt

        case .quote(let depth, let inlines):
            let sz = CGFloat(13.0 * zoom)
            let ind = Float(max(1, min(4, depth))) * 14
            return wrappedTextBlock(inlines, blockCacheKey: cacheKey, widthPt: max(100, widthPt - ind), sizePt: sz,
                                    lineHeight: 18.5 * zoom, extraHeight: 6, palette: palette, atlas: atlas).heightPt

        case .codeBlock(_, let lines, let isClosed):
            let zoneId = "code:\(blockKey)"
            let collapsible = isClosed && lines.count > ZeroKitChatTimeline.longCodeBlockLines
            let isExpanded = !collapsible || timeline.expandedCodeBlockKeys.contains(zoneId)
            let shownCount = isExpanded ? max(1, lines.count) : ZeroKitChatTimeline.collapsedCodePreviewLines
            let codeH = Float(shownCount) * (16.5 * zoom)
            return 28 + codeH + 12 + (collapsible ? 24 : 0)

        case .mermaid(let source):
            let showSource = timeline.mermaidShowSourceIds.contains(blockKey)
            let headerH: Float = 30
            let mmdState = ZeroKitRichBlockRasterizer.shared.mermaidState(
                source: source,
                isDark: !palette.isLight,
                maxWidthPt: max(200, widthPt - 24)
            ) { [weak self] in
                self?.notifyAsyncAssetResolved()
            }
            var diagramH: Float = 120
            switch mmdState {
            case .loading:
                diagramH = 72
            case .ready(let asset):
                let fit = fittedImageSize(asset.pointSize, maxWidthPt: max(120, widthPt - 24), maxHeightPt: 520)
                diagramH = Float(fit.height) + 16
            case .failed:
                let srcLines = source.components(separatedBy: "\n")
                diagramH = 26 + Float(max(1, srcLines.count)) * (16.5 * zoom) + 8
            }
            var sourceH: Float = 0
            if showSource, case .ready = mmdState {
                let srcLines = source.components(separatedBy: "\n")
                sourceH = Float(max(1, srcLines.count)) * (16.0 * zoom) + 16
            }
            return headerH + diagramH + sourceH + 8

        case .mathBlock(let tex):
            let st = ZeroKitRichBlockRasterizer.shared.mathState(
                tex: tex,
                display: true,
                colorHex: palette.textPrimaryHex,
                fontSizePt: 14.5 * zoom
            ) { [weak self] in
                self?.notifyAsyncAssetResolved()
            }
            switch st {
            case .ready(let asset):
                return Float(asset.pointSize.height) + 20
            default:
                return 38 * zoom
            }

        case .table(let headers, _, let rows):
            let layout = measureTableLayout(headers: headers, rows: rows, blockKey: cacheKey, availableWidth: widthPt, zoom: zoom, palette: palette, atlas: atlas)
            return layout.totalHeight + 8

        case .image(let source, _):
            return measureImageHeight(source: source, maxWidthPt: widthPt) + 6

        case .pathTiles(let tiles):
            return Self.pathTilesLayout(tiles, widthPt: widthPt, zoom: zoom, atlas: atlas).heightPt + 6

        case .referenced(let body):
            return toolViewCardHeight(Self.messageContentView(body), nil, entryId: "", revision: revision, widthPt: widthPt, zoom: zoom,
                                      palette: palette, atlas: atlas) + 4

        case .thematicBreak:
            return 14
        }
    }

    // MARK: - Drawing

    private func drawEmptyState(ctx: RenderContext, colRect: CGRect, palette: ResolvedColors, zoom: Float, clip: CGRect) {
        let midX = Float(colRect.midX)
        let midY = Float(colRect.midY) - 40
        let title: String
        let sub: String
        if let closed = timeline.closedReason {
            title = "Conversation closed"
            sub = closed
        } else {
            title = timeline.header.title ?? "Ready"
            sub = [timeline.header.cwd, timeline.header.branch].compactMap { $0 }.joined(separator: " · ")
        }
        let tw = Float(ctx.atlas.measureWidth(text: title, role: .semibold, sizePt: CGFloat(16 * zoom)))
        ctx.drawText(title, xPt: midX - tw * 0.5, yPt: midY, role: .semibold, sizePt: CGFloat(16 * zoom),
                     color: palette.textPrimary, clipPt: clip, layer: .baseChrome)
        if !sub.isEmpty {
            let sw = Float(ctx.atlas.measureWidth(text: sub, role: .regular, sizePt: CGFloat(12.5 * zoom)))
            ctx.drawText(sub, xPt: midX - min(sw, Float(colRect.width)) * 0.5, yPt: midY + 26, role: .regular,
                         sizePt: CGFloat(12.5 * zoom), color: palette.textSecondary, maxWidthPt: colRect.width, clipPt: clip, layer: .baseChrome)
        }
    }

    private func drawTimeline(
        ctx: RenderContext,
        vpRect: CGRect,
        colRect: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) {
        let curScroll = scroll.offset
        lastDrawnScrollOffset = curScroll
        // The rows show below the banner, which takes its own space at the top.
        let rowClip = bannerSpaceAtLayout > 0 ? bannerRowClip(vpRect) : vpRect
        let topCull = Float(vpRect.minY) - Self.drawCullMarginPt
        let botCull = Float(vpRect.maxY) + Self.drawCullMarginPt

        if timeline.header.hasMore {
            let loadY = Float(vpRect.minY) + contentInsetTop + bannerSpaceAtLayout + 8 - curScroll
            if loadY > topCull && loadY < contentInsetTop + bannerSpaceAtLayout + 60 {
                let label = timeline.isLoadingEarlier ? "Loading earlier messages…" : "↑ Load earlier messages"
                let lw = Float(ctx.atlas.measureWidth(text: label, role: .medium, sizePt: 11.5)) + 20
                let pill = CGRect(x: colRect.midX - CGFloat(lw * 0.5), y: CGFloat(loadY), width: CGFloat(lw), height: 22)
                ctx.addRect(pill, radiusPt: 11, fill: palette.codeBg, border: palette.line, borderWidthPt: 0.75, clipPt: rowClip, layer: .cards)
                ctx.drawText(label, xPt: Float(pill.minX) + 10, yPt: Float(pill.minY) + 4, role: .medium, sizePt: 11.5,
                             color: palette.textSecondary, clipPt: rowClip, layer: .cards)
                if !timeline.isLoadingEarlier {
                    registerButton(ctx, HitRegion(id: "load-earlier", rectPt: pill, clipRectPt: rowClip, zOrder: 15, role: .button, label: label),
                                       radiusPt: 11, ink: palette.textPrimary)
                    interactiveHitIds.insert("load-earlier")
                }
            }
        }

        // A rise in content shorter than the view: the rows it brought, and what follows them, are drawn lower.
        let drop = riseDrop
        let startIdx = firstRowIndexIntersecting(docY: curScroll + topCull - Float(vpRect.minY))
        var drawnRows: [ZeroKitChatTimeline.DisplayRow] = []
        defer { askShownPaths(drawnRows) }
        for i in startIdx..<cachedRows.count {
            let row = cachedRows[i]
            let docY = rowTopY[i] + (drop.map { i >= $0.from ? $0.by : 0 } ?? 0)
            let h = i < rowHeights.count ? rowHeights[i] : max(0, rowAnimById[row.id]?.animatedHeight ?? 40)
            let alpha = rowDrawAlpha(i)
            let screenY = Float(vpRect.minY) + docY - curScroll
            if screenY > botCull { break }
            if screenY + h < topCull { continue }
            liveMotion.drewRow(at: i)
            drawnRows.append(row)

            let xInset: CGFloat = row.indented ? 16 : 0
            let rowRect = CGRect(x: colRect.minX + xInset, y: CGFloat(screenY), width: colRect.width - xInset, height: CGFloat(h))
            let selText = rowSelectionText(row)
            selectionCursor = SelectionCursor(text: selText.text as NSString, pieceStarts: selText.pieceStarts, position: 0, atPieceStart: true)
            defer { selectionCursor = nil }
            drawRow(
                row,
                index: i,
                rect: rowRect,
                alpha: alpha,
                ctx: ctx,
                // A leaving row shows only what its shrinking height still holds.
                clip: leavingRowIds.contains(row.id) ? rowRect.intersection(rowClip) : rowClip,
                palette: palette,
                zoom: zoom,
                hoveredID: hoveredID
            )
            if liveJumpFlash?.rowId == row.id { drawLiveJumpFlash(rowId: row.id, rect: rowRect, ctx: ctx, clip: rowClip, palette: palette) }
        }
        if let leaving = leavingLine {
            let screenY = Float(vpRect.minY) + leaving.docTop - curScroll
            if screenY <= botCull && screenY + leaving.height >= topCull {
                let rect = CGRect(x: colRect.minX, y: CGFloat(screenY), width: colRect.width, height: CGFloat(leaving.height))
                drawRow(leaving.row, index: cachedRows.count, rect: rect, alpha: leaving.fade.offset(at: lastStepNow), ctx: ctx,
                        clip: rowClip, palette: palette, zoom: zoom, hoveredID: nil)
            }
        }

        drawnSearchMatchRect = nil
        if !searchQuery.isEmpty {
            let matchFill = SIMD4<Float>(0.96, 0.78, 0.18, 0.30)
            for mRect in textSelection.searchMatchRects(atlas: ctx.atlas) {
                let clipped = mRect.intersection(rowClip)
                if !clipped.isEmpty {
                    ctx.addRect(clipped, radiusPt: 2, fill: matchFill, clipPt: rowClip, layer: .cardOverlays)
                }
            }
            // A match brought on screen by where its text is in its row: by its line once drawn (the next frame
            // shows it in the band).
            if pendingSearchReveal > 0 {
                let left = pendingSearchReveal - 1
                pendingSearchReveal = 0
                revealSearchMatch(animated: false, passesLeft: left)
            }
            defer { noteSearchBand() }
            if let activeRect = activeSearchMatchHighlightRect(atlas: ctx.atlas) {
                drawnSearchMatchRect = activeRect
                let clipped = activeRect.intersection(rowClip)
                if !clipped.isEmpty {
                    ctx.addRect(
                        clipped,
                        radiusPt: 3,
                        fill: SIMD4<Float>(0.98, 0.60, 0.12, 0.52),
                        border: SIMD4<Float>(0.98, 0.60, 0.12, 0.95),
                        borderWidthPt: 1.0,
                        clipPt: rowClip,
                        layer: .cardOverlays
                    )
                }
            }
        }

#if os(macOS)
        // The new frame has registered newly exposed lines. Extend the
        // moving end before drawing highlights, retaining the drag anchor.
        updateSelectionDrag()
#endif
        if textSelection.hasSelection {
            for selRect in textSelection.selectionRects(atlas: ctx.atlas) {
                let clipped = clipSelectionRect(selRect).intersection(rowClip)
                if !clipped.isEmpty {
                    ctx.addRect(clipped, radiusPt: 2, fill: palette.selection, clipPt: rowClip, layer: .cardOverlays)
                }
            }
        }

        var footerY = Float(vpRect.minY) + footerTopY + (drop?.by ?? 0) - curScroll

        for entry in drawnOutbox {
            let box = CGRect(x: colRect.minX, y: CGFloat(footerY), width: colRect.width, height: 40)
            if box.maxY >= CGFloat(topCull) && box.minY <= CGFloat(botCull) {
                drawOutboxRow(entry, rect: box, ctx: ctx, clip: rowClip, palette: palette, zoom: zoom, hoveredID: hoveredID)
            }
            footerY += 48
        }
        footerY = drawSessionFooter(atY: footerY, colRect: colRect, ctx: ctx, clip: rowClip, cull: (topCull, botCull),
                                    palette: palette, zoom: zoom, hoveredID: hoveredID)

        if !showsRequestsInNativeDock {
            for req in timeline.header.requests {
                let card = CGRect(x: colRect.minX, y: CGFloat(footerY), width: colRect.width, height: 68)
                if card.maxY >= CGFloat(topCull) && card.minY <= CGFloat(botCull) {
                    drawPendingRequest(req, rect: card, ctx: ctx, clip: rowClip, palette: palette, zoom: zoom, hoveredID: hoveredID)
                }
                footerY += 76
            }
        }
    }

    private func drawRow(
        _ row: ZeroKitChatTimeline.DisplayRow,
        index: Int,
        rect: CGRect,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) {
        let entry = row.entry
        let (plain, markdown, timeLabel) = cachedEntryMeta(entry)

        switch entry.kind {
        case .userMessage(let blocks, let previewBlocks, let totalLines, let attachments, let delivery):
            let layout = computeUserBubbleLayout(
                entryId: entry.id,
                revision: entry.revision,
                blocks: blocks,
                previewBlocks: previewBlocks,
                totalLines: totalLines,
                attachments: attachments,
                isExpanded: row.isExpanded,
                colWidth: Float(rect.width),
                zoom: zoom,
                palette: palette,
                atlas: ctx.atlas
            )
            // The width laid out, or, while the row's height moves, the width on its way there.
            var bw = bubbleWidths[row.id] ?? (layout.bubbleWidth, layout.bubbleWidth)
            bw.target = layout.bubbleWidth
            if !animatingRowIds.contains(row.id) { bw.drawn = bw.target }
            bubbleWidths[row.id] = bw
            let maxBubbleW = CGFloat(bw.drawn)
            let bubbleX = rect.maxX - maxBubbleW
            let bubbleH = min(rect.height, CGFloat(layout.bubbleHeight))
            let bubbleRect = CGRect(x: bubbleX, y: rect.minY, width: maxBubbleW, height: bubbleH)
            ctx.addRect(bubbleRect, radiusPt: Float(DesignTokens.Radius.bubble), fill: palette.userBubble,
                        border: palette.line, borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)
            let msgHitId = "msg:\(entry.id)"
            messageCopyBodies[msgHitId] = (plain, markdown)
            registerHit(ctx, HitRegion(id: msgHitId, rectPt: bubbleRect, clipRectPt: clip, zOrder: 1, role: .group, label: "User message", value: Self.deliveryTag(delivery)))
            addTextBlockZone(bubbleRect.intersection(clip))

            var y = Float(bubbleRect.minY) + 10
            let textX = Float(bubbleRect.minX) + 16
            let textW = max(80, Float(bubbleRect.width) - 32)
            let bubbleClip = bubbleRect.intersection(clip)
            var lineOrd = 0
            if let collapsedLines = layout.collapsedLines {
                let sz = CGFloat(13.5 * zoom)
                for wLine in collapsedLines {
                    drawWrappedInlineLine(wLine, blockID: entry.id, blockIndex: index, lineOrd: &lineOrd,
                                          xPt: textX, yPt: y, sizePt: sz, alpha: alpha, ctx: ctx, clip: bubbleClip,
                                          palette: palette, hoveredID: hoveredID)
                    y += wLine.heightPt
                }
            } else if let wrappedParagraphs = layout.wrappedParagraphs {
                let sz = CGFloat(13.5 * zoom)
                for (bIdx, pLines) in wrappedParagraphs.enumerated() {
                    var cy = y
                    for wLine in pLines {
                        drawWrappedInlineLine(wLine, blockID: entry.id, blockIndex: index, lineOrd: &lineOrd,
                                              xPt: textX, yPt: cy, sizePt: sz, alpha: alpha, ctx: ctx, clip: bubbleClip,
                                              palette: palette, hoveredID: hoveredID)
                        cy += wLine.heightPt
                    }
                    y = cy + 3
                    if bIdx + 1 < wrappedParagraphs.count { y += 2 }
                }
            } else {
                for (bIdx, b) in layout.effectiveBlocks.enumerated() {
                    let blockDrawW: Float = switch b {
                    case .codeBlock, .thematicBreak, .referenced: textW
                    default: layout.wrapWidthPt
                    }
                    seekSelectionCursor(toBlock: bIdx)
                    y += drawMarkdownBlock(b, blockID: entry.id, blockSubKey: "\(entry.id):\(bIdx)", revision: entry.revision, blockIndex: index, lineOrd: &lineOrd,
                                           xPt: textX, yPt: y, widthPt: blockDrawW, alpha: alpha, ctx: ctx, clip: bubbleClip,
                                           palette: palette, zoom: zoom, hoveredID: hoveredID)
                    if bIdx + 1 < layout.effectiveBlocks.count { y += 2 }
                }
            }
            if let toggleLabel = layout.toggleLabel {
                let moreId = "user-more:\(entry.id)"
                let tSize = CGFloat(12 * zoom)
                let tw = ctx.drawText(toggleLabel, xPt: textX, yPt: y + 2, role: .medium, sizePt: tSize,
                                      color: palette.link, opacity: alpha, clipPt: bubbleClip, layer: .cards)
                let moreRect = CGRect(x: CGFloat(textX - 2), y: CGFloat(y), width: CGFloat(tw + 6), height: CGFloat(18 * zoom))
                registerHit(ctx, HitRegion(id: moreId, rectPt: moreRect, clipRectPt: bubbleClip, zOrder: 8, role: .button, label: toggleLabel))
                interactiveHitIds.insert(moreId)
                if hoveredID == moreId {
                    ctx.addRect(CGRect(x: CGFloat(textX), y: CGFloat(y + 16 * zoom), width: CGFloat(tw), height: 1),
                                fill: palette.link, opacity: alpha, clipPt: bubbleClip, layer: .cards)
                }
                y += 20 * zoom
            }
            if !layout.attachmentLayouts.isEmpty {
                for (attIdx, att) in layout.attachmentLayouts.enumerated() {
                    let chipRect = CGRect(x: CGFloat(textX + att.xOffset), y: CGFloat(y + att.yOffset), width: CGFloat(att.width), height: 20)
                    let attId = "user-att:\(entry.id):\(attIdx)"
                    let isClickable = (att.path != nil && !att.path!.isEmpty)
                    let isHover = isClickable && hoveredID == attId
                    let fill = isHover ? palette.codeHover : palette.codeBg.withAlpha(0.7)
                    ctx.addRect(chipRect, radiusPt: 6, fill: fill, border: palette.line, borderWidthPt: 0.6, opacity: alpha, clipPt: bubbleClip, layer: .cards)
                    ctx.drawText("📎 \(att.name)", xPt: Float(chipRect.minX) + 6, yPt: Float(chipRect.minY) + 3.5,
                                 role: .regular, sizePt: CGFloat(11.5 * zoom),
                                 color: isClickable ? palette.link : palette.textSecondary,
                                 opacity: alpha, maxWidthPt: chipRect.width - 12, clipPt: bubbleClip, layer: .cards)
                    if isClickable, let path = att.path {
                        userAttachmentPaths[attId] = path
                        registerButton(ctx, HitRegion(id: attId, rectPt: chipRect, clipRectPt: bubbleClip, zOrder: 8, role: .button, label: att.name),
                                           radiusPt: 6, ink: palette.textPrimary, opacity: alpha)
                        interactiveHitIds.insert(attId)
                    }
                }
            }
            let metaTop = Float(bubbleRect.maxY) + 4
            let metaRect = CGRect(x: rect.minX, y: CGFloat(metaTop), width: rect.width, height: CGFloat(14 * zoom))
            if let under = underBubble(row, delivery: delivery, palette: palette) {
                let timeAlpha = under.time == nil ? 0 : metaLineOpacity(row.id, frame: rect, line: metaRect, clip: clip, held: false)
                drawUnderBubble(under, rect: rect, top: metaTop, ctx: ctx, clip: clip, palette: palette,
                                zoom: zoom, alpha: alpha, timeAlpha: timeAlpha)
            } else if showMessageTimes, let timeLabel, rect.height >= bubbleH + CGFloat(12 * zoom) {
                let shown = metaLineOpacity(row.id, frame: rect, line: metaRect, clip: clip, held: false)
                if shown > 0 {
                    let timeSz = CGFloat(11 * zoom)
                    let tw = Float(ctx.atlas.measureWidth(text: timeLabel, role: .regular, sizePt: timeSz))
                    ctx.drawText(timeLabel, xPt: Float(rect.maxX) - tw - 4, yPt: metaTop,
                                 role: .regular, sizePt: timeSz, color: palette.textSecondary, opacity: alpha * shown * 0.85,
                                 clipPt: clip, layer: .baseChrome)
                }
            }

        case .assistantMessage(let blocks, _, let streaming, let author, let ending):
            let msgHitId = "msg:\(entry.id)"
            messageCopyBodies[msgHitId] = (plain, markdown)
            // Its value says what is drawn about it beside its text: how it ended, the turn's usage.
            let endWords = Self.answerEnding(ending).map { [$0.head, $0.tail].compactMap { $0 }.joined(separator: " · ") }
            let facts = [endWords, streaming ? nil : row.usage?.words].compactMap { $0 }
            registerHit(ctx, HitRegion(id: msgHitId, rectPt: rect, clipRectPt: clip, zOrder: 1, role: .group,
                                       label: author.map { [$0.title, $0.typeShown].compactMap { $0 }.joined(separator: " · ") } ?? "Assistant message",
                                       value: facts.isEmpty ? nil : facts.joined(separator: ", ")))

            var y = Float(rect.minY) + Self.answerTopPad
            let textX = Float(rect.minX)
            let textW = Float(rect.width)
            if let author {
                // A sub-agent wrote it: its name, and its type when that says more.
                let nw = ctx.drawText(author.title, xPt: textX, lineTopPt: y, role: .semibold, sizePt: CGFloat(11 * zoom),
                                      color: palette.link, opacity: alpha, clipPt: clip, layer: .baseChrome)
                if let type = author.typeShown {
                    ctx.drawText(" · \(type)", xPt: textX + nw, lineTopPt: y, role: .regular, sizePt: CGFloat(11 * zoom),
                                 color: palette.textSecondary, opacity: alpha, maxWidthPt: max(40, CGFloat(textW - nw - 5)),
                                 clipPt: clip, layer: .baseChrome)
                }
                y += 16
            }
            // A replaced answer: folded away until asked for, then drawn faded.
            let folded = Self.answerFolded(ending: ending, row: row)
            var answerPalette = palette
            answerPalette.markdown = markdownTheme.palette(dark: !palette.isLight)
            let bodyAlpha = ending == "superseded" ? alpha * 0.55 : alpha
            var lineOrd = 0
            let clipTop = Float(clip.minY) - 80
            let clipBot = Float(clip.maxY) + 80
            for (bIdx, b) in blocks.enumerated() where !folded {
                let stableKey = "\(entry.id):\(bIdx)"
                // Lines are numbered from their block's index, so the ids made from line numbers (links) stay the
                // same whether or not the blocks above are culled.
                lineOrd = bIdx << 20
                let bh = measureMarkdownBlock(b, blockKey: stableKey, revision: entry.revision, widthPt: textW, zoom: zoom, palette: palette, atlas: ctx.atlas)
                if y + bh < clipTop || y > clipBot {
                    y += bh + (bIdx + 1 < blocks.count ? 6 : 0)
                    continue
                }
                seekSelectionCursor(toBlock: bIdx)
                y += drawMarkdownBlock(b, blockID: entry.id, blockSubKey: stableKey, revision: entry.revision, blockIndex: index, lineOrd: &lineOrd,
                                       xPt: textX, yPt: y, widthPt: textW, alpha: bodyAlpha, ctx: ctx, clip: clip, palette: answerPalette, zoom: zoom, hoveredID: hoveredID)
                if bIdx + 1 < blocks.count { y += 6 }
            }
            let copyId = "copy:ans:\(entry.id)"
            if let end = Self.answerEnding(ending) {
                // How the answer ended, on its own quiet line under it.
                let lineH = Self.answerEndingH * zoom
                let ty = y + (lineH - 14 * zoom) / 2
                let sz = CGFloat(12 * zoom)
                var ex = textX
                ex += ctx.drawText(end.head, xPt: ex, lineTopPt: ty, role: .medium, sizePt: sz,
                                   color: toneColor(end.tone, palette: palette),
                                   opacity: alpha, maxWidthPt: CGFloat(textW), clipPt: clip, layer: .cards)
                if let tail = end.tail {
                    ex += ctx.drawText(" · \(tail)", xPt: ex, lineTopPt: ty, role: .regular, sizePt: sz, color: palette.textSecondary,
                                       opacity: alpha, maxWidthPt: max(20, CGFloat(textX + textW - ex)), clipPt: clip, layer: .cards)
                }
                if ending == "superseded" {
                    let supId = "sup:\(entry.id)"
                    let word = folded ? "Show anyway" : "Hide"
                    ex += ctx.drawText(" · ", xPt: ex, lineTopPt: ty, role: .regular, sizePt: sz, color: palette.textSecondary,
                                       opacity: alpha, clipPt: clip, layer: .cards)
                    let ww = ctx.drawText(word, xPt: ex, lineTopPt: ty, role: .medium, sizePt: sz, color: palette.link,
                                          opacity: alpha, clipPt: clip, layer: .cards)
                    if hoveredID == supId {
                        ctx.addRect(CGRect(x: CGFloat(ex), y: CGFloat(ty + 15 * zoom), width: CGFloat(ww), height: 1),
                                    fill: palette.link, opacity: alpha, clipPt: clip, layer: .cards)
                    }
                    registerHit(ctx, HitRegion(id: supId, rectPt: CGRect(x: CGFloat(ex - 3), y: CGFloat(y), width: CGFloat(ww + 6), height: CGFloat(lineH)),
                                               clipRectPt: clip, zOrder: 8, role: .toggle, label: word, isSelected: !folded))
                    interactiveHitIds.insert(supId)
                } else if ending == "stopped" && !streaming {
                    // A partial answer is copied from its line, whatever the copy setting.
                    drawCopyButton(copyId, text: markdown, label: "Copy as Markdown", xPt: ex + 8, yPt: y + (lineH - 18) / 2, alpha: alpha,
                                         ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
                }
                y += lineH
            }
            if streaming {
                let pulse = 0.45 + 0.55 * abs(sinf(pulseTime * 5.0))
                let cursor = CGRect(x: CGFloat(textX), y: CGFloat(y - 2), width: 7, height: 14)
                ctx.addRect(cursor, radiusPt: 3.5, fill: palette.link, opacity: pulse * alpha, clipPt: clip, layer: .cards)
                liveMotion.drewEveryFrame(cursor, clip: clip, opacity: alpha)
            } else {
                let hasTime = showMessageTimes && timeLabel != nil
                let hasCopy = showCopyFinal && ending != "stopped"
                let usage = row.usage?.words
                if answerHasMetaLine(row, ending: ending, timeLabel: timeLabel) {
                    var fx = textX
                    let fy = y + Self.answerMetaLineGap
                    let footSz = CGFloat(11 * zoom)
                    let metaRect = CGRect(x: CGFloat(textX), y: CGFloat(fy), width: CGFloat(textW), height: CGFloat(Self.metaLineH(zoom)))
                    let shown = metaLineOpacity(row.id, frame: rect, line: metaRect, clip: clip,
                                                held: hasCopy && (copiedButtonID == copyId && CACurrentMediaTime() < copiedButtonUntil
                                                                  || metaFocusedID == copyId))
                    if hasTime, let timeLabel {
                        let tw = Float(ctx.atlas.measureWidth(text: timeLabel, role: .regular, sizePt: footSz))
                        if shown > 0 {
                            ctx.drawText(timeLabel, xPt: fx, yPt: fy + 2, role: .regular, sizePt: footSz,
                                         color: palette.textSecondary, opacity: alpha * shown * 0.85, clipPt: clip, layer: .baseChrome)
                        }
                        fx += tw + 10
                    }
                    if let usage {
                        let maxW = max(40, textX + textW - fx - (hasCopy ? 30 : 0))
                        let uw = min(maxW, Float(ctx.atlas.measureWidth(text: usage, role: .regular, sizePt: footSz)))
                        if shown > 0 {
                            ctx.drawText(usage, xPt: fx, yPt: fy + 2, role: .regular, sizePt: footSz,
                                         color: palette.textSecondary, opacity: alpha * shown * 0.85,
                                         maxWidthPt: CGFloat(maxW), clipPt: clip, layer: .baseChrome)
                        }
                        fx += uw + 10
                    }
                    if hasCopy {
                        // Registered while hidden too: the keyboard reaches it, and focus on it shows the line.
                        drawCopyButton(copyId, text: markdown, label: "Copy as Markdown", xPt: fx, yPt: fy, alpha: alpha * shown,
                                       ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
                    }
                }
            }

        case .turnStatus(let line):
            drawTurnStatusRow(line, entry: entry, index: index, timeLabel: timeLabel, rect: rect, alpha: alpha, ctx: ctx, clip: clip,
                              palette: palette, zoom: zoom, hoveredID: hoveredID)

        case .workRun(_, let tools, let reasoning, _, let files, let add, let rem):
            let ws = row.workStatus
            let hitId = "work:\(entry.id)"
            let headerRect = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: min(28, rect.height))
            let isHover = hoveredID == hitId
            if isHover {
                ctx.addRect(headerRect, radiusPt: 6, fill: palette.codeHover.withAlpha(0.45), opacity: alpha, clipPt: clip, layer: .cards)
            }

            if ws?.askingLabel != nil {
                _ = ctx.drawSymbol("questionmark.circle.fill", centerXPt: Float(headerRect.minX) + 8, centerYPt: Float(headerRect.midY),
                                   pointSize: 11, role: .semibold, color: palette.synNumber, opacity: alpha, clipPt: clip, layer: .cards)
            } else if ws?.isRunning == true && (row.isExpanded || (ws?.liveSteps.isEmpty != false && (ws?.liveCount ?? 0) == 0)) {
                drawSpinnerRing(ctx: ctx, centerX: Float(headerRect.minX) + 8, centerY: Float(headerRect.midY),
                                radius: 4.5, dotSize: 1.8, color: palette.link, alpha: alpha, clip: clip)
            } else {
                let chevron = row.isExpanded ? "chevron.down" : "chevron.right"
                _ = ctx.drawSymbol(chevron, centerXPt: Float(headerRect.minX) + 8, centerYPt: Float(headerRect.midY),
                                   pointSize: 10, role: .semibold, color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
            }

            var parts: [String] = []
            if ws?.isRunning == true && ws?.turnEnded != true {
                if let elapsed = Self.formatLiveElapsed(iso8601: ws?.startedAt) {
                    parts.append("Working for \(elapsed)")
                    liveMotion.drewEverySecond(headerRect, clip: clip, opacity: alpha)
                } else {
                    parts.append("Working")
                }
            } else if let durMs = ws?.durationMs {
                parts.append("Worked for \(ZeroKitChatTimeline.formatDuration(durMs))")
            } else {
                parts.append("Worked")
            }
            if tools > 0 { parts.append("\(tools) \(tools == 1 ? "tool" : "tools")") }
            if ws?.turnEnded == true, let lc = ws?.liveCount, lc > 0 {
                parts.append("\(lc) running")
            }
            if reasoning > 0 && (ws?.isRunning != true || tools == 0) { parts.append("\(reasoning) thinking") }
            if files > 0 { parts.append("edited \(files) \(files == 1 ? "file" : "files")") }
            // The ended turn's tokens and cost, last.
            if let usage = row.usage?.words { parts.append(usage) }
            let wait = foldWait(row)
            if row.isLoading && wait == nil { parts.append("loading…") }
            let summary = parts.joined(separator: " · ")

            var rightX = Float(headerRect.maxX) - 8
            if add > 0 || rem > 0 {
                let remStr = "−\(rem)"
                let rw = Float(ctx.atlas.measureWidth(text: remStr, role: .monoMedium, sizePt: 11.5))
                rightX -= rw
                ctx.drawText(remStr, xPt: rightX, yPt: Float(headerRect.midY) - 7,
                             role: .monoMedium, sizePt: 11.5, color: palette.diffRemoveText, opacity: alpha, clipPt: clip, layer: .cards)
                rightX -= 6
                let addStr = "+\(add)"
                let aw = Float(ctx.atlas.measureWidth(text: addStr, role: .monoMedium, sizePt: 11.5))
                rightX -= aw
                ctx.drawText(addStr, xPt: rightX, yPt: Float(headerRect.midY) - 7,
                             role: .monoMedium, sizePt: 11.5, color: palette.diffAddText, opacity: alpha, clipPt: clip, layer: .cards)
                rightX -= 8
            }
            if let asking = ws?.askingLabel {
                let aw = Float(ctx.atlas.measureWidth(text: asking, role: .semibold, sizePt: 11)) + 12
                rightX -= aw
                let pill = CGRect(x: CGFloat(rightX), y: headerRect.midY - 8.5, width: CGFloat(aw), height: 17)
                ctx.addRect(pill, radiusPt: 5, fill: palette.synNumber.withAlpha(0.18),
                            border: palette.synNumber.withAlpha(0.55), borderWidthPt: 0.75, opacity: alpha, clipPt: clip, layer: .cards)
                ctx.drawText(asking, xPt: Float(pill.minX) + 6, yPt: Float(pill.minY) + 2, role: .semibold, sizePt: 11,
                             color: palette.synNumber, opacity: alpha, clipPt: clip, layer: .cards)
                rightX -= 8
            }

            ctx.drawText(summary, xPt: Float(headerRect.minX) + 22, yPt: Float(headerRect.midY) - 7.5, role: .medium,
                         sizePt: CGFloat(12.5 * zoom), color: palette.textSecondary, opacity: alpha,
                         maxWidthPt: max(80, CGFloat(rightX) - headerRect.minX - 26), clipPt: clip, layer: .cards)

            registerButton(ctx, HitRegion(id: hitId, rectPt: headerRect, clipRectPt: clip, zOrder: 5, role: .toggle,
                                         label: summary, isSelected: row.isExpanded),
                               radiusPt: 6, ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(hitId)

            if let wait, rect.height > headerRect.height + 6 {
                drawReadWaitLine(wait, what: "the steps", retryId: "fold-retry:\(entry.id)",
                                 xPt: Float(headerRect.minX) + 22, yPt: Float(headerRect.maxY), alpha: alpha, ctx: ctx, clip: clip,
                                 palette: palette, hoveredID: hoveredID)
            } else if foldWait(row) == nil {
                let lines = foldLiveLines(row)
                for (n, step) in lines.steps.enumerated() {
                    let slotRect = CGRect(x: rect.minX + 16, y: rect.minY + CGFloat(Self.foldHeaderH - 1 + Float(n) * Self.foldStepLineH),
                                          width: max(40, rect.width - 16), height: 22)
                    let slotClip = slotRect.intersection(clip)
                    drawnFoldLiveLines.append(DrawnFoldLiveLine(rowId: row.id, rect: slotRect, stepKey: step.stepKey, more: 0,
                                                                spinner: step.askingLabel == nil))
                    if step.askingLabel != nil {
                        _ = ctx.drawSymbol("questionmark.circle.fill", centerXPt: Float(slotRect.minX) + 8, centerYPt: Float(slotRect.midY),
                                           pointSize: 10.5, role: .semibold, color: palette.synNumber, opacity: alpha, clipPt: slotClip, layer: .cards)
                    } else {
                        drawSpinnerRing(ctx: ctx, centerX: Float(slotRect.minX) + 8, centerY: Float(slotRect.midY),
                                        radius: 4.2, dotSize: 1.6, color: palette.link, alpha: alpha, clip: slotClip)
                    }
                    let tr = (lines.steps.count == 1 ? liveStepTransitions[row.id] : nil)
                        ?? LiveStepTransition(current: step, previous: nil, progress: 1.0)
                    liveMotion.drewLiveStep(row: row.id, slotRect, clip: clip, opacity: alpha)
                    let t = max(0, min(1, tr.progress))
                    let ease = 1.0 - (1.0 - t) * (1.0 - t) * (1.0 - t)
                    let rollRect = CGRect(x: slotRect.minX + 18, y: slotRect.minY, width: max(20, slotRect.width - 18), height: slotRect.height)
                    let rollClip = rollRect.intersection(clip)
                    if let prev = tr.previous, t < 0.999 {
                        drawLiveCarouselStep(prev, in: rollRect, yOffset: -ease * 18.0, opacity: alpha * (1.0 - ease),
                                             ctx: ctx, clip: rollClip, palette: palette, zoom: zoom)
                    }
                    drawLiveCarouselStep(tr.current, in: rollRect, yOffset: (1.0 - ease) * 18.0, opacity: alpha * ease,
                                         ctx: ctx, clip: rollClip, palette: palette, zoom: zoom)
                }
                if lines.more > 0 {
                    let moreRect = CGRect(x: rect.minX + 34, y: rect.minY + CGFloat(Self.foldHeaderH + Float(lines.steps.count) * Self.foldStepLineH),
                                          width: max(40, rect.width - 34), height: CGFloat(Self.foldMoreLineH))
                    drawnFoldLiveLines.append(DrawnFoldLiveLine(rowId: row.id, rect: moreRect, stepKey: nil, more: lines.more, spinner: false))
                    ctx.drawText("+\(lines.more) more running", xPt: Float(moreRect.minX), yPt: Float(moreRect.minY) + 2,
                                 role: .regular, sizePt: CGFloat(11.5 * zoom), color: palette.textSecondary, opacity: alpha,
                                 clipPt: clip, layer: .cards)
                }
            }

        case .workingStatus(let label, let isWaitingDots, let startedAt):
            if isWaitingDots {
                for idx in 0..<3 {
                    let phase = 0.35 + 0.65 * max(0, sinf(pulseTime * 5.0 - Float(idx) * 0.95))
                    ctx.addRect(CGRect(x: rect.minX + 4 + CGFloat(idx) * 5.5, y: rect.midY - 2, width: 3.5, height: 3.5),
                                radiusPt: 1.75, fill: palette.link, opacity: alpha * phase, clipPt: clip, layer: .cards)
                }
                liveMotion.drewEveryFrame(CGRect(x: rect.minX + 4, y: rect.midY - 2, width: 14.5, height: 3.5), clip: clip, opacity: alpha)
            } else {
                drawSpinnerRing(ctx: ctx, centerX: Float(rect.minX) + 8, centerY: Float(rect.midY),
                                radius: 4.5, dotSize: 1.8, color: palette.link, alpha: alpha, clip: clip)
            }
            var rightX = Float(rect.maxX) - 8
            if let elapsed = Self.formatLiveClock(iso8601: startedAt) {
                let ew = Float(ctx.atlas.measureWidth(text: elapsed, role: .mono, sizePt: 11))
                rightX -= ew
                ctx.drawText(elapsed, xPt: rightX, yPt: Float(rect.midY) - 7, role: .mono, sizePt: 11,
                             color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
                liveMotion.drewEverySecond(rect, clip: clip, opacity: alpha)
                rightX -= 8
            }
            ctx.drawText(label, xPt: Float(rect.minX) + 24, yPt: Float(rect.midY) - 7.5, role: .medium,
                         sizePt: CGFloat(12.5 * zoom), color: palette.textSecondary, opacity: alpha,
                         maxWidthPt: max(60, CGFloat(rightX) - rect.minX - 28), clipPt: clip, layer: .cards)

        case .turnChanges(let chg):
            drawTurnChangesRow(
                chg,
                entry: entry,
                index: index,
                rect: rect,
                alpha: alpha,
                ctx: ctx,
                clip: clip,
                palette: palette,
                zoom: zoom,
                hoveredID: hoveredID
            )

        case .toolCall(let tc):
            let hitId = "tool:\(entry.id)"
            let isHover = hoveredID == hitId
            let rowClip = (rowAnimById[row.id].map { rect.height < CGFloat($0.measuredHeight - 0.5) } ?? false)
                ? rect.intersection(clip)
                : clip
            let headerRect = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: min(26, rect.height))
            if isHover {
                ctx.addRect(headerRect, radiusPt: 6, fill: palette.codeHover.withAlpha(0.45), opacity: alpha, clipPt: rowClip, layer: .cards)
            }

            let isLiveTool = tc.state == "running" || tc.state == "preparing"
            let toolAsking = isLiveTool ? timeline.askingLabel(forToolId: entry.id) : nil
            if toolAsking != nil {
                _ = ctx.drawSymbol("questionmark.circle.fill", centerXPt: Float(headerRect.minX) + 8, centerYPt: Float(headerRect.midY),
                                   pointSize: 10.5, role: .semibold, color: palette.synNumber, opacity: alpha, clipPt: rowClip, layer: .cards)
            } else if isLiveTool {
                drawSpinnerRing(ctx: ctx, centerX: Float(headerRect.minX) + 8, centerY: Float(headerRect.midY),
                                radius: 4.2, dotSize: 1.6, color: palette.link, alpha: alpha, clip: rowClip)
            } else {
                _ = ctx.drawSymbol(row.isExpanded ? "chevron.down" : "chevron.right",
                                   centerXPt: Float(headerRect.minX) + 8, centerYPt: Float(headerRect.midY),
                                   pointSize: 10, role: .semibold, color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
            }

            let kindSym = toolKindSymbol(tc.toolKind, displayType: tc.displayType)
            _ = ctx.drawSymbol(kindSym, centerXPt: Float(headerRect.minX) + 23, centerYPt: Float(headerRect.midY),
                               pointSize: 11, role: .medium, color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)

            let nameW = ctx.drawText(tc.name, xPt: Float(headerRect.minX) + 34, lineTopPt: Float(headerRect.midY) - 7.5,
                                     role: .medium, sizePt: CGFloat(12.5 * zoom), color: palette.textPrimary,
                                     opacity: alpha, clipPt: rowClip, layer: .cards)

            let subTarget: (conversationId: String, title: String)? = (entry.subagentTarget != nil || !timeline.header.tasks.isEmpty)
                ? timeline.childConversation(for: entry)
                : nil
            var rightEdge = Float(headerRect.maxX) - 6

            if let toolAsking {
                let aw = Float(ctx.atlas.measureWidth(text: toolAsking, role: .semibold, sizePt: 11)) + 12
                rightEdge -= aw
                let pill = CGRect(x: CGFloat(rightEdge), y: headerRect.midY - 8.5, width: CGFloat(aw), height: 17)
                ctx.addRect(pill, radiusPt: 5, fill: palette.synNumber.withAlpha(0.18),
                            border: palette.synNumber.withAlpha(0.55), borderWidthPt: 0.75, opacity: alpha, clipPt: rowClip, layer: .cards)
                ctx.drawText(toolAsking, xPt: Float(pill.minX) + 6, yPt: Float(pill.minY) + 2, role: .semibold, sizePt: 11,
                             color: palette.synNumber, opacity: alpha, clipPt: rowClip, layer: .cards)
                rightEdge -= 8
            }

            if let sub = subTarget {
                let subHitId = "subagent:\(entry.id)"
                let pillLabel = "Open ↗"
                let pw = Float(ctx.atlas.measureWidth(text: pillLabel, role: .medium, sizePt: 11)) + 12
                rightEdge -= pw
                let pillRect = CGRect(x: CGFloat(rightEdge), y: headerRect.midY - 9.5, width: CGFloat(pw), height: 19)
                let fill = hoveredID == subHitId ? palette.codeHover : palette.link.withAlpha(0.14)
                ctx.addRect(pillRect, radiusPt: 6, fill: fill, border: palette.link.withAlpha(0.55), borderWidthPt: 0.75,
                            opacity: alpha, clipPt: rowClip, layer: .cards)
                ctx.drawText(pillLabel, xPt: Float(pillRect.minX) + 6, yPt: Float(pillRect.minY) + 3,
                             role: .medium, sizePt: 11, color: palette.link, opacity: alpha, clipPt: rowClip, layer: .cards)
                subagentActions[subHitId] = sub
                registerButton(ctx, HitRegion(id: subHitId, rectPt: pillRect, clipRectPt: rowClip, zOrder: 9, role: .button, label: "Open \(sub.title)"),
                                   radiusPt: 6, ink: palette.textPrimary, opacity: alpha)
                interactiveHitIds.insert(subHitId)
                rightEdge -= 8
            }

            if let durMs = tc.durationMs {
                let durStr = durMs < 1000 ? "<1s" : String(format: "%ds", Int((Double(durMs) / 1000.0).rounded()))
                let dw = Float(ctx.atlas.measureWidth(text: durStr, role: .mono, sizePt: 11))
                rightEdge -= dw
                ctx.drawText(durStr, xPt: rightEdge, lineTopPt: Float(headerRect.midY) - 7,
                             role: .mono, sizePt: 11, color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
                rightEdge -= 8
            }

            if let fact = tc.endFact, !fact.isEmpty {
                let fw = Float(ctx.atlas.measureWidth(text: fact, role: .monoMedium, sizePt: 11))
                rightEdge -= fw
                ctx.drawText(fact, xPt: rightEdge, lineTopPt: Float(headerRect.midY) - 7,
                             role: .monoMedium, sizePt: 11, color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
                rightEdge -= 8
            }

            switch tc.endMark {
            case .tick:
                _ = ctx.drawSymbol("checkmark", centerXPt: rightEdge - 6, centerYPt: Float(headerRect.midY),
                                   pointSize: 10, role: .semibold, color: palette.success, opacity: alpha, clipPt: rowClip, layer: .cards)
                rightEdge -= 16
            case .word(let word, let danger):
                let role: FontRole = danger ? .medium : .regular
                let fw = Float(ctx.atlas.measureWidth(text: word, role: role, sizePt: 11))
                rightEdge -= fw
                ctx.drawText(word, xPt: rightEdge, lineTopPt: Float(headerRect.midY) - 7, role: role, sizePt: 11,
                             color: danger ? palette.danger : palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
                rightEdge -= 8
            case nil:
                break
            }

            let sumText = tc.summary.isEmpty ? (tc.command?.components(separatedBy: "\n").first ?? "") : tc.summary
            if !sumText.isEmpty {
                let sumX = Float(headerRect.minX) + 42 + nameW
                let availSum = max(30, CGFloat(rightEdge - sumX))
                ctx.drawText(sumText, xPt: sumX, lineTopPt: Float(headerRect.midY) - 7,
                             role: .mono, sizePt: CGFloat(11.5 * zoom), color: palette.textSecondary, opacity: alpha,
                             maxWidthPt: availSum, clipPt: rowClip, layer: .cards)
            }

            registerButton(ctx, HitRegion(id: hitId, rectPt: headerRect, clipRectPt: rowClip, zOrder: 5, role: .toggle,
                                         label: "\(tc.name) \(sumText)", isSelected: row.isExpanded),
                               radiusPt: 6, ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(hitId)

            if let wait = itemDetailWait(row) {
                if rect.height > headerRect.height + 6 {
                    drawReadWaitLine(wait, what: "the details", retryId: "head-retry:\(entry.id)",
                                     xPt: Float(rect.minX) + 19, yPt: Float(headerRect.maxY) + 3, alpha: alpha, ctx: ctx, clip: rowClip,
                                     palette: palette, hoveredID: hoveredID)
                }
            } else if row.isExpanded && rect.height > headerRect.height + 6 {
                drawToolCallDetail(
                    tc,
                    entryId: entry.id,
                    revision: entry.revision,
                    signature: entry.contentSignature,
                    blockIndex: index,
                    xPt: rect.minX + 19,
                    yPt: headerRect.maxY + 3,
                    widthPt: max(120, rect.width - 19),
                    alpha: alpha,
                    ctx: ctx,
                    clip: rowClip,
                    palette: palette,
                    zoom: zoom,
                    hoveredID: hoveredID
                )
            }

        case .reasoning(let subject, let vis, let lines, let durMs, let streaming, _):
            let hitId = "reason:\(entry.id)"
            let rowClip = (rowAnimById[row.id].map { rect.height < CGFloat($0.measuredHeight - 0.5) } ?? false)
                ? rect.intersection(clip)
                : clip
            let headerRect = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: min(24, rect.height))
            if hoveredID == hitId {
                ctx.addRect(headerRect, radiusPt: 6, fill: palette.codeHover.withAlpha(0.45), opacity: alpha, clipPt: rowClip, layer: .cards)
            }
            let leadSym = streaming ? "circle.dotted" : (row.isExpanded ? "chevron.down" : "chevron.right")
            _ = ctx.drawSymbol(leadSym, centerXPt: Float(headerRect.minX) + 8, centerYPt: Float(headerRect.midY),
                               pointSize: streaming ? 11 : 10, role: .semibold,
                               color: streaming ? palette.link : palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
            let durWord = durMs.map { $0 < 1000 ? "<1s" : "\($0 / 1000)s" }
            let baseLabel: String
            if streaming {
                baseLabel = "Thinking…"
            } else if vis == "summary" {
                baseLabel = "Thought" + (durWord.map { " for \($0)" } ?? "")
            } else {
                baseLabel = durWord.map { "Thought for \($0)" } ?? "Thought"
            }
            let fullLabel = subject.map { "\(baseLabel) · \($0)" } ?? baseLabel
            ctx.drawText(fullLabel, xPt: Float(headerRect.minX) + 22, yPt: Float(headerRect.midY) - 7,
                         role: .regular, sizePt: CGFloat(12 * zoom), color: palette.textSecondary, opacity: alpha,
                         maxWidthPt: max(80, headerRect.width - 32), clipPt: rowClip, layer: .cards)
            registerButton(ctx, HitRegion(id: hitId, rectPt: headerRect, clipRectPt: rowClip, zOrder: 5, role: .toggle,
                                         label: fullLabel, isSelected: row.isExpanded),
                               radiusPt: 6, ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(hitId)

            if let wait = itemDetailWait(row) {
                if rect.height > headerRect.height + 6 {
                    drawReadWaitLine(wait, what: "the details", retryId: "head-retry:\(entry.id)",
                                     xPt: Float(rect.minX) + 19, yPt: Float(headerRect.maxY) + 2, alpha: alpha, ctx: ctx, clip: rowClip,
                                     palette: palette, hoveredID: hoveredID)
                }
            } else if row.isExpanded && !lines.isEmpty && rect.height > headerRect.height + 6 {
                let rx = Float(rect.minX) + 19
                let rw = max(120, Float(rect.width) - 22)
                let wrapped = wrappedToolLines(
                    cacheKey: "reason:\(entry.id)#\(entry.revision)#\(entry.contentSignature)#\(Int(rw.rounded()))#\(zoomPercent)",
                    rawLines: lines,
                    widthPt: rw,
                    role: .regular,
                    sizePt: CGFloat(12.5 * zoom),
                    atlas: ctx.atlas
                )
                let lineH = 17.5 * zoom
                let contentH = Float(wrapped.count) * lineH + 6
                let maxBoxH = 180 * zoom
                let visibleH = min(contentH, maxBoxH)
                let bodyRect = CGRect(x: CGFloat(rx - 2), y: headerRect.maxY + 2, width: CGFloat(rw + 4), height: CGFloat(visibleH))
                let scrollId = "reason-scroll:\(entry.id)"
                let maxOff = max(0, contentH - visibleH)
                let scrollY: Float
                if maxOff > 0.5 {
                    let cur = nestedDrawOffset(scrollId, maxOffset: maxOff)
                    nestedVerticalZones.append(NestedScrollZone(id: scrollId, rectPt: bodyRect, maxOffsetY: maxOff))
                    scrollY = cur
                } else {
                    scrollY = 0
                }
                let bodyClip = bodyRect.intersection(rowClip)
                var lineOrd = 0
                var ry = Float(bodyRect.minY) + 2 - scrollY
                for wl in wrapped {
                    if ry + lineH >= Float(bodyRect.minY) - 4 && ry <= Float(bodyRect.maxY) + 4 {
                        ctx.drawText(wl, xPt: rx, yPt: ry, role: .regular, sizePt: CGFloat(12.5 * zoom),
                                     color: palette.textSecondary, opacity: alpha, clipPt: bodyClip, layer: .cards)
                        registerSelectableLine(SelectableLine(blockID: entry.id, blockIndex: index, lineOrdinal: lineOrd,
                                                              text: wl, rectPt: CGRect(x: CGFloat(rx), y: CGFloat(ry), width: CGFloat(rw), height: CGFloat(lineH)),
                                                              role: .regular, sizePt: CGFloat(12.5 * zoom)))
                    } else {
                        advanceSelectionCursor(over: wl)
                    }
                    lineOrd += 1
                    ry += lineH
                }
                if maxOff > 0.5 {
                    drawNestedScrollbarIfNeeded(zoneRect: bodyRect, scrollOffset: scrollY, contentH: contentH, ctx: ctx, clip: rowClip, palette: palette, alpha: alpha)
                }
            }

        case .statusEvent(let ev):
            drawEventRow(row, ev, index: index, rect: rect, alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
        }
    }

    private func toolKindSymbol(_ kind: String, displayType: String?) -> String {
        switch displayType ?? kind {
        case "shell", "execute": return "terminal"
        case "diff", "edit": return "pencil.line"
        case "read": return "doc.text"
        case "search": return "magnifyingglass"
        case "web", "fetch": return "globe"
        case "todo", "plan": return "checklist"
        case "task", "agent": return "person.2"
        case "delete": return "trash"
        case "think": return "sparkles"
        default: return "wrench.and.screwdriver"
        }
    }

    private func drawToolCallDetail(
        _ tc: ZeroKitChatTimeline.ToolCallData,
        entryId: String,
        revision: String,
        signature: Int,
        blockIndex: Int,
        xPt: CGFloat,
        yPt: CGFloat,
        widthPt: CGFloat,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) {
        var curY = yPt
        let bodyW = max(80, Float(widthPt) - 20)
        let widthInt = Int(bodyW.rounded())
        let monoSz = CGFloat(11.5 * zoom)
        let lineH = 16.5 * zoom
        let now = CACurrentMediaTime()

        // A view of its own first (a skill's arguments above what it returned), then the sections.
        if let view = tc.view {
            var lineOrd = 0
            let cardH = toolViewCardHeight(view, tc, entryId: entryId, revision: revision, widthPt: Float(widthPt), zoom: zoom,
                                           palette: palette, atlas: ctx.atlas)
            drawToolView(view, tc, key: "view", entryId: entryId, revision: revision, blockIndex: blockIndex, lineOrd: &lineOrd,
                         rect: CGRect(x: xPt, y: curY, width: widthPt, height: CGFloat(cardH)),
                         alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
            curY += CGFloat(cardH)
            if !tc.sections.isEmpty { curY += CGFloat(Self.toolCardGap) }
        }

        if tc.sections.count == 1 && tc.sections[0].style == .terminal {
            let sec = tc.sections[0]
            let headerH: Float = 28
            let wrapped = wrappedToolLines(
                cacheKey: "tool:\(entryId):\(sec.key)#\(revision)#\(signature)#\(widthInt)#\(zoomPercent)",
                rawLines: sec.lines,
                widthPt: bodyW,
                role: .mono,
                sizePt: monoSz,
                atlas: ctx.atlas
            )
            let contentH = sec.lines.isEmpty ? Float(0) : Float(wrapped.count) * lineH + 14
            let bodyH = sec.lines.isEmpty ? Float(0) : min(contentH, 175 * zoom)
            let cardH = headerH + bodyH
            let cardRect = CGRect(x: xPt, y: curY, width: widthPt, height: CGFloat(cardH))
            ctx.addRect(cardRect, radiusPt: Float(DesignTokens.Radius.tool), fill: palette.codeBg, border: palette.line,
                        borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)

            let headRect = CGRect(x: xPt, y: curY, width: widthPt, height: CGFloat(headerH))
            var rightX = Float(headRect.maxX) - 8
            if let copyCmd = sec.copyText, !copyCmd.isEmpty {
                let cmdCopyId = "copy:tool:\(entryId):cmd"
                let btnRect = CGRect(x: CGFloat(rightX - 22), y: headRect.midY - 10, width: 22, height: 20)
                let isHover = hoveredID == cmdCopyId
                let isCopied = copiedButtonID == cmdCopyId && now < copiedButtonUntil
                if isHover || isCopied {
                    ctx.addRect(btnRect, radiusPt: 5, fill: palette.codeHover, opacity: alpha, clipPt: clip, layer: .cards)
                }
                _ = ctx.drawSymbol(isCopied ? "checkmark" : "doc.on.doc", centerXPt: Float(btnRect.midX), centerYPt: Float(btnRect.midY),
                                   pointSize: 11, role: .medium, color: isCopied ? palette.success : palette.textSecondary,
                                   opacity: alpha, clipPt: clip, layer: .cards)
                copyCodeBodies[cmdCopyId] = copyCmd
                registerButton(ctx, HitRegion(id: cmdCopyId, rectPt: btnRect, clipRectPt: clip, zOrder: 9, role: .button, label: "Copy command"),
                                   radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
                interactiveHitIds.insert(cmdCopyId)
                rightX -= 28
            }
            if let badge = sec.statusBadge, !badge.isEmpty {
                let bw = Float(ctx.atlas.measureWidth(text: badge, role: .medium, sizePt: 11.5))
                rightX -= bw
                ctx.drawText(badge, xPt: rightX, lineTopPt: Float(headRect.midY) - 7, role: .medium, sizePt: 11.5,
                             color: sec.isStatusError ? palette.danger : palette.success, opacity: alpha, clipPt: clip, layer: .cards)
                rightX -= 8
            }
            let titleW = ctx.drawText(sec.title, xPt: Float(headRect.minX) + 10, lineTopPt: Float(headRect.midY) - 7,
                                      role: .medium, sizePt: CGFloat(11.5 * zoom), color: palette.textSecondary,
                                      opacity: alpha, clipPt: clip, layer: .cards)
            if let cmdLine = sec.headerCode, !cmdLine.isEmpty {
                let cmdX = Float(headRect.minX) + 18 + titleW
                ctx.drawText(cmdLine, xPt: cmdX, lineTopPt: Float(headRect.midY) - 7, role: .mono, sizePt: CGFloat(11.5 * zoom),
                             color: palette.textPrimary, opacity: alpha, maxWidthPt: max(30, CGFloat(rightX - cmdX)),
                             clipPt: clip, layer: .cards)
            }

            if bodyH > 0 {
                ctx.addRect(CGRect(x: xPt, y: headRect.maxY, width: widthPt, height: 0.75),
                            fill: palette.line, opacity: alpha, clipPt: clip, layer: .cards)
                let bodyRect = CGRect(x: xPt, y: headRect.maxY, width: widthPt, height: CGFloat(bodyH))
                let scrollId = "tool-scroll:\(entryId):\(sec.key)"
                let maxOff = max(0, contentH - bodyH)
                let scrollY: Float
                if maxOff > 0.5 {
                    let cur = nestedDrawOffset(scrollId, maxOffset: maxOff)
                    nestedVerticalZones.append(NestedScrollZone(id: scrollId, rectPt: bodyRect, maxOffsetY: maxOff))
                    scrollY = cur
                } else {
                    scrollY = 0
                }

                let bodyClip = bodyRect.intersection(clip)
                var lineOrd = 0
                var ly = Float(bodyRect.minY) + 7 - scrollY
                for wl in wrapped {
                    if ly + lineH >= Float(bodyRect.minY) - 4 && ly <= Float(bodyRect.maxY) + 4 {
                        ctx.drawText(wl, xPt: Float(bodyRect.minX) + 10, yPt: ly, role: .mono, sizePt: monoSz,
                                     color: palette.textSecondary, opacity: alpha, clipPt: bodyClip, layer: .cards)
                        registerSelectableLine(SelectableLine(blockID: entryId, blockIndex: blockIndex, lineOrdinal: lineOrd,
                                                              text: wl, rectPt: CGRect(x: bodyRect.minX + 10, y: CGFloat(ly), width: CGFloat(bodyW), height: CGFloat(lineH)),
                                                              role: .mono, sizePt: monoSz))
                    } else {
                        advanceSelectionCursor(over: wl)
                    }
                    lineOrd += 1
                    ly += lineH
                }

                if let outCopy = sec.bodyCopyText, !outCopy.isEmpty {
                    let outCopyId = "copy:tool:\(entryId):out"
                    let outBtn = CGRect(x: bodyRect.maxX - 30, y: bodyRect.minY + 5, width: 22, height: 20)
                    let isHover = hoveredID == outCopyId
                    let isCopied = copiedButtonID == outCopyId && now < copiedButtonUntil
                    if isHover || isCopied {
                        ctx.addRect(outBtn, radiusPt: 5, fill: palette.codeHover, opacity: alpha, clipPt: clip, layer: .cards)
                    }
                    _ = ctx.drawSymbol(isCopied ? "checkmark" : "doc.on.doc", centerXPt: Float(outBtn.midX), centerYPt: Float(outBtn.midY),
                                       pointSize: 10.5, role: .medium, color: isCopied ? palette.success : palette.textSecondary,
                                       opacity: alpha * (isHover || isCopied ? 1.0 : 0.72), clipPt: clip, layer: .cards)
                    copyCodeBodies[outCopyId] = outCopy
                    registerButton(ctx, HitRegion(id: outCopyId, rectPt: outBtn, clipRectPt: clip, zOrder: 9, role: .button, label: "Copy output"),
                                       radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
                    interactiveHitIds.insert(outCopyId)
                }

                if maxOff > 0.5 {
                    drawNestedScrollbarIfNeeded(zoneRect: bodyRect, scrollOffset: scrollY, contentH: contentH, ctx: ctx, clip: clip, palette: palette, alpha: alpha)
                }
            }
            curY = cardRect.maxY
        } else if !tc.sections.isEmpty {
            var prepared: [(sec: ZeroKitChatTimeline.ToolSection, wrapped: [String], contentH: Float, bodyH: Float)] = []
            var totalH: Float = 0
            for sec in tc.sections {
                let wrapped = wrappedToolLines(
                    cacheKey: "tool:\(entryId):\(sec.key)#\(revision)#\(signature)#\(widthInt)#\(zoomPercent)",
                    rawLines: sec.lines,
                    widthPt: bodyW,
                    role: .mono,
                    sizePt: monoSz,
                    atlas: ctx.atlas
                )
                let contentH = Float(max(1, wrapped.count)) * lineH + 12
                let bodyH = min(contentH, 185 * zoom)
                prepared.append((sec, wrapped, contentH, bodyH))
                totalH += 24 + bodyH
            }
            let cardRect = CGRect(x: xPt, y: curY, width: widthPt, height: CGFloat(totalH))
            ctx.addRect(cardRect, radiusPt: Float(DesignTokens.Radius.tool), fill: palette.codeBg, border: palette.line,
                        borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)

            var secY = curY
            var globalLineOrd = 0
            for (sIdx, item) in prepared.enumerated() {
                let sec = item.sec
                if sIdx > 0 {
                    ctx.addRect(CGRect(x: xPt, y: secY, width: widthPt, height: 0.75),
                                fill: palette.line, opacity: alpha, clipPt: clip, layer: .cards)
                }
                let secHead = CGRect(x: xPt, y: secY, width: widthPt, height: 24)
                ctx.drawText(sec.title, xPt: Float(secHead.minX) + 10, yPt: Float(secHead.midY) - 6.5,
                             role: .semibold, sizePt: CGFloat(10.5 * zoom), color: palette.textSecondary,
                             opacity: alpha, maxWidthPt: max(40, widthPt - 44), clipPt: clip, layer: .cards)
                if let copyVal = sec.copyText, !copyVal.isEmpty {
                    let copyId = "copy:tool:\(entryId):\(sec.key)"
                    let copyBtn = CGRect(x: secHead.maxX - 30, y: secHead.midY - 9.5, width: 22, height: 19)
                    let isHover = hoveredID == copyId
                    let isCopied = copiedButtonID == copyId && now < copiedButtonUntil
                    if isHover || isCopied {
                        ctx.addRect(copyBtn, radiusPt: 5, fill: palette.codeHover, opacity: alpha, clipPt: clip, layer: .cards)
                    }
                    _ = ctx.drawSymbol(isCopied ? "checkmark" : "doc.on.doc", centerXPt: Float(copyBtn.midX), centerYPt: Float(copyBtn.midY),
                                       pointSize: 10.5, role: .medium, color: isCopied ? palette.success : palette.textSecondary,
                                       opacity: alpha, clipPt: clip, layer: .cards)
                    copyCodeBodies[copyId] = copyVal
                    registerButton(ctx, HitRegion(id: copyId, rectPt: copyBtn, clipRectPt: clip, zOrder: 9, role: .button, label: "Copy \(sec.title.lowercased())"),
                                       radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
                    interactiveHitIds.insert(copyId)
                }

                let bodyRect = CGRect(x: xPt, y: secHead.maxY, width: widthPt, height: CGFloat(item.bodyH))
                let scrollId = "tool-scroll:\(entryId):\(sec.key)"
                let maxOff = max(0, item.contentH - item.bodyH)
                let scrollY: Float
                if maxOff > 0.5 {
                    let cur = nestedDrawOffset(scrollId, maxOffset: maxOff)
                    nestedVerticalZones.append(NestedScrollZone(id: scrollId, rectPt: bodyRect, maxOffsetY: maxOff))
                    scrollY = cur
                } else {
                    scrollY = 0
                }

                let bodyClip = bodyRect.intersection(clip)
                var jsonLines: [[ZeroKitCodeHighlighter.Span]]? = nil
                if sec.isJSON {
                    let hlKey = "tool:\(entryId):\(sec.key)#\(revision)#\(signature)#\(widthInt)#\(zoomPercent)"
                    if let cached = toolHighlightedSpansCache[hlKey] {
                        jsonLines = cached
                    } else {
                        let built = ZeroKitCodeHighlighter.highlight(lines: item.wrapped, language: "json")
                        toolHighlightedSpansCache[hlKey] = built
                        jsonLines = built
                    }
                }
                var ly = Float(bodyRect.minY) + 4 - scrollY
                for (wIdx, wl) in item.wrapped.enumerated() {
                    if ly + lineH >= Float(bodyRect.minY) - 4 && ryOrLess(ly, maxY: Float(bodyRect.maxY) + 4) {
                        if let jsonLines, wIdx < jsonLines.count {
                            ctx.drawCodeLine(jsonLines[wIdx], xPt: Float(bodyRect.minX) + 10, yPt: ly, role: .mono, sizePt: monoSz,
                                             opacity: alpha, clipPt: bodyClip, layer: .cards) { syntaxColor(for: $0, palette: palette) }
                        } else {
                            ctx.drawText(wl, xPt: Float(bodyRect.minX) + 10, yPt: ly, role: .mono, sizePt: monoSz,
                                         color: palette.textPrimary, opacity: alpha, clipPt: bodyClip, layer: .cards)
                        }
                        registerSelectableLine(SelectableLine(blockID: entryId, blockIndex: blockIndex, lineOrdinal: globalLineOrd,
                                                              text: wl, rectPt: CGRect(x: bodyRect.minX + 10, y: CGFloat(ly), width: CGFloat(bodyW), height: CGFloat(lineH)),
                                                              role: .mono, sizePt: monoSz))
                    } else {
                        advanceSelectionCursor(over: wl)
                    }
                    globalLineOrd += 1
                    ly += lineH
                }

                if maxOff > 0.5 {
                    drawNestedScrollbarIfNeeded(zoneRect: bodyRect, scrollOffset: scrollY, contentH: item.contentH, ctx: ctx, clip: clip, palette: palette, alpha: alpha)
                }
                secY = bodyRect.maxY
            }
            curY = cardRect.maxY
        }

        var contentOrd = 1 << 18
        for (i, cv) in tc.contentViews.enumerated() {
            if curY > yPt { curY += CGFloat(Self.toolCardGap) }
            let cardH = toolViewCardHeight(cv, tc, entryId: entryId, revision: revision, widthPt: Float(widthPt), zoom: zoom,
                                           palette: palette, atlas: ctx.atlas)
            drawToolView(cv, tc, key: "body\(i)", entryId: entryId, revision: revision, blockIndex: blockIndex, lineOrd: &contentOrd,
                         rect: CGRect(x: xPt, y: curY, width: widthPt, height: CGFloat(cardH)),
                         alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
            curY += CGFloat(cardH)
        }

        if !tc.diffFiles.isEmpty {
            var lineOrd = 0
            for (fIdx, raw) in tc.diffFiles.enumerated() {
                let df = resolvedDiff(raw)
                if fIdx > 0 { curY += 6 }
                let diffKey = "\(entryId):\(fIdx)"
                let bodyH = df.rows.isEmpty ? Float(22) : diffBodyHeight(df, key: diffKey, zoom: zoom)
                let cardRect = CGRect(x: xPt, y: curY, width: widthPt, height: CGFloat(26 + bodyH + diffTailH(df)))
                if let body = df.content {
                    // Read whole on open, then drawn as any diff.
                    wantContent(body.content, whole: true, atEnd: true)
                    drawContentTail(body, whole: true, what: "the diff", retryId: "content-retry:\(entryId):diff\(fIdx)", xPt: Float(xPt) + 10,
                                    yPt: Float(cardRect.maxY) - readWaitLineH - 1, alpha: alpha, ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
                }
                ctx.addRect(cardRect, radiusPt: Float(DesignTokens.Radius.tool), fill: palette.codeBg, border: palette.line,
                            borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)
                let headRect = CGRect(x: xPt, y: curY, width: widthPt, height: 26)
                var rx = Float(headRect.maxX) - 8
                let pathCopyId = "copy:diff:\(entryId):\(fIdx)"
                let pBtn = CGRect(x: CGFloat(rx - 22), y: headRect.midY - 9.5, width: 22, height: 19)
                let pHover = hoveredID == pathCopyId
                let pCopied = copiedButtonID == pathCopyId && now < copiedButtonUntil
                if pHover || pCopied {
                    ctx.addRect(pBtn, radiusPt: 5, fill: palette.codeHover, opacity: alpha, clipPt: clip, layer: .cards)
                }
                _ = ctx.drawSymbol(pCopied ? "checkmark" : "doc.on.doc", centerXPt: Float(pBtn.midX), centerYPt: Float(pBtn.midY),
                                   pointSize: 10.5, role: .medium, color: pCopied ? palette.success : palette.textSecondary,
                                   opacity: alpha, clipPt: clip, layer: .cards)
                copyCodeBodies[pathCopyId] = df.path
                registerButton(ctx, HitRegion(id: pathCopyId, rectPt: pBtn, clipRectPt: clip, zOrder: 9, role: .button, label: "Copy path"),
                                   radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
                interactiveHitIds.insert(pathCopyId)
                rx -= 28

                if let rem = df.removed, rem > 0 {
                    let s = "−\(rem)"
                    let sw = Float(ctx.atlas.measureWidth(text: s, role: .monoMedium, sizePt: 11))
                    rx -= sw
                    ctx.drawText(s, xPt: rx, lineTopPt: Float(headRect.midY) - 6.5, role: .monoMedium, sizePt: 11,
                                 color: palette.diffRemoveText, opacity: alpha, clipPt: clip, layer: .cards)
                    rx -= 6
                }
                if let add = df.added, add > 0 {
                    let s = "+\(add)"
                    let sw = Float(ctx.atlas.measureWidth(text: s, role: .monoMedium, sizePt: 11))
                    rx -= sw
                    ctx.drawText(s, xPt: rx, lineTopPt: Float(headRect.midY) - 6.5, role: .monoMedium, sizePt: 11,
                                 color: palette.diffAddText, opacity: alpha, clipPt: clip, layer: .cards)
                    rx -= 6
                }
                // The path is a link to the file at the edit's first numbered line, as a read's path is; a file the edit
                // deleted or moved away is no longer there.
                let pathX = Float(headRect.minX) + 10
                let pathTop = Float(headRect.midY) - 7
                let pathSz = CGFloat(11.5 * zoom)
                let linked = df.op != "delete" && df.op != "move"
                let shownPath = middleTruncated(displayPath(df.path), maxW: max(40, rx - pathX - 4), role: .mono, sizePt: pathSz, atlas: ctx.atlas)
                let pathW = ctx.drawText(shownPath, xPt: pathX, lineTopPt: pathTop, role: .mono, sizePt: pathSz,
                                         color: linked ? palette.link : palette.textPrimary, opacity: alpha, clipPt: clip, layer: .cards)
                if linked {
                    registerToolLink("link:diff:\(entryId):\(fIdx)", url: df.path, line: df.rows.lazy.compactMap(\.new).first, label: df.path,
                                     rect: CGRect(x: CGFloat(pathX) - 2, y: headRect.minY + 3, width: CGFloat(pathW) + 4, height: headRect.height - 6),
                                     underlineW: CGFloat(pathW), underlineY: CGFloat(pathTop + 15 * zoom), ctx: ctx, clip: clip, palette: palette,
                                     alpha: alpha, hoveredID: hoveredID)
                }
                ctx.addRect(CGRect(x: xPt, y: headRect.maxY, width: widthPt, height: 0.75),
                            fill: palette.line, opacity: alpha, clipPt: clip, layer: .cards)

                let bodyRect = CGRect(x: xPt, y: headRect.maxY, width: widthPt, height: CGFloat(bodyH))
                if df.rows.isEmpty {
                    let note = df.op == "delete" ? "Deleted file" : "No inline diff"
                    ctx.drawText(note, xPt: Float(bodyRect.minX) + 10, yPt: Float(bodyRect.minY) + 4,
                                 role: .regular, sizePt: 11.5, color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
                } else {
                    drawDiffBody(df, key: diffKey, entryId: entryId, blockIndex: blockIndex, lineOrd: &lineOrd, bodyRect: bodyRect,
                                 alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
                }
                curY = cardRect.maxY
            }
        }

        if !tc.todoSteps.isEmpty {
            let cardH = 12 + Float(tc.todoSteps.count) * (20 * zoom)
            let cardRect = CGRect(x: xPt, y: curY, width: widthPt, height: CGFloat(cardH))
            ctx.addRect(cardRect, radiusPt: Float(DesignTokens.Radius.tool), fill: palette.codeBg, border: palette.line,
                        borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)
            var sy = Float(cardRect.minY) + 6
            for st in tc.todoSteps {
                let done = st.status == "completed" || st.status == "done"
                let active = st.status == "in_progress"
                let sym = done ? "checkmark.circle.fill" : (active ? "record.circle" : "circle")
                let col = done ? palette.success : (active ? palette.link : palette.textSecondary)
                _ = ctx.drawSymbol(sym, centerXPt: Float(cardRect.minX) + 16, centerYPt: sy + 9 * zoom,
                                   pointSize: 11, role: .medium, color: col, opacity: alpha, clipPt: clip, layer: .cards)
                ctx.drawText(st.text, xPt: Float(cardRect.minX) + 28, yPt: sy + 2, role: .regular, sizePt: CGFloat(12 * zoom),
                             color: done ? palette.textSecondary : palette.textPrimary, opacity: alpha,
                             maxWidthPt: max(40, widthPt - 38), clipPt: clip, layer: .cards)
                sy += 20 * zoom
            }
            curY = cardRect.maxY
        }

        for (imgIdx, imgSrc) in tc.images.enumerated() {
            curY += 4
            let ih = drawImageBlock(source: imgSrc, alt: "Tool output image", hitId: "tool-img:\(entryId):\(imgIdx)",
                                    xPt: Float(xPt), yPt: Float(curY), widthPt: Float(widthPt - 12),
                                    alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom)
            curY += CGFloat(ih) + 4
        }

        if let extra = tc.extraView {
            if curY > yPt { curY += CGFloat(Self.toolCardGap) }
            var lineOrd = 1 << 19
            let cardH = toolViewCardHeight(extra, tc, entryId: entryId, revision: revision, widthPt: Float(widthPt), zoom: zoom,
                                           palette: palette, atlas: ctx.atlas)
            drawToolView(extra, tc, key: "extra", entryId: entryId, revision: revision, blockIndex: blockIndex, lineOrd: &lineOrd,
                         rect: CGRect(x: xPt, y: curY, width: widthPt, height: CGFloat(cardH)),
                         alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
            curY += CGFloat(cardH)
        }

        if tc.sections.isEmpty && tc.diffFiles.isEmpty && tc.todoSteps.isEmpty && tc.images.isEmpty && tc.view == nil && tc.contentViews.isEmpty,
           let err = tc.error, !err.isEmpty {
            let errRect = CGRect(x: xPt, y: curY, width: widthPt, height: 30)
            ctx.addRect(errRect, radiusPt: Float(DesignTokens.Radius.tool), fill: palette.codeBg, border: palette.danger.withAlpha(0.5),
                        borderWidthPt: 0.75, opacity: alpha, clipPt: clip, layer: .cards)
            ctx.drawText(err, xPt: Float(errRect.minX) + 10, yPt: Float(errRect.minY) + 8,
                         role: .monoMedium, sizePt: CGFloat(11 * zoom), color: palette.danger, opacity: alpha,
                         maxWidthPt: max(40, widthPt - 20), clipPt: clip, layer: .cards)
        }
    }

    // MARK: - Event rows

    /// An event row's line; one that opens is as tall as a tool row's header.
    static let eventRowH: Float = 26
    /// A gap's card: its line, then the Retry line or what the gap is.
    static let gapCardH: Float = 50

    /// The cards an opened event row shows: a run's earlier notices, else the event's own.
    private func eventCards(_ row: ZeroKitChatTimeline.DisplayRow, _ ev: ZeroKitChatTimeline.StatusEvent) -> [ZeroKitChatTimeline.ToolView] {
        row.earlier.isEmpty ? ev.opened : [ZeroKitChatTimeline.noticeRunView(row.earlier)]
    }

    private func eventCardsHeight(_ cards: [ZeroKitChatTimeline.ToolView], rowId: String, revision: String, widthPt: Float, zoom: Float,
                                  palette: ResolvedColors, atlas: GlyphAtlas?) -> Float {
        cards.enumerated().reduce(Float(0)) { h, c in
            h + (c.offset > 0 ? Self.toolCardGap : 0)
                + toolViewCardHeight(c.element, nil, entryId: rowId, revision: revision, widthPt: widthPt, zoom: zoom, palette: palette, atlas: atlas)
        }
    }

    /// A recap's text as far as its body held by reference is read (its preview before).
    private func recapText(_ recap: ZeroKitChatTimeline.Recap) -> String {
        guard let body = recap.content, let loaded = timeline.loadedContent[body.content.key] else { return recap.text }
        return loaded.text.trimmingCharacters(in: .whitespacesAndNewlines)
    }

    private func recapLines(_ row: ZeroKitChatTimeline.DisplayRow, _ recap: ZeroKitChatTimeline.Recap, widthPt: Float, zoom: Float, atlas: GlyphAtlas?) -> [String] {
        let text = recapText(recap)
        let w = max(60, widthPt - 20)
        return wrappedToolLines(cacheKey: "recap:\(row.id)#\(text.count)#\(text.hashValue)#\(Int(w.rounded()))#\(zoomPercent)",
                                rawLines: text.isEmpty ? [] : text.components(separatedBy: "\n"), widthPt: w, role: .regular,
                                sizePt: CGFloat(12 * zoom), atlas: atlas)
    }

    private func recapTailH(_ recap: ZeroKitChatTimeline.Recap) -> Float {
        guard let body = recap.content, timeline.contentTail(body.content) != nil else { return 0 }
        return readWaitLineH
    }

    /// A side question's words as far as its body held by reference is read (its preview before).
    private func asideQuestion(_ a: ZeroKitChatTimeline.Aside) -> String? {
        guard let body = a.questionContent, let loaded = timeline.loadedContent[body.content.key] else { return a.question }
        let t = loaded.text.trimmingCharacters(in: .whitespacesAndNewlines)
        return t.isEmpty ? nil : t
    }

    /// A side question's selectable text: the question's lines, then the answer's Markdown as its blocks read.
    private func asideSelectionLines(_ a: ZeroKitChatTimeline.Aside) -> [String] {
        var out = asideQuestion(a)?.components(separatedBy: "\n") ?? []
        if let answer = a.answer, case let blocks = planBlocks(answer, nil), !blocks.isEmpty {
            out += ZeroKitMarkdown.SelectionText(blocks: blocks).text.components(separatedBy: "\n")
        }
        return out
    }

    private func asideQuestionLines(_ row: ZeroKitChatTimeline.DisplayRow, _ a: ZeroKitChatTimeline.Aside, widthPt: Float, zoom: Float,
                                    atlas: GlyphAtlas?) -> [String] {
        guard let q = asideQuestion(a) else { return [] }
        let w = max(60, widthPt - 20)
        return wrappedToolLines(cacheKey: "aside:\(row.id)#\(q.count)#\(q.hashValue)#\(Int(w.rounded()))#\(zoomPercent)",
                                rawLines: q.components(separatedBy: "\n"), widthPt: w, role: .medium, sizePt: CGFloat(12 * zoom), atlas: atlas)
    }

    /// A side question's block: "Aside" (and its state's word) on the first line, the question's lines, the answer's
    /// Markdown blocks 6 pt under them, a read's tail line under a body held by reference until it is read whole.
    private func asideHeight(_ row: ZeroKitChatTimeline.DisplayRow, _ a: ZeroKitChatTimeline.Aside, widthPt: Float, zoom: Float,
                             palette: ResolvedColors, atlas: GlyphAtlas?) -> Float {
        let lines = asideQuestionLines(row, a, widthPt: widthPt, zoom: zoom, atlas: atlas)
        let tails = [a.questionContent, a.answer?.content].compactMap { $0 }.filter { timeline.contentTail($0.content) != nil }
        var h: Float = 24 + Float(lines.count) * 17 * zoom + Float(tails.count) * readWaitLineH
        let blocks = a.answer.map { planBlocks($0, nil) } ?? []
        for (i, b) in blocks.enumerated() {
            h += (i > 0 || !lines.isEmpty ? 6 : 0) + measureMarkdownBlock(b, blockKey: "\(row.id):aside:\(i)", revision: row.entry.revision,
                                                                          widthPt: max(40, widthPt - 20), zoom: zoom, palette: palette, atlas: atlas)
        }
        return h + 8
    }

    private func eventRowHeight(_ row: ZeroKitChatTimeline.DisplayRow, _ ev: ZeroKitChatTimeline.StatusEvent, widthPt: Float, zoom: Float,
                                palette: ResolvedColors, atlas: GlyphAtlas?) -> Float {
        if let aside = ev.aside { return asideHeight(row, aside, widthPt: widthPt, zoom: zoom, palette: palette, atlas: atlas) }
        if let recap = ev.recap {
            let lines = recapLines(row, recap, widthPt: widthPt, zoom: zoom, atlas: atlas)
            let cut = lines.count > ZeroKitChatTimeline.recapLines
            let shown = cut && !row.isExpanded ? ZeroKitChatTimeline.recapLines : lines.count
            return 24 + Float(shown) * 17 * zoom + (cut ? 22 : 0) + recapTailH(recap) + 8
        }
        if ev.gap != nil { return Self.gapCardH }
        if ev.isCard { return ev.detail?.isEmpty == false ? 42 : 28 }
        let cards = eventCards(row, ev)
        guard !cards.isEmpty else { return ev.detail?.isEmpty == false ? 36 : 24 }
        guard row.isExpanded else { return Self.eventRowH }
        return Self.eventRowH + 3 + eventCardsHeight(cards, rowId: row.id, revision: row.entry.revision, widthPt: max(120, widthPt - 19),
                                                     zoom: zoom, palette: palette, atlas: atlas) + 6
    }

    /// A title cut in the middle to fit `maxW`; a route ("a → b") keeps its arrow, each side cut in its middle.
    private func routeTruncated(_ text: String, maxW: Float, role: FontRole, sizePt: CGFloat, atlas: GlyphAtlas) -> String {
        let parts = text.components(separatedBy: " → ")
        guard parts.count == 2, Float(atlas.measureWidth(text: text, role: role, sizePt: sizePt)) > maxW else {
            return middleTruncated(text, maxW: maxW, role: role, sizePt: sizePt, atlas: atlas)
        }
        let side = (maxW - Float(atlas.measureWidth(text: " → ", role: role, sizePt: sizePt))) / 2
        return middleTruncated(parts[0], maxW: side, role: role, sizePt: sizePt, atlas: atlas) + " → "
            + middleTruncated(parts[1], maxW: side, role: role, sizePt: sizePt, atlas: atlas)
    }

    /// A sub-agent's Open ↗ pill ending at `rightX`: its width, 0 when the row leads to no sub-agent's conversation.
    private func drawEventSubagentPill(_ entry: ZeroKitChatTimeline.Entry, rightX: CGFloat, midY: CGFloat, ctx: RenderContext, clip: CGRect,
                                       palette: ResolvedColors, alpha: Float, hoveredID: String?) -> CGFloat {
        guard entry.subagentTarget != nil || !timeline.header.tasks.isEmpty, let sub = timeline.childConversation(for: entry) else { return 0 }
        let subHitId = "subagent:\(entry.id)"
        let pillLabel = "Open ↗"
        let pw = CGFloat(ctx.atlas.measureWidth(text: pillLabel, role: .medium, sizePt: 11)) + 12
        let pillRect = CGRect(x: rightX - pw, y: midY - 9.5, width: pw, height: 19)
        let fill = hoveredID == subHitId ? palette.codeHover : palette.link.withAlpha(0.14)
        ctx.addRect(pillRect, radiusPt: 6, fill: fill, border: palette.link.withAlpha(0.55), borderWidthPt: 0.75,
                    opacity: alpha, clipPt: clip, layer: .cards)
        ctx.drawText(pillLabel, xPt: Float(pillRect.minX) + 6, yPt: Float(pillRect.minY) + 3,
                     role: .medium, sizePt: 11, color: palette.link, opacity: alpha, clipPt: clip, layer: .cards)
        subagentActions[subHitId] = sub
        registerButton(ctx, HitRegion(id: subHitId, rectPt: pillRect, clipRectPt: clip, zOrder: 9, role: .button, label: "Open \(sub.title)"),
                       radiusPt: 6, ink: palette.textPrimary, opacity: alpha)
        interactiveHitIds.insert(subHitId)
        return pw
    }

    /// An event row: a recap's card cut to its first lines, a side question's block, a gap's card with Retry, an
    /// error's card, a line that opens to its cards (a command's output, a peer message's fields and payload, a run's
    /// earlier notices), or a plain line.
    private func drawEventRow(_ row: ZeroKitChatTimeline.DisplayRow, _ ev: ZeroKitChatTimeline.StatusEvent, index: Int, rect: CGRect, alpha: Float,
                              ctx: RenderContext, clip: CGRect, palette: ResolvedColors, zoom: Float, hoveredID: String?) {
        let entry = row.entry
        let rowClip = (rowAnimById[row.id].map { rect.height < CGFloat($0.measuredHeight - 0.5) } ?? false) ? rect.intersection(clip) : clip

        if let recap = ev.recap {
            ctx.addRect(rect, radiusPt: 8, fill: palette.codeBg.withAlpha(0.5), border: palette.line, borderWidthPt: 0.5,
                        opacity: alpha, clipPt: rowClip, layer: .cards)
            ctx.drawText("Recap", xPt: Float(rect.minX) + 10, yPt: Float(rect.minY) + 6, role: .semibold, sizePt: CGFloat(11 * zoom),
                         color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
            if let body = recap.content { wantContent(body.content, whole: true, atEnd: true) }
            let lines = recapLines(row, recap, widthPt: Float(rect.width), zoom: zoom, atlas: ctx.atlas)
            let cut = lines.count > ZeroKitChatTimeline.recapLines
            let lineH = 17 * zoom
            var y = Float(rect.minY) + 24
            for (k, line) in lines.prefix(cut && !row.isExpanded ? ZeroKitChatTimeline.recapLines : lines.count).enumerated() {
                let w = ctx.drawText(line, xPt: Float(rect.minX) + 10, lineTopPt: y, role: .regular, sizePt: CGFloat(12 * zoom),
                                     color: palette.textPrimary, opacity: alpha, clipPt: rowClip, layer: .cards)
                registerSelectableLine(SelectableLine(blockID: row.id, blockIndex: index, lineOrdinal: k, text: line,
                                                      rectPt: CGRect(x: rect.minX + 10, y: CGFloat(y), width: CGFloat(w), height: CGFloat(lineH)),
                                                      role: .regular, sizePt: CGFloat(12 * zoom)))
                y += lineH
            }
            if cut {
                let label = row.isExpanded ? "Show less" : "Show more"
                let hitId = "ev:\(row.id)"
                let lw = ctx.drawText(label, xPt: Float(rect.minX) + 10, lineTopPt: y + 3, role: .medium, sizePt: 11.5,
                                      color: palette.link, opacity: alpha, clipPt: rowClip, layer: .cards)
                let r = CGRect(x: rect.minX + 6, y: CGFloat(y), width: CGFloat(lw) + 8, height: 22)
                if hoveredID == hitId {
                    ctx.addRect(CGRect(x: rect.minX + 10, y: CGFloat(y + 18), width: CGFloat(lw), height: 1), fill: palette.link,
                                opacity: alpha, clipPt: rowClip, layer: .cards)
                }
                registerHit(ctx, HitRegion(id: hitId, rectPt: r, clipRectPt: rowClip, zOrder: 8, role: .button, label: label, isSelected: row.isExpanded))
                interactiveHitIds.insert(hitId)
                y += 22
            }
            if let body = recap.content {
                drawContentTail(body, whole: true, what: "the recap", retryId: "content-retry:\(row.id):recap", xPt: Float(rect.minX) + 10,
                                yPt: y, alpha: alpha, ctx: ctx, clip: rowClip, palette: palette, hoveredID: hoveredID)
            }
            return
        }

        if let aside = ev.aside {
            // Beside the turn: a quiet card in the recap's style, never a bubble or an answer, nothing to press.
            ctx.addRect(rect, radiusPt: 8, fill: palette.codeBg.withAlpha(0.5), border: palette.line, borderWidthPt: 0.5,
                        opacity: alpha, clipPt: rowClip, layer: .cards)
            let x = Float(rect.minX) + 10
            let lw = ctx.drawText("Aside", xPt: x, yPt: Float(rect.minY) + 6, role: .semibold, sizePt: CGFloat(11 * zoom),
                                  color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
            if let word = aside.stateWord {
                ctx.drawText(word, xPt: x + lw + 8, yPt: Float(rect.minY) + 6, role: .regular, sizePt: CGFloat(11 * zoom),
                             color: aside.state == "failed" ? palette.danger : palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
            }
            for body in [aside.questionContent, aside.answer?.content].compactMap({ $0 }) { wantContent(body.content, whole: true, atEnd: true) }
            let lineH = 17 * zoom
            var y = Float(rect.minY) + 24
            let lines = asideQuestionLines(row, aside, widthPt: Float(rect.width), zoom: zoom, atlas: ctx.atlas)
            for (k, line) in lines.enumerated() {
                let w = ctx.drawText(line, xPt: x, lineTopPt: y, role: .medium, sizePt: CGFloat(12 * zoom),
                                     color: palette.textPrimary, opacity: alpha, clipPt: rowClip, layer: .cards)
                registerSelectableLine(SelectableLine(blockID: row.id, blockIndex: index, lineOrdinal: k, text: line,
                                                      rectPt: CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(w), height: CGFloat(lineH)),
                                                      role: .medium, sizePt: CGFloat(12 * zoom)))
                y += lineH
            }
            if let body = aside.questionContent, timeline.contentTail(body.content) != nil {
                drawContentTail(body, whole: true, what: "the question", retryId: "content-retry:\(row.id):aside-q", xPt: x, yPt: y,
                                alpha: alpha, ctx: ctx, clip: rowClip, palette: palette, hoveredID: hoveredID)
                y += readWaitLineH
            }
            let textW = max(40, Float(rect.width) - 20)
            for (i, b) in (aside.answer.map { planBlocks($0, nil) } ?? []).enumerated() {
                if i > 0 || !lines.isEmpty { y += 6 }
                let sub = "\(row.id):aside:\(i)"
                let bh = measureMarkdownBlock(b, blockKey: sub, revision: entry.revision, widthPt: textW, zoom: zoom, palette: palette, atlas: ctx.atlas)
                if y + bh >= Float(clip.minY) - 80 && y <= Float(clip.maxY) + 80 {
                    var ord = (i + 1) << 20
                    _ = drawMarkdownBlock(b, blockID: row.id, blockSubKey: sub, revision: entry.revision, blockIndex: index, lineOrd: &ord,
                                          xPt: x, yPt: y, widthPt: textW, alpha: alpha, ctx: ctx, clip: rowClip, palette: palette,
                                          zoom: zoom, hoveredID: hoveredID)
                }
                y += bh
            }
            if let body = aside.answer?.content {
                drawContentTail(body, whole: true, what: "the answer", retryId: "content-retry:\(row.id):aside-a", xPt: x, yPt: y,
                                alpha: alpha, ctx: ctx, clip: rowClip, palette: palette, hoveredID: hoveredID)
            }
            return
        }

        if ev.isCard {
            ctx.addRect(rect, radiusPt: 8, fill: palette.codeBg.withAlpha(0.5), border: palette.line, borderWidthPt: 0.5,
                        opacity: alpha, clipPt: rowClip, layer: .cards)
            let badgeColor = ev.isError ? palette.danger : palette.textSecondary
            let bw = ctx.drawText(ev.badge, xPt: Float(rect.minX) + 10, yPt: Float(rect.minY) + 6, role: .semibold,
                                  sizePt: CGFloat(11 * zoom), color: badgeColor, opacity: alpha, clipPt: rowClip, layer: .cards)
            let pw = drawEventSubagentPill(entry, rightX: rect.maxX - 10, midY: rect.minY + 14, ctx: ctx, clip: rowClip, palette: palette,
                                           alpha: alpha, hoveredID: hoveredID)
            let rightX = Float(rect.maxX) - 10 - Float(pw) - (pw > 0 ? 8 : 0)
            let titleX = Float(rect.minX) + 18 + bw
            let tw = ctx.drawText(ev.title, xPt: titleX, yPt: Float(rect.minY) + 6, role: .regular,
                                  sizePt: CGFloat(11.5 * zoom), color: ev.isError ? palette.danger : palette.textPrimary,
                                  opacity: alpha, maxWidthPt: CGFloat(max(60, rightX - titleX)), clipPt: rowClip, layer: .cards)
            guard let gap = ev.gap else {
                if let detail = ev.detail, !detail.isEmpty {
                    ctx.drawText(detail, xPt: Float(rect.minX) + 10, yPt: Float(rect.minY) + 22, role: .mono,
                                 sizePt: CGFloat(10.5 * zoom), color: palette.textSecondary, opacity: alpha,
                                 maxWidthPt: CGFloat(max(60, rightX - Float(rect.minX) - 10)), clipPt: rowClip, layer: .cards)
                }
                return
            }
            if let detail = ev.detail, !detail.isEmpty, rightX - (titleX + tw) > 40 {
                ctx.drawText("· " + detail, xPt: titleX + tw + 6, yPt: Float(rect.minY) + 6, role: .regular, sizePt: CGFloat(11.5 * zoom),
                             color: palette.textSecondary, opacity: alpha, maxWidthPt: CGFloat(rightX - titleX - tw - 6), clipPt: rowClip, layer: .cards)
            }
            let lineX = Float(rect.minX) + 10, lineY = Float(rect.minY) + 22
            guard gap.retryable && timeline.header.capabilities.canReread else {
                ctx.drawText(gap.note, xPt: lineX, yPt: lineY + 4, role: .regular, sizePt: 11.5, color: palette.textSecondary, opacity: alpha,
                             maxWidthPt: CGFloat(max(60, Float(rect.maxX) - 10 - lineX)), clipPt: rowClip, layer: .cards)
                return
            }
            let retryId = "gap-retry:\(entry.id)"
            switch gapRetries[entry.id] {
            case .busy?, .recovered?:
                drawReadWaitLine(.loading, what: "", retryId: retryId, xPt: lineX, yPt: lineY, alpha: alpha, ctx: ctx, clip: rowClip,
                                 palette: palette, hoveredID: hoveredID)
            case .failed(let why)?:
                drawReadWaitLine(.failed, what: "", prefix: why, retryId: retryId, xPt: lineX, yPt: lineY, alpha: alpha, ctx: ctx, clip: rowClip,
                                 palette: palette, hoveredID: hoveredID)
            case nil:
                drawReadWaitLine(.failed, what: "these records", retryId: retryId, xPt: lineX, yPt: lineY, alpha: alpha, ctx: ctx, clip: rowClip,
                                 palette: palette, hoveredID: hoveredID)
            }
            return
        }

        let cards = eventCards(row, ev)
        let opens = !cards.isEmpty
        let lineH: CGFloat = opens ? CGFloat(Self.eventRowH) : 24
        let headerRect = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: min(lineH, rect.height))
        let hitId = "ev:\(row.id)"
        if opens && hoveredID == hitId {
            ctx.addRect(headerRect, radiusPt: 6, fill: palette.codeHover.withAlpha(0.45), opacity: alpha, clipPt: rowClip, layer: .cards)
        }
        let sym = ev.symbol ?? (ev.isError ? "xmark.circle.fill" : "checkmark.circle.fill")
        let symColor: SIMD4<Float> = ev.badge == "Peer" ? palette.link : ev.symbol == nil ? (ev.isError ? palette.danger : palette.success)
            : ev.words != nil && ev.badge == "Hook" ? palette.danger : palette.textSecondary
        let textX: Float
        if opens {
            _ = ctx.drawSymbol(row.isExpanded ? "chevron.down" : "chevron.right", centerXPt: Float(headerRect.minX) + 8, centerYPt: Float(headerRect.midY),
                               pointSize: 10, role: .semibold, color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
            _ = ctx.drawSymbol(sym, centerXPt: Float(headerRect.minX) + 23, centerYPt: Float(headerRect.midY),
                               pointSize: 11, role: .medium, color: symColor, opacity: alpha, clipPt: rowClip, layer: .cards)
            textX = Float(headerRect.minX) + 34
        } else {
            _ = ctx.drawSymbol(sym, centerXPt: Float(rect.minX) + 9, centerYPt: Float(rect.minY) + 12,
                               pointSize: 11, role: .medium, color: symColor, opacity: alpha, clipPt: rowClip, layer: .cards)
            textX = Float(rect.minX) + 22
        }
        let midY = opens ? headerRect.midY : rect.minY + 12
        let pw = drawEventSubagentPill(entry, rightX: rect.maxX - 6, midY: midY, ctx: ctx, clip: rowClip, palette: palette, alpha: alpha, hoveredID: hoveredID)
        var rightX = Float(rect.maxX) - 6 - Float(pw) - (pw > 0 ? 8 : 0)
        let words = row.earlier.isEmpty ? ev.words : "\(row.earlier.count + 1) notices"
        if let words, !words.isEmpty {
            let ww = Float(ctx.atlas.measureWidth(text: words, role: .regular, sizePt: CGFloat(11.5 * zoom)))
            if rightX - ww - textX > 80 {
                rightX -= ww
                ctx.drawText(words, xPt: rightX, lineTopPt: Float(midY) - 7.5 * zoom, role: .regular, sizePt: CGFloat(11.5 * zoom),
                             color: ev.badge == "Hook" ? palette.danger : palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
                rightX -= 8
            }
        }
        let titleSz = CGFloat(12.5 * zoom)
        let hasDetail = ev.detail?.isEmpty == false
        if opens {
            // One line: the title (a route cut in the middle) and the quiet first line of what it opens to.
            let titleMax = (rightX - textX) * (hasDetail ? 0.6 : 1)
            let shown = routeTruncated(ev.title, maxW: titleMax, role: .medium, sizePt: titleSz, atlas: ctx.atlas)
            let tw = ctx.drawText(shown, xPt: textX, lineTopPt: Float(midY) - 7.5 * zoom, role: .medium, sizePt: titleSz,
                                  color: palette.textPrimary, opacity: alpha, clipPt: rowClip, layer: .cards)
            if let detail = ev.detail, hasDetail, rightX - (textX + tw + 8) > 30 {
                ctx.drawText(detail, xPt: textX + tw + 8, lineTopPt: Float(midY) - 7 * zoom, role: .regular, sizePt: CGFloat(11.5 * zoom),
                             color: palette.textSecondary, opacity: alpha, maxWidthPt: CGFloat(rightX - textX - tw - 8), clipPt: rowClip, layer: .cards)
            }
            registerButton(ctx, HitRegion(id: hitId, rectPt: headerRect, clipRectPt: rowClip, zOrder: 5, role: .toggle,
                                          label: ev.title, isSelected: row.isExpanded),
                           radiusPt: 6, ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(hitId)
            guard row.isExpanded, rect.height > headerRect.height + 6 else { return }
            var y = headerRect.maxY + 3
            let cardW = max(120, rect.width - 19)
            var lineOrd = 0
            for (i, card) in cards.enumerated() {
                if i > 0 { y += CGFloat(Self.toolCardGap) }
                let h = toolViewCardHeight(card, nil, entryId: row.id, revision: entry.revision, widthPt: Float(cardW), zoom: zoom,
                                           palette: palette, atlas: ctx.atlas)
                drawToolView(card, nil, key: "ev\(i)", entryId: row.id, revision: entry.revision, blockIndex: index, lineOrd: &lineOrd,
                             rect: CGRect(x: rect.minX + 19, y: y, width: cardW, height: CGFloat(h)),
                             alpha: alpha, ctx: ctx, clip: rowClip, palette: palette, zoom: zoom, hoveredID: hoveredID)
                y += CGFloat(h)
            }
            return
        }
        ctx.drawText(ev.title, xPt: textX, yPt: Float(rect.minY) + 5, role: .regular, sizePt: CGFloat(12 * zoom), color: palette.textPrimary,
                     opacity: alpha, maxWidthPt: CGFloat(max(60, rightX - textX)), clipPt: rowClip, layer: .cards)
        if let detail = ev.detail, hasDetail {
            ctx.drawText(detail, xPt: textX, yPt: Float(rect.minY) + 21, role: .regular, sizePt: CGFloat(11 * zoom), color: palette.textSecondary,
                         opacity: alpha, maxWidthPt: CGFloat(max(60, rightX - textX)), clipPt: rowClip, layer: .cards)
        }
    }

    // MARK: - Tool views (read, search, web search, diff)

    /// A tool view's header line: the read's path, else the count line.
    static let toolViewHeaderH: Float = 26

    /// Rows of tool views: one line of code each; a file a little taller, with a gap above it after other rows; a
    /// citation two lines.
    private static func toolRowH(_ row: ZeroKitChatTimeline.ToolViewRow, after prev: ZeroKitChatTimeline.ToolViewRow?, zoom: Float) -> (gap: Float, h: Float) {
        switch row.kind {
        case .file: return (prev != nil && prev?.kind != .file ? 6 * zoom : 0, 21 * zoom)
        case .citation: return (prev != nil ? 4 * zoom : 0, (row.detail == nil ? 18 : 34) * zoom)
        case .question: return (prev != nil ? 8 * zoom : 0, 20 * zoom)
        case .choice, .field: return (0, 19 * zoom)
        case .event: return (0, 21 * zoom)
        default: return (0, 17 * zoom)
        }
    }

    private static func toolRowsHeight(_ rows: ArraySlice<ZeroKitChatTimeline.ToolViewRow>, zoom: Float) -> Float {
        var h: Float = 0
        var prev: ZeroKitChatTimeline.ToolViewRow?
        for r in rows {
            let m = toolRowH(r, after: prev, zoom: zoom)
            h += m.gap + m.h
            prev = r
        }
        return h
    }

    /// The rows' padding above and below them.
    private static func toolRowsPad(_ zoom: Float) -> Float { 6 * zoom }

    /// A read's, search's or web search's box: its rows' height and the height it shows (it scrolls inside past it).
    private func toolViewBoxHeight(_ view: ZeroKitChatTimeline.ToolView, zoom: Float) -> (contentH: Float, bodyH: Float) {
        guard !view.rows.isEmpty else { return (0, 0) }
        let contentH = Self.toolRowsHeight(view.rows[...], zoom: zoom) + 2 * Self.toolRowsPad(zoom)
        return (contentH, min(contentH, 260 * zoom))
    }

    /// The space between two cards of one opened tool row.
    static let toolCardGap: Float = 6

    /// A view's card: its header line where it has one, then its box of rows, or a plan's document.
    private func toolViewCardHeight(_ view: ZeroKitChatTimeline.ToolView, _ tc: ZeroKitChatTimeline.ToolCallData?, entryId: String,
                                    revision: String, widthPt: Float, zoom: Float, palette: ResolvedColors, atlas: GlyphAtlas?) -> Float {
        let view = resolvedView(view)
        let head = view.hasHeader ? Self.toolViewHeaderH : 0
        let tail: Float = view.content.flatMap { timeline.contentTail($0.content) } != nil ? readWaitLineH + 2 : 0
        guard view.kind == .plan else { return head + toolViewBoxHeight(view, zoom: zoom).bodyH + tail }
        return head + planDocumentHeight(planBlocks(view, tc), entryId: entryId, revision: revision, widthPt: widthPt, zoom: zoom,
                                         palette: palette, atlas: atlas) + tail
    }

    /// A plan's document under its header: its blocks as a message's, padded inside the card.
    private func planDocumentHeight(_ blocks: [ZeroKitMarkdown.Block], entryId: String, revision: String, widthPt: Float, zoom: Float,
                                    palette: ResolvedColors, atlas: GlyphAtlas?) -> Float {
        guard !blocks.isEmpty else { return 0 }
        let textW = max(40, widthPt - 24)
        var h: Float = 10 * zoom
        for (i, b) in blocks.enumerated() {
            h += measureMarkdownBlock(b, blockKey: "\(entryId):plan:\(i)", revision: revision, widthPt: textW, zoom: zoom, palette: palette, atlas: atlas)
            if i + 1 < blocks.count { h += 6 }
        }
        return h + 10 * zoom
    }

    /// The text a tool view row is drawn with: a file as the conversation's folder sees it.
    private func toolRowText(_ row: ZeroKitChatTimeline.ToolViewRow) -> String {
        row.kind == .file ? displayPath(row.text) : row.text
    }

    /// A diff's body: the rows it shows, and its "Show more" bar while rows are left.
    private func diffBodyHeight(_ df: ZeroKitChatTimeline.DiffFileEntry, key: String, zoom: Float) -> Float {
        let shown = ZeroKitChatTimeline.diffShownRows(df.rows.count, extra: timeline.toolExtraRows[key] ?? 0)
        let more: Float = shown < df.rows.count ? diffMoreBarH : 0
        return Self.toolRowsHeight(df.rows.prefix(shown), zoom: zoom) + 2 * Self.toolRowsPad(zoom) + more
    }

    /// The selectable text of an opened tool row, in the order it is drawn: sections, the view's rows, the diffs' shown rows.
    private func toolSelectionLines(_ tc: ZeroKitChatTimeline.ToolCallData, entryId: String) -> [String] {
        var out: [String] = []
        if let v = tc.view.map(resolvedView) {
            out += v.rows.filter(\.isSelectable).map(toolRowText)
            if v.kind == .plan, case let blocks = planBlocks(v, tc), !blocks.isEmpty {
                out += ZeroKitMarkdown.SelectionText(blocks: blocks).text.components(separatedBy: "\n")
            }
        }
        out += tc.sections.flatMap(\.lines)
        for cv in tc.contentViews { out += resolvedView(cv).rows.filter(\.isSelectable).map(toolRowText) }
        for (i, df) in tc.diffFiles.map(resolvedDiff).enumerated() where !df.rows.isEmpty {
            let n = ZeroKitChatTimeline.diffShownRows(df.rows.count, extra: timeline.toolExtraRows["\(entryId):\(i)"] ?? 0)
            out += df.rows.prefix(n).filter(\.isSelectable).map(\.text)
        }
        if let v = tc.extraView { out += v.rows.filter(\.isSelectable).map(toolRowText) }
        return out
    }

    /// A path as the conversation's folder sees it: relative inside it.
    private func displayPath(_ path: String) -> String {
        guard let cwd = timeline.header.cwd, !cwd.isEmpty else { return path }
        let base = cwd.hasSuffix("/") ? cwd : cwd + "/"
        return path.hasPrefix(base) && path.count > base.count ? String(path.dropFirst(base.count)) : path
    }

    /// `text` cut in the middle to fit `maxW`: a path keeps its start and its file name.
    func middleTruncated(_ text: String, maxW: Float, role: FontRole, sizePt: CGFloat, atlas: GlyphAtlas) -> String {
        guard Float(atlas.measureWidth(text: text, role: role, sizePt: sizePt)) > maxW else { return text }
        let chars = Array(text)
        var lo = 0, hi = chars.count
        var best = "…"
        while lo <= hi {
            let k = (lo + hi) / 2
            let head = k / 2, tail = k - head
            let cand = String(chars.prefix(head)) + "…" + String(chars.suffix(tail))
            if Float(atlas.measureWidth(text: cand, role: role, sizePt: sizePt)) <= maxW { best = cand; lo = k + 1 } else { hi = k - 1 }
        }
        return best
    }

    /// A link drawn in a tool view: its hit region, what it opens, its underline when hovered.
    private func registerToolLink(_ id: String, url: String, line: Int?, label: String, rect: CGRect, underlineW: CGFloat,
                                  underlineY: CGFloat, ctx: RenderContext, clip: CGRect, palette: ResolvedColors, alpha: Float, hoveredID: String?) {
        actionLinks[id] = url
        if let line { actionLinkLines[id] = line }
        registerHit(ctx, HitRegion(id: id, rectPt: rect, clipRectPt: clip, zOrder: 6, role: .link, label: label))
        if inputIdiom == .touch { heldInlineHitIDs.insert(id) }
        interactiveHitIds.insert(id)
        if hoveredID == id {
            ctx.addRect(CGRect(x: rect.minX, y: underlineY, width: underlineW, height: 1), fill: palette.link,
                        opacity: alpha, clipPt: clip, layer: .cards)
        }
    }

    /// A copy button at the right of a tool view's header line.
    private func drawToolCopyButton(_ id: String, text: String, label: String, midY: CGFloat, rightX: CGFloat, ctx: RenderContext,
                                    clip: CGRect, palette: ResolvedColors, alpha: Float, hoveredID: String?) {
        let btn = CGRect(x: rightX - 22, y: midY - 9.5, width: 22, height: 19)
        let isHover = hoveredID == id
        let isCopied = copiedButtonID == id && CACurrentMediaTime() < copiedButtonUntil
        if isHover || isCopied {
            ctx.addRect(btn, radiusPt: 5, fill: palette.codeHover, opacity: alpha, clipPt: clip, layer: .cards)
        }
        _ = ctx.drawSymbol(isCopied ? "checkmark" : "doc.on.doc", centerXPt: Float(btn.midX), centerYPt: Float(btn.midY),
                           pointSize: 10.5, role: .medium, color: isCopied ? palette.success : palette.textSecondary,
                           opacity: alpha, clipPt: clip, layer: .cards)
        copyCodeBodies[id] = text
        registerButton(ctx, HitRegion(id: id, rectPt: btn, clipRectPt: clip, zOrder: 9, role: .button, label: label),
                       radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
        interactiveHitIds.insert(id)
    }

    /// A tool view's card: the header line where it has one (a path as a link, else its title and its quiet facts; a
    /// sub-agent's Open; a copy button), then the rows in a box that scrolls inside the card, or a plan's document.
    private func drawToolView(
        _ view: ZeroKitChatTimeline.ToolView, _ tc: ZeroKitChatTimeline.ToolCallData?, key: String, entryId: String, revision: String,
        blockIndex: Int, lineOrd: inout Int, rect: CGRect,
        alpha: Float, ctx: RenderContext, clip: CGRect, palette: ResolvedColors, zoom: Float, hoveredID: String?
    ) {
        let view = resolvedView(view)
        ctx.addRect(rect, radiusPt: Float(DesignTokens.Radius.tool), fill: palette.codeBg, border: palette.line,
                    borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)
        let headH = CGFloat(view.hasHeader ? Self.toolViewHeaderH : 0)
        let headRect = CGRect(x: rect.minX, y: rect.minY, width: rect.width, height: headH)
        if view.hasHeader {
            var rightX = headRect.maxX - 8
            if let copy = view.copyText, !copy.isEmpty {
                drawToolCopyButton("copy:tool:\(entryId):\(key)", text: copy, label: view.copyLabel, midY: headRect.midY, rightX: rightX,
                                   ctx: ctx, clip: clip, palette: palette, alpha: alpha, hoveredID: hoveredID)
                rightX -= 28
            }
            var count = view.count
            if view.kind == .task, let entry = timeline.itemsById[entryId] {
                // The sub-agent's model and state are the live task's.
                let tid = entry.subagentTarget?.taskId
                if let task = timeline.header.tasks.first(where: { (tid != nil && $0.id == tid) || $0.launchedBy == entryId }) {
                    count = ([count, task.model, task.state?.replacingOccurrences(of: "_", with: " ")].compactMap { $0 }
                        .filter { !$0.isEmpty }).joined(separator: " · ")
                }
            }
            var headX = Float(headRect.minX) + 10
            let headTop = Float(headRect.midY) - 7.5 * zoom
            let headSz = CGFloat(11.5 * zoom)
            if let path = view.path {
                let shown = middleTruncated(displayPath(path), maxW: Float(rightX) - headX - 4, role: .mono, sizePt: headSz, atlas: ctx.atlas)
                let w = ctx.drawText(shown, xPt: headX, lineTopPt: headTop, role: .mono, sizePt: headSz, color: palette.link,
                                     opacity: alpha, clipPt: clip, layer: .cards)
                registerToolLink("link:toolview:\(entryId)", url: path, line: view.line, label: path,
                                 rect: CGRect(x: CGFloat(headX) - 2, y: headRect.minY + 3, width: CGFloat(w) + 4, height: headRect.height - 6),
                                 underlineW: CGFloat(w), underlineY: CGFloat(headTop + 15 * zoom), ctx: ctx, clip: clip, palette: palette,
                                 alpha: alpha, hoveredID: hoveredID)
                headX += w + 8
            } else if let title = view.title {
                let shown = middleTruncated(title, maxW: Float(rightX) - headX - 4, role: .monoMedium, sizePt: headSz, atlas: ctx.atlas)
                headX += ctx.drawText(shown, xPt: headX, lineTopPt: headTop, role: .monoMedium, sizePt: headSz, color: palette.textPrimary,
                                      opacity: alpha, clipPt: clip, layer: .cards) + 8
            }
            if let count, !count.isEmpty, Float(rightX) - headX > 30 {
                ctx.drawText(count, xPt: headX, lineTopPt: headTop, role: .regular, sizePt: headSz, color: palette.textSecondary,
                             opacity: alpha, maxWidthPt: CGFloat(Float(rightX) - headX - 4), clipPt: clip, layer: .cards)
            }
        }

        if view.kind == .plan {
            if let body = view.content {
                wantContent(body.content, whole: true, atEnd: true)
                drawContentTail(body, whole: true, what: tc == nil ? "the payload" : nil, retryId: "content-retry:\(entryId):\(key)", xPt: Float(rect.minX) + 10,
                                yPt: Float(rect.maxY) - readWaitLineH - 1, alpha: alpha, ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
            }
            let blocks = planBlocks(view, tc)
            guard !blocks.isEmpty else { return }
            if view.hasHeader {
                ctx.addRect(CGRect(x: rect.minX, y: headRect.maxY, width: rect.width, height: 0.75),
                            fill: palette.line, opacity: alpha, clipPt: clip, layer: .cards)
            }
            let textW = max(40, Float(rect.width) - 24)
            var y = Float(headRect.maxY) + 10 * zoom
            for (i, b) in blocks.enumerated() {
                let sub = "\(entryId):plan:\(i)"
                let bh = measureMarkdownBlock(b, blockKey: sub, revision: revision, widthPt: textW, zoom: zoom, palette: palette, atlas: ctx.atlas)
                if y + bh >= Float(clip.minY) - 80 && y <= Float(clip.maxY) + 80 {
                    var ord = (i + 1) << 20
                    _ = drawMarkdownBlock(b, blockID: entryId, blockSubKey: sub, revision: revision, blockIndex: blockIndex, lineOrd: &ord,
                                          xPt: Float(rect.minX) + 12, yPt: y, widthPt: textW, alpha: alpha, ctx: ctx, clip: clip,
                                          palette: palette, zoom: zoom, hoveredID: hoveredID)
                }
                y += bh + (i + 1 < blocks.count ? 6 : 0)
            }
            return
        }

        let box = toolViewBoxHeight(view, zoom: zoom)
        if let body = view.content {
            // The next part is read as the reader reaches the end of what is read.
            let maxOff = max(0, box.contentH - box.bodyH)
            let atEnd = maxOff <= 0.5 || nestedDrawOffset("tool-scroll:\(entryId):\(key)", maxOffset: maxOff) >= maxOff - 60 * zoom
            wantContent(body.content, whole: false, atEnd: atEnd)
            drawContentTail(body, whole: false, retryId: "content-retry:\(entryId):\(key)", xPt: Float(rect.minX) + 10,
                            yPt: Float(rect.maxY) - readWaitLineH - 1, alpha: alpha, ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
        }
        guard box.bodyH > 0 else { return }
        if view.hasHeader {
            ctx.addRect(CGRect(x: rect.minX, y: headRect.maxY, width: rect.width, height: 0.75),
                        fill: palette.line, opacity: alpha, clipPt: clip, layer: .cards)
        }
        let bodyRect = CGRect(x: rect.minX, y: headRect.maxY, width: rect.width, height: CGFloat(box.bodyH))
        let scrollId = "tool-scroll:\(entryId):\(key)"
        let maxOff = max(0, box.contentH - box.bodyH)
        var scrollY: Float = 0
        if maxOff > 0.5 {
            scrollY = nestedDrawOffset(scrollId, maxOffset: maxOff)
            nestedVerticalZones.append(NestedScrollZone(id: scrollId, rectPt: bodyRect, maxOffsetY: maxOff))
        }
        drawToolViewRows(view.rows[...], key: "\(entryId):\(key)", entryId: entryId, blockIndex: blockIndex, lineOrd: &lineOrd,
                         language: view.language, twoColumns: false, bodyRect: bodyRect, scrollY: scrollY,
                         alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
        if maxOff > 0.5 {
            drawNestedScrollbarIfNeeded(zoneRect: bodyRect, scrollOffset: scrollY, contentH: box.contentH, ctx: ctx, clip: clip, palette: palette, alpha: alpha)
        }
    }

    /// A diff's body: its first rows with both line numbers, and "Show more" while rows are left. Only the rows shown
    /// are measured and drawn.
    private func drawDiffBody(
        _ df: ZeroKitChatTimeline.DiffFileEntry, key: String, entryId: String, blockIndex: Int, lineOrd: inout Int, bodyRect: CGRect,
        alpha: Float, ctx: RenderContext, clip: CGRect, palette: ResolvedColors, zoom: Float, hoveredID: String?
    ) {
        let shown = ZeroKitChatTimeline.diffShownRows(df.rows.count, extra: timeline.toolExtraRows[key] ?? 0)
        let moreLabel = ZeroKitChatTimeline.diffMoreLabel(df.rows.count, shown: shown)
        let rowsRect = CGRect(x: bodyRect.minX, y: bodyRect.minY, width: bodyRect.width, height: bodyRect.height - (moreLabel == nil ? 0 : CGFloat(diffMoreBarH)))
        drawToolViewRows(df.rows.prefix(shown), key: "diff:\(key)", entryId: entryId, blockIndex: blockIndex, lineOrd: &lineOrd,
                         language: nil, twoColumns: true, bodyRect: rowsRect, scrollY: 0,
                         alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
        guard let moreLabel else { return }
        let bar = CGRect(x: bodyRect.minX + 1, y: rowsRect.maxY, width: max(10, bodyRect.width - 2), height: CGFloat(diffMoreBarH) - 1)
        let moreId = "tool-more:\(key)"
        ctx.addRect(CGRect(x: bodyRect.minX, y: bar.minY, width: bodyRect.width, height: 0.75),
                    fill: palette.line, opacity: alpha * 0.75, clipPt: clip, layer: .cards)
        if hoveredID == moreId {
            ctx.addRect(bar, radiusPt: 0, fill: palette.codeHover.withAlpha(0.65), opacity: alpha, clipPt: clip, layer: .cards)
        }
        let tw = Float(ctx.atlas.measureWidth(text: moreLabel, role: .medium, sizePt: 11.5))
        ctx.drawText(moreLabel, xPt: Float(bar.midX) - tw * 0.5, lineTopPt: Float(bar.midY) - 7.5, role: .medium, sizePt: 11.5,
                     color: palette.link, opacity: alpha, clipPt: clip, layer: .cards)
        toolMoreKeys[moreId] = key
        registerButton(ctx, HitRegion(id: moreId, rectPt: bar, clipRectPt: clip, zOrder: 8, role: .button, label: moreLabel),
                       radiusPt: 0, ink: palette.textPrimary, opacity: alpha)
        interactiveHitIds.insert(moreId)
    }

    /// Draws tool view rows in `bodyRect` from its top less `scrollY`: the line numbers in a quiet gutter that stays in
    /// place (two columns for a diff: old and new), the code text after it scrolling sideways together, files and
    /// citations as links. Each selectable row registers its text without its numbers.
    private func drawToolViewRows(
        _ rows: ArraySlice<ZeroKitChatTimeline.ToolViewRow>, key: String, entryId: String, blockIndex: Int, lineOrd: inout Int,
        language: String?, twoColumns: Bool, bodyRect: CGRect, scrollY: Float,
        alpha: Float, ctx: RenderContext, clip: CGRect, palette: ResolvedColors, zoom: Float, hoveredID: String?
    ) {
        let sz = CGFloat(11.5 * zoom)
        let numSz = CGFloat(10.5 * zoom)
        let pad = Self.toolRowsPad(zoom)
        // A column only for numbers some row has: a created file's diff has no old numbers.
        let maxOld = rows.reduce(0) { max($0, $1.old ?? 0) }
        let maxNew = rows.reduce(0) { max($0, $1.new ?? 0) }
        let maxNumber = max(maxOld, maxNew)
        let colW: Float = maxNumber > 0 ? ctx.gutterWidth(maxNumber: maxNumber, sizePt: numSz, padPt: (twoColumns ? 8 : 12) * zoom) : 0
        let oldW: Float = twoColumns && maxOld > 0 ? colW : 0
        let gutterW = twoColumns ? oldW + (maxNew > 0 ? colW : 0) : colW
        let signW: Float = twoColumns ? 12 * zoom : 0
        let minX = Float(bodyRect.minX)
        let textX = minX + (gutterW > 0 ? gutterW + 8 * zoom : 10) + signW
        let availW = max(40, Float(bodyRect.maxX) - 10 - textX)
        let bodyClip = bodyRect.intersection(clip)
        let codeClip = CGRect(x: CGFloat(textX - 2), y: bodyRect.minY, width: max(1, bodyRect.maxX - CGFloat(textX - 2) - 6),
                              height: bodyRect.height).intersection(clip)

        let widthKey = "\(key)#\(rows.count)#\(rows.first?.text.hashValue ?? 0)#\(zoomPercent)"
        let maxCodeW: Float
        if let w = toolViewWidthCache[widthKey] {
            maxCodeW = w
        } else {
            maxCodeW = rows.reduce(Float(0)) { $1.scrollsSideways ? max($0, Float(ctx.atlas.measureWidth(text: $1.text, role: .mono, sizePt: sz))) : $0 }
            if toolViewWidthCache.count > 400 { toolViewWidthCache.removeAll(keepingCapacity: true) }
            toolViewWidthCache[widthKey] = maxCodeW
        }
        let maxScrollX = max(0, maxCodeW - availW + 4)
        let hZone = "tool-h:\(key)"
        if maxScrollX > 2 { registerHorizontalZone(ctx, hZone, rect: bodyClip, maxOffset: maxScrollX) }
        let scrollX = maxScrollX > 2 ? horizontalDrawOffset(hZone, maxOffset: maxScrollX) : 0

        var spans: [[ZeroKitCodeHighlighter.Span]]?
        if let language, language != "text" {
            let hlKey = "view:\(key)#\(rows.count)#\(rows.first?.text.hashValue ?? 0)#\(language)"
            if let cached = toolHighlightedSpansCache[hlKey] {
                spans = cached
            } else {
                let built = ZeroKitCodeHighlighter.highlight(lines: rows.map(\.text), language: language)
                toolHighlightedSpansCache[hlKey] = built
                spans = built
            }
        }

        // The gutter's edge, where no file header runs across it.
        if gutterW > 0 && !rows.contains(where: { $0.kind == .file }) {
            ctx.addRect(CGRect(x: bodyRect.minX + CGFloat(gutterW) + 2, y: bodyRect.minY, width: 0.75, height: bodyRect.height),
                        fill: palette.line.withAlpha(0.55), opacity: alpha, clipPt: bodyClip, layer: .cards)
        }
        let numColor = palette.textSecondary.withAlpha(0.75)
        var y = Float(bodyRect.minY) + pad - scrollY
        var prev: ZeroKitChatTimeline.ToolViewRow?
        for (offset, row) in rows.enumerated() {
            let m = Self.toolRowH(row, after: prev, zoom: zoom)
            prev = row
            y += m.gap
            let rowTop = y
            y += m.h
            guard rowTop + m.h >= Float(bodyClip.minY) - 4, rowTop <= Float(bodyClip.maxY) + 4 else {
                if row.isSelectable { advanceSelectionCursor(over: row.text); lineOrd += 1 }
                continue
            }
            let lineTop = rowTop + (m.h - 17 * zoom) * 0.5 + 1.5 * zoom
            let rowRect = CGRect(x: bodyRect.minX, y: CGFloat(rowTop), width: bodyRect.width, height: CGFloat(m.h))
            switch row.kind {
            case .add, .remove:
                ctx.addRect(rowRect, fill: row.kind == .add ? palette.diffAddBg : palette.diffRemoveBg, opacity: alpha, clipPt: bodyClip, layer: .cards)
            case .hunk:
                ctx.addRect(rowRect, fill: palette.codeHover.withAlpha(0.55), opacity: alpha, clipPt: bodyClip, layer: .cards)
            default:
                break
            }
            if twoColumns {
                if let o = row.old {
                    ctx.drawLineNumber(o, rightXPt: minX + colW - 4 * zoom, lineTopPt: lineTop + 0.5 * zoom, sizePt: numSz, color: numColor,
                                       opacity: alpha, clipPt: bodyClip, layer: .cards)
                }
                if let n = row.new {
                    ctx.drawLineNumber(n, rightXPt: minX + oldW + colW - 4 * zoom, lineTopPt: lineTop + 0.5 * zoom, sizePt: numSz, color: numColor,
                                       opacity: alpha, clipPt: bodyClip, layer: .cards)
                }
                if row.kind == .add || row.kind == .remove {
                    ctx.drawText(row.kind == .add ? "+" : "−", xPt: textX - signW, lineTopPt: lineTop, role: .mono, sizePt: sz,
                                 color: row.kind == .add ? palette.diffAddText : palette.diffRemoveText, opacity: alpha, clipPt: bodyClip, layer: .cards)
                }
            } else if let n = row.new, row.kind != .file, row.kind != .citation {
                ctx.drawLineNumber(n, rightXPt: minX + colW - 6 * zoom, lineTopPt: lineTop + 0.5 * zoom, sizePt: numSz, color: numColor,
                                   opacity: alpha, clipPt: bodyClip, layer: .cards)
            }

            switch row.kind {
            case .code, .add, .remove, .hunk:
                let x = textX - scrollX
                for mark in row.marks {
                    let ns = row.text as NSString
                    guard mark.upperBound <= ns.length else { continue }
                    let x0 = x + Float(ctx.atlas.measureWidth(text: ns.substring(to: mark.lowerBound), role: .mono, sizePt: sz))
                    let w0 = Float(ctx.atlas.measureWidth(text: ns.substring(with: NSRange(location: mark.lowerBound, length: mark.count)), role: .mono, sizePt: sz))
                    ctx.addRect(CGRect(x: CGFloat(x0) - 1, y: CGFloat(rowTop) + 1, width: CGFloat(max(3, w0)) + 2, height: CGFloat(m.h) - 2),
                                radiusPt: 3, fill: palette.synNumber.withAlpha(palette.isLight ? 0.22 : 0.30), opacity: alpha,
                                clipPt: codeClip, layer: .cards)
                }
                if let spans, offset < spans.count, row.kind == .code {
                    ctx.drawCodeLine(spans[offset], xPt: x, yPt: lineTop, role: .mono, sizePt: sz, opacity: alpha, clipPt: codeClip, layer: .cards) {
                        syntaxColor(for: $0, palette: palette)
                    }
                } else {
                    let color: SIMD4<Float> = switch row.kind {
                    case .add: palette.diffAddText
                    case .remove: palette.diffRemoveText
                    case .hunk: palette.textSecondary
                    default: palette.textPrimary
                    }
                    ctx.drawText(row.text, xPt: x, lineTopPt: lineTop, role: .mono, sizePt: sz, color: color, opacity: alpha,
                                 clipPt: codeClip, layer: .cards)
                }
                // Where the line is drawn, as wide as the view scrolls: a place in it is found where its text is shown.
                let lineRect = CGRect(x: CGFloat(x), y: CGFloat(rowTop), width: CGFloat(availW + maxScrollX), height: CGFloat(m.h))
                registerSelectableLine(SelectableLine(blockID: entryId, blockIndex: blockIndex, lineOrdinal: lineOrd, text: row.text,
                                                      rectPt: lineRect, role: .mono, sizePt: sz), addsIBeamZone: false)
                selectableTextZones.append(lineRect.intersection(codeClip).insetBy(dx: -4, dy: -4))
                clippedSelectableLines.append((lineRect, codeClip))
                lineOrd += 1

            case .file:
                let fx = minX + 10
                let maxW = Float(bodyRect.maxX) - 10 - fx
                let shown = middleTruncated(toolRowText(row), maxW: maxW, role: .monoMedium, sizePt: sz, atlas: ctx.atlas)
                let w = ctx.drawText(shown, xPt: fx, lineTopPt: lineTop, role: .monoMedium, sizePt: sz, color: palette.link,
                                     opacity: alpha, clipPt: bodyClip, layer: .cards)
                let textRect = CGRect(x: CGFloat(fx), y: CGFloat(rowTop), width: CGFloat(w), height: CGFloat(m.h))
                if let link = row.link {
                    registerToolLink("link:toolview:\(key):\(offset)", url: link, line: row.linkLine, label: row.text,
                                     rect: textRect.insetBy(dx: -2, dy: 0), underlineW: CGFloat(w), underlineY: CGFloat(lineTop + 15 * zoom),
                                     ctx: ctx, clip: bodyClip, palette: palette, alpha: alpha, hoveredID: hoveredID)
                }
                registerSelectableLine(SelectableLine(blockID: entryId, blockIndex: blockIndex, lineOrdinal: lineOrd, text: toolRowText(row),
                                                      rectPt: textRect, role: .monoMedium, sizePt: sz))
                lineOrd += 1

            case .question:
                let qSz = CGFloat(12 * zoom)
                let qTop = rowTop + (m.h - 17 * zoom) * 0.5 + 1 * zoom
                let w = ctx.drawText(row.text, xPt: minX + 10, lineTopPt: qTop, role: .medium, sizePt: qSz, color: palette.textPrimary,
                                     opacity: alpha, maxWidthPt: CGFloat(Float(bodyRect.maxX) - 20 - minX), clipPt: bodyClip, layer: .cards)
                registerSelectableLine(SelectableLine(blockID: entryId, blockIndex: blockIndex, lineOrdinal: lineOrd, text: row.text,
                                                      rectPt: CGRect(x: CGFloat(minX + 10), y: CGFloat(qTop), width: CGFloat(w), height: CGFloat(16 * zoom)),
                                                      role: .medium, sizePt: qSz))
                lineOrd += 1

            case .field:
                let fSz = CGFloat(12 * zoom)
                let fTop = rowTop + (m.h - 17 * zoom) * 0.5 + 1 * zoom
                ctx.drawText(row.detail ?? "", xPt: minX + 10, lineTopPt: fTop, role: .regular, sizePt: CGFloat(11.5 * zoom),
                             color: palette.textSecondary, opacity: alpha, clipPt: bodyClip, layer: .cards)
                let vx = minX + 10 + 46 * zoom
                let shown = middleTruncated(row.text, maxW: Float(bodyRect.maxX) - 10 - vx, role: .regular, sizePt: fSz, atlas: ctx.atlas)
                let w = ctx.drawText(shown, xPt: vx, lineTopPt: fTop, role: .regular, sizePt: fSz, color: palette.textPrimary,
                                     opacity: alpha, clipPt: bodyClip, layer: .cards)
                registerSelectableLine(SelectableLine(blockID: entryId, blockIndex: blockIndex, lineOrdinal: lineOrd, text: row.text,
                                                      rectPt: CGRect(x: CGFloat(vx), y: CGFloat(fTop), width: CGFloat(w), height: CGFloat(16 * zoom)),
                                                      role: .regular, sizePt: fSz))
                lineOrd += 1

            case .choice, .event:
                let cSz = CGFloat(12 * zoom)
                let cTop = rowTop + (m.h - 17 * zoom) * 0.5 + 1 * zoom
                let isEvent = row.kind == .event
                let sym = row.picked ? "checkmark.circle.fill" : (isEvent ? "xmark.circle.fill" : "circle")
                let symColor = row.picked ? palette.success : (isEvent ? palette.danger : palette.textSecondary.withAlpha(0.6))
                _ = ctx.drawSymbol(sym, centerXPt: minX + 18 * zoom, centerYPt: rowTop + m.h * 0.5,
                                   pointSize: CGFloat(10.5 * zoom), role: .medium, color: symColor,
                                   opacity: alpha, clipPt: bodyClip, layer: .cards)
                let cx = minX + 30 * zoom
                let maxW = Float(bodyRect.maxX) - 10 - cx
                let strong = row.picked && !isEvent
                let w = ctx.drawText(row.text, xPt: cx, lineTopPt: cTop, role: strong ? .medium : .regular, sizePt: cSz,
                                     color: row.picked || isEvent ? palette.textPrimary : palette.textSecondary, opacity: alpha,
                                     maxWidthPt: CGFloat(maxW), clipPt: bodyClip, layer: .cards)
                if let about = row.detail, maxW - w > 40 {
                    ctx.drawText(about, xPt: cx + w + 8, lineTopPt: cTop + 0.5 * zoom, role: .regular, sizePt: CGFloat(11 * zoom),
                                 color: palette.textSecondary.withAlpha(0.8), opacity: alpha, maxWidthPt: CGFloat(maxW - w - 8),
                                 clipPt: bodyClip, layer: .cards)
                }
                registerSelectableLine(SelectableLine(blockID: entryId, blockIndex: blockIndex, lineOrdinal: lineOrd, text: row.text,
                                                      rectPt: CGRect(x: CGFloat(cx), y: CGFloat(cTop), width: CGFloat(w), height: CGFloat(16 * zoom)),
                                                      role: strong ? .medium : .regular, sizePt: cSz))
                lineOrd += 1

            case .citation:
                let maxW = CGFloat(Float(bodyRect.maxX) - 10 - textX)
                let titleTop = rowTop + 1 * zoom
                let tw = ctx.drawText(row.text, xPt: textX, lineTopPt: titleTop, role: .medium, sizePt: CGFloat(12 * zoom),
                                      color: row.detail == nil ? palette.link : palette.textPrimary, opacity: alpha, maxWidthPt: maxW,
                                      clipPt: bodyClip, layer: .cards)
                if row.detail == nil, let link = row.link {
                    // A result without a title: its URL is the title line and the link.
                    registerToolLink("link:toolview:\(key):\(offset)", url: link, line: nil, label: link,
                                     rect: CGRect(x: CGFloat(textX) - 2, y: CGFloat(titleTop) - 1, width: CGFloat(tw) + 4, height: CGFloat(17 * zoom)),
                                     underlineW: CGFloat(tw), underlineY: CGFloat(titleTop + 15 * zoom), ctx: ctx, clip: bodyClip,
                                     palette: palette, alpha: alpha, hoveredID: hoveredID)
                }
                if let n = row.new {
                    ctx.drawLineNumber(n, rightXPt: minX + colW - 6 * zoom, lineTopPt: titleTop + 1 * zoom, sizePt: numSz, color: numColor,
                                       opacity: alpha, clipPt: bodyClip, layer: .cards)
                }
                registerSelectableLine(SelectableLine(blockID: entryId, blockIndex: blockIndex, lineOrdinal: lineOrd, text: row.text,
                                                      rectPt: CGRect(x: CGFloat(textX), y: CGFloat(titleTop), width: CGFloat(tw), height: CGFloat(16 * zoom)),
                                                      role: .medium, sizePt: CGFloat(12 * zoom)))
                lineOrd += 1
                if let url = row.detail {
                    let urlTop = titleTop + 16 * zoom
                    let shown = middleTruncated(url.replacingOccurrences(of: "https://", with: ""), maxW: Float(maxW),
                                                role: .regular, sizePt: CGFloat(11 * zoom), atlas: ctx.atlas)
                    let w = ctx.drawText(shown, xPt: textX, lineTopPt: urlTop, role: .regular, sizePt: CGFloat(11 * zoom), color: palette.link,
                                         opacity: alpha, clipPt: bodyClip, layer: .cards)
                    if let link = row.link {
                        registerToolLink("link:toolview:\(key):\(offset)", url: link, line: nil, label: url,
                                         rect: CGRect(x: CGFloat(textX) - 2, y: CGFloat(urlTop) - 1, width: CGFloat(w) + 4, height: CGFloat(16 * zoom)),
                                         underlineW: CGFloat(w), underlineY: CGFloat(urlTop + 14 * zoom), ctx: ctx, clip: bodyClip,
                                         palette: palette, alpha: alpha, hoveredID: hoveredID)
                    }
                }

            case .note:
                ctx.drawText(row.text, xPt: twoColumns ? minX + 10 : textX, lineTopPt: lineTop, role: .regular, sizePt: sz,
                             color: palette.textSecondary, opacity: alpha, clipPt: bodyClip, layer: .cards)
            }
        }
    }

    private func ryOrLess(_ y: Float, maxY: Float) -> Bool {
        y <= maxY
    }

    private func drawNestedScrollbarIfNeeded(
        zoneRect: CGRect,
        scrollOffset: Float,
        contentH: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        alpha: Float
    ) {
        let trackH = Float(max(12, zoneRect.height - 8))
        guard contentH > Float(zoneRect.height) + 1 else { return }
        let fracH = max(0.12, min(1.0, Float(zoneRect.height) / contentH))
        let thumbH = max(18, trackH * fracH)
        let maxOff = max(1, contentH - Float(zoneRect.height))
        let fracY = max(0, min(1, scrollOffset / maxOff))
        let thumbY = Float(zoneRect.minY) + 4 + (trackH - thumbH) * fracY
        let thumbRect = CGRect(x: zoneRect.maxX - 5, y: CGFloat(thumbY), width: 3, height: CGFloat(thumbH))
        ctx.addRect(thumbRect, radiusPt: 1.5, fill: palette.textSecondary, opacity: 0.42 * alpha, clipPt: clip, layer: .cardOverlays)
    }

    // MARK: - Live Step Carousel & Turn Changes Card Helpers

    func drawSpinnerRing(
        ctx: RenderContext,
        centerX: Float,
        centerY: Float,
        radius: Float,
        dotSize: Float,
        color: SIMD4<Float>,
        alpha: Float,
        clip: CGRect,
        layer: RenderLayer = .cards
    ) {
        let extent = CGFloat(radius + dotSize)
        liveMotion.drewEveryFrame(CGRect(x: CGFloat(centerX) - extent, y: CGFloat(centerY) - extent, width: extent * 2, height: extent * 2),
                                  clip: clip, opacity: alpha)
        let dotCount = 6
        let baseAngle = pulseTime * 5.2
        for i in 0..<dotCount {
            let frac = Float(i) / Float(dotCount)
            let ang = baseAngle - frac * Float.pi * 2.0
            let dx = cosf(ang) * radius
            let dy = sinf(ang) * radius
            let fade = max(0.18, 1.0 - frac * 0.82)
            let r = CGRect(
                x: CGFloat(centerX + dx - dotSize * 0.5),
                y: CGFloat(centerY + dy - dotSize * 0.5),
                width: CGFloat(dotSize),
                height: CGFloat(dotSize)
            )
            ctx.addRect(r, radiusPt: dotSize * 0.5, fill: color, opacity: alpha * fade, clipPt: clip, layer: layer)
        }
    }

    private func drawLiveCarouselStep(
        _ step: ZeroKitChatTimeline.WorkFoldLiveStep,
        in rect: CGRect,
        yOffset: Float,
        opacity: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float
    ) {
        guard opacity > 0.01 else { return }
        let cy = Float(rect.midY) + yOffset
        _ = ctx.drawSymbol(step.icon, centerXPt: Float(rect.minX) + 8, centerYPt: cy,
                           pointSize: 10.5, role: .medium, color: palette.textSecondary, opacity: opacity, clipPt: clip, layer: .cards)
        let titleW = ctx.drawText(step.title, xPt: Float(rect.minX) + 20, lineTopPt: cy - 7,
                                  role: .medium, sizePt: CGFloat(12 * zoom),
                                  color: step.isThinking ? palette.textSecondary : palette.textPrimary,
                                  opacity: opacity, clipPt: clip, layer: .cards)
        if let detail = step.detail, !detail.isEmpty {
            let dx = Float(rect.minX) + 26 + titleW
            let availW = max(20, Float(rect.maxX) - dx - 8)
            ctx.drawText(detail, xPt: dx, lineTopPt: cy - 6.5, role: .mono, sizePt: CGFloat(11 * zoom),
                         color: palette.textSecondary, opacity: opacity * 0.88,
                         maxWidthPt: CGFloat(availW), clipPt: clip, layer: .cards)
        }
    }

    private func displayRelativePath(_ path: String) -> String {
        guard let cwd = timeline.header.cwd, !cwd.isEmpty else { return path }
        let prefix = cwd.hasSuffix("/") ? cwd : (cwd + "/")
        if path.hasPrefix(prefix) {
            return String(path.dropFirst(prefix.count))
        }
        return path
    }

    /// Where the read stands for something an opened row still misses: being read, or missing with nothing reading
    /// it (a read that failed, or one that ended and left it missing), which offers Retry.
    enum ReadWait: Equatable {
        case loading
        case failed
    }

    /// The height of the line that says a read is on its way or could not be done.
    /// A line under a card that may hold a control (Loading…, Couldn't load · Retry, how much of a body is read), and a
    /// diff's "Show more" bar: on touch as tall as a finger's target, its words centred in it.
    var readWaitLineH: Float { inputIdiom == .touch ? Float(ZeroKitTouchTargets.minimumSide) : 24 }
    var diffMoreBarH: Float { inputIdiom == .touch ? Float(ZeroKitTouchTargets.minimumSide) : 26 }

    /// A work group's header, each running step's line under it when folded, and the line counting the calls past three.
    static let foldHeaderH: Float = 28
    static let foldStepLineH: Float = 24
    static let foldMoreLineH: Float = 20

    /// What a folded work group draws under its header for its calls still running: a line for each of the first three
    /// running calls in their order (or for the thinking after the last call), and how many running calls go past
    /// three. Measuring, drawing and the row's measure key all read this one answer.
    func foldLiveLines(_ row: ZeroKitChatTimeline.DisplayRow) -> (steps: [ZeroKitChatTimeline.WorkFoldLiveStep], more: Int) {
        guard !row.isExpanded, let ws = row.workStatus else { return ([], 0) }
        return (ws.liveSteps, ws.moreLiveCount)
    }

    /// The height of an answer's ending line (at zoom 1).
    static let answerEndingH: Float = 22
    /// Above an answer's text: its first line's own leading sets it off from the entry above.
    static let answerTopPad: Float = 2
    /// An answer with nothing to draw still takes a line's height.
    static let answerMinH: Float = 20

    /// An ended answer keeps a meta line under it: its time, its turn's usage or its copy button.
    func answerHasMetaLine(_ row: ZeroKitChatTimeline.DisplayRow, ending: String?, timeLabel: String?) -> Bool {
        showMessageTimes && timeLabel != nil || showCopyFinal && ending != "stopped" || row.usage?.words != nil
    }

    /// The tag of a user message the agent took as it worked or held for later (`delivery`); another word has none.
    static func deliveryTag(_ delivery: String?) -> String? {
        switch delivery {
        case "steer": return "Steer"
        case "queued": return "Queued"
        default: return nil
        }
    }

    /// A replaced answer is folded away until it is asked for (its row opened).
    static func answerFolded(ending: String?, row: ZeroKitChatTimeline.DisplayRow) -> Bool {
        ending == "superseded" && !row.isExpanded
    }

    /// An answer's ending line: its words, the words after them, and how they are marked.
    static func answerEnding(_ ending: String?) -> (head: String, tail: String?, tone: ZeroKitChatTimeline.TurnStatusLine.Tone)? {
        switch ending {
        case nil: return nil
        case "stopped": return ("Stopped by you", "partial answer", .quiet)
        case "max_tokens": return ("Cut off at the output limit", "max_tokens", .warning)
        case "refusal": return ("The model declined to answer", "refusal", .danger)
        case "superseded": return ("Replaced by a later answer", nil, .quiet)
        case let word?: return (word, nil, .quiet)
        }
    }

    /// A one-line turn status row; a failure's card: its details' width in a row `rowW` wide, and their line height.
    static func turnStatusLineH(_ zoom: Float) -> Float { max(24, 18 * zoom + 6) }
    static func turnFailureDetailWidth(_ rowW: Float) -> Float { max(80, rowW - 28 - 14) }
    static func turnFailureDetailLineH(_ zoom: Float) -> Float { 16 * zoom }

    private func toneColor(_ tone: ZeroKitChatTimeline.TurnStatusLine.Tone, palette: ResolvedColors) -> SIMD4<Float> {
        switch tone {
        case .quiet: return palette.textSecondary
        case .warning: return palette.synNumber
        case .danger: return palette.danger
        }
    }

    /// A failed turn's details, broken at `widthPt`.
    private func turnStatusDetailLines(_ line: ZeroKitChatTimeline.TurnStatusLine, widthPt: Float, zoom: Float, atlas: GlyphAtlas?) -> [String] {
        guard let details = line.details else { return [] }
        return wrappedToolLines(
            cacheKey: "outcome:\(line.turnId)#\(details.hashValue)#\(Int(widthPt.rounded()))#\(zoomPercent)",
            rawLines: details.components(separatedBy: "\n"),
            widthPt: widthPt,
            role: .mono,
            sizePt: CGFloat(11 * zoom),
            atlas: atlas
        )
    }

    /// The key of a changes card's open file: the turn and the path apart by a character neither holds.
    static func turnChangeFileKey(turnId: String, path: String) -> String { "\(turnId)\u{1F}\(path)" }

    /// The files of a changes card that are open, in the card's order.
    private func openTurnChangeFiles(_ chg: ZeroKitChatTimeline.TurnChangesData) -> [ZeroKitChatTimeline.TurnChangesFile] {
        chg.files.filter { timeline.expandedTurnChangeFileKeys.contains(Self.turnChangeFileKey(turnId: chg.turnId, path: $0.path)) }
    }

    /// The wait for items an opened row shows whole: nil when all are held whole; else those absent or heads are
    /// being read, or could not be.
    private func readWait(_ itemIds: [String]) -> ReadWait? {
        var missing = false
        var busy = false
        var failed = false
        for id in itemIds {
            if let item = timeline.itemsById[id], !isHeadItem(item) { continue }
            missing = true
            if timeline.loadingItemIds.contains(id) { busy = true }
            if timeline.failedLoadIds.contains(id) { failed = true }
        }
        guard missing else { return nil }
        return failed || !busy ? .failed : .loading
    }

    /// The wait under an open file: its edits not held whole.
    private func turnChangeDiffWait(_ file: ZeroKitChatTimeline.TurnChangesFile) -> ReadWait? {
        readWait(file.parts.map(\.itemId))
    }

    /// The wait under an opened tool or reasoning row held only as its head: its whole item.
    private func itemDetailWait(_ row: ZeroKitChatTimeline.DisplayRow) -> ReadWait? {
        guard row.isExpanded, isHeadItem(row.entry) else { return nil }
        return readWait([row.entry.id])
    }

    /// The wait under an open fold, read from its runs: being read, or failed.
    private func foldWait(_ row: ZeroKitChatTimeline.DisplayRow) -> ReadWait? {
        guard row.isExpanded else { return nil }
        let runs = row.workRunIds
        if runs.contains(where: { timeline.failedLoadIds.contains($0) }) { return .failed }
        if runs.contains(where: { timeline.loadingItemIds.contains($0) }) { return .loading }
        return nil
    }

    /// The wait under an open card's file list, read from the turn's runs with edits: being read, failed, or ended
    /// with no file to list.
    private func turnChangesFilesWait(_ chg: ZeroKitChatTimeline.TurnChangesData) -> ReadWait? {
        let runs = chg.editWorkRunIds
        guard !runs.isEmpty else { return nil }
        if runs.contains(where: { timeline.failedLoadIds.contains($0) }) { return .failed }
        if runs.contains(where: { timeline.loadingItemIds.contains($0) }) { return .loading }
        return chg.files.isEmpty ? .failed : nil
    }

    /// The wait drawn under the file list: a read with no file listed yet, or one that failed. Files listed before
    /// their runs are read are what the card opens to, and the read's end only adds to it: a line that came and went
    /// would make the opening card grow past its height and shrink back.
    private func turnChangesFilesWaitShown(_ chg: ZeroKitChatTimeline.TurnChangesData) -> ReadWait? {
        let wait = turnChangesFilesWait(chg)
        return wait == .loading && !chg.files.isEmpty ? nil : wait
    }

    /// What a row's layout depends on beyond its entry and its own open state: for an open changes card, which files
    /// are open, what their edits hold, and where their reads stand; for an opened head or fold, where its read stands.
    private func rowStateTag(_ row: ZeroKitChatTimeline.DisplayRow) -> String {
        switch row.entry.kind {
        case .toolCall(let tc):
            // The rows a long diff shows ("Show more").
            let extra = tc.diffFiles.indices.map { String(timeline.toolExtraRows["\(row.entry.id):\($0)"] ?? 0) }
            let bodies = row.isExpanded ? timeline.contentStateTag(ZeroKitChatTimeline.referencedBodies(row.entry.kind)) : ""
            return Self.waitTag(itemDetailWait(row)) + extra.joined(separator: ",") + "|" + bodies
        case .reasoning:
            return Self.waitTag(itemDetailWait(row))
        case .statusEvent(let ev):
            // A run's notices, the opened cards' and the recap's bodies as they are read, a gap's Retry.
            let run = row.earlier.map { "\($0.id)#\($0.revision)" }.joined(separator: ",")
            let bodies = timeline.contentStateTag(ZeroKitChatTimeline.referencedBodies(ev, opened: row.isExpanded))
            let gap = ev.gap == nil ? "" : gapRetries[row.entry.id].map { "\($0)" } ?? "-"
            return run + "|" + bodies + "|" + gap
        case .workRun:
            // What it draws under its header changes with the tasks its calls started, not with its entries.
            let lines = foldLiveLines(row)
            return Self.waitTag(foldWait(row)) + "s\(lines.steps.count)" + (lines.more > 0 ? "m" : "")
        case .assistantMessage(let blocks, _, _, _, _):
            // The turn's usage under its answer adds the footer line; its bodies held by reference grow as they are read.
            return (row.usage?.words ?? "") + "|" + timeline.contentStateTag(ZeroKitChatTimeline.referencedBodies(blocks))
        case .userMessage(let blocks, _, _, _, _):
            // Its bodies held by reference as they are read; its long pasted blocks folded or open.
            let open = blocks.indices.filter { timeline.expandedCodeBlockKeys.contains("code:\(row.entry.id):\($0)") }
            return timeline.contentStateTag(ZeroKitChatTimeline.referencedBodies(blocks)) + "|" + open.map(String.init).joined(separator: ",")
        case .turnChanges(let chg) where row.isExpanded:
            let files = openTurnChangeFiles(chg).map { f in
                "\(f.path)#\(turnChangePartsTag(f))#\(Self.waitTag(turnChangeDiffWait(f)))"
            }
            return files.joined(separator: ",") + "|" + Self.waitTag(turnChangesFilesWait(chg))
        default:
            return ""
        }
    }

    private static func waitTag(_ wait: ReadWait?) -> String {
        switch wait {
        case nil: return "-"
        case .loading: return "l"
        case .failed: return "f"
        }
    }

    private func wrappedTurnChangeDiff(
        _ file: ZeroKitChatTimeline.TurnChangesFile,
        turnId: String,
        bodyW: Float,
        diffSz: CGFloat,
        atlas: GlyphAtlas?
    ) -> [String] {
        let lines = turnChangeDiffLines(file)
        guard !lines.isEmpty else { return [] }
        let key = "chgdiff:\(turnId):\(file.path)#\(turnChangePartsTag(file))#\(lines.count)#\(Int(bodyW.rounded()))#\(zoomPercent)"
        return wrappedToolLines(cacheKey: key, rawLines: lines, widthPt: bodyW, role: .mono, sizePt: diffSz, atlas: atlas)
    }

    /// The diff lines of a file in a turn-changes card, from the loaded edits that made it.
    private func turnChangeDiffLines(_ file: ZeroKitChatTimeline.TurnChangesFile) -> [String] {
        var rawLines: [String] = []
        for p in file.parts {
            guard let item = timeline.itemsById[p.itemId], !isHeadItem(item) else { continue }
            if case .toolCall(let tc) = item.kind, p.fileIndex < tc.diffFiles.count {
                rawLines.append(contentsOf: tc.diffFiles[p.fileIndex].diffLines)
            }
        }
        return rawLines
    }

    /// Changes when any edit behind a turn-changes file changes or finishes loading.
    private func turnChangePartsTag(_ file: ZeroKitChatTimeline.TurnChangesFile) -> String {
        file.parts.map { p in
            timeline.itemsById[p.itemId].map { "\($0.revision)\(isHeadItem($0) ? "h" : "")" } ?? "0"
        }.joined(separator: ",")
    }

    private func measureTurnChangesHeight(
        _ chg: ZeroKitChatTimeline.TurnChangesData,
        isExpanded: Bool,
        widthPt: Float,
        zoom: Float,
        atlas: GlyphAtlas?
    ) -> Float {
        guard isExpanded else { return 34 }
        var h: Float = 32
        let diffLineH = 15.5 * zoom
        let diffSz = CGFloat(11 * zoom)
        let bodyW = max(80, widthPt - 20)

        for file in chg.files {
            h += 26
            guard timeline.expandedTurnChangeFileKeys.contains(Self.turnChangeFileKey(turnId: chg.turnId, path: file.path)) else { continue }
            let wrapped = wrappedTurnChangeDiff(file, turnId: chg.turnId, bodyW: bodyW, diffSz: diffSz, atlas: atlas)
            if !wrapped.isEmpty {
                let contentH = Float(wrapped.count) * diffLineH + 10
                h += min(contentH, 210 * zoom)
            }
            if turnChangeDiffWait(file) != nil { h += readWaitLineH }
            if model != nil { h += 24 }
        }
        if turnChangesFilesWaitShown(chg) != nil {
            h += chg.files.isEmpty ? 26 : 24
        }
        return h + 6
    }

    private func drawTurnChangesRow(
        _ chg: ZeroKitChatTimeline.TurnChangesData,
        entry: ZeroKitChatTimeline.Entry,
        index: Int,
        rect: CGRect,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) {
        let rowClip = (rowAnimById["changes:\(chg.turnId)"].map { rect.height < CGFloat($0.measuredHeight - 0.5) } ?? false)
            ? rect.intersection(clip)
            : clip
        let cardRect = CGRect(x: rect.minX, y: rect.minY + 1, width: rect.width, height: max(28, rect.height - 2))
        ctx.addRect(cardRect, radiusPt: Float(DesignTokens.Radius.tool), fill: palette.codeBg, border: palette.line,
                    borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: rowClip, layer: .cards)

        let canOpen = !chg.files.isEmpty || !chg.editWorkRunIds.isEmpty
        let isOpen = timeline.expandedTurnChangesIds.contains(chg.turnId)
        // The header keeps its height while the card opens and closes under it.
        let headH: CGFloat = min(31, cardRect.height)
        let headRect = CGRect(x: cardRect.minX, y: cardRect.minY, width: cardRect.width, height: headH)
        let headId = "chg:\(chg.turnId)"
        if canOpen && hoveredID == headId {
            ctx.addRect(headRect, radiusPt: Float(DesignTokens.Radius.tool), fill: palette.codeHover.withAlpha(0.5),
                        opacity: alpha, clipPt: rowClip, layer: .cards)
        }

        _ = ctx.drawSymbol("pencil.line", centerXPt: Float(headRect.minX) + 14, centerYPt: Float(headRect.midY),
                           pointSize: 11, role: .medium, color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
        let label = chg.filesChanged == 1 ? "Edited 1 file" : "Edited \(chg.filesChanged) files"
        let lw = ctx.drawText(label, xPt: Float(headRect.minX) + 26, lineTopPt: Float(headRect.midY) - 7,
                              role: .semibold, sizePt: CGFloat(12 * zoom), color: palette.textPrimary,
                              opacity: alpha, clipPt: rowClip, layer: .cards)
        var statX = Float(headRect.minX) + 34 + lw
        let addStr = "+\(chg.addedLines)"
        statX += ctx.drawText(addStr, xPt: statX, lineTopPt: Float(headRect.midY) - 6.5, role: .monoMedium, sizePt: 11.5,
                              color: palette.diffAddText, opacity: alpha, clipPt: rowClip, layer: .cards) + 6
        let remStr = "−\(chg.removedLines)"
        _ = ctx.drawText(remStr, xPt: statX, lineTopPt: Float(headRect.midY) - 6.5, role: .monoMedium, sizePt: 11.5,
                         color: palette.diffRemoveText, opacity: alpha, clipPt: rowClip, layer: .cards)

        if canOpen {
            _ = ctx.drawSymbol(isOpen ? "chevron.down" : "chevron.right",
                               centerXPt: Float(headRect.maxX) - 14, centerYPt: Float(headRect.midY),
                               pointSize: 10, role: .semibold, color: palette.textSecondary, opacity: alpha, clipPt: rowClip, layer: .cards)
            registerButton(ctx, HitRegion(id: headId, rectPt: headRect, clipRectPt: rowClip, zOrder: 6, role: .toggle,
                                         label: label, isSelected: isOpen),
                               radiusPt: Float(DesignTokens.Radius.tool), ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(headId)
        }

        guard isOpen && canOpen && cardRect.height > 36 else { return }
        ctx.addRect(CGRect(x: cardRect.minX, y: headRect.maxY, width: cardRect.width, height: 0.75),
                    fill: palette.line, opacity: alpha, clipPt: rowClip, layer: .cards)

        var curY = Float(headRect.maxY) + 1
        let diffLineH = 15.5 * zoom
        let diffSz = CGFloat(11 * zoom)
        let bodyW = max(80, Float(cardRect.width) - 20)
        var lineOrd = 0

        for file in chg.files {
            if curY > Float(rowClip.maxY) + 40 { break }
            let fileOpen = timeline.expandedTurnChangeFileKeys.contains(Self.turnChangeFileKey(turnId: chg.turnId, path: file.path))
            let fileHitId = "chg-file:\(chg.turnId):\(file.path)"
            turnChangeFileActions[fileHitId] = (chg.turnId, file.path)
            let fileRect = CGRect(x: cardRect.minX + 2, y: CGFloat(curY), width: max(20, cardRect.width - 4), height: 26)
            if hoveredID == fileHitId {
                ctx.addRect(fileRect, radiusPt: 5, fill: palette.codeHover.withAlpha(0.5), opacity: alpha, clipPt: rowClip, layer: .cards)
            }

            let badgeCol: SIMD4<Float> = switch file.status {
            case "A": palette.diffAddText
            case "D": palette.diffRemoveText
            case "R": palette.synNumber
            default: palette.link
            }
            let badgeRect = CGRect(x: fileRect.minX + 8, y: fileRect.midY - 7.5, width: 15, height: 15)
            ctx.addRect(badgeRect, radiusPt: 4, fill: badgeCol.withAlpha(0.16), border: badgeCol.withAlpha(0.45),
                        borderWidthPt: 0.6, opacity: alpha, clipPt: rowClip, layer: .cards)
            let stW = Float(ctx.atlas.measureWidth(text: file.status, role: .monoMedium, sizePt: 10))
            ctx.drawText(file.status, xPt: Float(badgeRect.midX) - stW * 0.5, lineTopPt: Float(badgeRect.minY) + 1.5,
                         role: .monoMedium, sizePt: 10, color: badgeCol, opacity: alpha, clipPt: rowClip, layer: .cards)

            var rx = Float(fileRect.maxX) - 10
            let fRem = "−\(file.removed)"
            let fRemW = Float(ctx.atlas.measureWidth(text: fRem, role: .monoMedium, sizePt: 11))
            rx -= fRemW
            ctx.drawText(fRem, xPt: rx, lineTopPt: Float(fileRect.midY) - 6.5, role: .monoMedium, sizePt: 11,
                         color: palette.diffRemoveText, opacity: alpha, clipPt: rowClip, layer: .cards)
            rx -= 6
            let fAdd = "+\(file.added)"
            let fAddW = Float(ctx.atlas.measureWidth(text: fAdd, role: .monoMedium, sizePt: 11))
            rx -= fAddW
            ctx.drawText(fAdd, xPt: rx, lineTopPt: Float(fileRect.midY) - 6.5, role: .monoMedium, sizePt: 11,
                         color: palette.diffAddText, opacity: alpha, clipPt: rowClip, layer: .cards)
            rx -= 8

            let name = displayRelativePath(file.path) + (file.status == "R" && file.moveTo != nil ? " → \(displayRelativePath(file.moveTo!))" : "")
            ctx.drawText(name, xPt: Float(badgeRect.maxX) + 8, lineTopPt: Float(fileRect.midY) - 7,
                         role: .mono, sizePt: CGFloat(11.5 * zoom), color: palette.textPrimary,
                         opacity: alpha, maxWidthPt: max(40, CGFloat(rx) - badgeRect.maxX - 10),
                         clipPt: rowClip, layer: .cards)

            registerButton(ctx, HitRegion(id: fileHitId, rectPt: fileRect, clipRectPt: rowClip, zOrder: 7, role: .toggle,
                                         label: name, isSelected: fileOpen),
                               radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(fileHitId)
            curY += 26

            if fileOpen {
                let wrapped = wrappedTurnChangeDiff(file, turnId: chg.turnId, bodyW: bodyW, diffSz: diffSz, atlas: ctx.atlas)
                if !wrapped.isEmpty {
                    let contentH = Float(wrapped.count) * diffLineH + 10
                    let bodyH = min(contentH, 210 * zoom)
                    let bodyRect = CGRect(x: cardRect.minX + 6, y: CGFloat(curY), width: max(20, cardRect.width - 12), height: CGFloat(bodyH))
                    ctx.addRect(bodyRect, radiusPt: 6, fill: palette.codeBg.withAlpha(0.75), border: palette.line.withAlpha(0.65),
                                borderWidthPt: 0.6, opacity: alpha, clipPt: rowClip, layer: .cards)
                    let scrollId = "chg-diff:\(chg.turnId):\(file.path)"
                    let maxOff = max(0, contentH - bodyH)
                    let scrollY: Float
                    if maxOff > 0.5 {
                        let cur = nestedDrawOffset(scrollId, maxOffset: maxOff)
                        nestedVerticalZones.append(NestedScrollZone(id: scrollId, rectPt: bodyRect, maxOffsetY: maxOff))
                        scrollY = cur
                    } else {
                        scrollY = 0
                    }
                    let bodyClip = bodyRect.intersection(rowClip)
                    var dy = Float(bodyRect.minY) + 5 - scrollY
                    for dl in wrapped {
                        if dy + diffLineH >= Float(bodyRect.minY) - 4 && dy <= Float(bodyRect.maxY) + 4 {
                            let isAdd = dl.hasPrefix("+") && !dl.hasPrefix("+++")
                            let isDel = dl.hasPrefix("-") && !dl.hasPrefix("---")
                            let isHunk = dl.hasPrefix("@@")
                            if isAdd || isDel {
                                ctx.addRect(CGRect(x: bodyRect.minX + 2, y: CGFloat(dy - 1), width: bodyRect.width - 4, height: CGFloat(diffLineH)),
                                            radiusPt: 2, fill: isAdd ? palette.diffAddBg : palette.diffRemoveBg,
                                            opacity: alpha, clipPt: bodyClip, layer: .cards)
                            }
                            let fg = isAdd ? palette.diffAddText : isDel ? palette.diffRemoveText : (isHunk ? palette.link : palette.textSecondary)
                            ctx.drawText(dl, xPt: Float(bodyRect.minX) + 8, yPt: dy, role: .mono, sizePt: diffSz,
                                         color: fg, opacity: alpha, clipPt: bodyClip, layer: .cards)
                            registerSelectableLine(SelectableLine(blockID: entry.id, blockIndex: index, lineOrdinal: lineOrd,
                                                                  text: dl, rectPt: CGRect(x: bodyRect.minX + 8, y: CGFloat(dy), width: CGFloat(bodyW), height: CGFloat(diffLineH)),
                                                                  role: .mono, sizePt: diffSz))
                        } else {
                            advanceSelectionCursor(over: dl)
                        }
                        lineOrd += 1
                        dy += diffLineH
                    }
                    if maxOff > 0.5 {
                        drawNestedScrollbarIfNeeded(zoneRect: bodyRect, scrollOffset: scrollY, contentH: contentH, ctx: ctx, clip: rowClip, palette: palette, alpha: alpha)
                    }
                    curY += bodyH
                }

                if let wait = turnChangeDiffWait(file) {
                    drawReadWaitLine(wait, what: "the diff", retryId: "chg-retry:\(chg.turnId)",
                                     xPt: Float(cardRect.minX) + 14, yPt: curY, alpha: alpha, ctx: ctx, clip: rowClip, palette: palette, hoveredID: hoveredID)
                    curY += readWaitLineH
                }

                if model != nil {
                    let openId = "chg-open:\(chg.turnId):\(file.path)"
                    let openLabel = "Open in Diff"
                    let ow = Float(ctx.atlas.measureWidth(text: openLabel, role: .medium, sizePt: 11.5))
                    let openRect = CGRect(x: cardRect.minX + 12, y: CGFloat(curY + 2), width: CGFloat(ow + 8), height: 20)
                    ctx.drawText(openLabel, xPt: Float(openRect.minX) + 4, yPt: Float(openRect.minY) + 3,
                                 role: .medium, sizePt: 11.5, color: palette.link, opacity: alpha, clipPt: rowClip, layer: .cards)
                    if hoveredID == openId {
                        ctx.addRect(CGRect(x: openRect.minX + 4, y: openRect.maxY - 3, width: CGFloat(ow), height: 1),
                                    fill: palette.link, opacity: alpha, clipPt: rowClip, layer: .cards)
                    }
                    turnChangeOpenActions[openId] = file.path
                    registerHit(ctx, HitRegion(id: openId, rectPt: openRect, clipRectPt: rowClip, zOrder: 8, role: .link, label: openLabel))
                    interactiveHitIds.insert(openId)
                    curY += 24
                }
            }
        }

        if let wait = turnChangesFilesWaitShown(chg) {
            drawReadWaitLine(wait, what: "the files", retryId: "chg-retry:\(chg.turnId)",
                             xPt: Float(cardRect.minX) + 14, yPt: curY, alpha: alpha, ctx: ctx, clip: rowClip, palette: palette, hoveredID: hoveredID)
        }
    }

    /// A copy button (22 × 18 at `xPt`, `yPt`) that copies `text`, with a check mark for a moment once it did.
    private func drawCopyButton(
        _ id: String,
        text: String,
        label: String,
        xPt: Float,
        yPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        hoveredID: String?
    ) {
        let copyRect = CGRect(x: CGFloat(xPt), y: CGFloat(yPt), width: 22, height: 18)
        let isCopied = copiedButtonID == id && CACurrentMediaTime() < copiedButtonUntil
        if alpha > 0 {
            if hoveredID == id || isCopied {
                ctx.addRect(copyRect, radiusPt: 5, fill: palette.codeHover.withAlpha(0.75), opacity: alpha, clipPt: clip, layer: .cards)
            }
            _ = ctx.drawSymbol(isCopied ? "checkmark" : "doc.on.doc", centerXPt: Float(copyRect.midX), centerYPt: Float(copyRect.midY),
                               pointSize: 11, role: .medium, color: isCopied ? palette.success : palette.textSecondary,
                               opacity: alpha, clipPt: clip, layer: .cards)
        }
        copyCodeBodies[id] = text
        registerButton(ctx, HitRegion(id: id, rectPt: copyRect, clipRectPt: clip, zOrder: 8, role: .button, label: label),
                       radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
        interactiveHitIds.insert(id)
    }

    /// A line of a turn that is not an item: a quiet line (its mark, its words, an origin's label and the turn's start
    /// time at its end), or a failure's card, its reason in full under its words, selectable and copied by its button.
    private func drawTurnStatusRow(
        _ line: ZeroKitChatTimeline.TurnStatusLine,
        entry: ZeroKitChatTimeline.Entry,
        index: Int,
        timeLabel: String?,
        rect: CGRect,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) {
        let color = toneColor(line.tone, palette: palette)
        let sz = CGFloat(12 * zoom)
        registerHit(ctx, HitRegion(id: "status:\(entry.id)", rectPt: rect, clipRectPt: clip, zOrder: 1, role: .group,
                                   label: [line.head, line.label].compactMap { $0 }.joined(separator: " · "), value: line.details))
        guard let details = line.details else {
            let lineH = Self.turnStatusLineH(zoom)
            let ty = Float(rect.minY) + (lineH - 15 * zoom) / 2
            _ = ctx.drawSymbol(line.symbol, centerXPt: Float(rect.minX) + 9, centerYPt: Float(rect.minY) + lineH / 2,
                               pointSize: CGFloat(11 * zoom), role: .medium, color: color, opacity: alpha, clipPt: clip, layer: .cards)
            var right = Float(rect.maxX) - 6
            if line.isOrigin, let timeLabel {
                let tSz = CGFloat(11 * zoom)
                let tw = Float(ctx.atlas.measureWidth(text: timeLabel, role: .regular, sizePt: tSz))
                right -= tw
                ctx.drawText(timeLabel, xPt: right, yPt: ty + 1, role: .regular, sizePt: tSz, color: palette.textSecondary,
                             opacity: alpha * 0.85, clipPt: clip, layer: .cards)
                right -= 10
            }
            let x = Float(rect.minX) + 22
            let hw = ctx.drawText(line.head, xPt: x, lineTopPt: ty, role: .medium, sizePt: sz, color: color, opacity: alpha,
                                  maxWidthPt: max(40, CGFloat(right - x)), clipPt: clip, layer: .cards)
            if let label = line.label, x + hw + 20 < right {
                ctx.drawText(" · \(label)", xPt: x + hw, lineTopPt: ty, role: .regular, sizePt: sz, color: palette.textSecondary,
                             opacity: alpha, maxWidthPt: CGFloat(right - x - hw - 5), clipPt: clip, layer: .cards)
            }
            return
        }

        ctx.addRect(rect, radiusPt: 8, fill: palette.danger.withAlpha(0.07), border: palette.danger.withAlpha(0.35), borderWidthPt: 0.75,
                    opacity: alpha, clipPt: clip, layer: .cards)
        let headTop = Float(rect.minY) + 5 * max(1, zoom)
        _ = ctx.drawSymbol(line.symbol, centerXPt: Float(rect.minX) + 14, centerYPt: headTop + 8 * zoom,
                           pointSize: CGFloat(11 * zoom), role: .semibold, color: color, opacity: alpha, clipPt: clip, layer: .cards)
        let copyId = "copy:outcome:\(line.turnId)"
        drawCopyButton(copyId, text: details, label: "Copy details", xPt: Float(rect.maxX) - 28, yPt: Float(rect.minY) + 4,
                       alpha: alpha, ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
        let x = Float(rect.minX) + 28
        ctx.drawText(line.head, xPt: x, yPt: headTop, role: .semibold, sizePt: sz, color: color, opacity: alpha,
                     maxWidthPt: max(40, rect.width - 28 - 36), clipPt: clip, layer: .cards)
        let detailW = Self.turnFailureDetailWidth(Float(rect.width))
        let lineH = Self.turnFailureDetailLineH(zoom)
        let dSz = CGFloat(11 * zoom)
        var y = Float(rect.minY) + 24 * max(1, zoom)
        for (k, wl) in turnStatusDetailLines(line, widthPt: detailW, zoom: zoom, atlas: ctx.atlas).enumerated() {
            ctx.drawText(wl, xPt: x, yPt: y, role: .mono, sizePt: dSz, color: palette.textSecondary, opacity: alpha,
                         clipPt: clip, layer: .cards)
            registerSelectableLine(SelectableLine(blockID: entry.id, blockIndex: index, lineOrdinal: k, text: wl,
                                                  rectPt: CGRect(x: CGFloat(x), y: CGFloat(y), width: CGFloat(detailW), height: CGFloat(lineH)),
                                                  role: .mono, sizePt: dSz))
            y += lineH
        }
    }

    /// "Loading…" while a read is in flight; failed, "Couldn't load <what> · Retry", Retry being `retryId`.
    /// The line under a body's card while it is not read whole: Loading… while a read is in flight, Couldn't load ·
    /// Retry after one failed, else how much of it is read (the rest comes as the reader scrolls on) or shown.
    private func drawContentTail(_ body: ZeroKitChatTimeline.ContentBody, whole: Bool, what: String? = nil, retryId: String, xPt: Float, yPt: Float,
                                 alpha: Float, ctx: RenderContext, clip: CGRect, palette: ResolvedColors, hoveredID: String?) {
        guard let tail = timeline.contentTail(body.content) else { return }
        switch tail {
        case .loading:
            drawReadWaitLine(.loading, what: "", retryId: retryId, xPt: xPt, yPt: yPt, alpha: alpha, ctx: ctx, clip: clip,
                             palette: palette, hoveredID: hoveredID)
        case .failed:
            contentRetries[retryId] = (body.content, whole)
            let what = timeline.loadedContent[body.content.key] == nil ? (what ?? (whole ? "the plan" : "the content")) : "the rest"
            drawReadWaitLine(.failed, what: what, retryId: retryId, xPt: xPt, yPt: yPt, alpha: alpha, ctx: ctx, clip: clip,
                             palette: palette, hoveredID: hoveredID)
        case .partial(let read, let size, let atLimit):
            let f = { (n: UInt64) in ByteCountFormatter.string(fromByteCount: Int64(n), countStyle: .file) }
            ctx.drawText(atLimit ? "Showing \(f(read)) of \(f(size))" : "Read \(f(read)) of \(f(size))", xPt: xPt, yPt: yPt + (readWaitLineH - 24) / 2 + 4,
                         role: .regular, sizePt: 11.5, color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
        }
    }

    private func drawReadWaitLine(
        _ wait: ReadWait,
        what: String,
        prefix said: String? = nil,
        retryId: String,
        xPt: Float,
        yPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        hoveredID: String?
    ) {
        // The words where a 24 pt line has them, in the middle of the line's height; Retry takes the line's height.
        let ty = yPt + (readWaitLineH - 24) / 2
        if wait == .failed {
            let prefix = (said ?? "Couldn't load \(what)") + " · "
            let pw = ctx.drawText(prefix, xPt: xPt, yPt: ty + 4, role: .regular, sizePt: 11.5,
                                  color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
            let rw = ctx.drawText("Retry", xPt: xPt + pw, yPt: ty + 4, role: .medium, sizePt: 11.5,
                                  color: palette.link, opacity: alpha, clipPt: clip, layer: .cards)
            let retryRect = inputIdiom == .touch
                ? CGRect(x: CGFloat(xPt + pw - 2), y: CGFloat(yPt), width: CGFloat(rw + 4), height: CGFloat(readWaitLineH))
                : CGRect(x: CGFloat(xPt + pw - 2), y: CGFloat(ty), width: CGFloat(rw + 4), height: 22)
            if hoveredID == retryId {
                ctx.addRect(CGRect(x: CGFloat(xPt + pw), y: CGFloat(ty + 18), width: CGFloat(rw), height: 1),
                            fill: palette.link, opacity: alpha, clipPt: clip, layer: .cards)
            }
            registerHit(ctx, HitRegion(id: retryId, rectPt: retryRect, clipRectPt: clip, zOrder: 8, role: .button, label: "Retry"))
            interactiveHitIds.insert(retryId)
        } else {
            ctx.drawText("Loading…", xPt: xPt, yPt: ty + 4, role: .regular, sizePt: 11.5,
                         color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
        }
    }


    private static func formatLiveElapsed(iso8601: String?) -> String? {
        guard let date = parseISO8601(iso8601) else { return nil }
        let s = max(0, Int(Date().timeIntervalSince(date)))
        if s < 60 { return "\(s)s" }
        let m = s / 60
        let r = s % 60
        if m < 60 { return String(format: "%dm %02ds", m, r) }
        return String(format: "%dh %02dm", m / 60, m % 60)
    }

    private static func formatLiveClock(iso8601: String?) -> String? {
        guard let date = parseISO8601(iso8601) else { return nil }
        let s = max(0, Int(Date().timeIntervalSince(date)))
        let m = s / 60
        let r = s % 60
        if m >= 60 { return String(format: "%d:%02d:%02d", m / 60, m % 60, r) }
        return String(format: "%d:%02d", m, r)
    }

    private static let isoFracFormatter: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime, .withFractionalSeconds]
        return f
    }()

    private static let isoPlainFormatter: ISO8601DateFormatter = {
        let f = ISO8601DateFormatter()
        f.formatOptions = [.withInternetDateTime]
        return f
    }()

    private static func parseISO8601(_ raw: String?) -> Date? {
        guard let raw, !raw.isEmpty else { return nil }
        return isoFracFormatter.date(from: raw) ?? isoPlainFormatter.date(from: raw)
    }

    // MARK: - Markdown Block Rendering

    private func drawMarkdownBlock(
        _ block: ZeroKitMarkdown.Block,
        blockID: String,
        blockSubKey: String,
        revision: String,
        blockIndex: Int,
        lineOrd: inout Int,
        xPt: Float,
        yPt: Float,
        widthPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) -> Float {
        let h = drawMarkdownBlockContent(block, blockID: blockID, blockSubKey: blockSubKey, revision: revision, blockIndex: blockIndex,
                                         lineOrd: &lineOrd, xPt: xPt, yPt: yPt, widthPt: widthPt, alpha: alpha, ctx: ctx,
                                         clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
        switch block {
        case .heading, .paragraph, .listItem, .quote, .codeBlock, .table, .mathBlock:
            // The block's whole box plus the gap below it, so the zones of consecutive text blocks touch.
            let box = CGRect(x: CGFloat(xPt), y: CGFloat(yPt), width: CGFloat(widthPt), height: CGFloat(h + 6))
            addTextBlockZone(box.intersection(clip))
        case .mermaid, .image, .pathTiles, .thematicBreak, .referenced:
            break
        }
        return h
    }

    private func drawMarkdownBlockContent(
        _ block: ZeroKitMarkdown.Block,
        blockID: String,
        blockSubKey: String,
        revision: String,
        blockIndex: Int,
        lineOrd: inout Int,
        xPt: Float,
        yPt: Float,
        widthPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) -> Float {
        let blockCacheKey = "\(blockSubKey)#\(revision)"
        switch block {
        case .heading(let lvl, let inlines):
            let base: Float = switch lvl {
            case 1: 18.5
            case 2: 16.0
            case 3: 14.5
            default: 13.5
            }
            let sz = CGFloat(base * zoom)
            let styledInlines = inlines.map { node -> ZeroKitMarkdown.InlineNode in
                if case .text(let s, var st) = node {
                    st.isBold = true
                    return .text(s, st)
                }
                return node
            }
            let lines = wrappedTextBlock(styledInlines, blockCacheKey: blockCacheKey, widthPt: widthPt, sizePt: sz,
                                         lineHeight: Float(sz) * 1.42, extraHeight: 6, palette: palette, atlas: ctx.atlas).lines
            var cy = yPt + 2
            for line in lines {
                drawWrappedInlineLine(line, blockID: blockID, blockIndex: blockIndex, lineOrd: &lineOrd,
                                      xPt: xPt, yPt: cy, sizePt: sz, alpha: alpha, ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID, heading: lvl)
                cy += line.heightPt
            }
            return (cy - yPt) + 4

        case .paragraph(let inlines):
            let sz = CGFloat(13.5 * zoom)
            let lines = wrappedTextBlock(inlines, blockCacheKey: blockCacheKey, widthPt: widthPt, sizePt: sz,
                                         lineHeight: 19.5 * zoom, extraHeight: 3, palette: palette, atlas: ctx.atlas).lines
            var cy = yPt
            for line in lines {
                drawWrappedInlineLine(line, blockID: blockID, blockIndex: blockIndex, lineOrd: &lineOrd,
                                      xPt: xPt, yPt: cy, sizePt: sz, alpha: alpha, ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
                cy += line.heightPt
            }
            return (cy - yPt) + 3

        case .listItem(let indent, let marker, let task, let inlines, let column):
            let sz = CGFloat(13.5 * zoom)
            let layout = listItemLayout(indent: indent, marker: marker, column: column, sizePt: sz, atlas: ctx.atlas)
            let ind = layout.text
            let lines = wrappedTextBlock(inlines, blockCacheKey: blockCacheKey, widthPt: max(100, widthPt - ind), sizePt: sz,
                                         lineHeight: 19.5 * zoom, extraHeight: 3, palette: palette, atlas: ctx.atlas).lines
            // The marker sits on the first line's text line and baseline, also when a formula makes that line taller.
            let markerTop = yPt + (lines.first?.textTopPt ?? 0)
            let markerBaseline = yPt + (lines.first?.baselinePt ?? inlineTextBaseline(textHeight: 19.5 * zoom, sizePt: sz, atlas: ctx.atlas))
            if let task {
                let sym = task == .checked ? "checkmark.square.fill" : "square"
                let col = task == .checked ? palette.link : palette.textSecondary
                _ = ctx.drawSymbol(sym, centerXPt: xPt + ind - 10, centerYPt: markerTop + 9.5 * zoom, pointSize: 12.5 * CGFloat(zoom),
                                   role: .medium, color: col, opacity: alpha, clipPt: clip, layer: .cards)
            } else {
                let mw = Float(ctx.atlas.measureWidth(text: marker, role: .semibold, sizePt: sz))
                let markerX = xPt + layout.markerRight - mw
                ctx.drawText(marker, xPt: markerX, baselinePt: markerBaseline, role: .semibold, sizePt: sz,
                             color: palette.markdown.map { ResolvedColors.markdownRGB($0.marker) } ?? palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
                if drawnInlinePieces != nil {
                    let markerY = markerBaseline - Float(CTFontGetAscent(ctx.atlas.font(role: .semibold, sizePt: sz)))
                    drawnInlinePieces?.append(DrawnInlinePiece(
                        blockID: blockID, line: lineOrd, kind: .marker, text: marker,
                        rectPt: CGRect(x: CGFloat(markerX), y: CGFloat(markerY), width: CGFloat(mw), height: sz),
                        baselinePt: markerBaseline, lineRectPt: .zero, image: nil))
                }
            }
            var cy = yPt
            for line in lines {
                drawWrappedInlineLine(line, blockID: blockID, blockIndex: blockIndex, lineOrd: &lineOrd,
                                      xPt: xPt + ind, yPt: cy, sizePt: sz, alpha: alpha, ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
                cy += line.heightPt
            }
            return (cy - yPt) + 3

        case .quote(let depth, let inlines):
            let sz = CGFloat(13.0 * zoom)
            let d = max(1, min(4, depth))
            let ind = Float(d) * 14
            let lines = wrappedTextBlock(inlines, blockCacheKey: blockCacheKey, widthPt: max(100, widthPt - ind), sizePt: sz,
                                         lineHeight: 18.5 * zoom, extraHeight: 6, palette: palette, atlas: ctx.atlas).lines
            let totalH = lines.reduce(Float(0)) { $0 + $1.heightPt }
            for barIdx in 0..<d {
                let bx = xPt + Float(barIdx) * 10 + 2
                ctx.addRect(CGRect(x: CGFloat(bx), y: CGFloat(yPt + 2), width: 2.5, height: CGFloat(max(8, totalH - 4))),
                            radiusPt: 1.25, fill: palette.markdown.map { ResolvedColors.markdownRGB($0.quote) } ?? palette.line, opacity: alpha, clipPt: clip, layer: .cards)
            }
            var cy = yPt
            for line in lines {
                drawWrappedInlineLine(line, blockID: blockID, blockIndex: blockIndex, lineOrd: &lineOrd,
                                      xPt: xPt + ind, yPt: cy, sizePt: sz, alpha: alpha, ctx: ctx, clip: clip, palette: palette, hoveredID: hoveredID)
                cy += line.heightPt
            }
            return totalH + 6

        case .codeBlock(let language, let lines, let isClosed):
            return drawCodeBlock(language: language, lines: lines, isClosed: isClosed, zoneId: "code:\(blockSubKey)", blockID: blockID,
                                 blockIndex: blockIndex, lineOrd: &lineOrd, xPt: xPt, yPt: yPt, widthPt: widthPt,
                                 alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)

        case .mermaid(let source):
            return drawMermaidBlock(source: source, blockKey: blockSubKey, blockID: blockID, blockIndex: blockIndex,
                                    lineOrd: &lineOrd, xPt: xPt, yPt: yPt, widthPt: widthPt, alpha: alpha,
                                    ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)

        case .mathBlock(let tex):
            return drawMathBlock(tex: tex, blockKey: blockSubKey, blockID: blockID, blockIndex: blockIndex, lineOrd: &lineOrd,
                                 xPt: xPt, yPt: yPt, widthPt: widthPt, alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom)

        case .table(let headers, let alignments, let rows):
            return drawTableBlock(headers: headers, alignments: alignments, rows: rows, zoneId: "tbl:\(blockSubKey)",
                                  blockKey: blockCacheKey, blockID: blockID, blockIndex: blockIndex, lineOrd: &lineOrd,
                                  xPt: xPt, yPt: yPt, widthPt: widthPt, alpha: alpha, ctx: ctx, clip: clip, palette: palette,
                                  zoom: zoom, hoveredID: hoveredID)

        case .image(let source, let alt):
            return drawImageBlock(source: source, alt: alt, hitId: "img:\(blockSubKey)", xPt: xPt, yPt: yPt,
                                  widthPt: widthPt, alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom) + 6

        case .pathTiles(let tiles):
            return drawPathTiles(tiles, hitPrefix: "img:\(blockSubKey)", xPt: xPt, yPt: yPt, widthPt: widthPt, alpha: alpha,
                                 ctx: ctx, clip: clip, palette: palette, zoom: zoom) + 6

        case .thematicBreak:
            ctx.addRect(CGRect(x: CGFloat(xPt), y: CGFloat(yPt + 6), width: CGFloat(widthPt), height: 1),
                        radiusPt: 0, fill: palette.line, opacity: alpha, clipPt: clip, layer: .cards)
            return 14

        case .referenced(let body):
            let view = Self.messageContentView(body)
            let h = toolViewCardHeight(view, nil, entryId: blockID, revision: revision, widthPt: widthPt, zoom: zoom, palette: palette, atlas: ctx.atlas)
            drawToolView(view, nil, key: blockSubKey, entryId: blockID, revision: revision, blockIndex: blockIndex, lineOrd: &lineOrd,
                         rect: CGRect(x: CGFloat(xPt), y: CGFloat(yPt + 2), width: CGFloat(widthPt), height: CGFloat(h)),
                         alpha: alpha, ctx: ctx, clip: clip, palette: palette, zoom: zoom, hoveredID: hoveredID)
            return h + 4
        }
    }

    private func drawCodeBlock(
        language: String?,
        lines: [String],
        isClosed: Bool,
        zoneId: String,
        blockID: String,
        blockIndex: Int,
        lineOrd: inout Int,
        xPt: Float,
        yPt: Float,
        widthPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) -> Float {
        let codeSz = CGFloat(12.0 * zoom)
        let lh: Float = 16.5 * zoom
        let collapsible = isClosed && lines.count > ZeroKitChatTimeline.longCodeBlockLines
        let isExpanded = !collapsible || timeline.expandedCodeBlockKeys.contains(zoneId)
        let shownCount = isExpanded ? max(1, lines.count) : ZeroKitChatTimeline.collapsedCodePreviewLines
        let footerH: Float = collapsible ? 24 : 0
        let boxH = 28 + Float(shownCount) * lh + 8 + footerH
        let boxRect = CGRect(x: CGFloat(xPt), y: CGFloat(yPt + 2), width: CGFloat(widthPt), height: CGFloat(boxH - 4))
        ctx.addRect(boxRect, radiusPt: Float(DesignTokens.Radius.codeBlock), fill: palette.codeBg,
                    border: palette.line, borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)

        let langLabel = (language?.isEmpty == false) ? language! : "code"
        ctx.drawText(langLabel, xPt: Float(boxRect.minX) + 12, yPt: Float(boxRect.minY) + 6,
                     role: .monoMedium, sizePt: 11, color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)

        let copyId = "copy-code:\(zoneId)"
        let copied = copiedButtonID == copyId
        let copyLabel = copied ? "Copied" : "Copy"
        let cw = Float(ctx.atlas.measureWidth(text: copyLabel, role: .medium, sizePt: 11)) + 16
        let copyRect = CGRect(x: boxRect.maxX - CGFloat(cw) - 8, y: boxRect.minY + 4, width: CGFloat(cw), height: 18)
        let copyBg = hoveredID == copyId ? palette.codeHover : palette.codeBg
        ctx.addRect(copyRect, radiusPt: 5, fill: copyBg, border: palette.line, borderWidthPt: 0.5, opacity: alpha, clipPt: clip, layer: .cards)
        ctx.drawText(copyLabel, xPt: Float(copyRect.minX) + 8, yPt: Float(copyRect.minY) + 2.5,
                     role: .medium, sizePt: 11, color: copied ? palette.success : palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
        copyCodeBodies[copyId] = lines.joined(separator: "\n")
        registerButton(ctx, HitRegion(id: copyId, rectPt: copyRect, clipRectPt: clip, zOrder: 8, role: .button, label: "Copy code"),
                           radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
        interactiveHitIds.insert(copyId)

        let totalChars = lines.reduce(0) { $0 + $1.count }
        let codeKey = CodeBlockCacheKey(
            zoneId: zoneId,
            lineCount: lines.count,
            firstHash: lines.first?.hashValue ?? 0,
            lastHash: lines.last?.hashValue ?? 0,
            totalChars: totalChars,
            zoomPercent: zoomPercent
        )
        let cachedCode: CachedCodeBlock
        if let existing = codeBlockCache[codeKey] {
            cachedCode = existing
        } else {
            let hl = ZeroKitCodeHighlighter.highlight(lines: lines, language: language)
            var mw: Float = 0
            for line in lines {
                let w = Float(ctx.atlas.measureWidth(text: line, role: .mono, sizePt: codeSz))
                if w > mw { mw = w }
            }
            let built = CachedCodeBlock(highlighted: hl, maxLineW: mw)
            codeBlockCache[codeKey] = built
            cachedCode = built
        }
        let availW = max(60, widthPt - 24)
        let maxScrollX = max(0, cachedCode.maxLineW - availW)
        if maxScrollX > 2 {
            registerHorizontalZone(ctx, zoneId, rect: boxRect, maxOffset: maxScrollX)
        }
        let scrollX = horizontalDrawOffset(zoneId, maxOffset: maxScrollX)

        var cy = Float(boxRect.minY) + 26
        let codeClip = CGRect(
            x: boxRect.minX + 8,
            y: boxRect.minY + 24,
            width: max(10, boxRect.width - 16),
            height: max(10, boxRect.height - 26 - CGFloat(footerH))
        ).intersection(clip)
        let codeMinY = Float(codeClip.minY) - 24
        let codeMaxY = Float(codeClip.maxY) + 24
        for (idx, spans) in cachedCode.highlighted.prefix(shownCount).enumerated() {
            if cy + lh < codeMinY || cy > codeMaxY {
                advanceSelectionCursor(over: idx < lines.count ? lines[idx] : "")
                lineOrd += 1
                cy += lh
                continue
            }
            ctx.drawCodeLine(spans, xPt: Float(boxRect.minX) + 12 - scrollX, yPt: cy, role: .mono, sizePt: codeSz,
                             opacity: alpha, clipPt: codeClip, layer: .cards) { syntaxColor(for: $0, palette: palette) }
            let rawLine = idx < lines.count ? lines[idx] : ""
            // Where the line is drawn, as wide as the block scrolls: a place in it is found, and its selection drawn,
            // where its text is at the offset shown.
            let lineRect = CGRect(x: boxRect.minX + 12 - CGFloat(scrollX), y: CGFloat(cy),
                                  width: boxRect.width - 24 + CGFloat(maxScrollX), height: CGFloat(lh))
            registerSelectableLine(SelectableLine(blockID: blockID, blockIndex: blockIndex, lineOrdinal: lineOrd,
                                                  text: rawLine, rectPt: lineRect, role: .mono, sizePt: codeSz),
                                   addsIBeamZone: false)
            selectableTextZones.append(lineRect.intersection(codeClip).insetBy(dx: -4, dy: -4))
            clippedSelectableLines.append((lineRect, codeClip))
            lineOrd += 1
            cy += lh
        }

        if collapsible {
            let barRect = CGRect(x: boxRect.minX + 1, y: boxRect.maxY - 24, width: max(10, boxRect.width - 2), height: 23)
            let toggleId = "code-more:\(zoneId)"
            let isHover = hoveredID == toggleId
            ctx.addRect(CGRect(x: boxRect.minX, y: barRect.minY, width: boxRect.width, height: 0.75),
                        fill: palette.line, opacity: alpha * 0.75, clipPt: clip, layer: .cards)
            if isHover {
                ctx.addRect(barRect, radiusPt: 0, fill: palette.codeHover.withAlpha(0.65), opacity: alpha, clipPt: clip, layer: .cards)
            }
            let toggleLabel = isExpanded ? "Show less" : "Show all \(lines.count) lines"
            let tw = Float(ctx.atlas.measureWidth(text: toggleLabel, role: .medium, sizePt: 11.5))
            ctx.drawText(toggleLabel, xPt: Float(barRect.midX) - tw * 0.5, yPt: Float(barRect.minY) + 5,
                         role: .medium, sizePt: 11.5, color: palette.link, opacity: alpha, clipPt: clip, layer: .cards)
            codeCollapseToggleKeys[toggleId] = zoneId
            registerButton(ctx, HitRegion(id: toggleId, rectPt: barRect, clipRectPt: clip, zOrder: 8, role: .button, label: toggleLabel),
                               radiusPt: 0, ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(toggleId)
        }
        return boxH + 4
    }

    private func drawMermaidBlock(
        source: String,
        blockKey: String,
        blockID: String,
        blockIndex: Int,
        lineOrd: inout Int,
        xPt: Float,
        yPt: Float,
        widthPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) -> Float {
        let mmdState = ZeroKitRichBlockRasterizer.shared.mermaidState(
            source: source,
            isDark: !palette.isLight,
            maxWidthPt: max(200, widthPt - 24)
        ) { [weak self] in
            self?.notifyAsyncAssetResolved()
        }
        let showSource = timeline.mermaidShowSourceIds.contains(blockKey)

        var diagramH: Float = 72
        var readyAsset: ZeroKitRasterAsset?
        var errorMsg: String?
        switch mmdState {
        case .loading:
            diagramH = 72
        case .ready(let asset):
            readyAsset = asset
            let fit = fittedImageSize(asset.pointSize, maxWidthPt: max(120, widthPt - 24), maxHeightPt: 520)
            diagramH = Float(fit.height) + 16
        case .failed(let err):
            errorMsg = err
            let srcLines = source.components(separatedBy: "\n")
            diagramH = 26 + Float(max(1, srcLines.count)) * (16.5 * zoom) + 8
        }

        let srcLines = source.components(separatedBy: "\n")
        let sourceH: Float = (showSource && readyAsset != nil) ? (Float(max(1, srcLines.count)) * (16.0 * zoom) + 16) : 0
        let totalH = 30 + diagramH + sourceH + 4
        let cardRect = CGRect(x: CGFloat(xPt), y: CGFloat(yPt + 2), width: CGFloat(widthPt), height: CGFloat(totalH))
        ctx.addRect(cardRect, radiusPt: Float(DesignTokens.Radius.codeBlock), fill: palette.codeBg,
                    border: palette.line, borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)

        ctx.drawText("Mermaid", xPt: Float(cardRect.minX) + 12, yPt: Float(cardRect.minY) + 7,
                     role: .monoMedium, sizePt: 11, color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)

        // Top-right buttons: [Copy] and [Source/Diagram]
        let copyId = "copy-mmd:\(blockKey)"
        let copied = copiedButtonID == copyId
        let copyLabel = copied ? "Copied" : "Copy"
        let cw = Float(ctx.atlas.measureWidth(text: copyLabel, role: .medium, sizePt: 11)) + 14
        let copyRect = CGRect(x: cardRect.maxX - CGFloat(cw) - 8, y: cardRect.minY + 5, width: CGFloat(cw), height: 18)
        ctx.addRect(copyRect, radiusPt: 5, fill: hoveredID == copyId ? palette.codeHover : palette.codeBg,
                    border: palette.line, borderWidthPt: 0.5, opacity: alpha, clipPt: clip, layer: .cards)
        ctx.drawText(copyLabel, xPt: Float(copyRect.minX) + 7, yPt: Float(copyRect.minY) + 2.5,
                     role: .medium, sizePt: 11, color: copied ? palette.success : palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
        copyCodeBodies[copyId] = source
        registerButton(ctx, HitRegion(id: copyId, rectPt: copyRect, clipRectPt: clip, zOrder: 8, role: .button, label: "Copy Mermaid source"),
                           radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
        interactiveHitIds.insert(copyId)

        if readyAsset != nil {
            let toggleId = "mmd-src:\(blockKey)"
            let tLabel = showSource ? "Hide Source" : "Source"
            let tw = Float(ctx.atlas.measureWidth(text: tLabel, role: .medium, sizePt: 11)) + 14
            let toggleRect = CGRect(x: copyRect.minX - CGFloat(tw) - 6, y: cardRect.minY + 5, width: CGFloat(tw), height: 18)
            ctx.addRect(toggleRect, radiusPt: 5, fill: hoveredID == toggleId ? palette.codeHover : palette.codeBg,
                        border: palette.line, borderWidthPt: 0.5, opacity: alpha, clipPt: clip, layer: .cards)
            ctx.drawText(tLabel, xPt: Float(toggleRect.minX) + 7, yPt: Float(toggleRect.minY) + 2.5,
                         role: .medium, sizePt: 11, color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
            mermaidToggleKeys[toggleId] = blockKey
            registerButton(ctx, HitRegion(id: toggleId, rectPt: toggleRect, clipRectPt: clip, zOrder: 8, role: .button, label: tLabel),
                               radiusPt: 5, ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(toggleId)
        }

        let bodyTop = Float(cardRect.minY) + 30
        if let asset = readyAsset {
            let fit = fittedImageSize(asset.pointSize, maxWidthPt: max(120, widthPt - 24), maxHeightPt: 520)
            let dest = CGRect(x: cardRect.midX - fit.width * 0.5, y: CGFloat(bodyTop + 6), width: fit.width, height: fit.height)
            let texKey = "mmd:\(palette.isLight ? "L" : "D"):\(source.hashValue)"
            if let tex = texture(forKey: texKey, asset: asset) {
                ctx.addIconSprite(dest, texture: tex, opacity: alpha, clipPt: clip, layer: .cards)
                let zoomId = "mmd-zoom:\(blockKey)"
                mediaAssetsByHitId[zoomId] = asset
                mediaHitIds.insert(zoomId)
                registerHit(ctx, HitRegion(id: zoomId, rectPt: dest, clipRectPt: clip, zOrder: 6, role: .image, label: "Open diagram viewer"))
                interactiveHitIds.insert(zoomId)
            }
            if showSource {
                var sy = bodyTop + diagramH + 6
                ctx.addRect(CGRect(x: cardRect.minX + 10, y: CGFloat(sy - 4), width: cardRect.width - 20, height: 0.75),
                            fill: palette.line, opacity: alpha, clipPt: clip, layer: .cards)
                let hlKey = "mmd:\(blockKey)#\(srcLines.count)#\(source.hashValue)"
                let highlighted: [[ZeroKitCodeHighlighter.Span]]
                if let cached = mermaidHighlightedCache[hlKey] {
                    highlighted = cached
                } else {
                    let built = ZeroKitCodeHighlighter.highlight(lines: srcLines, language: "mermaid")
                    mermaidHighlightedCache[hlKey] = built
                    highlighted = built
                }
                for spans in highlighted {
                    ctx.drawCodeLine(spans, xPt: Float(cardRect.minX) + 12, yPt: sy, role: .mono, sizePt: CGFloat(11.5 * zoom),
                                     opacity: alpha, clipPt: clip, layer: .cards) { syntaxColor(for: $0, palette: palette) }
                    sy += 16.0 * zoom
                }
            }
        } else if let errorMsg {
            ctx.drawText("Diagram fallback (\(errorMsg))", xPt: Float(cardRect.minX) + 12, yPt: bodyTop + 2,
                         role: .regular, sizePt: 11, color: palette.danger, opacity: alpha, clipPt: clip, layer: .cards)
            var sy = bodyTop + 22
            for line in srcLines {
                ctx.drawText(line, xPt: Float(cardRect.minX) + 12, yPt: sy, role: .mono, sizePt: CGFloat(11.5 * zoom),
                             color: palette.textPrimary, opacity: alpha, maxWidthPt: CGFloat(widthPt - 24), clipPt: clip, layer: .cards)
                sy += 16.5 * zoom
            }
        } else {
            ctx.drawText("Rendering Mermaid diagram…", xPt: Float(cardRect.minX) + 12, yPt: bodyTop + 24,
                         role: .regular, sizePt: 12, color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
        }

        registerSelectableLine(SelectableLine(blockID: blockID, blockIndex: blockIndex, lineOrdinal: lineOrd,
                                              text: source, rectPt: cardRect, role: .mono, sizePt: 12), addsIBeamZone: false)
        lineOrd += 1
        return totalH + 4
    }

    private func drawMathBlock(
        tex: String,
        blockKey: String,
        blockID: String,
        blockIndex: Int,
        lineOrd: inout Int,
        xPt: Float,
        yPt: Float,
        widthPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float
    ) -> Float {
        let st = ZeroKitRichBlockRasterizer.shared.mathState(
            tex: tex,
            display: true,
            colorHex: palette.textPrimaryHex,
            fontSizePt: 14.5 * zoom
        ) { [weak self] in
            self?.notifyAsyncAssetResolved()
        }

        let boxH: Float
        let boxRect: CGRect
        switch st {
        case .ready(let asset):
            boxH = Float(asset.pointSize.height) + 16
            boxRect = CGRect(x: CGFloat(xPt), y: CGFloat(yPt + 2), width: CGFloat(widthPt), height: CGFloat(boxH))
            ctx.addRect(boxRect, radiusPt: 8, fill: palette.codeBg.withAlpha(0.45), border: palette.line.withAlpha(0.6),
                        borderWidthPt: 0.5, opacity: alpha, clipPt: clip, layer: .cards)

            let zoneId = "math:\(blockKey)"
            let contentW = Float(asset.pointSize.width)
            let availW = max(80, widthPt - 20)
            let maxScrollX = max(0, contentW - availW)
            if maxScrollX > 2 {
                registerHorizontalZone(ctx, zoneId, rect: boxRect, maxOffset: maxScrollX)
            }
            let scrollX = horizontalDrawOffset(zoneId, maxOffset: maxScrollX)
            let drawX = maxScrollX > 2 ? CGFloat(xPt + 10 - scrollX) : (boxRect.midX - asset.pointSize.width * 0.5)
            let dest = CGRect(x: drawX, y: boxRect.minY + 8, width: asset.pointSize.width, height: asset.pointSize.height)
            let mathClip = boxRect.insetBy(dx: 6, dy: 2).intersection(clip)
            let texKey = "math:D:\(Int((14.5 * zoom).rounded())):\(palette.textPrimaryHex):\(tex.hashValue)"
            if let mtlTex = texture(forKey: texKey, asset: asset) {
                ctx.addIconSprite(dest, texture: mtlTex, opacity: alpha, clipPt: mathClip, layer: .cards)
            }
        default:
            boxH = 34 * zoom
            boxRect = CGRect(x: CGFloat(xPt), y: CGFloat(yPt + 2), width: CGFloat(widthPt), height: CGFloat(boxH))
            ctx.addRect(boxRect, radiusPt: 8, fill: palette.codeBg.withAlpha(0.45), border: palette.line.withAlpha(0.6),
                        borderWidthPt: 0.5, opacity: alpha, clipPt: clip, layer: .cards)
            let fallback = ZeroKitRichBlockRasterizer.prettifyTeXFallback(tex)
            ctx.drawText(fallback, xPt: xPt + 12, yPt: Float(boxRect.midY) - 7, role: .serifMedium,
                         sizePt: CGFloat(13.5 * zoom), color: palette.textPrimary, opacity: alpha,
                         maxWidthPt: CGFloat(widthPt - 24), clipPt: clip, layer: .cards)
        }

        let hitId = "latex:\(blockKey)"
        latexCopyBodies[hitId] = "$$\n\(tex)\n$$"
        registerHit(ctx, HitRegion(id: hitId, rectPt: boxRect, clipRectPt: clip, zOrder: 4, role: .group, label: "Math formula"))
        registerSelectableLine(SelectableLine(blockID: blockID, blockIndex: blockIndex, lineOrdinal: lineOrd,
                                              text: "$$\(tex)$$", rectPt: boxRect, role: .mono, sizePt: 12))
        lineOrd += 1
        return boxH + 6
    }

    private func drawImageBlock(
        source: ZeroKitMarkdown.ImageSource,
        alt: String,
        hitId: String,
        xPt: Float,
        yPt: Float,
        widthPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float
    ) -> Float {
        if case .remoteURL(let url, let host, _) = source {
            let label = "Image: \(host.isEmpty ? url : host)"
            let w = Float(ctx.atlas.measureWidth(text: label, role: .medium, sizePt: 12)) + 26
            let pill = CGRect(x: CGFloat(xPt), y: CGFloat(yPt), width: CGFloat(min(widthPt, w)), height: 26)
            ctx.addRect(pill, radiusPt: 7, fill: palette.codeBg, border: palette.line, borderWidthPt: 0.75, opacity: alpha, clipPt: clip, layer: .cards)
            _ = ctx.drawSymbol("photo", centerXPt: Float(pill.minX) + 13, centerYPt: Float(pill.midY), pointSize: 11,
                               role: .medium, color: palette.link, opacity: alpha, clipPt: clip, layer: .cards)
            ctx.drawText(label, xPt: Float(pill.minX) + 24, yPt: Float(pill.midY) - 7, role: .medium, sizePt: 12,
                         color: palette.link, opacity: alpha, maxWidthPt: max(40, pill.width - 30), clipPt: clip, layer: .cards)
            actionLinks[hitId] = url
            registerButton(ctx, HitRegion(id: hitId, rectPt: pill, clipRectPt: clip, zOrder: 6, role: .link, label: label),
                               radiusPt: 7, ink: palette.textPrimary, opacity: alpha)
            interactiveHitIds.insert(hitId)
            return 30
        }

        let st = ZeroKitImageStore.shared.state(for: source, machineId: machineId, paneId: paneId, session: session, model: model) { [weak self] in
            self?.notifyAsyncAssetResolved()
        }

        switch st {
        case .loading:
            let box = CGRect(x: CGFloat(xPt), y: CGFloat(yPt), width: min(CGFloat(Self.imagePlaceholderW), CGFloat(widthPt)), height: 140)
            ctx.addRect(box, radiusPt: Float(DesignTokens.Radius.image), fill: palette.codeBg, border: palette.line,
                        borderWidthPt: 0.75, opacity: alpha, clipPt: clip, layer: .cards)
            ctx.drawText("Loading image…", xPt: Float(box.minX) + 12, yPt: Float(box.midY) - 7, role: .regular, sizePt: 12,
                         color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
            return 140

        case .failed(let reason):
            let line = Self.imageFailureLine(alt: alt, reason: reason, maxWidthPt: widthPt, atlas: ctx.atlas)
            let box = CGRect(x: CGFloat(xPt), y: CGFloat(yPt), width: CGFloat(line.boxW), height: 30)
            ctx.addRect(box, radiusPt: 6, fill: palette.codeBg, border: palette.line, borderWidthPt: 0.5, opacity: alpha, clipPt: clip, layer: .cards)
            var x = Float(box.minX) + 10
            if line.nameW >= 12 {
                x += ctx.drawText(line.name, xPt: x, yPt: Float(box.midY) - 7, role: .regular, sizePt: 11.5, color: palette.textSecondary,
                                  opacity: alpha, maxWidthPt: CGFloat(line.nameW), clipPt: clip, layer: .cards)
            }
            ctx.drawText(line.nameW >= 12 ? line.tail : String(line.tail.dropFirst(3)), xPt: x, yPt: Float(box.midY) - 7, role: .regular,
                         sizePt: 11.5, color: palette.textSecondary, opacity: alpha, maxWidthPt: box.maxX - CGFloat(x) - 10, clipPt: clip, layer: .cards)
            // A file that exists but cannot be shown as a picture (too large, not decodable) opens as its file.
            if case .localPath(let path, _, _) = source, pathOpens(path) {
                actionLinks[hitId] = path
                registerButton(ctx, HitRegion(id: hitId, rectPt: box, clipRectPt: clip, zOrder: 6, role: .link, label: line.name),
                               radiusPt: 6, ink: palette.textPrimary, opacity: alpha)
                interactiveHitIds.insert(hitId)
            }
            return 34

        case .ready(let asset):
            let fit = fittedImageSize(asset.pointSize, maxWidthPt: widthPt, maxHeightPt: 320)
            let rect = CGRect(x: CGFloat(xPt), y: CGFloat(yPt), width: fit.width, height: fit.height)
            let texKey = "img:\(asset.suggestedName):\(asset.cgImage.width)x\(asset.cgImage.height):\(source.hashValue)"
            if let tex = texture(forKey: texKey, asset: asset) {
                ctx.addCard(
                    rect,
                    radiusPt: Float(DesignTokens.Radius.image),
                    border: palette.line,
                    borderWidthPt: 0.75,
                    tint: .zero,
                    shadowStrength: 0.15,
                    rgbaTexture: tex,
                    uvRectOverride: SIMD4<Float>(0, 0, 1, 1),
                    opacity: alpha,
                    clipPt: clip,
                    layer: .cards
                )
            }
            mediaAssetsByHitId[hitId] = asset
            mediaHitIds.insert(hitId)
            registerHit(ctx, HitRegion(id: hitId, rectPt: rect, clipRectPt: clip, zOrder: 6, role: .image, label: alt.isEmpty ? "Image" : alt))
            interactiveHitIds.insert(hitId)
            return Float(fit.height)
        }
    }

    /// The tiles of a message's written pictures and videos (`Block.pathTiles`): squares in rows across the width, at
    /// most `ZeroKitMessagePaths.tilesShown`; each taller by a line when a tile's name takes two (`pathTileName`).
    static func pathTilesLayout(_ tiles: [ZeroKitMarkdown.PathTile], widthPt: Float, zoom: Float,
                                atlas: GlyphAtlas?) -> (side: Float, tileH: Float, gap: Float, perRow: Int, widthPt: Float, heightPt: Float) {
        let side = 96 * max(0.8, zoom), gap: Float = 6
        let drawn = max(1, min(tiles.count, ZeroKitMessagePaths.tilesShown))
        let lines = tiles.prefix(drawn).map { pathTileName($0, side: side, atlas: atlas).count }.max() ?? 1
        let tileH = side + Float(max(0, lines - 1)) * pathTileNameLineH
        let perRow = max(1, min(drawn, Int((widthPt + gap) / (side + gap))))
        let rows = (drawn + perRow - 1) / perRow
        return (side, tileH, gap, perRow, Float(perRow) * (side + gap) - gap, Float(rows) * (tileH + gap) - gap)
    }

    static let pathTileNameSize: CGFloat = 11
    static let pathTileNameLineH: Float = 13

    /// A tile's name as drawn: a written path's file name on one line, cut at its end; the alt text of the image a
    /// tile stands for on up to two lines, the second cut at its end.
    static func pathTileName(_ tile: ZeroKitMarkdown.PathTile, side: Float, atlas: GlyphAtlas?) -> [String] {
        guard !tile.label.isEmpty, let atlas else { return [tile.title] }
        return atlas.wrapLines(text: tile.label, role: .medium, sizePt: pathTileNameSize, maxWidthPt: CGFloat(side - 12), maxLines: 2).map(\.text)
    }

    /// The picture a tile reads: the message image of its path (`ZeroKitImageStore`, the same read and cap).
    static func pathTileSource(_ tile: ZeroKitMarkdown.PathTile) -> ZeroKitMarkdown.ImageSource {
        .localPath(path: tile.path, mime: nil, name: tile.name)
    }

    /// The tiles (`pathTilesLayout`): a picture once read, which opens in the viewer (before that, or when it cannot be
    /// read, a tile with its name that opens its link); a video with a play mark and its name, which opens its link
    /// (the player); with more than fit, the last place says "+N" and opens the first tile it hides.
    private func drawPathTiles(_ tiles: [ZeroKitMarkdown.PathTile], hitPrefix: String, xPt: Float, yPt: Float, widthPt: Float,
                               alpha: Float, ctx: RenderContext, clip: CGRect, palette: ResolvedColors, zoom: Float) -> Float {
        let l = Self.pathTilesLayout(tiles, widthPt: widthPt, zoom: zoom, atlas: ctx.atlas)
        let drawn = min(tiles.count, ZeroKitMessagePaths.tilesShown)
        let radius = Float(DesignTokens.Radius.image)
        for i in 0..<drawn {
            let r = CGRect(x: CGFloat(xPt + Float(i % l.perRow) * (l.side + l.gap)), y: CGFloat(yPt + Float(i / l.perRow) * (l.tileH + l.gap)),
                           width: CGFloat(l.side), height: CGFloat(l.tileH))
            let tile = tiles[i]
            /// A plate with its text centred (`symbol` nil), or with the symbol where a square's middle is and the text's
            /// lines at the foot.
            func plate(symbol: String?, lines: [String], size: CGFloat) {
                ctx.addRect(r, radiusPt: radius, fill: palette.codeBg, border: palette.line, borderWidthPt: 0.75, opacity: alpha, clipPt: clip, layer: .cards)
                if let symbol {
                    _ = ctx.drawSymbol(symbol, centerXPt: Float(r.midX), centerYPt: Float(r.minY) + l.side / 2 - 8, pointSize: 22, role: .medium,
                                       color: palette.textSecondary, opacity: alpha, clipPt: clip, layer: .cards)
                }
                for (n, text) in lines.enumerated() {
                    let w = min(Float(r.width) - 12, Float(ctx.atlas.measureWidth(text: text, role: .medium, sizePt: size)))
                    let textY = symbol == nil ? Float(r.midY) - Float(size) * 0.6
                        : Float(r.maxY) - Float(size) - 12 - Float(lines.count - 1 - n) * Self.pathTileNameLineH
                    ctx.drawText(text, xPt: Float(r.midX) - w / 2, yPt: textY, role: .medium, sizePt: size, color: palette.textSecondary,
                                 opacity: alpha, maxWidthPt: r.width - 12, clipPt: clip, layer: .cards)
                }
            }
            if drawn < tiles.count && i == drawn - 1 {
                let label = "+\(tiles.count - i)", hitId = "\(hitPrefix):more"
                plate(symbol: nil, lines: [label], size: 17)
                pathMoreActions[hitId] = (tile.isVideo ? nil : "\(hitPrefix):\(i)", tile.link)
                registerButton(ctx, HitRegion(id: hitId, rectPt: r, clipRectPt: clip, zOrder: 6, role: .button, label: label),
                               radiusPt: radius, ink: palette.textPrimary, opacity: alpha)
                interactiveHitIds.insert(hitId)
                continue
            }
            let hitId = "\(hitPrefix):\(i)"
            if !tile.isVideo, case .ready(let asset) = imageState(Self.pathTileSource(tile), onReady: {}),
               let tex = texture(forKey: "tile:\(tile.path):\(asset.cgImage.width)x\(asset.cgImage.height)", asset: asset) {
                ctx.addCard(r, radiusPt: radius, border: palette.line, borderWidthPt: 0.75, tint: .zero, shadowStrength: 0.15,
                            rgbaTexture: tex, opacity: alpha, clipPt: clip, layer: .cards)
                mediaAssetsByHitId[hitId] = asset
                mediaHitIds.insert(hitId)
                registerHit(ctx, HitRegion(id: hitId, rectPt: r, clipRectPt: clip, zOrder: 6, role: .image, label: tile.title))
            } else {
                plate(symbol: tile.isVideo ? "play.circle.fill" : "photo", lines: Self.pathTileName(tile, side: l.side, atlas: ctx.atlas),
                      size: Self.pathTileNameSize)
                actionLinks[hitId] = tile.link
                registerButton(ctx, HitRegion(id: hitId, rectPt: r, clipRectPt: clip, zOrder: 6, role: .link, label: tile.title),
                               radiusPt: radius, ink: palette.textPrimary, opacity: alpha)
            }
            interactiveHitIds.insert(hitId)
        }
        return l.heightPt
    }

    // MARK: - GFM Table Layout & Rendering

    private struct TableLayout {
        let colWidths: [Float]
        let rowHeights: [Float]
        let headerHeight: Float
        let totalWidth: Float
        let totalHeight: Float
        let wrappedHeaders: [[WrappedInlineLine]]
        let wrappedRows: [[[WrappedInlineLine]]]
    }

    private func measureTableLayout(
        headers: [[ZeroKitMarkdown.InlineNode]],
        rows: [[[ZeroKitMarkdown.InlineNode]]],
        blockKey: String,
        availableWidth: Float,
        zoom: Float,
        palette: ResolvedColors,
        atlas: GlyphAtlas?
    ) -> TableLayout {
        let widthInt = max(120, Int(availableWidth.rounded()))
        let cacheKey = TableCacheKey(
            blockKey: blockKey,
            widthInt: widthInt,
            zoomPercent: zoomPercent,
            isDark: !palette.isLight,
            assetGen: assetGeneration,
            headerCount: headers.count,
            rowCount: rows.count
        )
        if let cached = tableLayoutCache[cacheKey] {
            return cached
        }

        let cols = max(1, headers.count)
        let sz = CGFloat(12.5 * zoom)
        var colWidths = Array(repeating: Float(64), count: cols)

        func naturalWidth(_ nodes: [ZeroKitMarkdown.InlineNode], bold: Bool) -> Float {
            var w: Float = 0
            for n in nodes {
                switch n {
                case .text(let s, var st):
                    if bold { st.isBold = true }
                    w += measureInlineTextWidth(s, style: st, sizePt: sz, atlas: atlas, leadingIcon: st.target.flatMap(linkLeadingIcon(for:)))
                case .inlineMath(let tex, _):
                    let m = measureInlineMath(tex: tex, raw: tex, sizePt: sz, palette: palette)
                    w += m.widthPt
                case .inlineLocalImage(_, let alt):
                    w += Float(atlas?.measureWidth(text: alt.isEmpty ? "image" : alt, role: .medium, sizePt: sz) ?? 48)
                }
            }
            return w
        }

        for c in 0..<cols {
            colWidths[c] = max(colWidths[c], min(280, naturalWidth(headers[c], bold: true) + 20))
        }
        for r in rows {
            for c in 0..<min(cols, r.count) {
                colWidths[c] = max(colWidths[c], min(300, naturalWidth(r[c], bold: false) + 20))
            }
        }

        var totalW = colWidths.reduce(0, +)
        if totalW < availableWidth && cols > 0 {
            let extra = (availableWidth - totalW) / Float(cols)
            for c in 0..<cols { colWidths[c] += extra }
            totalW = availableWidth
        }

        func wrapCell(_ nodes: [ZeroKitMarkdown.InlineNode], colW: Float, bold: Bool) -> ([WrappedInlineLine], Float) {
            let styled = bold ? nodes.map { n -> ZeroKitMarkdown.InlineNode in
                if case .text(let s, var st) = n { st.isBold = true; return .text(s, st) }
                return n
            } : nodes
            let wrapped = wrapInlineNodes(styled, widthPt: max(40, colW - 18), sizePt: sz, palette: palette, atlas: atlas, lineHeight: 17.5 * zoom)
            let h = max(28, wrapped.reduce(0) { $0 + $1.heightPt } + 12)
            return (wrapped, h)
        }

        var headerH: Float = 30
        var wrappedHeaders: [[WrappedInlineLine]] = []
        wrappedHeaders.reserveCapacity(cols)
        for c in 0..<cols {
            let (wrapped, ch) = wrapCell(headers[c], colW: colWidths[c], bold: true)
            wrappedHeaders.append(wrapped)
            headerH = max(headerH, ch)
        }
        var rowHeights: [Float] = []
        rowHeights.reserveCapacity(rows.count)
        var wrappedRows: [[[WrappedInlineLine]]] = []
        wrappedRows.reserveCapacity(rows.count)
        for r in rows {
            var rh: Float = 28
            var rowCells: [[WrappedInlineLine]] = []
            rowCells.reserveCapacity(cols)
            for c in 0..<min(cols, r.count) {
                let (wrapped, ch) = wrapCell(r[c], colW: colWidths[c], bold: false)
                rowCells.append(wrapped)
                rh = max(rh, ch)
            }
            wrappedRows.append(rowCells)
            rowHeights.append(rh)
        }
        let totalH = headerH + rowHeights.reduce(0, +)
        let result = TableLayout(
            colWidths: colWidths,
            rowHeights: rowHeights,
            headerHeight: headerH,
            totalWidth: totalW,
            totalHeight: totalH,
            wrappedHeaders: wrappedHeaders,
            wrappedRows: wrappedRows
        )
        tableLayoutCache[cacheKey] = result
        return result
    }

    private func drawTableBlock(
        headers: [[ZeroKitMarkdown.InlineNode]],
        alignments: [ZeroKitMarkdown.TableAlignment],
        rows: [[[ZeroKitMarkdown.InlineNode]]],
        zoneId: String,
        blockKey: String,
        blockID: String,
        blockIndex: Int,
        lineOrd: inout Int,
        xPt: Float,
        yPt: Float,
        widthPt: Float,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) -> Float {
        let layout = measureTableLayout(headers: headers, rows: rows, blockKey: blockKey, availableWidth: widthPt, zoom: zoom, palette: palette, atlas: ctx.atlas)
        let boxW = min(widthPt, layout.totalWidth)
        let tableRect = CGRect(x: CGFloat(xPt), y: CGFloat(yPt + 2), width: CGFloat(boxW), height: CGFloat(layout.totalHeight))
        ctx.addRect(tableRect, radiusPt: Float(DesignTokens.Radius.codeBlock), fill: palette.codeBg.withAlpha(0.28),
                    border: palette.line, borderWidthPt: 0.75, opacity: alpha, continuous: true, clipPt: clip, layer: .cards)

        let maxScrollX = max(0, layout.totalWidth - widthPt)
        if maxScrollX > 2 {
            registerHorizontalZone(ctx, zoneId, rect: tableRect, maxOffset: maxScrollX)
        }
        let scrollX = horizontalDrawOffset(zoneId, maxOffset: maxScrollX)
        let tableClip = tableRect.insetBy(dx: 1, dy: 1).intersection(clip)
        let sz = CGFloat(12.5 * zoom)

        // Header background
        let headerRect = CGRect(x: tableRect.minX, y: tableRect.minY, width: tableRect.width, height: CGFloat(layout.headerHeight))
        ctx.addRect(headerRect, radiusPt: 0, fill: palette.codeBg, opacity: alpha, clipPt: tableClip, layer: .cards)

        func drawWrappedCells(_ cells: [[WrappedInlineLine]], rowY: Float, rowH: Float) {
            var cx = xPt - scrollX
            for c in 0..<layout.colWidths.count {
                let cw = layout.colWidths[c]
                if c > 0 {
                    ctx.addRect(CGRect(x: CGFloat(cx), y: CGFloat(rowY), width: 0.75, height: CGFloat(rowH)),
                                fill: palette.line, opacity: alpha, clipPt: tableClip, layer: .cards)
                }
                if c < cells.count {
                    let wrapped = cells[c]
                    var cellY = rowY + 6
                    let align = c < alignments.count ? alignments[c] : .leading
                    for wLine in wrapped {
                        let padX: Float = switch align {
                        case .leading: 9
                        case .center: max(9, (cw - wLine.widthPt) * 0.5)
                        case .trailing: max(9, cw - wLine.widthPt - 9)
                        }
                        drawWrappedInlineLine(wLine, blockID: blockID, blockIndex: blockIndex, lineOrd: &lineOrd,
                                              xPt: cx + padX, yPt: cellY, sizePt: sz, alpha: alpha, ctx: ctx, clip: tableClip, palette: palette, hoveredID: hoveredID)
                        cellY += wLine.heightPt
                    }
                }
                cx += cw
            }
        }

        drawWrappedCells(layout.wrappedHeaders, rowY: Float(tableRect.minY), rowH: layout.headerHeight)
        var ry = Float(tableRect.minY) + layout.headerHeight
        ctx.addRect(CGRect(x: tableRect.minX, y: CGFloat(ry), width: tableRect.width, height: 0.75),
                    fill: palette.line, opacity: alpha, clipPt: tableClip, layer: .cards)
        for (rIdx, wrappedRow) in layout.wrappedRows.enumerated() {
            let rh = layout.rowHeights[rIdx]
            if rIdx > 0 {
                ctx.addRect(CGRect(x: tableRect.minX, y: CGFloat(ry), width: tableRect.width, height: 0.75),
                            fill: palette.line, opacity: alpha, clipPt: tableClip, layer: .cards)
            }
            drawWrappedCells(wrappedRow, rowY: ry, rowH: rh)
            ry += rh
        }

        return layout.totalHeight + 8
    }

    // MARK: - Inline Wrapping & Drawing

    /// An inline formula as a line of text places it: the advance it takes, where its image goes, and how far
    /// its ink reaches above and below the text baseline.
    private struct InlineMathBox {
        let asset: ZeroKitRasterAsset?
        let widthPt: Float
        /// The image's left edge from the start of the advance.
        let imageXPt: Float
        /// The image's top from the baseline (negative: above it).
        let imageYPt: Float
        let ascentPt: Float
        let descentPt: Float
    }

    private enum InlineSegment {
        case text(String, ZeroKitMarkdown.InlineStyle, Float, leadingIcon: String?)
        case math(tex: String, raw: String, box: InlineMathBox)
    }

    private struct WrappedInlineLine {
        let segments: [InlineSegment]
        let widthPt: Float
        let heightPt: Float
        /// The text line inside the line. The line is taller only when a formula reaches further above or below
        /// the baseline than the text line has room for; text, chips, links and list markers keep to the text line.
        let textTopPt: Float
        let textHeightPt: Float
        /// The text baseline from the top of the line.
        let baselinePt: Float
    }

    /// One piece a line may break before (or must keep with what precedes it): a word with the spaces after
    /// it, a CJK character, a dash pair, a piece of code, or a formula. Text widths leave out the chip insets.
    private struct InlineAtom {
        let segment: InlineSegment
        let widthPt: Float
        let canBreakBefore: Bool
        /// A line break written in the text: the line ends here (an empty line where two follow each other).
        var isBreak = false
    }

    /// Space a formula keeps from the text on either side, besides the spaces written around it.
    private static let inlineMathSidePt: Float = 1.5
    /// Characters a line may not start with: closing brackets and quotes, CJK and Latin punctuation, small kana.
    static let noLineStart: Set<Character> = Set("、。，．：；！？）］｝〕〉》」』】〗〙〛〞〟’”…‥・ー々ゝゞヽヾぁぃぅぇぉっゃゅょゎァィゥェォッャュョヮヵヶ,.;:!?)]}%")
    /// Characters a line may not end with: opening brackets and quotes.
    static let noLineEnd: Set<Character> = Set("（［｛〔〈《「『【〖〘〚〝‘“([{")

    /// Characters a line may break before or after without a space: CJK ideographs, kana, Hangul, CJK
    /// punctuation and full-width forms.
    private static func isWideBreakable(_ ch: Character) -> Bool {
        guard let v = ch.unicodeScalars.first?.value else { return false }
        return (0x1100...0x11FF).contains(v) || (0x2E80...0x9FFF).contains(v) || (0xAC00...0xD7AF).contains(v)
            || (0xF900...0xFAFF).contains(v) || (0xFE30...0xFE4F).contains(v) || (0xFF00...0xFFEF).contains(v)
            || (0x20000...0x3FFFF).contains(v)
    }

    private static func isLineSpace(_ ch: Character) -> Bool { ch == " " || ch == "\t" || ch == "\n" }

    /// A pane's address and a written path have no icon: whether they are links changes while the row is shown, and
    /// their text keeps its place either way.
    private func linkLeadingIcon(for target: ZeroKitMarkdown.InlineTarget) -> String? {
        switch target {
        case .herdr, .path:
            return nil
        case .remoteImage:
            return "photo"
        case .link(let url):
            switch ZeroKitMarkdown.classifyLink(url) {
            case .web?: return "globe"
            case .local?: return "display"
            case nil: return "display"
            }
        }
    }

    private func leadingIconAdvance(icon: String?, fontSize: CGFloat) -> Float {
        guard icon != nil else { return 0 }
        return Float(max(9.5, fontSize * 0.88)) + 3.5
    }

    private func measureInlineTextWidth(
        _ text: String,
        style: ZeroKitMarkdown.InlineStyle,
        sizePt: CGFloat,
        atlas: GlyphAtlas?,
        leadingIcon: String? = nil
    ) -> Float {
        let (role, sz, inset) = fontMetrics(for: style, baseSize: sizePt)
        let w = Float(atlas?.measureWidth(text: text, role: role, sizePt: sz) ?? CGFloat(text.count) * 7.2)
        return w + inset * 2 + leadingIconAdvance(icon: leadingIcon, fontSize: sz)
    }

    private func fontMetrics(for style: ZeroKitMarkdown.InlineStyle, baseSize: CGFloat) -> (FontRole, CGFloat, Float) {
        if style.isCode {
            return (.monoMedium, max(10, baseSize - 1.5), 4)
        }
        if case .remoteImage = style.target {
            return (.medium, max(10, baseSize - 1.0), 6)
        }
        if style.isBold && style.isItalic {
            return (.bold, baseSize, 0)
        }
        if style.isBold {
            return (.semibold, baseSize, 0)
        }
        if style.isItalic {
            return (.italic, baseSize, 0)
        }
        if let target = style.target, !target.isWrittenReference {
            return (.medium, baseSize, 0)
        }
        return (.regular, baseSize, 0)
    }

    private func sliceStringToFit(
        _ str: String,
        style: ZeroKitMarkdown.InlineStyle,
        maxWidth: Float,
        sizePt: CGFloat,
        atlas: GlyphAtlas?,
        leadingIcon: String?
    ) -> [(String, Float, String?)] {
        guard !str.isEmpty else { return [] }
        let chars = Array(str)
        var pieces: [(String, Float, String?)] = []
        var startIdx = 0
        var icon = leadingIcon
        while startIdx < chars.count {
            let remainingStr = String(chars[startIdx...])
            let fullW = measureInlineTextWidth(remainingStr, style: style, sizePt: sizePt, atlas: atlas, leadingIcon: icon)
            if fullW <= maxWidth {
                pieces.append((remainingStr, fullW, icon))
                break
            }
            var bestIdx = startIdx + 1
            var bestW = measureInlineTextWidth(String(chars[startIdx..<bestIdx]), style: style, sizePt: sizePt, atlas: atlas, leadingIcon: icon)
            var lo = startIdx + 2
            var hi = chars.count
            while lo <= hi {
                let mid = (lo + hi) / 2
                let w = measureInlineTextWidth(String(chars[startIdx..<mid]), style: style, sizePt: sizePt, atlas: atlas, leadingIcon: icon)
                if w <= maxWidth {
                    bestIdx = mid
                    bestW = w
                    lo = mid + 1
                } else {
                    hi = mid - 1
                }
            }
            let chunk = String(chars[startIdx..<bestIdx])
            pieces.append((chunk, bestW, icon))
            icon = nil
            startIdx = bestIdx
        }
        return pieces
    }

    private func measureInlineMath(tex: String, raw: String, sizePt: CGFloat, palette: ResolvedColors) -> InlineMathBox {
        let st = ZeroKitRichBlockRasterizer.shared.mathState(
            tex: tex,
            display: false,
            colorHex: palette.textPrimaryHex,
            fontSizePt: Float(sizePt)
        ) { [weak self] in
            self?.notifyAsyncAssetResolved()
        }
        let side = Self.inlineMathSidePt
        if case .ready(let asset) = st {
            let ink = asset.inkRectPt ?? CGRect(origin: .zero, size: asset.pointSize)
            // Without a measured baseline, the ink is centred on the middle of lower-case letters.
            let baseline = asset.baselinePt.map { Float($0) } ?? Float(ink.midY) + Float(sizePt) * 0.27
            return InlineMathBox(asset: asset, widthPt: Float(ink.width) + side * 2, imageXPt: side - Float(ink.minX),
                                 imageYPt: -baseline, ascentPt: baseline - Float(ink.minY), descentPt: Float(ink.maxY) - baseline)
        }
        // Until the formula is rendered its source stands in, as a chip on the text line.
        let fallback = ZeroKitRichBlockRasterizer.prettifyTeXFallback(tex)
        let w = Float(lastAtlas?.measureWidth(text: fallback, role: .serifMedium, sizePt: sizePt) ?? CGFloat(fallback.count) * 7.2) + 8
        return InlineMathBox(asset: nil, widthPt: w, imageXPt: 0, imageYPt: 0, ascentPt: 0, descentPt: 0)
    }

    /// Where text sits in a text line of `textHeight`: the y it is drawn at, from the line's top.
    private func inlineTextInset(textHeight: Float, sizePt: CGFloat) -> Float {
        max(1, (textHeight - Float(sizePt) * 1.25) * 0.4)
    }

    /// The baseline of regular text in a text line of `textHeight`, from the line's top.
    private func inlineTextBaseline(textHeight: Float, sizePt: CGFloat, atlas: GlyphAtlas?) -> Float {
        let ascent = atlas.map { Float(CTFontGetAscent($0.font(role: .regular, sizePt: sizePt))) } ?? Float(sizePt) * 0.95
        return inlineTextInset(textHeight: textHeight, sizePt: sizePt) + ascent
    }

    /// Splits text into the pieces a line may break between: words with the spaces after them, each CJK
    /// character, and runs of dashes (a dash pair stays whole).
    private func splitTextUnits(_ text: String) -> [String] {
        var out: [String] = []
        var cur = ""
        for ch in text {
            if let last = cur.last, !Self.isLineSpace(ch),
               Self.isLineSpace(last) || Self.isWideBreakable(last) || Self.isWideBreakable(ch) || (last == "—") != (ch == "—") {
                out.append(cur)
                cur.removeAll(keepingCapacity: true)
            }
            cur.append(ch)
        }
        if !cur.isEmpty {
            out.append(cur)
        }
        return out
    }

    private func splitWrapUnits(_ text: String, isCode: Bool) -> [String] {
        var out: [String] = []
        var cur = ""
        for ch in text {
            cur.append(ch)
            let isCJK = ch.unicodeScalars.first.map {
                (0x4E00...0x9FFF).contains($0.value) ||
                (0x3400...0x4DBF).contains($0.value) ||
                (0x3000...0x303F).contains($0.value) ||
                (0xFF00...0xFFEF).contains($0.value)
            } ?? false
            let isCodeSep = isCode && "/:;,-_?&=\\.".contains(ch)
            if ch == " " || ch == "\t" || isCJK || isCodeSep {
                out.append(cur)
                cur.removeAll(keepingCapacity: true)
            }
        }
        if !cur.isEmpty {
            out.append(cur)
        }
        return out
    }

    /// The inline nodes as the pieces lines are made of, each with whether a line may break before it.
    /// A break is allowed after spaces, around CJK characters, dashes and formulas, and between the pieces of
    /// a code span or link; never before a space or a character that may not start a line, never after one that
    /// may not end a line, and not inside a word whose parts have different styles.
    private func inlineAtoms(
        _ nodes: [ZeroKitMarkdown.InlineNode],
        sizePt: CGFloat,
        palette: ResolvedColors,
        atlas: GlyphAtlas?
    ) -> [InlineAtom] {
        var atoms: [InlineAtom] = []
        var prevLast: Character?
        var prevNode = -1
        func add(_ segment: InlineSegment, width: Float, first: Character?, last: Character?, node: Int) {
            var canBreak = !atoms.isEmpty
            if let f = first, Self.isLineSpace(f) || Self.noLineStart.contains(f) {
                canBreak = false
            } else if let p = prevLast, Self.noLineEnd.contains(p) {
                canBreak = false
            } else if node != prevNode, let p = prevLast, let f = first,
                      !(Self.isLineSpace(p) || Self.isWideBreakable(p) || Self.isWideBreakable(f) || p == "—" || f == "—") {
                canBreak = false
            }
            atoms.append(InlineAtom(segment: segment, widthPt: width, canBreakBefore: canBreak))
            prevLast = last
            prevNode = node
        }
        func addText(_ s: String, style: ZeroKitMarkdown.InlineStyle, icon: String?, node: Int) {
            if s.contains("\n") {
                for (k, part) in s.components(separatedBy: "\n").enumerated() {
                    if k > 0 {
                        atoms.append(InlineAtom(segment: .text("", style, 0, leadingIcon: nil), widthPt: 0, canBreakBefore: true, isBreak: true))
                        prevLast = nil
                    }
                    if !part.isEmpty { addText(part, style: style, icon: k == 0 ? icon : nil, node: node) }
                }
                return
            }
            let (role, sz, _) = fontMetrics(for: style, baseSize: sizePt)
            // A pane's address wraps as the text it is written in: being a link or not never moves it.
            let units = (style.isCode || style.target.map { !$0.isWrittenReference } == true) ? splitWrapUnits(s, isCode: true) : splitTextUnits(s)
            for (u, unit) in units.enumerated() {
                let unitIcon = u == 0 ? icon : nil
                let w = Float(atlas?.measureWidth(text: unit, role: role, sizePt: sz) ?? CGFloat(unit.count) * 7.2)
                    + leadingIconAdvance(icon: unitIcon, fontSize: sz)
                add(.text(unit, style, w, leadingIcon: unitIcon), width: w, first: unit.first, last: unit.last, node: node)
            }
        }
        for (n, node) in nodes.enumerated() {
            switch node {
            case .text(let s, let style):
                guard !s.isEmpty else { continue }
                addText(s, style: style, icon: style.target.flatMap(linkLeadingIcon(for:)), node: n)
            case .inlineMath(let tex, let raw):
                let box = measureInlineMath(tex: tex, raw: raw, sizePt: sizePt, palette: palette)
                add(.math(tex: tex, raw: raw, box: box), width: box.widthPt, first: nil, last: nil, node: n)
            case .inlineLocalImage(let path, let alt):
                let label = alt.isEmpty ? (path as NSString).lastPathComponent : alt
                var st = ZeroKitMarkdown.InlineStyle()
                st.target = .link(url: path)
                addText(label, style: st, icon: "display", node: n)
            }
        }
        return atoms
    }

    /// Breaks the inline nodes into lines no wider than `widthPt`. Lines are filled greedily; when a piece
    /// does not fit, the line ends before it, or before the last piece on the line a break is allowed before,
    /// so punctuation stays with the word, chip or formula it follows. Every line's width is measured as drawn,
    /// and a line found too wide gives its last breakable piece to the next line. A line break in the text ends a
    /// line where it stands.
    private func wrapInlineNodes(
        _ nodes: [ZeroKitMarkdown.InlineNode],
        widthPt: Float,
        sizePt: CGFloat,
        palette: ResolvedColors,
        atlas: GlyphAtlas?,
        lineHeight: Float
    ) -> [WrappedInlineLine] {
        wrapInlineAtoms(inlineAtoms(nodes, sizePt: sizePt, palette: palette, atlas: atlas),
                        widthPt: widthPt, sizePt: sizePt, atlas: atlas, lineHeight: lineHeight)
    }

    private func wrapInlineAtoms(
        _ pieces: [InlineAtom],
        widthPt: Float,
        sizePt: CGFloat,
        atlas: GlyphAtlas?,
        lineHeight: Float
    ) -> [WrappedInlineLine] {
        let maxW = max(80, widthPt)
        var atoms = pieces
        let baseline = inlineTextBaseline(textHeight: lineHeight, sizePt: sizePt, atlas: atlas)
        var lines: [WrappedInlineLine] = []

        func joinsRun(_ k: Int, lineStart: Int) -> Bool {
            guard k > lineStart,
                  case .text(_, let style, _, let icon) = atoms[k].segment, icon == nil,
                  case .text(_, let prevStyle, _, _) = atoms[k - 1].segment else { return false }
            return style == prevStyle
        }
        func insets(_ k: Int, lineStart: Int) -> Float {
            guard case .text(_, let style, _, _) = atoms[k].segment, !joinsRun(k, lineStart: lineStart) else { return 0 }
            return fontMetrics(for: style, baseSize: sizePt).2 * 2
        }
        /// Grows a line by whole points for ink reaching past its text line by more than a point.
        func growth(_ overshoot: Float) -> Float {
            overshoot <= 1 ? 0 : (overshoot - 1).rounded(.up)
        }
        /// Appends the line of `atoms[lineStart..<end]` and returns where the next line starts.
        func appendLine(_ lineStart: Int, _ end: Int) -> Int {
            var end = end
            while true {
                var segments: [InlineSegment] = []
                var total: Float = 0
                var above: Float = 0
                var below: Float = 0
                var run: (text: String, style: ZeroKitMarkdown.InlineStyle, icon: String?)?
                func flushRun() {
                    guard let r = run else { return }
                    let w = measureInlineTextWidth(r.text, style: r.style, sizePt: sizePt, atlas: atlas, leadingIcon: r.icon)
                    segments.append(.text(r.text, r.style, w, leadingIcon: r.icon))
                    total += w
                    run = nil
                }
                for k in lineStart..<end {
                    switch atoms[k].segment {
                    case .text(let s, let style, _, let icon):
                        if run != nil, joinsRun(k, lineStart: lineStart) {
                            run?.text.append(s)
                        } else {
                            flushRun()
                            run = (s, style, icon)
                        }
                    case .math(_, _, let box):
                        flushRun()
                        segments.append(atoms[k].segment)
                        total += box.widthPt
                        if box.asset != nil {
                            above = max(above, box.ascentPt - baseline)
                            below = max(below, box.descentPt - (lineHeight - baseline))
                        }
                    }
                }
                flushRun()
                if total > maxW + 0.01, let k = (lineStart + 1 ..< end).last(where: { atoms[$0].canBreakBefore }) {
                    end = k
                    continue
                }
                let top = growth(above)
                lines.append(WrappedInlineLine(segments: segments, widthPt: total, heightPt: lineHeight + top + growth(below),
                                               textTopPt: top, textHeightPt: lineHeight, baselinePt: top + baseline))
                return end
            }
        }

        var lineStart = 0
        var i = 0
        var lineW: Float = 0
        while lineStart < atoms.count {
            var end = atoms.count
            if i < atoms.count {
                if atoms[i].isBreak {
                    // The line ends at a written break; the break ending the text adds no line after it.
                    let next = appendLine(lineStart, i)
                    lineStart = next == i ? i + 1 : next
                    i = lineStart
                    lineW = 0
                    continue
                }
                let added = atoms[i].widthPt + insets(i, lineStart: lineStart)
                if lineW + added <= maxW {
                    lineW += added
                    i += 1
                    continue
                }
                if i == lineStart {
                    // A single piece wider than the line: text is cut where it must be, a formula stays whole.
                    if case .text(let s, let style, _, let icon) = atoms[i].segment, s.count > 1 {
                        let inset = fontMetrics(for: style, baseSize: sizePt).2
                        let pieces = sliceStringToFit(s, style: style, maxWidth: maxW, sizePt: sizePt, atlas: atlas, leadingIcon: icon)
                        if pieces.count > 1 {
                            let first = atoms[i].canBreakBefore
                            let cut = pieces.enumerated().map { k, p in
                                InlineAtom(segment: .text(p.0, style, p.1 - inset * 2, leadingIcon: p.2),
                                           widthPt: p.1 - inset * 2, canBreakBefore: k == 0 ? first : true)
                            }
                            atoms.replaceSubrange(i...i, with: cut)
                            continue
                        }
                    }
                    lineW += added
                    i += 1
                    continue
                }
                end = i
                if !atoms[i].canBreakBefore, let k = (lineStart + 1 ..< i).last(where: { atoms[$0].canBreakBefore }) {
                    end = k
                }
            }
            lineStart = appendLine(lineStart, end)
            i = lineStart
            lineW = 0
        }
        return lines.isEmpty
            ? [WrappedInlineLine(segments: [], widthPt: 0, heightPt: lineHeight, textTopPt: 0, textHeightPt: lineHeight, baselinePt: baseline)]
            : lines
    }

    private func drawWrappedInlineLine(
        _ line: WrappedInlineLine,
        blockID: String,
        blockIndex: Int,
        lineOrd: inout Int,
        xPt: Float,
        yPt: Float,
        sizePt: CGFloat,
        alpha: Float,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        hoveredID: String?,
        heading: Int? = nil
    ) {
        var cx = xPt
        var selRuns: [SelectableRun] = []
        var fullPlain = ""
        // Text, chips, links and fallback formulas keep to the text line; only formula images use the room a
        // taller line has above or below it.
        let bandTop = yPt + line.textTopPt
        let bandH = line.textHeightPt
        let lineRect = CGRect(x: CGFloat(xPt), y: CGFloat(yPt), width: CGFloat(line.widthPt), height: CGFloat(line.heightPt))
        let baseline = yPt + line.baselinePt

        for (idx, seg) in line.segments.enumerated() {
            switch seg {
            case .text(let str, let style, let totalW, let leadingIcon):
                let (role, sz, inset) = fontMetrics(for: style, baseSize: sizePt)
                // A pane's address is a link only while a pane has it, a written path once its machine said it exists
                // (and is not a folder); otherwise each is the text around it. Only the colour and underline differ, so
                // a link appears without moving anything.
                var linkTarget = style.target
                switch linkTarget {
                case .herdr(let addr)? where !herdrAddressNamesAPane(addr): linkTarget = nil
                case .path(let link)? where !pathOpens(link): linkTarget = nil
                default: break
                }
                let col = palette.inlineColor(style, heading: heading, linkActive: linkTarget != nil)
                let chipRect = CGRect(x: CGFloat(cx), y: CGFloat(bandTop + 1), width: CGFloat(totalW), height: CGFloat(bandH - 3))

                if style.isCode {
                    ctx.addRect(chipRect, radiusPt: Float(DesignTokens.Radius.inlineCode), fill: palette.codeBg,
                                border: palette.line, borderWidthPt: 0.5, opacity: alpha, clipPt: clip, layer: .cards)
                } else if case .remoteImage = style.target {
                    ctx.addRect(chipRect, radiusPt: 6, fill: palette.codeBg, border: palette.line, borderWidthPt: 0.6,
                                opacity: alpha, clipPt: clip, layer: .cards)
                }

                if let target = linkTarget {
                    let linkRect = CGRect(x: CGFloat(cx), y: CGFloat(bandTop), width: CGFloat(totalW), height: CGFloat(bandH))
                    let hitId: String
                    switch target {
                    case .link(let url), .remoteImage(let url, _, _), .path(let url):
                        hitId = "link:\(blockID):\(lineOrd):\(idx)"
                        actionLinks[hitId] = url
                    case .herdr(let addr):
                        hitId = "herdr:\(blockID):\(lineOrd):\(idx)"
                        actionHerdr[hitId] = addr
                    }
                    registerHit(ctx, HitRegion(id: hitId, rectPt: linkRect, clipRectPt: clip, zOrder: 6, role: .link, label: str))
                    if inputIdiom == .touch { heldInlineHitIDs.insert(hitId) }
                    interactiveHitIds.insert(hitId)
                    let isHov = hoveredID == hitId
                    ctx.addRect(CGRect(x: CGFloat(cx), y: CGFloat(bandTop + bandH - 2), width: CGFloat(totalW), height: isHov ? 1.15 : 0.8),
                                fill: col.withAlpha(isHov ? 1.0 : 0.55), opacity: alpha, clipPt: clip, layer: .cards)
                }

                let iconAdv = leadingIconAdvance(icon: leadingIcon, fontSize: sz)
                if let leadingIcon {
                    let symSz = max(9.5, sz * 0.82)
                    _ = ctx.drawSymbol(
                        leadingIcon,
                        centerXPt: cx + inset + Float(symSz) * 0.5,
                        centerYPt: bandTop + bandH * 0.48,
                        pointSize: symSz,
                        role: .medium,
                        color: col,
                        opacity: alpha,
                        clipPt: clip,
                        layer: .cards
                    )
                }

                // Every piece, a chip's text too, on the line's baseline.
                ctx.drawText(str, xPt: cx + inset + iconAdv, baselinePt: baseline, role: role, sizePt: sz,
                             color: col, opacity: alpha, clipPt: clip, layer: .cards)
                if drawnInlinePieces != nil {
                    let pieceRect = style.isCode
                        ? chipRect
                        : CGRect(x: CGFloat(cx), y: CGFloat(yPt), width: CGFloat(totalW), height: CGFloat(line.heightPt))
                    drawnInlinePieces?.append(DrawnInlinePiece(
                        blockID: blockID, line: lineOrd, kind: style.isCode ? .code : .text, text: str, rectPt: pieceRect,
                        baselinePt: baseline, lineRectPt: lineRect, image: nil))
                }

                if style.isStrikethrough {
                    ctx.addRect(CGRect(x: CGFloat(cx), y: CGFloat(bandTop + bandH * 0.52), width: CGFloat(totalW), height: 1),
                                fill: col, opacity: alpha, clipPt: clip, layer: .cards)
                }

                selRuns.append(SelectableRun(text: str, xOffsetPt: CGFloat(cx - xPt), widthPt: CGFloat(totalW),
                                             textInsetPt: CGFloat(inset + iconAdv), role: role, sizePt: sz))
                fullPlain += str
                cx += totalW

            case .math(let tex, let raw, let box):
                if let asset = box.asset {
                    let texKey = "math:I:\(Int(Float(sizePt).rounded())):\(palette.textPrimaryHex):\(tex.hashValue)"
                    // The formula's baseline on the text baseline, its ink `inlineMathSidePt` from its neighbours.
                    let dest = CGRect(x: CGFloat(cx + box.imageXPt), y: CGFloat(baseline + box.imageYPt),
                                      width: asset.pointSize.width, height: asset.pointSize.height)
                    if let mtlTex = texture(forKey: texKey, asset: asset) {
                        ctx.addIconSprite(dest, texture: mtlTex, opacity: alpha, clipPt: clip, layer: .cards)
                    }
                    let hitId = "latex:\(blockID):\(lineOrd):\(idx)"
                    latexCopyBodies[hitId] = raw
                    // The formula's advance, over the text line and whatever of the ink reaches past it.
                    let hitTop = min(CGFloat(bandTop), dest.minY + (asset.inkRectPt?.minY ?? 0))
                    let hitBottom = max(CGFloat(bandTop + bandH), dest.minY + (asset.inkRectPt?.maxY ?? dest.height))
                    let hitRect = CGRect(x: CGFloat(cx), y: hitTop, width: CGFloat(box.widthPt), height: hitBottom - hitTop)
                    registerHit(ctx, HitRegion(id: hitId, rectPt: hitRect, clipRectPt: clip, zOrder: 5, role: .group, label: raw))
                    if drawnInlinePieces != nil {
                        drawnInlinePieces?.append(DrawnInlinePiece(
                            blockID: blockID, line: lineOrd, kind: .math, text: raw, rectPt: dest, baselinePt: baseline,
                            lineRectPt: lineRect, image: asset.cgImage))
                    }
                } else {
                    let fallback = ZeroKitRichBlockRasterizer.prettifyTeXFallback(tex)
                    let chipRect = CGRect(x: CGFloat(cx), y: CGFloat(bandTop + 1), width: CGFloat(box.widthPt), height: CGFloat(bandH - 3))
                    ctx.addRect(chipRect, radiusPt: 4, fill: palette.codeBg, opacity: alpha, clipPt: clip, layer: .cards)
                    ctx.drawText(fallback, xPt: cx + 4, baselinePt: baseline, role: .serifMedium, sizePt: sizePt,
                                 color: palette.textPrimary, opacity: alpha, clipPt: clip, layer: .cards)
                    if drawnInlinePieces != nil {
                        drawnInlinePieces?.append(DrawnInlinePiece(
                            blockID: blockID, line: lineOrd, kind: .math, text: raw, rectPt: chipRect, baselinePt: baseline,
                            lineRectPt: lineRect, image: nil))
                    }
                }
                fullPlain += raw
                cx += box.widthPt
            }
        }

        if !fullPlain.isEmpty {
            registerSelectableLine(SelectableLine(
                blockID: blockID,
                blockIndex: blockIndex,
                lineOrdinal: lineOrd,
                text: fullPlain,
                rectPt: CGRect(x: CGFloat(xPt), y: CGFloat(yPt), width: CGFloat(max(20, cx - xPt)), height: CGFloat(line.heightPt)),
                role: .regular,
                sizePt: sizePt,
                runs: selRuns
            ))
        }
        lineOrd += 1
    }

    // MARK: - Outbox, Requests, Badge, Latest Pill & Scrollbar

    private func drawOutboxRow(
        _ entry: OutboxEntryValue,
        rect: CGRect,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) {
        let isRefused = entry.receipt == "refused"
        let isUnknown = entry.receipt == "unknown" || entry.unconfirmed != nil
        let border = isRefused ? palette.danger : isUnknown ? palette.link.withAlpha(0.6) : palette.line
        ctx.addRect(rect, radiusPt: 10, fill: palette.codeBg, border: border, borderWidthPt: 0.75, clipPt: clip, layer: .cards)

        let agentName = timeline.header.agentName ?? "The agent"
        let badge: String
        let badgeColor: SIMD4<Float>
        let body: String
        if entry.unconfirmed != nil {
            badge = "Unconfirmed"
            badgeColor = palette.danger
            body = entry.text ?? "\(agentName) may not have received this"
        } else if isRefused {
            badge = "Not sent"
            badgeColor = palette.danger
            let desc = ZeroKitCommandCatalog.reasonDescription(entry.reason, agentName: agentName, fallback: entry.message).text
            let preview = (entry.text?.isEmpty == false) ? " · \(entry.text!)" : ""
            body = desc + preview
        } else {
            badge = "Unknown"
            badgeColor = palette.link
            body = entry.text ?? "Result unknown"
        }

        // Compute action buttons aligned on the trailing edge of the card
        var buttons: [(action: String, label: String, primary: Bool)] = []
        if entry.unconfirmed != nil {
            if entry.kind != "agent.edit_queued" && entry.kind != "request.answer" {
                buttons.append(("retry", "Retry", true))
            }
            buttons.append(("dismiss", "Dismiss", false))
        } else if isRefused {
            buttons.append(("dismiss", "Dismiss", false))
        } else if entry.receipt == "unknown" {
            buttons.append(("check", "Check", false))
            if !entry.resolved {
                buttons.append(("resolve", "Unblock", true))
            }
        }

        let pills = buttons.map { btn -> QueueRowButton in
            let hitId = "outbox-\(btn.action):\(entry.commandId)"
            outboxActions[hitId] = (btn.action, entry)
            return QueueRowButton(hitId: hitId, label: btn.label, primary: btn.primary)
        }
        drawQueueRow(badge: badge, badgeColor: badgeColor, body: body, buttons: pills, rect: rect, ctx: ctx, clip: clip,
                     zoom: zoom, hoveredID: hoveredID, palette: palette, frame: false)
    }

    /// The line under a user bubble, where its time sits: a sent message's mark (its words, then its actions as quiet
    /// text buttons), or a recorded message's delivery tag (with its time when message times are on). The same fact
    /// is the same line in the same place in both forms, so the record taking a sent message keeps its height.
    struct UnderBubble {
        var words: String
        var tone: SIMD4<Float>
        /// Each action's hit id, label, and what binds the hit id to it (called when drawn).
        var actions: [(id: String, label: String, bind: () -> Void)]
        /// A recorded message's time, before its tag: part of the message's meta line, shown as that line is.
        var time: String? = nil
    }

    /// The line under a user bubble; nil: its time line, if message times are on.
    func underBubble(_ row: ZeroKitChatTimeline.DisplayRow, delivery: String?, palette: ResolvedColors) -> UnderBubble? {
        if let b = row.sent {
            guard let words = b.word(agentName: timeline.header.agentName ?? "The agent") else { return nil }
            let tone = b.mark == .refused || b.mark == .unconfirmed ? palette.danger : palette.textSecondary
            return UnderBubble(words: words, tone: tone, actions: session?.viewOnly == true ? [] : sentActions(b))
        }
        guard let tag = Self.deliveryTag(delivery) else { return nil }
        return UnderBubble(words: tag, tone: palette.textSecondary, actions: [],
                           time: showMessageTimes ? cachedEntryMeta(row.entry).timeLabel : nil)
    }

    /// A sent bubble's actions by its mark: the outbox entry's, the agent's held message's, or the waiting message's.
    private func sentActions(_ b: ZeroKitSentBubble) -> [(id: String, label: String, bind: () -> Void)] {
        if let m = b.waiting {
            return heldRowButtons(m).map { c in (c.button.hitId, c.button.label, { [unowned self] in self.sessionActions[c.button.hitId] = c.action }) }
        }
        let boxEmpty = !composerHasText && composer.draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
        return b.actions(timeline.header.capabilities, boxEmpty: boxEmpty).compactMap { a in
            if let e = b.entry {
                let id = "outbox-\(a.action):\(e.commandId)"
                return (id, a.label, { [unowned self] in self.outboxActions[id] = (a.action, e) })
            }
            if let q = b.queued {
                let id = "agentq-\(a.action):\(q.id)"
                return (id, a.label, { [unowned self] in self.sessionActions[id] = a.action == "edit" ? .queuedEdit(q.text) : .queuedSteer })
            }
            return nil
        }
    }

    /// One line, or two on a column too narrow for the words and the actions side by side (the actions go under the
    /// words, so the words are never cut for them).
    func underBubbleLines(_ u: UnderBubble, width: Float, zoom: Float, atlas: GlyphAtlas?) -> Int {
        guard !u.actions.isEmpty else { return 1 }
        let sz = CGFloat(11 * zoom)
        let words = Float(atlas?.measureWidth(text: u.words, role: .regular, sizePt: sz) ?? CGFloat(u.words.count) * sz * 0.55)
        let acts = u.actions.reduce(Float(0)) { $0 + 14 + Float(atlas?.measureWidth(text: $1.label, role: .medium, sizePt: sz) ?? CGFloat($1.label.count) * sz * 0.6) }
        return words + acts <= width - 8 ? 1 : 2
    }

    private func drawUnderBubble(_ u: UnderBubble, rect: CGRect, top: Float, ctx: RenderContext, clip: CGRect,
                                 palette: ResolvedColors, zoom: Float, alpha: Float, timeAlpha: Float) {
        let sz = CGFloat(11 * zoom)
        let two = underBubbleLines(u, width: Float(rect.width), zoom: zoom, atlas: ctx.atlas) == 2
        let actTop = two ? top + 18 * zoom : top
        var x = Float(rect.maxX) - 4
        for a in u.actions.reversed() {
            a.bind()
            let w = Float(ctx.atlas.measureWidth(text: a.label, role: .medium, sizePt: sz))
            x -= w
            let hit = CGRect(x: CGFloat(x - 4), y: CGFloat(actTop - 2), width: CGFloat(w + 8), height: CGFloat(16 * zoom))
            registerButton(ctx, HitRegion(id: a.id, rectPt: hit, clipRectPt: clip, zOrder: 8, role: .button, label: a.label),
                           radiusPt: 5, ink: palette.link, opacity: alpha)
            interactiveHitIds.insert(a.id)
            ctx.drawText(a.label, xPt: x, yPt: actTop, role: .medium, sizePt: sz, color: palette.link, opacity: alpha,
                         clipPt: clip, layer: .baseChrome)
            x -= 14
        }
        let end = two || u.actions.isEmpty ? Float(rect.maxX) - 4 : x
        let room = max(40, end - Float(rect.minX) - 8)
        let w = min(room, Float(ctx.atlas.measureWidth(text: u.words, role: .regular, sizePt: sz)))
        ctx.drawText(u.words, xPt: end - w, yPt: top, role: .regular, sizePt: sz, color: u.tone, opacity: alpha * 0.9,
                     maxWidthPt: CGFloat(w), clipPt: clip, layer: .baseChrome)
        if let time = u.time, timeAlpha > 0 {
            let t = "\(time) · "
            let tw = Float(ctx.atlas.measureWidth(text: t, role: .regular, sizePt: sz))
            ctx.drawText(t, xPt: end - w - tw, yPt: top, role: .regular, sizePt: sz, color: palette.textSecondary,
                         opacity: alpha * timeAlpha * 0.85, clipPt: clip, layer: .baseChrome)
        }
    }

    /// A pending request in the conversation (touch: its form is the dock over the message box): its kicker, title
    /// and subject, the time left; a press brings the form back when it was folded away. (A launch's ask is a card of
    /// its own: `launchAskCard`.)
    func drawPendingRequest(
        _ req: ZeroKitChatTimeline.PendingRequest,
        rect: CGRect,
        ctx: RenderContext,
        clip: CGRect,
        palette: ResolvedColors,
        zoom: Float,
        hoveredID: String?
    ) {
        let cardId = "req-card:\(req.id)"
        ctx.addRect(rect, radiusPt: 12, fill: hoveredID == cardId ? palette.codeHover : palette.codeBg, border: palette.link.withAlpha(0.55),
                    borderWidthPt: 1.0, continuous: true, clipPt: clip, layer: .cards)
        let agent = (timeline.header.agentName ?? "").isEmpty ? "The agent" : timeline.header.agentName!
        ctx.addRect(CGRect(x: rect.minX + 14, y: rect.minY + 14.5, width: 7, height: 7), radiusPt: 3.5,
                    fill: req.blocking ? palette.link : palette.textSecondary, clipPt: clip, layer: .cards)
        let head = ZeroKitRequestForm.heading(req, agentName: agent)
        ctx.drawText(head, xPt: Float(rect.minX) + 26, yPt: Float(rect.minY) + 10, role: .semibold,
                     sizePt: CGFloat(12.5 * zoom), color: palette.textPrimary, maxWidthPt: rect.width - 40, clipPt: clip, layer: .cards)
        let sub = req.questions.first?.text ?? req.summary ?? (req.plan != nil ? "Plan to review" : "Waiting for your answer")
        ctx.drawText(sub, xPt: Float(rect.minX) + 14, yPt: Float(rect.minY) + 36, role: .regular,
                     sizePt: CGFloat(12 * zoom), color: palette.textSecondary, maxWidthPt: rect.width - 28, clipPt: clip, layer: .cards)
        pendingRequestCards[cardId] = req.id
        registerButton(ctx, HitRegion(id: cardId, rectPt: rect, clipRectPt: clip, zOrder: 9, role: .button, label: head),
                       radiusPt: 12, ink: palette.textPrimary, continuous: true)
        interactiveHitIds.insert(cardId)
    }

    private func drawTopStatusBadge(ctx: RenderContext, vpRect: CGRect, palette: ResolvedColors) {
        let isIdle = canvasHost?.isRenderingIdle ?? true
        let fps = Int((canvasHost?.framesPerSecond ?? 0).rounded())
        let text = isIdle || fps == 0 ? "ZeroKit Metal · 0 Hz" : "ZeroKit Metal · \(fps) Hz"
        let w = Float(ctx.atlas.measureWidth(text: text, role: .monoMedium, sizePt: 10.5)) + 16
        let badge = CGRect(x: vpRect.maxX - CGFloat(w) - 14, y: vpRect.minY + CGFloat(contentInsetTop) + 8, width: CGFloat(w), height: 20)
        ctx.addSoftShadow(badge, radiusPt: 10, sigmaPt: 4, offsetYPt: 1,
                          color: SIMD4<Float>(0, 0, 0, palette.isLight ? 0.08 : 0.22),
                          clipPt: vpRect, layer: .overlay)
        ctx.addRect(badge, radiusPt: 10, fill: palette.pillSurface, border: palette.line, borderWidthPt: 0.75,
                    opacity: 0.96, continuous: true, clipPt: vpRect, layer: .overlay)
        ctx.drawText(text, xPt: Float(badge.minX) + 8, yPt: Float(badge.minY) + 3.5, role: .monoMedium, sizePt: 10.5,
                     color: palette.textSecondary, clipPt: vpRect, layer: .overlay)
    }

    /// Whether the Latest pill is drawn: the conversation is read away from its end.
    var showsLatestPill: Bool { !isDocument && !isAutoFollow && (scroll.maxOffset - scroll.offset) > 24 }

    /// Whether the region `id` is a control drawn over the conversation that stays in place as it scrolls (the Latest
    /// pill, the live rows' actions): on touch, a finger on it while the conversation moves is the control's, not a
    /// catch of the motion.
    func staysOverConversation(_ id: String) -> Bool { id == "latest-pill" || liveActions[id] != nil }

    /// The top of the Latest pill: 28 tall, 10 above the bottom inset and the live rows.
    func latestPillMinY(_ vpRect: CGRect) -> CGFloat {
        vpRect.maxY - CGFloat(contentInsetBottom + liveSpaceAtLayout) - 28 - 10
    }

    private func drawLatestPillIfNeeded(ctx: RenderContext, vpRect: CGRect, palette: ResolvedColors, hoveredID: String?) {
        guard showsLatestPill else { return }
        let label = "↓ Latest"
        let w = Float(ctx.atlas.measureWidth(text: label, role: .semibold, sizePt: 12)) + 24
        let pill = CGRect(x: vpRect.midX - CGFloat(w * 0.5), y: latestPillMinY(vpRect), width: CGFloat(w), height: 28)
        let isHover = hoveredID == "latest-pill"
        ctx.addSoftShadow(pill, radiusPt: 14, sigmaPt: 6, offsetYPt: 2,
                          color: SIMD4<Float>(0, 0, 0, palette.isLight ? 0.12 : 0.30),
                          clipPt: vpRect, layer: .overlay)
        ctx.addRect(pill, radiusPt: 14, fill: isHover ? palette.codeHover : palette.floatingSurface,
                    border: palette.line, borderWidthPt: 0.75, continuous: true, clipPt: vpRect, layer: .overlay)
        ctx.drawText(label, xPt: Float(pill.minX) + 12, yPt: Float(pill.minY) + 6.5, role: .semibold, sizePt: 12,
                     color: palette.textPrimary, clipPt: vpRect, layer: .overlay)
        registerButton(ctx, HitRegion(id: "latest-pill", rectPt: pill, clipRectPt: vpRect, zOrder: 20, role: .button, label: "Jump to latest"),
                           radiusPt: 14, ink: palette.textPrimary, continuous: true, layer: .overlay)
        interactiveHitIds.insert("latest-pill")
    }

    private func drawScrollbarIfNeeded(ctx: RenderContext, vpRect: CGRect, palette: ResolvedColors) {
        guard scroll.maxOffset > 2 else {
            lastScrollbarTrack = .zero
            lastScrollbarThumb = .zero
            return
        }
        let track = CGRect(x: vpRect.maxX - 9, y: vpRect.minY + CGFloat(contentInsetTop) + 34, width: 4,
                           height: max(20, vpRect.height - CGFloat(contentInsetTop + contentInsetBottom) - 46))
        let fracVisible = min(1, Float(vpRect.height) / max(1, totalContentH))
        let thumbH = max(24, Float(track.height) * fracVisible)
        let travel = max(1, Float(track.height) - thumbH)
        let progress = max(0, min(1, scroll.offset / max(1, scroll.maxOffset)))
        let thumb = CGRect(x: track.minX, y: track.minY + CGFloat(travel * progress), width: 4, height: CGFloat(thumbH))
        lastScrollbarTrack = track
        lastScrollbarThumb = thumb
        guard scrollbarAlpha > 0.01 else { return }
        let thumbAlpha = (isDraggingScrollbar ? 0.68 : 0.40) * scrollbarAlpha
        ctx.addRect(thumb, radiusPt: 2, fill: palette.textPrimary.withAlpha(thumbAlpha),
                    clipPt: vpRect, layer: .overlay)
        ctx.registerScrollbar(ScrollbarGeometry(id: "chat-scroll", trackRectPt: track, thumbRectPt: thumb,
                                                hitRectPt: track.insetBy(dx: -4, dy: 0), maxOffset: scroll.maxOffset, isHorizontal: false))
    }

    // MARK: - Wrapping & Syntax Colors

    func wrapLines(_ text: String, role: FontRole, sizePt: CGFloat, maxWidthPt: Float, atlas: GlyphAtlas?) -> [String] {
        guard !text.isEmpty else { return [""] }
        if let atlas {
            return atlas.wrapLines(text: text, role: role, sizePt: sizePt, maxWidthPt: CGFloat(max(80, maxWidthPt))).map(\.text)
        }
        return [text]
    }

    private func activeSearchMatchHighlightRect(atlas: GlyphAtlas) -> CGRect? {
        guard currentSearchMatchIndex >= 0, currentSearchMatchIndex < searchMatches.count else { return nil }
        let target = searchMatches[currentSearchMatchIndex]
        let found = drawnSearchOccurrences(inRow: target.rowId)
        guard !found.isEmpty else { return nil }
        let (line, range) = found[min(target.occurrenceInRow, found.count - 1)]
        let x0 = xOffsetInSelectableLine(line, utf16Index: range.location, atlas: atlas)
        let x1 = xOffsetInSelectableLine(line, utf16Index: range.location + range.length, atlas: atlas)
        return CGRect(x: line.rectPt.minX + min(x0, x1), y: line.rectPt.minY, width: max(4, abs(x1 - x0)), height: line.rectPt.height)
    }

    func xOffsetInSelectableLine(_ line: SelectableLine, utf16Index: Int, atlas: GlyphAtlas) -> CGFloat {
        guard !line.runs.isEmpty else {
            return atlas.xOffset(in: line.text, utf16Index: utf16Index, role: line.role, sizePt: line.sizePt)
        }
        var cursor = 0
        for run in line.runs {
            let runLen = (run.text as NSString).length
            if utf16Index <= cursor {
                return run.xOffsetPt + run.textInsetPt
            }
            if utf16Index <= cursor + runLen {
                let local = utf16Index - cursor
                return run.xOffsetPt + run.textInsetPt + atlas.xOffset(in: run.text, utf16Index: local, role: run.role, sizePt: run.sizePt)
            }
            cursor += runLen
        }
        if let last = line.runs.last {
            return last.xOffsetPt + last.widthPt
        }
        return 0
    }

    private func syntaxColor(for role: ZeroKitCodeHighlighter.TokenRole, palette: ResolvedColors) -> SIMD4<Float> {
        switch role {
        case .plain: return palette.textPrimary
        case .keyword: return palette.synKeyword
        case .type: return palette.synType
        case .string: return palette.synString
        case .number: return palette.synNumber
        case .comment: return palette.textSecondary
        case .attribute: return palette.synAttribute
        case .function: return palette.synFunction
        case .diffAdd: return palette.diffAddText
        case .diffRemove: return palette.diffRemoveText
        case .diffHunk: return palette.link
        }
    }
}

struct ResolvedColors {
    var markdown: MarkdownTheme.Palette?
    static func markdownRGB(_ rgb: Int) -> SIMD4<Float> {
        SIMD4(Float(rgb >> 16) / 255, Float((rgb >> 8) & 255) / 255, Float(rgb & 255) / 255, 1)
    }

    func inlineColor(_ style: ZeroKitMarkdown.InlineStyle, heading: Int?, linkActive: Bool) -> SIMD4<Float> {
        if linkActive { return markdown.map { Self.markdownRGB($0.link) } ?? link }
        if style.isStrikethrough { return textSecondary }
        guard let markdown else { return textPrimary }
        if style.isCode { return Self.markdownRGB(markdown.code) }
        if let heading { return Self.markdownRGB(markdown.heading(heading)) }
        if style.isBold { return Self.markdownRGB(markdown.strong) }
        if style.isItalic { return Self.markdownRGB(markdown.emphasis) }
        return textPrimary
    }

    let isLight: Bool
    let textPrimary: SIMD4<Float>
    let textPrimaryHex: String
    let textSecondary: SIMD4<Float>
    let line: SIMD4<Float>
    let codeBg: SIMD4<Float>
    let codeHover: SIMD4<Float>
    let userBubble: SIMD4<Float>
    let link: SIMD4<Float>
    let selection: SIMD4<Float>
    let success: SIMD4<Float>
    let danger: SIMD4<Float>
    let diffAddText: SIMD4<Float>
    let diffRemoveText: SIMD4<Float>
    let diffAddBg: SIMD4<Float>
    let diffRemoveBg: SIMD4<Float>
    let glassTint: SIMD4<Float>
    let pillSurface: SIMD4<Float>
    /// The fill of a control that floats over the conversation (the Latest pill): the pane's own surface, opaque, so
    /// the text under it does not show through.
    let floatingSurface: SIMD4<Float>

    let synKeyword: SIMD4<Float>
    let synType: SIMD4<Float>
    let synString: SIMD4<Float>
    let synNumber: SIMD4<Float>
    let synAttribute: SIMD4<Float>
    let synFunction: SIMD4<Float>

    /// A touch pane lies on an opaque ground, where the glass ground's bubble fill is nearly invisible.
    static var opaqueGround: Bool {
        #if os(iOS)
        true
        #else
        false
        #endif
    }

    init(theme: Theme, isLight: Bool, opaqueGround: Bool = ResolvedColors.opaqueGround) {
        self.isLight = isLight
        textPrimary = Self.rgba(theme.color(.text))
        textPrimaryHex = Self.hex(textPrimary)
        textSecondary = Self.rgba(theme.color(.secondary))
        line = Self.rgba(theme.color(.line))
        let baseCode = Self.rgba(theme.color(.code))
        codeBg = baseCode
        codeHover = ZeroKitPalette.shiftOKLabLightness(baseCode, deltaL: isLight ? -0.04 : 0.05)
        userBubble = Self.rgba(theme.color(opaqueGround ? .userBubbleOpaque : .userBubble))
        link = Self.rgba(theme.color(.link))
        selection = Self.rgba(theme.color(.selection))
        success = Self.rgba(theme.color(.success))
        danger = Self.rgba(theme.color(.danger))
        diffAddText = Self.rgba(theme.color(.diffAddText))
        diffRemoveText = Self.rgba(theme.color(.diffRemoveText))
        diffAddBg = Self.rgba(theme.color(.diffAddBg))
        diffRemoveBg = Self.rgba(theme.color(.diffRemoveBg))
        glassTint = isLight ? SIMD4<Float>(1, 1, 1, 0.25) : SIMD4<Float>(0.12, 0.13, 0.15, 0.35)
        pillSurface = baseCode.withAlpha(0.94)
        floatingSurface = ZeroKitColorShim.srgba(theme.color(.nativeCanvas), isLight: isLight).withAlpha(1)

        synKeyword = Self.rgba(theme.color(.ansi05))
        synType = Self.rgba(theme.color(.ansi06))
        synString = Self.rgba(theme.color(.ansi02))
        synNumber = Self.rgba(theme.color(.ansi03))
        synAttribute = Self.rgba(theme.color(.ansi01))
        synFunction = Self.rgba(theme.color(.ansi04))
    }

    static func rgba(_ color: Color) -> SIMD4<Float> {
        ZeroKitColorShim.srgba(color)
    }

    static func hex(_ c: SIMD4<Float>) -> String {
        let r = max(0, min(255, Int((c.x * 255).rounded())))
        let g = max(0, min(255, Int((c.y * 255).rounded())))
        let b = max(0, min(255, Int((c.z * 255).rounded())))
        return String(format: "#%02x%02x%02x", r, g, b)
    }
}

private extension SIMD4 where Scalar == Float {
    func withAlpha(_ a: Float) -> SIMD4<Float> {
        SIMD4<Float>(x, y, z, a)
    }
}

extension NativeTextSelection {
    /// Where a press or drag at `pt` lands in the text, as a document does it: `pt` itself on a line; on blank
    /// space, a point on the nearest line by vertical distance (by horizontal distance among lines that share
    /// the band, such as table cells side by side), its x clamped into the line, so left of the line gives its
    /// start and right of it gives its end. Nil when no line is drawn. With `block`, only that block's lines count.
    func nearestTextPoint(to pt: CGPoint, inBlock block: Int? = nil) -> CGPoint? {
        var best: (rect: CGRect, dy: CGFloat, dx: CGFloat)?
        for line in lines where block == nil || line.blockIndex == block {
            let r = line.rectPt
            // The slack the selection's own hit test gives a line.
            if r.insetBy(dx: -4, dy: -2).contains(pt) { return pt }
            let dy = max(0, r.minY - pt.y, pt.y - r.maxY)
            let dx = max(0, r.minX - pt.x, pt.x - r.maxX)
            if let b = best, dy > b.dy + 0.5 || (dy >= b.dy - 0.5 && dx >= b.dx) { continue }
            best = (r, dy, dx)
        }
        guard let r = best?.rect else { return nil }
        return CGPoint(x: min(max(pt.x, r.minX), r.maxX), y: r.midY)
    }
}

extension ZeroKitChatController: ZeroKitSentBubbles {}
