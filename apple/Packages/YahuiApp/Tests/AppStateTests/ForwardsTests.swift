import Foundation
import Testing
@testable import AppState

/// Localhost links through a forward: the toast says which
/// port, a moved port is made plain, a refusal opens nothing; attachment
/// limits are checked before an upload.
@MainActor @Suite struct ForwardsTests {
    final class FakeForwards: ForwardAPI, @unchecked Sendable {
        var result: Result<LinkOpen, FilesError> = .success(.asIs("x"))
        var stopped: [String] = []
        func linkPlan(url: String, machineIsLocal: Bool) -> LinkPlan {
            let fwd = !machineIsLocal && url.contains("localhost")
            return LinkPlan(forward: fwd, remotePort: fwd ? 3000 : nil, url: url)
        }
        func linkRewrite(url: String, localPort: UInt16) -> String? { nil }
        func openLink(machineId: String, url: String, machineIsLocal: Bool) async throws -> LinkOpen { try result.get() }
        func forwardOpen(machineId: String, remotePort: UInt16) async throws -> ForwardInfo { throw FilesError(code: "x") }
        func forwardList() -> [ForwardInfo] { [] }
        func forwardStop(id: String) -> Bool { stopped.append(id); return true }
        func forwardEvents() -> (any ForwardFeedHandle)? { nil }
    }

    func store(_ api: FakeForwards) -> (AppModel, ForwardStore) {
        let model = AppModel(storage: MemoryStorage())
        model.forwards.apiOverride = api
        return (model, model.forwards)
    }

    @Test func forwardedOpensTheRewrittenURLAndSaysWhichPort() async {
        let api = FakeForwards()
        let (model, s) = store(api)
        #expect(s.plan("http://localhost:3000/a", machineId: "box") != nil)
        #expect(s.plan("https://example.com", machineId: "box") == nil)
        let f = ForwardInfo(id: "f1", machineId: "box", remotePort: 3000, localPort: 3001, localUrl: "http://localhost:3001", state: .active)
        api.result = .success(.forwarded("http://localhost:3001/a", f))
        let u = await s.open("http://localhost:3000/a", machineId: "box")
        #expect(u == "http://localhost:3001/a")
        #expect(s.forwards.map(\.id) == ["f1"])
        #expect(s.forward(machineId: "box", remotePort: 3000)?.localPort == 3001)
        let toast = model.commands.toasts.toasts.last?.message ?? ""
        #expect(toast.contains("→ localhost:3001") && toast.contains("3000 is in use here"), "\(toast)")
        s.stop("f1")
        #expect(api.stopped == ["f1"] && s.forwards.isEmpty)
    }

    @Test func refusedOpensNothingAndSaysNothingListens() async {
        let api = FakeForwards()
        let (model, s) = store(api)
        api.result = .failure(FilesError(code: "connection_refused"))
        let u = await s.open("http://localhost:3000/", machineId: "box")
        #expect(u == nil)
        let toast = model.commands.toasts.toasts.last
        #expect(toast?.isError == true)
        #expect(toast?.message.hasPrefix("Nothing is listening on") == true, "\(toast?.message ?? "")")
        #expect(ForwardStore.reasonText("forbidden", machine: "box", port: 3000).contains("can only view"))
    }

    @Test func attachmentLimitsInWords() {
        let p = AttachmentPolicy(maxBytes: 20 * 1024 * 1024, maxCount: 10)
        #expect(AttachmentLimits.refusal(size: 1000, count: 0, policy: p) == nil)
        #expect(AttachmentLimits.refusal(size: 21 * 1024 * 1024, count: 0, policy: p)?.contains("too large") == true)
        #expect(AttachmentLimits.refusal(size: 10, count: 10, policy: p)?.contains("At most 10") == true)
        #expect(AttachmentLimits.text("store_full").contains("full"))
    }
}
