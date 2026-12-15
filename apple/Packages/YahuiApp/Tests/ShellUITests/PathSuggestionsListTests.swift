#if os(macOS)
import AppState
import Foundation
import SwiftUI
import Testing
@testable import ShellUI

/// The folder list under a path field on the Mac: which keys it takes from the field and what they
/// do, where it opens, its height, and hover only after the pointer moved.
@Suite("Folder list keys")
struct PathListKeysTests {
    private func state(open: Bool = true, drawable: Bool = true, hasPath: Bool = true, highlighted: String? = nil,
                       completion: String? = nil, markedText: Bool = false) -> PathListKeyState {
        PathListKeyState(open: open, drawable: drawable, hasPath: hasPath, highlighted: highlighted, completion: completion,
                         markedText: markedText)
    }

    @Test func aShownListTakesTheArrowsReturnOnAHighlightTabWithACompletionAndEsc() {
        let s = state(highlighted: "api", completion: "~/Prototypes/")
        #expect(s.action(.down) == .move(1))
        #expect(s.action(.up) == .move(-1))
        #expect(s.action(.enter) == .choose("api"))
        #expect(s.action(.tab) == .complete("~/Prototypes/"))
        #expect(s.action(.escape) == .close)
    }

    @Test func returnWithoutAHighlightAndTabWithNothingToCompleteGoOn() {
        let s = state()
        #expect(s.action(.enter) == .pass, "the sheet's primary takes Return")
        #expect(s.action(.tab) == .pass, "Tab moves to the next field")
    }

    @Test func aClosedListTakesOnlyDownAndOnlyOverAPath() {
        let s = state(open: false, highlighted: nil, completion: "~/Prototypes/")
        #expect(s.action(.down) == .open)
        #expect(s.action(.up) == .pass)
        #expect(s.action(.enter) == .pass)
        #expect(s.action(.tab) == .pass, "Tab completes only while the list shows")
        #expect(s.action(.escape) == .pass, "Esc is the sheet's Cancel")
        #expect(state(open: false, hasPath: false).action(.down) == .pass, "no path: the caret's ↓")
    }

    @Test func anOpenListWithNothingToDrawTakesNoKey() {
        let s = state(drawable: false, highlighted: nil, completion: "~/Prototypes/")
        for key in [PathListKey.down, .up, .enter, .tab, .escape] {
            #expect(s.action(key) == .pass, "\(key)")
        }
    }

    @Test func everyKeyIsTheInputMethodsWhileItComposes() {
        let s = state(highlighted: "api", completion: "~/Prototypes/", markedText: true)
        for key in [PathListKey.down, .up, .enter, .tab, .escape] {
            #expect(s.action(key) == .pass, "\(key)")
        }
        #expect(state(open: false, markedText: true).action(.down) == .pass)
    }

    @Test func onlyPlainKeysAreTheLists() {
        #expect(PathListKey(.tab, modifiers: []) == .tab)
        #expect(PathListKey(.downArrow, modifiers: .numericPad) == .down, "an arrow's own flag")
        #expect(PathListKey(.tab, modifiers: .shift) == nil, "⇧Tab goes back a field")
        #expect(PathListKey(.downArrow, modifiers: .command) == nil)
        #expect(PathListKey(.return, modifiers: .option) == nil)
        #expect(PathListKey("a", modifiers: []) == nil)
    }
}

@Suite("Folder list placement and size")
struct PathListPlacementTests {
    private let gap: CGFloat = 3

    @Test func underTheFieldWhenItFits() {
        let p = PathListPlacement(field: CGRect(x: 20, y: 100, width: 300, height: 22), container: CGSize(width: 600, height: 500),
                                  content: 200, gap: gap)
        #expect(!p.above)
        #expect(p.y == 125)
        #expect(p.height == 200)
    }

    @Test func aboveTheFieldWhenBelowIsTooSmallAndAboveIsLarger() {
        let p = PathListPlacement(field: CGRect(x: 20, y: 300, width: 300, height: 22), container: CGSize(width: 600, height: 380),
                                  content: 200, gap: gap)
        #expect(p.above)
        #expect(p.height == 200)
        #expect(p.y == 300 - gap - 200, "its bottom a gap above the field")
    }

    @Test func aboveAndShortenedWhenNeitherSideHoldsIt() {
        let p = PathListPlacement(field: CGRect(x: 0, y: 150, width: 300, height: 22), container: CGSize(width: 600, height: 230),
                                  content: 260, gap: gap)
        #expect(p.above)
        #expect(p.height == 150 - 2 * gap)
        #expect(p.y == gap)
    }

    @Test func belowAndShortenedWhenBelowIsTheLargerRoom() {
        let p = PathListPlacement(field: CGRect(x: 0, y: 40, width: 300, height: 22), container: CGSize(width: 600, height: 200),
                                  content: 260, gap: gap)
        #expect(!p.above)
        #expect(p.height == 200 - 62 - 2 * gap)
    }

    @MainActor @Test func tenRowsThenTheyScrollAndTheCheckboxAddsItsRow() {
        #expect(PathSuggestionsList.contentHeight(rows: 3, note: false, footer: false) == 78)
        #expect(PathSuggestionsList.contentHeight(rows: 10, note: false, footer: false) == 260)
        #expect(PathSuggestionsList.contentHeight(rows: 40, note: false, footer: false) == 260)
        #expect(PathSuggestionsList.contentHeight(rows: 40, note: false, footer: true) == 287, "260, a hairline, a row")
        #expect(PathSuggestionsList.contentHeight(rows: 0, note: true, footer: false) == 26, "loading or the permission note")
        #expect(PathSuggestionsList.contentHeight(rows: 0, note: false, footer: true) == 27, "hidden matches only: the checkbox")
    }

    @Test func hoverWaitsUntilThePointerMoves() {
        var m = PointerMotion(at: CGPoint(x: 10, y: 10))
        let seen = [m.saw(CGPoint(x: 10, y: 10)), m.saw(CGPoint(x: 10, y: 10)), m.saw(CGPoint(x: 11, y: 10)),
                    m.saw(CGPoint(x: 10, y: 10))]
        // A hover from the list appearing under the pointer; again; the first move; back where it was: still moved.
        #expect(seen == [false, false, true, true])
        var unknown = PointerMotion(at: nil)
        let first = unknown.saw(CGPoint(x: 10, y: 10))
        #expect(first, "no start known: a hover is a move")
    }
}

private func dir(_ name: String) -> FileEntry { FileEntry(name: name, kind: "dir", hidden: name.hasPrefix(".")) }

/// The keys against a real `PathSuggestions` over a far side that lists from a table.
@Suite("Folder list keys on the model") @MainActor
struct PathListModelKeysTests {
    final class Files: FilesAPI, @unchecked Sendable {
        let table: [String: Result<[FileEntry], FilesError>]
        init(_ table: [String: Result<[FileEntry], FilesError>]) { self.table = table }

        func fileTree(machineId: String, scope: FileScope) -> (any FileTreeHandle)? { nil }
        func filesResolve(machineId: String, link: String, workspaceId: String?, terminalId: String?,
                          conversationId: String?) async throws -> ResolvedFile { throw FilesError(code: "not_found") }
        func filesStat(machineId: String, scope: FileScope, path: String) async throws -> FileStat { throw FilesError(code: "not_found") }
        func filesRead(machineId: String, scope: FileScope, path: String, offset: UInt64, maxBytes: UInt64?,
                       revision: String?) async throws -> FileChunk { throw FilesError(code: "not_found") }
        func watchFile(machineId: String, scope: FileScope, path: String) -> (any FileWatchHandle)? { nil }
        func filesList(machineId: String, scope: FileScope, path: String, depth: UInt32?, cursor: String?) async throws -> FileDirPage {
            let entries = try (table[path] ?? .failure(FilesError(code: "not_found"))).get()
            return FileDirPage(root: FileRoot(scope: scope, dir: nil), dirs: [FileDir(path: path, entries: entries)])
        }
    }

    private let files = Files([
        "~/": .success([dir(".config"), dir("Documents"), dir("Prototypes"), FileEntry(name: "notes.txt", kind: "file")]),
        "~/locked/": .failure(FilesError(code: "permission_denied")),
        "~/dots/": .success([dir(".a"), dir(".b")]),
    ])

    /// A list of the form's machine, at `text`, once its directory has answered.
    private func listed(_ text: String) async throws -> PathSuggestions {
        let s = PathSuggestions(api: files, machineId: "m1", loadingDelay: .seconds(30))
        s.update(text: text, machineId: "m1")
        for _ in 0..<200 where s.status == .idle { try await Task.sleep(for: .milliseconds(5)) }
        return s
    }

    private func key(_ s: PathSuggestions, _ k: PathListKey, write: (String) -> Void = { _ in }) -> Bool {
        PathSuggestionsList.perform(PathListKeyState(s, markedText: false).action(k), on: s, write: write)
    }

    @Test func downOpensTheClosedListOnItsFirstRowAndReturnChoosesIt() async throws {
        let s = try await listed("~/")
        #expect(s.rows.map(\.name) == ["Documents", "Prototypes"])
        #expect(!PathSuggestionsList.shown(s), "a form opens with its list closed")
        #expect(key(s, .down))
        #expect(s.open && s.highlighted == "Documents")
        #expect(PathSuggestionsList.shown(s) && PathSuggestionsList.takesReturn(s), "the sheet's Esc and Return are the list's")
        #expect(key(s, .down))
        #expect(s.highlighted == "Prototypes")
        var written: [String] = []
        #expect(key(s, .enter) { written.append($0) })
        #expect(written == ["~/Prototypes/"])
    }

    @Test func tabCompletesTheTypedNameAndEscClosesTheList() async throws {
        let s = try await listed("~/Pro")
        s.open = true
        var written: [String] = []
        #expect(key(s, .tab) { written.append($0) })
        #expect(written == ["~/Prototypes/"])
        #expect(key(s, .escape))
        #expect(!s.open && !PathSuggestionsList.shown(s))
        #expect(!key(s, .escape), "the next Esc is the sheet's")
    }

    @Test func whatTheOpenListDraws() async throws {
        let locked = try await listed("~/locked/")
        locked.open = true
        #expect(locked.status == .failed("permission_denied") && PathSuggestionsList.drawable(locked), "the permission note")
        let hiddenOnly = try await listed("~/dots/")
        hiddenOnly.open = true
        #expect(hiddenOnly.rows.isEmpty && hiddenOnly.offersShowHidden && PathSuggestionsList.shown(hiddenOnly),
                "hidden folders only: the checkbox alone")
        #expect(PathSuggestionsList.contentHeight(hiddenOnly) == 27)
        let gone = try await listed("~/gone/")
        gone.open = true
        #expect(!PathSuggestionsList.drawable(gone) && !PathSuggestionsList.shown(gone), "not_found: no list; Esc cancels")
    }
}
#endif
