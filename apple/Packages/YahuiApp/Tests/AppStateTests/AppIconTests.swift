import Foundation
import Testing
@testable import AppState

/// The app icon (three designs, default 光标 y): the preference, its
/// default, the names shown and the iPhone's alternate icon names.
@MainActor @Suite struct AppIconTests {
    @Test func cursorByDefaultAndKept() {
        let storage = MemoryStorage()
        let p = AppIconPreference(storage: storage)
        #expect(p.value == .cursor)
        p.value = .bi
        #expect(AppIconPreference(storage: storage).value == .bi, "the choice survives a relaunch")
        #expect(AppModel(storage: storage).appIcon.value == .bi)
    }

    @Test func namesFilesAndAlternates() {
        #expect(AppIconChoice.allCases.map(\.title) == ["雅 Y", "光标 y", "璧"])
        #expect(AppIconChoice.cursor.fileStem == "yahui-cursor")
        #expect(AppIconChoice.cursor.alternateIconName == nil, "Cursor is the primary icon")
        #expect(AppIconChoice.monogram.alternateIconName == "AppIcon-monogram")
        #expect(AppIconChoice(alternateIconName: "AppIcon-bi") == .bi)
        #expect(AppIconChoice(alternateIconName: nil) == .cursor)
    }
}
