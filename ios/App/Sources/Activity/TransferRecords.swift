import Foundation
import SoulbeetCore

/// What became of a download that the server does not list any more.
enum TransferEnd: Equatable, Sendable {
    case running
    /// With the words for the list.
    case completed(String), failed(String)
    /// Taken off the list on another device, or not known to the server any more.
    case gone
}

/// The server's record of each download. The core reads it, too, but does not tell the state.
struct TransferRecords {
    let writer: ServerWriter

    @MainActor
    func end(of job: String) async throws -> TransferEnd {
        do {
            var record = try await read(job)
            // No source had it, and the search went on as another job.
            if let next = record.continuedBy { record = try await read(next) }
            switch record.state {
            case "done": return .completed("In library")
            case "cancelled": return .completed("Cancelled")
            case "failed": return .failed(problemText(record.failure?.problem ?? .downloadFailed))
            case "dismissed": return .gone
            default: return .running
            }
        } catch SignInError.notOffered {
            // Its record is deleted, or the server is too old to have any. Asking again would not help.
            return .gone
        }
    }

    @MainActor
    private func read(_ job: String) async throws -> Record {
        try await writer.post(Record.self, "api/downloads/diagnostics", ["job_id": job])
    }

    private struct Record: Decodable {
        let state: String
        let continuedBy: String?
        let failure: ServerFailure?
    }
}
