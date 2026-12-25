import Foundation

/// Settings handed from one layout to the other while it is up (the iPhone's
/// sheet with its pushed pages; the window's cover with a chosen page beside
/// the list of pages): the same page on both, as far as each has it.
public enum SettingsHandOver {
    /// The window's chosen page for an iPhone sheet with `pushed` on its stack: the page pushed first; with
    /// none pushed (the list of every section) the page the window chose last, else `first`.
    public static func chosen<Page: Equatable>(pushed: [Page], chosen: Page?, first: Page) -> Page {
        pushed.first ?? chosen ?? first
    }

    /// The iPhone's stack for a window on `chosen`: that page pushed when it is one the iPhone has a page of its
    /// own for (`ownPages`; the others are sections of its list), else the list. A stack already on that page is
    /// kept as it is, with what is pushed over it.
    public static func pushed<Page: Equatable>(chosen: Page?, pushed: [Page], ownPages: [Page]) -> [Page] {
        guard let chosen, ownPages.contains(chosen) else { return [] }
        return pushed.first == chosen ? pushed : [chosen]
    }
}
