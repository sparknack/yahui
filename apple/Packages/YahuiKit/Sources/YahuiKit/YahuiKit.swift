// A thin layer over the generated YahuiFFI bindings: pull-based async
// sequences for the three event channels, Identifiable conformances and
// error helpers. No state, no buffering: see core/yahui-ffi (crate docs,
// "Events and back-pressure").

@_exported import YahuiFFI

// MARK: - Identifiable

extension Machine: Identifiable {}
extension Runtime: Identifiable {}
extension Workspace: Identifiable {}
extension Tab: Identifiable {}
extension Pane: Identifiable {}
extension Terminal: Identifiable {}

extension HubStatus: Identifiable {
    public var id: UInt32 { index }
}

extension ViewMember: Identifiable {
    public var id: String { terminalId }
}

extension Catalog: Identifiable {
    public var id: String { machineId }
}

extension SidebarNode: Identifiable {}

// MARK: - Errors

extension FfiError {
    /// The protocol's business error code (`forbidden`, `target_stale`,
    /// `target_gone`, …) of a refusal or a closed view.
    public var code: String? {
        switch self {
        case let .Refused(code, _, _): return code
        case let .ViewClosed(code, _): return code
        default: return nil
        }
    }
}

// MARK: - Event sequences
//
// Each `next()` is one pull across the boundary; nothing is buffered here, so
// a consumer that stops iterating leaves events in the Rust-side bounded
// queues (see the crate docs). Cancelling the iterating task closes the
// source: the pending Rust call cannot be cancelled otherwise.

/// Client-wide events (hubs, machines, routes, discovery).
public struct ClientEventSequence: AsyncSequence, Sendable {
    public typealias Element = ClientEvent
    let source: ClientEvents

    public struct AsyncIterator: AsyncIteratorProtocol {
        let source: ClientEvents
        public mutating func next() async -> ClientEvent? {
            let source = self.source
            return await withTaskCancellationHandler {
                await source.next()
            } onCancel: {
                source.close()
            }
        }
    }

    public func makeAsyncIterator() -> AsyncIterator { AsyncIterator(source: source) }
}

/// Catalog changes, coalesced per machine; read the catalog after each batch.
public struct CatalogChangeSequence: AsyncSequence, Sendable {
    public typealias Element = [CatalogChange]
    let source: CatalogEvents

    public struct AsyncIterator: AsyncIteratorProtocol {
        let source: CatalogEvents
        public mutating func next() async -> [CatalogChange]? {
            let source = self.source
            return await withTaskCancellationHandler {
                await source.next()
            } onCancel: {
                source.close()
            }
        }
    }

    public func makeAsyncIterator() -> AsyncIterator { AsyncIterator(source: source) }
}

/// A view's events in batches, `closed` last. The view reopens itself after
/// recoverable losses (a `reset` with `reopened: true` and a repaint follow);
/// `closed` means a final end. Cancelling the iterating task closes the view
/// (views end when their UI goes away).
public struct ViewEventSequence: AsyncSequence, Sendable {
    public typealias Element = [ViewEvent]
    let view: TerminalView

    public struct AsyncIterator: AsyncIteratorProtocol {
        let view: TerminalView
        public mutating func next() async -> [ViewEvent]? {
            let view = self.view
            return await withTaskCancellationHandler {
                await view.nextEvents()
            } onCancel: {
                Task { try? await view.close() }
            }
        }
    }

    public func makeAsyncIterator() -> AsyncIterator { AsyncIterator(view: view) }
}

extension YahuiClient {
    /// Client-wide events from now on.
    public func eventSequence() -> ClientEventSequence {
        ClientEventSequence(source: events())
    }

    /// Catalog changes from now on.
    public func catalogChangeSequence() -> CatalogChangeSequence {
        CatalogChangeSequence(source: catalogEvents())
    }
}

extension TerminalView {
    /// This view's events (take them from one consumer only).
    public var eventSequence: ViewEventSequence { ViewEventSequence(view: self) }
}
