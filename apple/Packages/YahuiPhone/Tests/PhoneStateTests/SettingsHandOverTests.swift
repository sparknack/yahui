import Testing
@testable import PhoneState

// Settings up while the iPhone's screens and the window change places: the same page on both.

@Suite struct SettingsHandOverTests {
    enum Page: Equatable { case machines, appearance, terminal, about }
    static let own: [Page] = [.machines, .appearance]

    /// The page pushed on the iPhone is the page the window opens on.
    @Test func thePushedPageIsTheWindowsChosenPage() {
        #expect(SettingsHandOver.chosen(pushed: [Page.appearance], chosen: .machines, first: .machines) == .appearance)
    }

    /// The iPhone's list of every section: the window keeps the page it chose last, or opens on the first.
    @Test func theListKeepsTheWindowsLastPage() {
        #expect(SettingsHandOver.chosen(pushed: [], chosen: Page.terminal, first: .machines) == .terminal)
        #expect(SettingsHandOver.chosen(pushed: [], chosen: nil, first: Page.machines) == .machines)
    }

    /// A page the iPhone has a page for is pushed; a page that is a section of its list shows the list.
    @Test func theChosenPageIsPushedWhereTheiPhoneHasIt() {
        #expect(SettingsHandOver.pushed(chosen: Page.appearance, pushed: [], ownPages: Self.own) == [.appearance])
        #expect(SettingsHandOver.pushed(chosen: Page.terminal, pushed: [.machines], ownPages: Self.own) == [])
        #expect(SettingsHandOver.pushed(chosen: nil, pushed: [.machines], ownPages: Self.own) == [])
    }

    /// There and back again changes nothing.
    @Test func thereAndBackKeepsThePage() {
        let page = SettingsHandOver.chosen(pushed: [Page.machines], chosen: .about, first: .machines)
        #expect(SettingsHandOver.pushed(chosen: page, pushed: [.machines], ownPages: Self.own) == [.machines])
    }
}
