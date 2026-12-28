import Testing

@testable import Soulbeet

struct ListStateTests {
    @Test(arguments: [SyncService.Status.idle, .syncing])
    func theFirstSyncIsStillToCome(status: SyncService.Status) {
        #expect(ListState.of(isEmpty: true, hasSynced: false, status: status) == .syncing)
    }

    @Test(arguments: [SyncService.Status.offline, .failed("x")])
    func nothingArrivedYet(status: SyncService.Status) {
        #expect(ListState.of(isEmpty: true, hasSynced: false, status: status) == .offline)
    }

    @Test(arguments: [SyncService.Status.idle, .syncing, .offline, .failed("x")])
    func afterASyncEmptyMeansEmpty(status: SyncService.Status) {
        #expect(ListState.of(isEmpty: true, hasSynced: true, status: status) == .empty)
        #expect(ListState.of(isEmpty: false, hasSynced: false, status: status) == .ready)
    }
}
