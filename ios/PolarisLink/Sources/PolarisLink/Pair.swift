import Foundation

/// Pairs this device with the computer that made the link. Takes until somebody there answers. When
/// the task that waits for it is cancelled, the computer stops asking.
public func pair(keyBytes: Data, name: String, link: String, waiting: Waiting) async throws -> Paired {
    let pairing = try Pairing(keyBytes: keyBytes, name: name, link: link, waiting: waiting)
    return try await withTaskCancellationHandler {
        try await pairing.done()
    } onCancel: {
        pairing.stop()
    }
}
