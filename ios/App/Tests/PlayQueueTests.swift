import Foundation
import Testing

@testable import Soulbeet

struct PlayQueueTests {
    private func queue(_ ids: [String], at index: Int = 0, shuffled: Bool = false) -> PlayQueue {
        var queue = PlayQueue()
        queue.start(ids, at: index, shuffled: shuffled)
        return queue
    }

    private func ids(_ queue: PlayQueue) -> [String] { queue.entries.map(\.songID) }

    @Test func startsAtTheTappedSong() {
        let queue = queue(["a", "b", "c"], at: 1)
        #expect(queue.current?.songID == "b" && ids(queue) == ["a", "b", "c"])
        #expect(queue.next(isAutomatic: true)?.songID == "c")
    }

    @Test func anEmptyListIsAnEmptyQueue() {
        let queue = queue([])
        #expect(queue.current == nil && queue.next(isAutomatic: true) == nil)
    }

    @Test func shufflePutsTheCurrentSongFirstAndRestoresTheOrder() {
        let all = (0..<50).map(String.init)
        var queue = queue(all, at: 20)
        let playing = queue.current
        queue.setShuffled(true)
        #expect(queue.current == playing && queue.currentIndex == 0)
        #expect(Set(ids(queue)) == Set(all) && ids(queue) != all)
        queue.append(["new"])
        queue.setShuffled(false)
        #expect(ids(queue) == all + ["new"] && queue.current == playing)
    }

    @Test func startingShuffledBeginsAnywhere() {
        let all = (0..<50).map(String.init)
        let firsts = (0..<20).map { _ in queue(all, shuffled: true).current?.songID }
        #expect(Set(firsts).count > 1)
    }

    @Test(arguments: [false, true])
    func playNextGoesDirectlyAfterTheCurrentSong(shuffled: Bool) {
        var queue = queue(["a", "b", "c"])
        queue.setShuffled(shuffled)
        queue.playNext(["x", "y"])
        #expect(Array(ids(queue)[0...2]) == ["a", "x", "y"])
        queue.setShuffled(false)
        #expect(ids(queue) == ["a", "x", "y", "b", "c"])
    }

    // MARK: Added songs

    @Test(arguments: [false, true])
    func addedSongsPlayNextInTheirOrder(shuffled: Bool) {
        var queue = queue(["a", "b", "c"])
        queue.setShuffled(shuffled)
        queue.addToQueue(["x"])
        queue.addToQueue(["y", "z"])
        #expect(Array(ids(queue)[0...3]) == ["a", "x", "y", "z"] && ids(queue).count == 6)
        queue.playNext(["first"])
        queue.addToQueue(["last"])
        #expect(Array(ids(queue)[0...5]) == ["a", "first", "x", "y", "z", "last"])
        queue.setShuffled(false)
        #expect(ids(queue) == ["a", "first", "x", "y", "z", "last", "b", "c"])
    }

    @Test func whatPlayedAlreadyNoLongerCounts() {
        var queue = queue(["a", "b", "c"])
        queue.addToQueue(["x", "y"])
        _ = queue.advance(isAutomatic: true)
        queue.addToQueue(["z"])
        #expect(ids(queue) == ["a", "x", "y", "z", "b", "c"])
        queue.jump(to: queue.entries[4].id)
        queue.addToQueue(["new"])
        #expect(ids(queue) == ["a", "x", "y", "z", "b", "new", "c"])
        queue.start(["a", "b"], at: 0, shuffled: false)
        queue.addToQueue(["x"])
        #expect(ids(queue) == ["a", "x", "b"])
    }

    @Test func shufflingKeepsAddedSongsNext() {
        let all = (0..<50).map(String.init)
        var queue = queue(all)
        queue.addToQueue(["x", "y"])
        queue.setShuffled(true)
        #expect(Array(ids(queue)[0...2]) == ["0", "x", "y"])
        // Another song plays when the order comes back.
        queue.jump(to: queue.entries[3].id)
        queue.addToQueue(["v", "w"])
        queue.setShuffled(false)
        let place = queue.currentIndex ?? 0
        #expect(Array(ids(queue)[(place + 1)...(place + 2)]) == ["v", "w"])
        #expect(ids(queue).filter { Int($0) != nil } == all && ids(queue).count == 54)
    }

    /// In front of the playlist, b and c, stand x, y and z.
    @Test(arguments: [
        (from: 1, to: 4, then: ["a", "y", "z", "x", "new", "b", "c"]), (from: 5, to: 2, then: ["a", "x", "c", "y", "z", "new", "b"]),
        (from: 3, to: 6, then: ["a", "x", "y", "new", "b", "c", "z"]), (from: 5, to: 4, then: ["a", "x", "y", "z", "new", "c", "b"]),
    ])
    func movedSongsKeepTheOthersInOrder(from: Int, to: Int, then: [String]) {
        var queue = queue(["a", "b", "c"])
        queue.addToQueue(["x", "y", "z"])
        queue.move(fromOffsets: [from], toOffset: to)
        queue.addToQueue(["new"])
        #expect(ids(queue) == then)
    }

    @Test func removedSongsLeaveTheOthersInOrder() {
        var queue = queue(["a", "b"])
        queue.addToQueue(["x", "y", "z"])
        queue.remove(queue.entries[3].id)
        queue.keepOnly(["a", "b", "y"])
        queue.addToQueue(["new"])
        #expect(ids(queue) == ["a", "y", "new", "b"])
    }

    @Test func addedSongsStandBeforeEndless() {
        var queue = endless(at: 2)
        queue.addToQueue(["d"])
        queue.addToQueue(["e"])
        #expect(ids(queue) == ["a", "b", "c", "d", "e", "x", "y"] && marked(queue) == ["x", "y"])
        var empty = PlayQueue()
        empty.addToQueue(["a"])
        empty.addToQueue(["b"])
        empty.addToQueue(["c"])
        #expect(ids(empty) == ["a", "b", "c"] && empty.currentIndex == 0)
    }

    @Test(arguments: [false, true])
    func addedSongsSurviveARestart(shuffled: Bool) throws {
        var queue = queue(["a", "b", "c"], at: 1)
        queue.setShuffled(shuffled)
        queue.addToQueue(["x", "y", "z"])
        let saved = queue.saved
        var back = try #require(
            PlayQueue.restored(
                songIDs: saved.songIDs, currentIndex: saved.currentIndex, shuffleOrder: saved.shuffleOrder, added: queue.addedCount,
                keeping: ["a", "b", "c", "x", "z"])).queue
        back.addToQueue(["new"])
        let place = back.currentIndex ?? 0
        #expect(Array(ids(back)[place...(place + 3)]) == ["b", "x", "z", "new"])
    }

    @Test func earlierIsTheLatestFirst() {
        #expect(queue(["a", "b", "c", "d"], at: 2).earlier.map(\.songID) == ["b", "a"])
        #expect(queue(["a", "b"]).earlier.isEmpty && PlayQueue().earlier.isEmpty)
    }

    // MARK: Songs that cannot play

    private let onlyAAndD = { (id: String) in ["a", "d"].contains(id) }

    @Test func passesOverSongsThatCannotPlay() {
        var queue = queue(["a", "b", "c", "d", "e"])
        #expect(queue.next(isAutomatic: true, where: onlyAAndD)?.songID == "d")
        #expect(queue.advance(isAutomatic: false, where: onlyAAndD)?.songID == "d")
        #expect(queue.next(isAutomatic: true, where: onlyAAndD) == nil)
        #expect(queue.goBack(where: onlyAAndD)?.songID == "a" && queue.goBack(where: onlyAAndD) == nil)
        #expect(ids(queue) == ["a", "b", "c", "d", "e"])
    }

    @Test func passesOverThemAroundTheEnd() {
        var queue = queue(["b", "a", "c", "d", "e"], at: 3)
        queue.repeatMode = .all
        #expect(queue.next(isAutomatic: true, where: onlyAAndD)?.songID == "a")
        #expect(queue.advance(isAutomatic: true, where: onlyAAndD)?.songID == "a")
        #expect(queue.goBack(where: onlyAAndD)?.songID == "d")
        #expect(queue.next(isAutomatic: true, where: { _ in false }) == nil)
    }

    @Test func repeatingOneSongStaysOnIt() {
        var queue = queue(["a", "b"], at: 1)
        queue.repeatMode = .one
        #expect(queue.next(isAutomatic: true, where: onlyAAndD)?.songID == "b")
        #expect(queue.next(isAutomatic: false, where: onlyAAndD)?.songID == "a")
    }

    @Test func aShuffledStartBeginsWithASongThatCanPlay() {
        for _ in 0..<30 {
            var queue = PlayQueue()
            queue.start(["a", "b", "c", "d", "e"], at: 0, shuffled: true, where: onlyAAndD)
            #expect(onlyAAndD(queue.current?.songID ?? "") && queue.entries.count == 5)
        }
    }

    @Test func addingToAnEmptyQueueMakesTheFirstSongCurrent() {
        var queue = PlayQueue()
        queue.append(["a", "b"])
        #expect(queue.current?.songID == "a")
        var other = PlayQueue()
        other.playNext(["a"])
        #expect(other.current?.songID == "a")
    }

    @Test func theEndDependsOnRepeat() {
        var queue = queue(["a", "b"], at: 1)
        #expect(queue.next(isAutomatic: true) == nil && queue.next(isAutomatic: false) == nil)
        queue.repeatMode = .all
        #expect(queue.next(isAutomatic: true)?.songID == "a" && queue.next(isAutomatic: false)?.songID == "a")
        queue.repeatMode = .one
        #expect(queue.next(isAutomatic: true)?.songID == "b" && queue.next(isAutomatic: false)?.songID == "a")
    }

    @Test func movesOnAndBack() {
        var queue = queue(["a", "b", "c"])
        let songs = [queue.advance(isAutomatic: true), queue.advance(isAutomatic: false), queue.goBack(), queue.goBack()]
        #expect(songs.map { $0?.songID } == ["b", "c", "b", "a"])
        let before = queue.goBack()
        #expect(before == nil && queue.current?.songID == "a")
    }

    @Test func advancingPastTheEndStaysOnTheLastSong() {
        var queue = queue(["a"])
        let next = queue.advance(isAutomatic: true)
        #expect(next == nil && queue.current?.songID == "a")
    }

    @Test func removesOneOfTwoEqualSongs() {
        var queue = queue(["a", "b", "a"])
        queue.remove(queue.entries[2].id)
        #expect(ids(queue) == ["a", "b"] && queue.current?.songID == "a")
        queue.setShuffled(true)
        queue.setShuffled(false)
        #expect(ids(queue) == ["a", "b"])
    }

    @Test func removingTheCurrentSongMovesOn() {
        var queue = queue(["a", "b", "c"], at: 1)
        queue.remove(queue.entries[1].id)
        #expect(queue.current?.songID == "c")
        queue.remove(queue.entries[1].id)
        #expect(queue.current?.songID == "a")
        queue.remove(queue.entries[0].id)
        #expect(queue.current == nil && queue.entries.isEmpty)
    }

    @Test func removingAnEarlierSongKeepsTheCurrentOne() {
        var queue = queue(["a", "b", "c"], at: 2)
        queue.remove(queue.entries[0].id)
        #expect(queue.current?.songID == "c")
    }

    @Test func movingSongsKeepsTheCurrentOne() {
        var queue = queue(["a", "b", "c", "d"], at: 1)
        queue.move(fromOffsets: [3], toOffset: 0)
        #expect(ids(queue) == ["d", "a", "b", "c"] && queue.current?.songID == "b")
        // The new order is the one to return to.
        queue.setShuffled(true)
        queue.setShuffled(false)
        #expect(ids(queue) == ["d", "a", "b", "c"])
    }

    @Test func movingWhileShuffledLeavesTheOriginalOrder() {
        var queue = queue(["a", "b", "c", "d"])
        queue.setShuffled(true)
        queue.move(fromOffsets: [3], toOffset: 1)
        queue.setShuffled(false)
        #expect(ids(queue) == ["a", "b", "c", "d"])
    }

    @Test func jumpsToASong() {
        var queue = queue(["a", "b", "c"])
        queue.jump(to: queue.entries[2].id)
        #expect(queue.current?.songID == "c")
        queue.jump(to: UUID())
        #expect(queue.current?.songID == "c")
    }

    @Test func keepsTheCurrentSongEvenWhenItIsGone() {
        var queue = queue(["a", "b", "c", "b"], at: 1)
        queue.keepOnly(["c"])
        #expect(ids(queue) == ["b", "c"] && queue.current?.songID == "b")
    }

    /// Other devices send the order before shuffling, so every other song can still come.
    @Test func arrivingShuffledPlaysEveryOtherSong() {
        var queue = PlayQueue(arriving: ["c", "a", "b"], at: 1, shuffled: true, repeatMode: .all)
        #expect(ids(queue).first == "a" && Set(ids(queue)) == ["a", "b", "c"])
        #expect(queue.isShuffled && queue.current?.songID == "a" && queue.repeatMode == .all)
        queue.setShuffled(false)
        #expect(ids(queue) == ["c", "a", "b"] && queue.current?.songID == "a")
    }

    @Test func arrivingOutsideTheQueueStaysInside() {
        #expect(PlayQueue(arriving: ["a", "b"], at: 9, shuffled: false, repeatMode: .off).current?.songID == "b")
        #expect(PlayQueue(arriving: [], at: 3, shuffled: true, repeatMode: .off).current == nil)
    }

    @Test func replacingWhatFollowsKeepsTheSong() {
        var queue = queue(["a", "b", "c", "d"], at: 1)
        let playing = queue.current
        queue.replaceUpcoming(["x", "y"])
        #expect(ids(queue) == ["a", "b", "x", "y"] && queue.current == playing)
        queue.setShuffled(true)
        queue.replaceUpcoming(["z"])
        #expect(ids(queue) == ["b", "z"] && queue.current == playing)
        queue.setShuffled(false)
        #expect(ids(queue) == ["b", "z"] && queue.current == playing)
    }

    @Test func tellsWhatFollows() {
        func following(_ mode: PlayQueue.RepeatMode, at index: Int = 1, _ most: Int = 5, hidden: Set<String> = []) -> [Int] {
            var queue = PlayQueue()
            queue.start(["a", "b", "c", "d"], at: index, shuffled: false)
            queue.repeatMode = mode
            let found = queue.following(most) { !hidden.contains($0) }
            #expect(found.allSatisfy { queue.entries[$0.index] == $0.entry })
            #expect(found.first?.entry == queue.next(isAutomatic: true) { !hidden.contains($0) })
            return found.map(\.index)
        }
        #expect(following(.off) == [2, 3] && following(.off, 1) == [2] && following(.off, at: 3).isEmpty)
        #expect(following(.all) == [2, 3, 0, 1, 2] && following(.all, at: 3, 2) == [0, 1])
        #expect(following(.one) == [1, 1, 1, 1, 1])
        #expect(following(.off, hidden: ["c"]) == [3] && following(.all, hidden: ["c", "a"]) == [3, 1, 3, 1, 3])
        #expect(following(.all, hidden: ["a", "b", "c", "d"]).isEmpty && PlayQueue().following(3).isEmpty)
    }

    // MARK: Endless

    /// a, b and c, and x and y from Endless.
    private func endless(at index: Int = 0, shuffled: Bool = false) -> PlayQueue {
        var queue = queue(["a", "b", "c"], at: index)
        queue.setShuffled(shuffled)
        queue.appendEndless([("x", "Same genre"), ("y", "Same artist")])
        return queue
    }

    private func marked(_ queue: PlayQueue) -> [String] { queue.entries.filter { queue.isEndless($0.id) }.map(\.songID) }

    @Test func ownSongsStandBeforeEndless() {
        var queue = endless()
        #expect(ids(queue) == ["a", "b", "c", "x", "y"] && marked(queue) == ["x", "y"])
        #expect(queue.reasons[queue.entries[3].id] == "Same genre")
        queue.append(["d"])
        queue.playNext(["n"])
        #expect(ids(queue) == ["a", "n", "b", "c", "d", "x", "y"] && marked(queue) == ["x", "y"])
        // Songs that played already stay where they are.
        queue.jump(to: queue.entries[5].id)
        queue.append(["e"])
        #expect(ids(queue) == ["a", "n", "b", "c", "d", "x", "e", "y"])
    }

    @Test func addingWhileShuffledKeepsEndlessLastInBothOrders() {
        var queue = endless(shuffled: true)
        queue.append(["d"])
        #expect(ids(queue).suffix(3) == ["d", "x", "y"])
        queue.setShuffled(false)
        #expect(ids(queue) == ["a", "b", "c", "d", "x", "y"])
    }

    @Test func shuffleLeavesEndlessBehind() {
        for _ in 0..<20 {
            var queue = endless(at: 1)
            queue.setShuffled(true)
            #expect(ids(queue)[0] == "b" && Set(ids(queue)[1...2]) == ["a", "c"] && ids(queue).suffix(2) == ["x", "y"])
        }
        // What Endless played already is not mixed in again.
        var queue = endless()
        queue.jump(to: queue.entries[4].id)
        queue.setShuffled(true)
        #expect(ids(queue)[0] == "x" && queue.current?.songID == "y" && queue.earlier.map(\.songID) == ["x"])
        #expect(Set(ids(queue).suffix(3)) == ["a", "b", "c"])
    }

    @Test func aSongMovedAmongOwnOnesIsMine() {
        var queue = endless()
        queue.move(fromOffsets: [4], toOffset: 2, claims: true)
        #expect(ids(queue) == ["a", "b", "y", "c", "x"] && marked(queue) == ["x"])
        // To the very end of the own songs.
        queue.move(fromOffsets: [4], toOffset: 4, claims: true)
        #expect(marked(queue).isEmpty)
    }

    @Test func aClaimedSongStaysMineAfterShuffling() {
        var queue = endless(shuffled: true)
        queue.move(fromOffsets: [4], toOffset: 1, claims: true)
        queue.setShuffled(false)
        #expect(ids(queue) == ["a", "b", "c", "y", "x"] && marked(queue) == ["x"])
    }

    @Test func ownSongsDoNotGetBehindEndless() {
        var queue = endless()
        queue.move(fromOffsets: [1], toOffset: 5)
        #expect(ids(queue) == ["a", "c", "b", "x", "y"] && marked(queue) == ["x", "y"])
        queue.move(fromOffsets: [3], toOffset: 5)
        #expect(ids(queue) == ["a", "c", "b", "y", "x"])
    }

    @Test func removingEndlessKeepsWhatPlayed() {
        var queue = endless()
        queue.jump(to: queue.entries[3].id)
        queue.removeEndless()
        #expect(ids(queue) == ["a", "b", "c", "x"] && queue.current?.songID == "x" && marked(queue) == ["x"])
        queue.setShuffled(true)
        #expect(ids(queue).count == 4)
        queue.start(["a"], at: 0, shuffled: false)
        #expect(queue.reasons.isEmpty)
    }

    @Test(arguments: [false, true])
    func endlessSurvivesARestart(shuffled: Bool) throws {
        let queue = endless(at: 1, shuffled: shuffled)
        let saved = queue.saved
        #expect(saved.songIDs == ["a", "b", "c", "x", "y"] && saved.endless == [3, 4])
        let back = try #require(
            PlayQueue.restored(
                songIDs: saved.songIDs, currentIndex: saved.currentIndex, shuffleOrder: saved.shuffleOrder, endless: saved.endless,
                keeping: ["a", "b", "c", "y"]))
        #expect(marked(back.queue) == ["y"] && ids(back.queue).last == "y" && back.queue.current?.songID == "b")
    }

    /// The row of Endless stands between two own songs and two added ones.
    @Test(arguments: [
        (from: 0, to: 2, source: 0, target: 2, claims: true), (from: 3, to: 1, source: 2, target: 1, claims: true),
        (from: 4, to: 2, source: 3, target: 2, claims: true), (from: 4, to: 3, source: 3, target: 2, claims: false),
        (from: 0, to: 5, source: 0, target: 4, claims: false),
    ])
    func rowsKnowWhereASongMoves(from: Int, to: Int, source: Int, target: Int, claims: Bool) {
        var queue = PlayQueue(arriving: ["p", "a", "b"], at: 0, shuffled: false, repeatMode: .off)
        queue.appendEndless([("x", ""), ("y", "")])
        let rows = UpcomingRows(Array(queue.entries.dropFirst()), in: queue, hasEndless: true)
        let move = rows.move(from: [from], to: to)
        #expect(rows.all.count == 5 && move.source == [source] && move.target == target && move.claims == claims)
    }
}
