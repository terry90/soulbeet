import SoulbeetCore
import Testing

@testable import Soulbeet

struct WaitingChangesTests {
    private func row(_ seq: Int64, _ kind: String, _ payload: String = "{}", failed: Bool = false) -> FfiOutboxRow {
        FfiOutboxRow(
            seq: seq, idempotencyKey: "", kind: kind, songId: "s\(seq)", payloadJson: payload, createdAt: 0, attempts: 1,
            lastError: "https://example.com/?token=secret", nextRetryAt: 0, deadLetter: failed)
    }

    @Test(arguments: [
        ("star", #"{"kind":"star","song_id":"a","starred":true}"#, "Favorite"),
        ("star", #"{"kind":"star","song_id":"a","starred":false}"#, "Remove from Favorites"),
        ("rate", #"{"kind":"rate","song_id":"a","rating":4}"#, "Rate 4 stars"),
        ("rate", #"{"kind":"rate","song_id":"a","rating":1}"#, "Rate 1 star"),
        ("rate", #"{"kind":"rate","song_id":"a","rating":0}"#, "Remove rating"),
        ("keep", "{}", "Keep"), ("drop", "{}", "Drop"), ("scrobble", "{}", "Count a play"),
        ("star", "damaged", "Change"), ("something new", "{}", "Change"),
    ])
    func saysWhatEachChangeDoes(kind: String, payload: String, text: String) {
        #expect(waitingChanges(pending: [row(1, kind, payload)], failed: []).map(\.text) == [text])
    }

    @Test func failedOnesComeFirst() {
        let all = waitingChanges(
            pending: [row(1, "keep"), row(2, "refused")], failed: [row(3, "drop", failed: true)])
        #expect(all.map(\.id) == [3, 1] && all.map(\.hasFailed) == [true, false] && all.map(\.songID) == ["s3", "s1"])
    }
}
