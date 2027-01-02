import AVFoundation
import SoulbeetCore
import SwiftUI
import Testing

@testable import Soulbeet

/// The whole app with stand-in music, in a window of its own.
@MainActor
final class Stage {
    let core = FakeCore()
    let engine = FakeEngine()
    let speaker = FakeCastChannel()
    let outputs = FakeOutputs()
    let phone = FakePhoneVolume()
    let silence = FakeSilence()
    let clipOutput = FakeClipOutput()
    let services: AppServices
    let account: Account
    private let folder = URL.temporaryDirectory.appending(path: "Stage-\(UUID().uuidString)")
    private(set) var window: UIWindow?
    let alerts = FakeAlerts()
    let places = FakePlaces()

    init(
        look: Look = .glass, pages: [String: String] = [:], refusals: [String: StubServer.Reply] = [:],
        noticeTime: Duration = .seconds(4), deleteUndoTime: Duration = .seconds(5),
        prepare: (inout FakeCore.Answers) -> Void = { _ in }
    ) async throws {
        try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        var answers = core.answers
        try Self.addMusic(to: &answers, covers: folder)
        prepare(&answers)
        core.answers = answers
        let store = SessionStore(service: folder.lastPathComponent, mark: folder.appending(path: "installed"))
        _ = try store.load()
        let server = try #require(URL(string: "https://example.com"))
        account = Account(server: server, userID: "u1", username: "alice")
        try store.save(SavedSession(account: account, token: "old", renewedAt: .now, isLeaving: false))
        let settings = AppSettings()
        settings.lookChoice = look
        let website = StubServer { refusals[$0.url.path()] ?? .init(body: pages[$0.url.path()] ?? "<html></html>") }
        services = AppServices(
            session: SessionService(
                store: store, cores: FakeCores(core),
                client: { _ in SignInClient(server: website.url, configuration: StubServer.configuration) },
                stepLimit: .milliseconds(200)), settings: settings, choices: nil,
            engine: engine, finder: CastFinder(looks: false),
            speaker: { [speaker] _ in speaker }, route: AudioRoute(outputs: { [outputs] in outputs.now }, again: .zero), picked: PickedLyrics(), past: TransferMemory(), phone: phone, silence: silence,
            clipOutput: clipOutput, network: StubServer.configuration, alerts: alerts, places: places,
            noticeTime: noticeTime, deleteUndoTime: deleteUndoTime)
        core.answers.streams = website.url
        await services.session.start()
        // A sync that is held never ends.
        if answers.holdsSync { Task { [services] in await services.sync.syncNow() } } else { await services.sync.syncNow() }
    }

    isolated deinit {
        window?.isHidden = true
        try? FileManager.default.removeItem(at: folder)
    }

    func show(_ view: some View, size: DynamicTypeSize = .large, most: Int = 40) async throws {
        let scene = try #require(UIApplication.shared.connectedScenes.first as? UIWindowScene)
        let window = UIWindow(windowScene: scene)
        window.rootViewController = UIHostingController(
            rootView: view.modifier(AppStyle()).environment(services).environment(Navigator()).environment(\.dynamicTypeSize, size))
        window.isHidden = false
        self.window = window
        try await settle(most: most)
        // On a slow Mac, two pictures can be the same because the page is not there yet.
        var waits = 0
        while waits < 10, try scrollViews().isEmpty {
            try await Task.sleep(for: .milliseconds(150))
            waits += 1
        }
        if waits > 0 { try await settle(most: most) }
    }

    /// As after a restart: in the player, but not playing.
    func load(song index: Int) {
        let songs = core.answers.songs
        var queue = PlayQueue()
        queue.start(songs.map(\.id), at: index, shuffled: false)
        services.player.restore(queue, songs: songs, position: 60)
    }

    /// Waits until two pictures in a row are the same, or for `most` pictures where a text keeps moving.
    func settle(most: Int = 40) async throws {
        var last: Data?
        for _ in 0..<most {
            try await Task.sleep(for: .milliseconds(150))
            let next = picture(scale: 1)?.cgImage?.dataProvider?.data as Data?
            if next != nil, next == last { return }
            last = next
        }
    }

    func picture(scale: CGFloat? = nil) -> UIImage? {
        guard let window else { return nil }
        let format = UIGraphicsImageRendererFormat.preferred()
        if let scale { format.scale = scale }
        return UIGraphicsImageRenderer(bounds: window.bounds, format: format).image { _ in
            window.drawHierarchy(in: window.bounds, afterScreenUpdates: true)
        }
    }

    /// Whether the page in front is higher than the screen.
    func scrolls() throws -> Bool { try scrollViews().contains { $0.contentSize.height > $0.bounds.height } }

    func scroll(down points: CGFloat) throws {
        let page = try #require(scrollViews().max { $0.bounds.height < $1.bounds.height })
        page.contentOffset.y += points
    }

    /// Scrolls the page in front to its end and tells how much of the page the bars cover there.
    func coveredAtTheEnd() throws -> CGFloat {
        let window = try #require(window)
        let page = try #require(scrollViews().first { $0.contentSize.height > $0.bounds.height })
        // Lists learn the real size of their rows on the way.
        for _ in 0..<10 {
            page.contentOffset.y = page.contentSize.height + page.adjustedContentInset.bottom - page.bounds.height
            page.layoutIfNeeded()
        }
        let end = page.convert(CGPoint(x: 0, y: page.contentSize.height), to: window).y
        return window.bounds.height - end
    }

    /// How much wider and higher the page in front is than its room.
    func overflow() throws -> CGSize {
        let page = try #require(scrollViews().max { $0.bounds.height < $1.bounds.height })
        let room = page.bounds.inset(by: page.adjustedContentInset)
        return CGSize(width: page.contentSize.width - room.width, height: page.contentSize.height - room.height)
    }

    /// Without those that are kept behind the page in front.
    private func scrollViews() throws -> [UIScrollView] {
        func all(_ view: UIView) -> [UIView] {
            view.isHidden || view.alpha < 0.01 ? [] : [view] + view.subviews.flatMap(all)
        }
        return all(try #require(window)).compactMap { $0 as? UIScrollView }
    }

    /// At one pixel per point, four bytes each.
    func pixels() throws -> (bytes: [UInt8], width: Int, height: Int) {
        let image = try #require(picture(scale: 1)?.cgImage)
        let (width, height) = (image.width, image.height)
        var bytes = [UInt8](repeating: 0, count: width * height * 4)
        let space = try #require(CGColorSpace(name: CGColorSpace.sRGB))
        let context = try #require(
            CGContext(
                data: &bytes, width: width, height: height, bitsPerComponent: 8, bytesPerRow: width * 4, space: space,
                bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue))
        context.draw(image, in: CGRect(x: 0, y: 0, width: width, height: height))
        return (bytes, width, height)
    }

    /// How many points at the bottom, where the tabs are, have this color.
    func pointsInTheTabs(where matches: (_ red: Int, _ green: Int, _ blue: Int) -> Bool) throws -> Int {
        let (bytes, width, height) = try pixels()
        return stride(from: (height - 110) * width * 4, to: bytes.count, by: 4)
            .count { matches(Int(bytes[$0]), Int(bytes[$0 + 1]), Int(bytes[$0 + 2])) }
    }

    /// The color at the left edge, this far down the page.
    func edge(at part: Double) throws -> [UInt8] {
        let (bytes, width, height) = try pixels()
        let start = (Int(Double(height) * part) * width + 4) * 4
        return Array(bytes[start..<start + 3])
    }

    /// The color at the left edge in the middle of the page, and how wide everything in another color is there.
    func middle() throws -> (edge: [UInt8], width: Int) {
        let (bytes, width, height) = try pixels()
        func color(_ x: Int, _ y: Int) -> [UInt8] { Array(bytes[(y * width + x) * 4..<(y * width + x) * 4 + 3]) }
        let edge = color(4, height / 2)
        let columns = (0..<width).filter { x in
            (height * 2 / 5..<height * 3 / 5).contains { y in zip(color(x, y), edge).contains { abs(Int($0) - Int($1)) > 40 } }
        }
        return (edge, (columns.last ?? 0) - (columns.first ?? 0))
    }

    /// How many points in the bar at the top of a sheet, between the title and the last button, are bright.
    func brightPointsBesideTheTitle() throws -> Int {
        let (bytes, width, _) = try pixels()
        return (50..<120).reduce(0) { sum, y in
            sum + (width * 65 / 100..<width * 83 / 100).count { x in bytes[(y * width + x) * 4..<(y * width + x) * 4 + 3].allSatisfy { $0 > 180 } }
        }
    }

    /// The rows at the top of a page that the glass around the buttons covers, and those of the green number on it.
    func glassAndNumber() throws -> (glass: ClosedRange<Int>, number: ClosedRange<Int>) {
        let (bytes, width, _) = try pixels()
        func color(_ x: Int, _ y: Int) -> [Int] { (0..<3).map { Int(bytes[(y * width + x) * 4 + $0]) } }
        let (rows, columns) = (40..<120, width / 2..<width)
        let canvas = color(width / 2, 44)
        let glass = rows.filter { y in columns.count { x in zip(color(x, y), canvas).contains { abs($0 - $1) > 12 } } > 90 }
        let number = rows.filter { y in columns.contains { x in let c = color(x, y); return c[0] < 80 && c[1] > 200 } }
        return (try #require(glass.first)...(try #require(glass.last)), try #require(number.first)...(try #require(number.last)))
    }

    /// How many bright points this picture has from the first row that differs in the other one.
    func brightPointsFromTheFirstChange(to other: [UInt8]) throws -> Int {
        let (bytes, width, _) = try pixels()
        let row = width * 4
        guard bytes.count == other.count,
            let first = stride(from: 0, to: bytes.count, by: row).first(where: { bytes[$0..<$0 + row] != other[$0..<$0 + row] })
        else { throw NothingChanged() }
        return stride(from: first, to: bytes.count, by: 4).count { bytes[$0..<$0 + 3].allSatisfy { $0 > 120 } }
    }

    struct NothingChanged: Error {}

    /// Text of controls that iOS draws, in a font that is not the app's.
    func otherFonts() throws -> [String] {
        func labels(in view: UIView) -> [UILabel] { (view as? UILabel).map { [$0] } ?? view.subviews.flatMap(labels) }
        return try labels(in: #require(window)).filter { label in
            label.text?.isEmpty == false && !["Space Grotesk", "Commit Mono", "CommitMono"].contains { label.font.familyName.hasPrefix($0) }
        }.map { "\($0.text ?? ""): \($0.font.familyName)" }
    }

    /// The controls of iOS on the page, which are glass since version 26.
    func drawnByIOS() throws -> [String] {
        func all(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(all) }
        let views = all(try #require(window))
        let kinds: [(String, UIView.Type)] = [
            ("UISegmentedControl", UISegmentedControl.self), ("UISlider", UISlider.self), ("UISwitch", UISwitch.self),
        ]
        return kinds.filter { kind in views.contains { $0.isKind(of: kind.1) } }.map(\.0)
    }

    /// Into the folder named by PICTURES_DIR, for looking at it.
    func save(_ name: String) throws {
        let data = try #require(picture()?.pngData())
        guard let folder = ProcessInfo.processInfo.environment["PICTURES_DIR"] else { return }
        try data.write(to: URL(filePath: folder).appending(path: name + ".png"))
    }

    private static func addMusic(to answers: inout FakeCore.Answers, covers: URL) throws {
        let colors: [UIColor] = [.systemOrange, .systemTeal, .systemIndigo, .white, .systemYellow, .systemRed]
        for (index, color) in colors.enumerated() {
            let image = UIGraphicsImageRenderer(size: CGSize(width: 300, height: 300)).image { context in
                color.setFill()
                context.fill(CGRect(x: 0, y: 0, width: 300, height: 300))
                UIColor.black.withAlphaComponent(0.7).setFill()
                context.cgContext.fillEllipse(in: CGRect(x: 60, y: 60, width: 180, height: 180))
            }
            let file = covers.appending(path: "cover\(index).png")
            try image.pngData()?.write(to: file)
            answers.covers["cover\(index)"] = file.path
        }
        let names = ["Glass Atlas", "Night Owls", "Paper Harbor", "Long Way Down", "Kopper", "Red Letter"]
        answers.albums = names.enumerated().map { index, name in
            var album = FfiAlbum.fake("album\(index)", artist: "artist\(index)", cover: "cover\(index)", created: "2026-12-0\(index + 1)")
            album.name = name
            album.artistName = "Static Harbor"
            album.year = 2020
            return album
        }
        answers.artists = names.indices.map { FfiArtist.fake("artist\($0)", name: "Static Harbor") }
        answers.playlists = [
            .mix("winter_holiday", kind: "seasonal", cover: "cover5"), .mix("drive", cover: "cover0"),
            .mix("late_night", cover: "cover2"), .mix("rainy_day"), .mix("taste_island_core_1", cover: "cover3"),
            .mix("taste_island_core_2", cover: "cover4"), .mix("taste_island_core_3", cover: "cover5"),
            .own("Road Trip", cover: "cover1"), .own("Sunday Dinner", songs: 1), .own("For the Long Way Home", cover: "cover4")]
        let mixNames = ["Christmas Mix", "Drive Mix", "Late Night", "Rainy Day", "Indie Rock & Friends", "Electronic", "Jazz"]
        for (index, name) in mixNames.enumerated() { answers.playlists[index].name = name }
        answers.tiles = (0..<5).map { index in
            FfiResumeTile(
                playlist: false, collectionId: "album\(index)", title: names[index], subtitle: "Morning Tide",
                coverArtId: "cover\(index)", slug: nil, kind: nil, songId: "s\(index)", index: 0,
                positionMs: UInt64(index) * 30_000, durationMs: 150_000, finishing: false)
        }
        answers.playlists += [
            .mix("focus", cover: "cover1"), .mix("balanced", kind: "discovery", cover: "cover2"),
            .mix("deep_cuts", kind: "discovery", cover: "cover0"), .mix("forgotten_gems", cover: "cover3"),
            .mix("fresh_arrivals", cover: "cover4"), .mix("decade_90s", cover: "cover5"), .mix("decade_2000s"),
            .mix("taste_island_specialty_kids", cover: "cover1"),
        ]
        answers.listsSongs = true
        let titles = [
            "Morning Tide", "A Very Long Song Title That Does Not Fit on One Line at All", "Echo", "Kestrel", "Under Glass",
            "Lanterns",
        ]
        answers.songs = (0..<24).map { index in
            var song = FfiTrack.fake("s\(index)", album: "album\(index % 6)", seconds: Int64(150 + index * 7))
            song.title = titles[index % 6]
            song.artistName = "Static Harbor"
            song.artistId = "artist\(index % 6)"
            song.albumName = names[index % 6]
            song.coverArtId = "cover\(index % 6)"
            song.starred = index % 4 == 0
            song.userRating = Int64(index % 6)
            song.isDiscovery = (6...8).contains(index)
            return song
        }
        answers.triage = (6...8).map { index in
            let expires = Date.now.addingTimeInterval(Double(index - 6) * 3 * 86_400 + 7_200).formatted(.iso8601)
            var row = FfiDiscoveryTrack.fake("pick\(index)", song: "s\(index)", expires: expires)
            row.mixSlug = index == 7 ? "deep_cuts" : "balanced"
            if index < 8 { row.reasonJson = #"{"summary":"Because you often play Static Harbor in the evening"}"# }
            return row
        }
    }
}

@MainActor
@Suite(.timeLimit(.minutes(2)))
struct ScreenPictures {
    @Test(arguments: Look.allCases, [Navigator.Area.home, .discover, .search, .library, .activity])
    func tabs(look: Look, area: Navigator.Area) async throws {
        let stage = try await Stage(look: look)
        let navigator = Navigator()
        navigator.select(area)
        try await stage.show(MainScreen(account: stage.account, navigator: navigator))
        try stage.save("\(area)-\(look)")
    }

    @Test(arguments: Look.allCases, [3, 12])
    func theUnreadNumberStaysInsideTheGlass(look: Look, count: Int) async throws {
        let stage = try await Stage(look: look) { $0.notifications = (0..<count).map { .share("n\($0)") } }
        await stage.services.inbox.refresh()
        try await stage.show(MainScreen(account: stage.account))
        try stage.save("home-unread-\(count)-\(look)")
        // Classic has no glass.
        guard look == .glass else { return }
        let (glass, number) = try stage.glassAndNumber()
        #expect(number.lowerBound >= glass.lowerBound + 3, "\(glass) \(number)")
    }

    /// Right after signing in there is nothing to show yet.
    @Test(arguments: Look.allCases)
    func firstSync(look: Look) async throws {
        let stage = try await Stage(look: look) {
            ($0.songs, $0.albums, $0.artists, $0.playlists, $0.tiles) = ([], [], [], [], [])
            $0.holdsSync = true
        }
        // The spinner never stands still.
        try await stage.show(MainScreen(account: stage.account), most: 8)
        try stage.save("first-sync-\(look)")
        let middle = try stage.middle()
        #expect(zip(middle.edge, [0x0F, 0x05, 0x18] as [UInt8]).allSatisfy { abs(Int($0) - Int($1)) <= 3 }, "\(middle.edge)")
        #expect(middle.width > 120)
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func discover(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        await stage.services.libraryChanged()
        #expect(stage.services.offersMoods)
        let navigator = Navigator()
        navigator.select(.discover)
        try await stage.show(MainScreen(account: stage.account, navigator: navigator), size: size)
        try stage.save("discover-top-\(look)-\(size)")
        _ = try stage.coveredAtTheEnd()
        try await stage.settle()
        try stage.save("discover-end-\(look)-\(size)")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func bars(look: Look, size: DynamicTypeSize) async throws {
        for (name, index) in [("song", 1), ("bright", 3)] {
            let stage = try await Stage(look: look)
            stage.load(song: index)
            try await stage.show(MainScreen(account: stage.account), size: size)
            try stage.save("bar-\(name)-\(look)-\(size)")
        }
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func activity(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) { $0.transfers = .many }
        let navigator = Navigator()
        navigator.select(.activity)
        try await stage.show(MainScreen(account: stage.account, navigator: navigator), size: size)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("activity-transfers-\(look)-\(size)")
        _ = try stage.coveredAtTheEnd()
        try await stage.settle()
        try stage.save("activity-transfers-end-\(look)-\(size)")
        navigator.select(.home)
        try await stage.settle()
        try stage.save("activity-home-\(look)-\(size)")
    }

    /// What the app remembers looks like what the core lists.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func pastTransfers(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        stage.services.transfers.received(
            .fake([
                .fake("1", .completed, title: "Night Owls", isAlbum: true, ending: .inLibrary, items: (0..<9).map { .fake("1-\($0)", .inLibrary) }),
                .fake("2", .failed, title: "Kestrel", notes: [.problem(problem: .badFile)]),
                .fake("3", .completed, title: "Under Glass", ending: .inLibrary),
            ]))
        let navigator = Navigator()
        navigator.select(.activity)
        try await stage.show(MainScreen(account: stage.account, navigator: navigator), size: size)
        // The core knows none of them any more.
        await stage.services.transfers.refresh()
        try await stage.settle()
        #expect(stage.services.transfers.snapshot?.groups.isEmpty == true && stage.services.transfers.badge == 0)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("activity-past-\(look)-\(size)")
    }

    /// The tab counts what comes to this iPhone and what the server does, and opens where something happens.
    @Test(arguments: Look.allCases)
    func phoneDownloadsOnTheTab(look: Look) async throws {
        let songs = FfiPinTarget.playlist(id: "Songs")
        let stage = try await Stage(look: look) {
            $0.members[songs] = $0.songs.prefix(4).map(\.id)
            $0.pins = [songs]
            $0.holdsDownloads = true
        }
        let services = stage.services
        await services.downloads.refresh()
        for _ in 0..<200 where services.downloads.remaining < 4 { try await Task.sleep(for: .milliseconds(10)) }
        let navigator = Navigator()
        try await stage.show(MainScreen(account: stage.account, navigator: navigator))
        #expect(services.activityCount == services.transfers.badge + 4)
        try stage.save("tab-count-\(look)")
        navigator.select(.activity)
        try await stage.settle()
        #expect(navigator.activity == (services.transfers.badge > 0 ? .transfers : .downloads))
        try stage.save("tab-count-open-\(look)")
        stage.core.answers.pins = []
        stage.core.answers.holdsDownloads = false
        for _ in 0..<200 where !services.downloads.loading.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
    }

    /// iOS would draw it red.
    @Test(arguments: Look.allCases)
    func theCountIsGreen(look: Look) async throws {
        let stage = try await Stage(look: look) {
            ($0.songs, $0.albums, $0.artists, $0.playlists, $0.tiles) = ([], [], [], [], [])
            $0.transfers = .many
        }
        try await stage.show(MainScreen(account: stage.account))
        #expect(stage.services.activityCount > 0)
        try stage.save("tab-count-color-\(look)")
        #expect(try stage.pointsInTheTabs { $0 > 200 && $1 < 110 && $2 < 110 } == 0)
        #expect(try stage.pointsInTheTabs { $0 < 25 && abs($1 - 0xE5) < 15 && abs($2 - 0x8D) < 15 } > 60)
    }

    @Test(arguments: Look.allCases)
    func collections(look: Look) async throws {
        let stage = try await Stage(look: look) {
            $0.pins = [.album(id: "album4"), .album(id: "album1"), .playlist(id: "Road Trip"), .track(id: "s3"), .track(id: "s2")]
        }
        let sections = LibrarySection.allCases.map { ($0.rawValue, Route.section($0)) }
        let pages = [
            ("album", Route.album(id: "album1")), ("artist", .artist(id: "artist1", albumID: "album1")),
            ("playlist", .playlist(id: "Road Trip", name: "Road Trip")),
        ]
        for (name, route) in pages + sections {
            let navigator = Navigator()
            navigator.open(route)
            try await stage.show(MainScreen(account: stage.account, navigator: navigator))
            try stage.save("\(name)-\(look)")
        }
    }

    /// What was added to the queue is said on the pages only, and everything else in the player too.
    @Test(arguments: [true, false])
    func addingSaysNothingInThePlayer(asNext: Bool) async throws {
        let stage = try await Stage(noticeTime: .seconds(600))
        stage.load(song: 2) // A short title stays still between pictures.
        let services = stage.services
        defer { services.player.tell(nil) }
        let song = try #require(services.shown.currentSong)
        let text = asNext ? "Plays next." : "Added to the queue."
        try await stage.show(NowPlayingScreen(tint: nil) { _ in })
        services.add([song], asNext: asNext)
        try await stage.settle()
        let withNotice = try stage.pixels().bytes
        #expect(services.notice(inPlayer: false) == text && services.notice(inPlayer: true) == nil)
        services.player.tell(nil)
        try await stage.settle()
        #expect(try stage.pixels().bytes == withNotice)
        services.player.tell("Your server cannot be reached.")
        #expect(services.notice(inPlayer: true) == "Your server cannot be reached." && services.notice(inPlayer: false) != nil)
        services.add([song], asNext: asNext)
        #expect(services.notice(inPlayer: true) == nil)
    }

    /// The page and everything that opens above it.
    @Test(arguments: Look.allCases, Theme.allCases)
    func themes(look: Look, theme: Theme) async throws {
        let stage = try await Stage(look: look)
        stage.services.connection.settings.theme = theme
        stage.load(song: 1)
        await stage.services.edits.refresh()
        let canvas: [UInt8] = theme == .pureBlack ? [0, 0, 0] : [0x0F, 0x05, 0x18]
        let navigator = Navigator()
        navigator.open(.section(.songs))
        let pages: [(String, AnyView)] = [
            ("songs", AnyView(MainScreen(account: stage.account, navigator: navigator))),
            ("home", AnyView(MainScreen(account: stage.account))),
            ("settings", AnyView(SettingsScreen(account: stage.account))),
            ("player", AnyView(NowPlayingScreen(tint: RGB(0x30B0C7)) { _ in })),
            ("question", AnyView(MainScreen(account: stage.account).question("Delete Playlist?", isPresented: .constant(true)) {
                Button("Cancel", role: .cancel) {}
                Button("Delete", role: .destructive) {}
            } message: { Text("This cannot be undone.") })),
        ]
        for (name, page) in pages {
            try await stage.show(page)
            // The cover colors the player in Midnight, and a question darkens the page.
            if name != "question", name != "player" || theme == .pureBlack {
                #expect(zip(try stage.middle().edge, canvas).allSatisfy { abs(Int($0) - Int($1)) <= 1 }, "\(name)")
            }
            // The player above the tabs of Classic.
            if name == "songs", look == .classic {
                #expect((try stage.edge(at: 0.88) == [0, 0, 0]) == (theme == .pureBlack))
            }
            try stage.save("theme-\(name)-\(theme)-\(look)")
        }
    }

    /// Every new song has its buttons, also with large text.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func waitingSongs(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        await stage.services.edits.refresh()
        try await stage.show(NavigationStack { SectionList(section: .discovery).pageTop("Library") }, size: size)
        #expect(stage.services.edits.deck.count == 3)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("waiting-\(look)-\(size)")
    }

    /// Under the bars, there must be room for the last row of a page.
    @Test(arguments: Look.allCases, [Route.section(.songs), .album(id: "album1")])
    func theLastRowCanBeReached(look: Look, route: Route) async throws {
        let stage = try await Stage(look: look)
        stage.load(song: 1)
        let navigator = Navigator()
        navigator.open(route)
        try await stage.show(MainScreen(account: stage.account, navigator: navigator), size: .accessibility3)
        let covered = try stage.coveredAtTheEnd()
        #expect(covered >= (look == .classic ? 150 : 130))
        try stage.save("end-\(look)-\(route == .section(.songs) ? "songs" : "album")")
    }

    /// The page needs the room more. Buttons and tabs stay large enough for a finger.
    @Test func theBarOfClassicIsLow() async throws {
        let stage = try await Stage(look: .classic)
        stage.load(song: 1)
        let host = UIHostingController(rootView: BottomPanel(tint: nil) {}.environment(stage.services).environment(Navigator()))
        host.safeAreaRegions = []
        let height = host.sizeThatFits(in: CGSize(width: 402, height: 900)).height
        #expect((122...132).contains(height), "\(height)")
    }

    /// Every state of the page, and the player while another device plays.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func devices(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        let (services, core) = (stage.services, stage.core)
        func page(_ name: String, _ view: some View = DevicesScreen()) async throws {
            try await stage.show(view, size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("devices-\(name)-\(look)-\(size)")
        }
        func hear(_ others: [FfiConnectDevice], active: String? = nil) async throws {
            core.hear([.fake(CoreStore.deviceID(), name: "iPhone")] + others, active: active)
            for _ in 0..<100 where services.devices.devices != others { try await Task.sleep(for: .milliseconds(10)) }
            #expect(services.devices.devices.map(\.deviceId) == others.map(\.deviceId))
        }
        var music = FfiPlaybackSnapshot.fake(["s3", "s4"], seconds: 73)
        music.title = "Kestrel"
        music.coverArtId = "cover3"
        let kitchen = FfiConnectDevice.fake("kitchen", music: music)
        let long = FfiConnectDevice.fake("long", name: "The Computer in the Very Large Living Room Upstairs")

        services.devices.screenChanged(isOnScreen: true)
        for _ in 0..<100 where !core.journal.all.contains("link 30") { try await Task.sleep(for: .milliseconds(10)) }
        music.isPlaying = true
        try await hear([.fake("kitchen", music: music)], active: "kitchen")
        #expect(services.showsPlayer && services.otherDeviceName == "Kitchen")
        try await page("elsewhere", MainScreen(account: stage.account))
        stage.load(song: 0)
        try await hear([])
        try await page("none")
        try await hear([kitchen, long])
        try await page("list")

        let shared = FfiMemberPlayer(
            grantId: "grant", session: "music", owner: "Sam", deviceName: "Living room", title: "Kestrel",
            artist: "Paper Harbor", playing: true, positionMs: 73_000, durationMs: 198_000, volume: 0.4)
        let grant = FfiMemberGrant(grantId: "offline", deviceId: "tv", deviceName: "Upstairs TV", username: "Alex")
        core.members.state.withLock {
            $0.players = [shared]
            $0.access.grants = [grant]
        }
        try await page("shared")
        try await page("member-controls", ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                DeviceText(name: shared.deviceName, line: shared.owner)
                MemberPlayerControls(player: shared) { _ in Issue.record("Opening Devices sent a command") }
                MemberAccessEditor(member: MemberRemote(), grants: [grant])
            }
            .padding(16).card().padding(16)
        })
        #expect(core.members.state.withLock { $0.commands.isEmpty && $0.edits.isEmpty })
        core.members.state.withLock {
            $0.players = []
            $0.access.grants = []
        }

        // Asked while the page is open. Closing the page takes the question back.
        try await stage.show(DevicesScreen(), size: size, most: 8)
        services.mover.move(to: "kitchen")
        #expect(services.mover.question != nil)
        try await Task.sleep(for: .milliseconds(600))
        #expect(try stage.overflow().width <= 0.5, "question")
        try stage.save("devices-question-\(look)-\(size)")
        try await page("list")
        #expect(services.mover.question == nil)
        services.mover.move(to: "long")
        try await page("moving")
        core.answers.cannotSend = true
        services.mover.forget()
        services.mover.move(to: "long")
        try await page("no-answer")
        services.mover.forget()
        try await hear([.fake("kitchen", music: music), long], active: "kitchen")
        services.remote.control("kitchen")
        try await page("controlled")
        try await page("bar", MainScreen(account: stage.account))
        try await page("player", NowPlayingScreen(tint: RGB(0x30B0C7)) { _ in }.padding(.top, 12))
        if size == .large { #expect(try stage.overflow().height <= 0.5, "It must fit without scrolling.") }
        // Nothing plays there. The devices must stay in reach.
        try await hear([long])
        services.remote.control("long")
        #expect(services.shown.queue.current == nil && services.showsPlayer)
        try await page("empty")
        try await page("empty-bar", MainScreen(account: stage.account))
        services.remote.stopControlling()
        #expect(services.shown.queue.current != nil && services.otherDeviceName == nil)
    }

    /// Google Cast speakers on the Devices page, and the player while one of them plays.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func speakers(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        let (services, channel) = (stage.services, stage.speaker)
        func page(_ name: String, _ view: some View = DevicesScreen(), most: Int = 8) async throws {
            try await stage.show(view, size: size, most: most)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("speakers-\(name)-\(look)-\(size)")
        }
        let kitchen = CastSpeaker.fake("Kitchen")
        stage.load(song: 0)
        services.cast.finder.changed(.waiting(.dns(-65570)))
        try await page("denied")
        services.cast.finder.changed(.ready)
        services.cast.finder.show([kitchen, .fake("The Speaker in the Very Large Living Room Upstairs")])
        try await page("list")
        services.cast.move(to: kitchen)
        // These never stand still, and the speaker has ten seconds to answer.
        try await page("connecting", most: 2)
        try await page("connecting-bar", MainScreen(account: stage.account), most: 2)
        for _ in 0..<500 where channel.last("LAUNCH") == nil { try await Task.sleep(for: .milliseconds(10)) }
        channel.status(try #require(channel.last("LAUNCH")).request, level: 0.4)
        for _ in 0..<500 where services.cast.state != .on(kitchen) { try await Task.sleep(for: .milliseconds(10)) }
        #expect(services.otherDeviceName == "Kitchen" && services.cast.volume == 0.4)
        services.player.resume()
        for _ in 0..<500 where channel.last("QUEUE_LOAD") == nil { try await Task.sleep(for: .milliseconds(10)) }
        let load = try #require(channel.last("QUEUE_LOAD")), media = try #require(load.items.first?["media"])
        channel.media(load.request, ["playerState": "PLAYING", "currentTime": 20, "currentItemId": 1, "media": media])
        for _ in 0..<500 where services.player.state != .playing { try await Task.sleep(for: .milliseconds(10)) }
        #expect(services.place.line == "Playing on Kitchen")
        try await page("on")
        try await page("bar", MainScreen(account: stage.account))
        try await page("player", NowPlayingScreen(tint: RGB(0x30B0C7)) { _ in }.padding(.top, 12))
        stage.window?.makeKey()
        services.cast.isInFront = true
        for _ in 0..<500 where !stage.phone.isWatched { try await Task.sleep(for: .milliseconds(10)) }
        stage.phone.press(3)
        #expect(abs((services.cast.volume ?? 0) - 0.55) < 0.001 && stage.phone.level == 0.5)
        try await stage.settle(most: 4)
        try stage.save("speakers-volume-\(look)-\(size)")
        services.connection.settings.isOfflineOnly = true
        for _ in 0..<500 where services.cast.state != .none { try await Task.sleep(for: .milliseconds(10)) }
        try await page("offline")
    }

    /// The library, the catalog with every kind of button, and every way to find nothing.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func search(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look, prepare: Self.addCatalog)
        let (services, navigator) = (stage.services, Navigator())
        navigator.select(.search)
        try await stage.show(MainScreen(account: stage.account, navigator: navigator), size: size)
        func page(_ name: String, words: String? = nil, tab: SearchTab = .all) async throws {
            if let words { services.catalog.words = words }
            services.catalog.tab = tab
            try await stage.settle(most: 4)
            for _ in 0..<200 where services.catalog.isAsking { try await Task.sleep(for: .milliseconds(10)) }
            try await stage.settle(most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("search-\(name)-\(look)-\(size)")
        }
        try await page("all", words: "song")
        _ = try stage.coveredAtTheEnd()
        try await page("all-end")
        services.requests.received(Self.onItsWay)
        services.requests.watch([.fake("Imported"), .fake("Match")])
        try await page("tracks", tab: .tracks)
        try await page("albums", tab: .albums)
        try await page("artists", tab: .artists)
        try await page("nothing", words: "nothing")
        try await page("no-answer", words: "slow")
        services.catalog.words = "parts"
        services.catalog.tab = .all
        try await eventually { services.catalog.pending == [.albums, .artists] }
        try await stage.settle(most: 6)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("search-parts-\(look)-\(size)")
        stage.core.answers.catalogListeners["parts"]?.onPart(
            found: .fake("parts", songs: ["Song of the Harbor"], albums: ["Morning Light"], artists: ["Harbor", "Kestrel"]))
        try await eventually { services.catalog.parts.map(\.kind) == [.tracks, .artists, .albums] }
        try await stage.settle(most: 6)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("search-late-\(look)-\(size)")
        services.connection.settings.isOfflineOnly = true
        try await page("offline", words: "song")
    }

    /// Music of the library in both parts and at the top of its page, before and while it plays.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func searchOwned(look: Look, size: DynamicTypeSize) async throws {
        let album = FfiOnlineAlbumMatch.fake("Long Way Down", artist: "Static Harbor", tracks: 4)
        let stage = try await Stage(look: look) { answers in
            var found = FfiRemoteCatalogResults.fake("tide", songs: ["Echo", "Kestrel", "Tide Table"], albums: ["Morning Light"])
            for index in 0..<2 { found.tracks[index] = .fake(found.tracks[index].title, artist: "Static Harbor") }
            found.albums.insert(album, at: 0)
            answers.catalog["tide"] = found
            answers.remoteAlbums[album.id] = FfiRemoteAlbumDetail(album: album, tracks: found.tracks)
            (answers.albums[3].libraryKey, answers.albums[3].songCount) = (album.libraryKey, 4)
        }
        let (services, navigator) = (stage.services, Navigator())
        await services.catalog.refreshOwned()
        navigator.select(.search)
        try await stage.show(MainScreen(account: stage.account, navigator: navigator), size: size)
        services.catalog.words = "tide"
        try await eventually { services.catalog.inCatalog.songs.count == 3 && !services.catalog.isAsking }
        func page(_ name: String) async throws {
            try await stage.settle(most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("search-owned-\(name)-\(look)-\(size)")
        }
        let mine = try #require(services.catalog.inLibrary.songs.first), echo = services.catalog.inCatalog.songs[0]
        #expect(services.requests.slot(of: echo) == .ready && services.requests.slot(of: album) == .ready)
        try await page("quiet")
        services.play([mine])
        try await eventually { services.sign(of: mine) == .pause }
        try await page("library")
        services.press(echo)
        try await eventually { services.sign(of: echo) == .pause }
        try await page("catalog")
        try await stage.show(OnlineAlbumScreen(album: album), size: size, most: 8)
        try await page("album")
    }

    /// Jump Back In and a mix while they play, and the page on the narrowest iPhone.
    @Test(arguments: Look.allCases)
    func homeWhileItPlays(look: Look) async throws {
        let stage = try await Stage(look: look)
        let (services, answers) = (stage.services, stage.core.answers)
        func page(_ name: String, width: CGFloat? = nil) async throws {
            try await stage.show(NavigationStack { HomeScreen(account: stage.account) }.frame(width: width), most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("home-\(name)-\(look)")
        }
        services.resume(answers.tiles[2])
        try await eventually { services.sign(of: answers.tiles[2]) == .pause }
        try await page("tile")
        try await page("narrow", width: 375)
        services.play(mix: answers.playlists[0])
        try await eventually { services.sign(of: answers.playlists[0]) == .pause }
        try await page("mix")
    }

    /// Discs of their own, and a cover that is there, on its way and missing.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func editionPage(look: Look, size: DynamicTypeSize) async throws {
        var album = FfiOnlineAlbumMatch.fake("Morning Light", id: "r1")
        (album.mbid, album.releaseDate, album.edition, album.format, album.country) = ("r1", "2009-05-10", "2009 remaster", "2xCD", "GB")
        let tracks = (0..<6).map { index in
            var song = FfiOnlineTrackMatch.fake("Song \(index)")
            (song.key, song.disc, song.position) = ("mb:track:r1:t\(index)", UInt32(index / 3 + 1), UInt32(index % 3 + 1))
            return song
        }
        let cover = UIGraphicsImageRenderer(size: CGSize(width: 250, height: 250)).jpegData(withCompressionQuality: 0.8) {
            UIColor.systemTeal.setFill()
            $0.fill(CGRect(x: 0, y: 0, width: 250, height: 250))
        }
        let stage = try await Stage(look: look) { answers in
            answers.bootstrap = .success(.with(navidrome: .fake, covers: true))
            answers.remoteAlbums["r1"] = FfiRemoteAlbumDetail(album: album, tracks: tracks)
        }
        try await eventually { stage.services.session.servesCovers == true }
        for name in ["missing", "loading", "there"] {
            stage.services.covers.close()
            stage.core.answers.holdsCatalogCovers = name == "loading"
            stage.core.answers.catalogCovers["r1"] = name == "missing" ? nil : .success(cover)
            try await stage.show(OnlineAlbumScreen(album: album), size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("edition-\(name)-\(look)-\(size)")
        }
        stage.core.answers.holdsCatalogCovers = false
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func catalogPages(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(
            look: look,
            pages: [
                "/api/folder": "null",
                "/api/metadata/editions": """
                    [{"id":"e1","title":"Morning Light","year":"2021","country":"GB","disambiguation":"deluxe edition",
                    "format":"CD","track_count":18},{"id":"e2","title":"Morning Light","year":"2022","country":null,
                    "disambiguation":null,"format":"Digital Media","track_count":1}]
                    """,
            ], prepare: Self.addCatalog)
        await stage.services.requests.checkFolder()
        #expect(stage.services.requests.folder == .missing)
        for (name, route) in [
            ("album", Route.onlineAlbum(.fake("Morning Light"))), ("artist", .onlineArtist(id: "deezer:Harbor", name: "Harbor")),
            ("missing", .onlineAlbum(.fake("Gone"))),
        ] {
            let navigator = Navigator()
            navigator.select(.search)
            navigator.open(route)
            try await stage.show(MainScreen(account: stage.account, navigator: navigator), size: size)
            stage.services.requests.received(Self.onItsWay)
            try await stage.settle(most: 6)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("catalog-\(name)-\(look)-\(size)")
            // At the usual size, they fit without scrolling.
            guard name != "missing", size != .large else { continue }
            _ = try stage.coveredAtTheEnd()
            try await stage.settle(most: 6)
            try stage.save("catalog-\(name)-end-\(look)-\(size)")
        }
        try await stage.show(EditionsScreen(album: .fake("Morning Light")), size: size)
        try stage.save("catalog-editions-\(look)-\(size)")
    }

    /// The page for choosing a source, from the first moment to a part that failed.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func downloadOptions(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        let picks = stage.services.picks
        picks.open(.album(id: "a1", title: "Morning Light", artist: "Harbor"))
        let page = try #require(stage.core.answers.picks.first)
        try await stage.show(DownloadOptionsSheet(picks: picks), size: size)
        func draw(_ name: String, _ view: FfiPickView) async throws {
            page.shown = view
            page.listener.onChanged()
            try await eventually { picks.view == view }
            try await stage.settle(most: 6)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("options-\(name)-\(look)-\(size)")
        }
        let ticked = [FfiPickSong.fake("One", .ticked), .fake("A Very Long Song Title That Does Not Fit on One Line", .ticked), .fake("Three")]
        let cards = [
            FfiPickCard.fake("Morning Light (Deluxe Edition)", best: true, open: true, all: .some, songs: ticked),
            .fake("Morning Light", quality: "FLAC 16/44", expected: 14, freeSlot: false, queue: 12),
            .fake("morning_light_320", service: "Other", startsLossy: true, quality: "MP3 320"),
        ]
        try await draw("searching", .fake(searching: true))
        var found = FfiPickView.fake(
            cards: cards, bar: .choose(songs: 2, services: ["Soulseek"], nameServices: false, folderMissing: false))
        found.sources = 50
        found.unavailable = [FfiPickService(id: "o", name: "Other", sources: 0)]
        found.services.append(FfiPickService(id: "o", name: "Other", sources: 1))
        try await draw("sources", found)
        found.bar = .choose(songs: 2, services: ["Soulseek"], nameServices: false, folderMissing: true)
        try await draw("no-folder", found)
        found.cards[0].songs = [.fake("One", .queued), .fake("Two", .notShared), .fake("Three", .busy)]
        found.cards[0].all = .noBox
        found.bar = .result(
            result: .fake(
                .needsSource, queued: 1, songs: 2,
                reasons: [FfiPickReason(why: .busy, title: "Three", songs: 1, wait: 20)], retry: 1, wait: 20, otherSource: 1, transfers: true))
        try await draw("result", found)
        found.otherSource = FfiPickMissing(title: "Two", songs: 1, othersQueued: 1)
        found.cards = [cards[1]]
        found.bar = .choose(songs: 0, services: [], nameServices: false, folderMissing: false)
        try await draw("other", found)
        var nothing = FfiPickView.fake(hasOpenSongs: false)
        nothing.nothingFound = true
        nothing.leftOut = .lossy
        nothing.earlier = [cards[1]]
        try await draw("nothing", nothing)
        nothing.nothingFound = false
        nothing.noAnswer = .timedOut
        nothing.leftOut = nil
        try await draw("no-answer", nothing)
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func directSearch(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look, pages: ["/api/folder": "null"]) { answers in
            answers.directServices = .success([
                FfiDirectService(id: "slskd", name: "Soulseek", isSlow: false),
                FfiDirectService(id: "dc", name: "Direct Connect", isSlow: true),
            ])
        }
        let (services, navigator) = (stage.services, Navigator())
        await services.requests.checkFolder()
        navigator.select(.search)
        services.direct.open(with: "", tab: .all)
        try await stage.show(MainScreen(account: stage.account, navigator: navigator), size: size)
        try await eventually { services.direct.isSettled }
        try await stage.settle(most: 6)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("direct-empty-\(look)-\(size)")
        services.direct.words = "morning light"
        services.direct.search()
        let page = try #require(stage.core.answers.picks.first)
        page.shown = .fake(
            cards: [.fake("Morning Light", best: true, open: true, all: .all, songs: [.fake("One", .ticked), .fake("Two", .ticked)]), .fake("Other")],
            bar: .choose(songs: 2, services: ["Soulseek"], nameServices: false, folderMissing: true))
        page.listener.onChanged()
        try await eventually { services.direct.picks.view?.cards.count == 2 }
        try await stage.settle(most: 6)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("direct-found-\(look)-\(size)")
        // At the usual size, it fits without scrolling.
        guard size != .large else { return }
        _ = try stage.coveredAtTheEnd()
        try await stage.settle(most: 6)
        try stage.save("direct-end-\(look)-\(size)")
        services.connection.settings.isOfflineOnly = true
        try await stage.settle(most: 6)
        try stage.save("direct-offline-\(look)-\(size)")
    }

    /// Which release a finished download is.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func matches(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) { answers in
            var album = FfiMatchChoices.fake(.album, titles: ["Morning Light", "Morning Light (A Very Long Name of a Deluxe Edition)"])
            album.candidates[0].year = 2021
            album.candidates[0].country = "GB"
            album.candidates[0].tracks = FfiTrackFit(matched: 12, total: 14, extraFiles: 1)
            album.candidates[0].difference = "Year and track list differ"
            answers.matches["album"] = album
            answers.matches["song"] = .fake(.track, titles: ["Tide"])
            answers.matches["none"] = .fake(.album, titles: [])
            answers.matches["tags"] = .fake(.track, titles: [], missingTags: true)
        }
        for item in ["album", "song", "none", "tags", "failed"] {
            let picker = stage.services.transfers.matches(of: item)
            await picker.load()
            if item == "album" { picker.picked = picker.choices?.candidates.first }
            try await stage.show(MatchScreen(title: "Morning Light", picker: picker), size: size)
            #expect(try stage.overflow().width <= 0.5, "\(item)")
            try stage.save("match-\(item)-\(look)-\(size)")
        }
    }

    private static func addCatalog(to answers: inout FakeCore.Answers) {
        let songs = ["Song of the Harbor", "Getting", "Started", "Choose", "Match", "Imported", "Old Song with a Very Long Name That Needs Two Lines"]
        var results = FfiRemoteCatalogResults.fake(
            "song", songs: songs, albums: ["Morning Light", "Coming"], artists: ["Harbor", "The Very Long Name of an Orchestra", "Kestrel"],
            gap: .artists)
        results.artists[1].fanCount = 12_345_678
        answers.catalog["song"] = results
        answers.catalog["nothing"] = .fake(
            "nothing", end: .fake(.nothing, musicBrainz: true, words: "nothing"),
            endWhenOwned: .fake(.nothing, musicBrainz: true, words: "nothing"))
        answers.catalogErrors["slow"] = FfiCatalogMiss.Missed(end: .fake(.timedOut, musicBrainz: true, words: "slow"))
        answers.catalogParts["parts"] = [
            .fake("parts", songs: ["Song of the Harbor"], endWhenOwned: nil, pending: [.albums, .artists])
        ]
        answers.catalogDelays["parts"] = 10_000
        answers.listed = ["Match": .needsMatch, "Imported": .imported]
        let album = FfiOnlineAlbumMatch.fake("Morning Light", tracks: 14)
        answers.remoteAlbums[album.id] = FfiRemoteAlbumDetail(album: album, tracks: songs.map { .fake($0) })
        var single = FfiOnlineAlbumMatch.fake("Getting", id: "deezer:single")
        single.releaseTypes = ["Single"]
        var other = FfiOnlineArtistMatch.fake("Harbor")
        other.id = "deezer:other"
        other.disambiguation = "folk band from Norway"
        answers.remoteArtists["deezer:Harbor"] = FfiRemoteArtistDetail(
            artist: .fake("Harbor"), provider: "deezer", others: [other], topTracks: songs.prefix(3).map { .fake($0) },
            albums: [album, single, .fake("Coming")], complete: false)
    }

    private static var onItsWay: FfiTransferSnapshot {
        func key(_ title: String) -> String { FfiOnlineTrackMatch.fake(title).nameKey ?? "" }
        var list = FfiTransferSnapshot.fake()
        list.freshness = .live
        list.holdsRequests = false
        var waiting = FfiTransferGroup.fake("waits", .needsSource)
        waiting.waiting = FfiWaiting(
            jobId: "j1", target: .song(title: "Choose", artist: "Artist", album: nil, recordingMbid: nil, seconds: nil,
                key: nil, disc: nil, position: nil),
            nameKey: key("Choose"))
        list.groups = [waiting]
        list.onItsWay = .fake(
            songs: [key("Getting"): .getting(percent: 40), key("Started"): .getting(percent: nil)],
            albums: [key("Coming"): .getting(percent: 70)])
        return list
    }

    @Test func anotherLookKeepsTabAndPages() async throws {
        let stage = try await Stage()
        let navigator = Navigator()
        navigator.select(.discover)
        navigator.open(.album(id: "album1"))
        try await stage.show(MainScreen(account: stage.account, navigator: navigator))
        for look in [Look.classic, .glass] {
            stage.services.connection.settings.lookChoice = look
            try await stage.settle()
            #expect(navigator.area == .discover && navigator.path(of: .discover) == [.album(id: "album1")])
        }
    }
}

/// Pages that stand alone or cover others. They run on another simulator, to save time.
@MainActor
@Suite(.timeLimit(.minutes(2)))
struct SheetPictures {
    private func activityPage(_ section: ActivitySection) -> some View {
        let navigator = Navigator()
        navigator.activity = section
        return NavigationStack { ActivityScreen() }.environment(navigator)
    }

    /// Songs with long titles in the library, new, in Japanese and in Arabic, and a new song on its last day.
    @Test(arguments: [1, 7, 6, 13, 19], [DynamicTypeSize.large, .accessibility5])
    func nowPlaying(song: Int, size: DynamicTypeSize) async throws {
        let details = #"{"subsonic-response":{"song":{"bitDepth":24,"samplingRate":96000}}}"#
        let stage = try await Stage(pages: ["/rest/getSong": details]) {
            for index in $0.songs.indices { ($0.songs[index].suffix, $0.songs[index].isLossless) = ("flac", true) }
            $0.songs[13].title = "夜明け前の静かな港で聞こえる古い歌とその長い余韻について"
            $0.songs[13].artistName = "静かな港の楽団と友人たち、そして遠い街から来た多くのゲスト歌手"
            $0.songs[19].title = "أغنية طويلة جدا عن الميناء الهادئ في الصباح الباكر"
        }
        stage.core.answers.files = ["s1"]
        await stage.services.downloads.refresh()
        await stage.services.edits.refresh()
        #expect((stage.services.edits.pick(for: stage.core.answers.songs[song]) != nil) == [6, 7].contains(song))
        stage.load(song: song)
        // A sheet leaves some of the screen free.
        try await stage.show(NowPlayingScreen(tint: RGB(0x30B0C7)) { _ in }.padding(.top, 12), size: size, most: 10)
        let overflow = try stage.overflow()
        #expect(overflow.width <= 0.5)
        if size == .large { #expect(overflow.height <= 0.5, "It must fit without scrolling.") }
        try stage.save("player-\(song)-\(size)")
        stage.services.player.resume()
        try await stage.settle(most: 6)
        #expect(stage.services.player.isActive)
        #expect(stage.services.quality?.text == (song == 1 ? "MP3 320" : "FLAC 24/96"))
        #expect(try stage.overflow().width <= 0.5)
        if size == .large { #expect(try stage.overflow().height <= 0.5, "It must fit without scrolling.") }
        try stage.save("player-\(song)-\(size)-playing")
    }

    /// The cover and the lyrics need the room more.
    @Test func thePlayerWastesNoRoom() async throws {
        let stage = try await Stage()
        stage.load(song: 1)
        try await stage.show(NowPlayingScreen(tint: nil) { _ in }, most: 10)
        let (bytes, width, height) = try stage.pixels()
        // The song's name moves, so only what is below it counts.
        func color(_ x: Int, _ y: Int) -> [Int] { (0..<3).map { Int(bytes[(y * width + x) * 4 + $0]) } }
        let canvas = color(4, height - 4)
        func hasSomething(_ y: Int) -> Bool { (24..<width - 24).contains { x in zip(color(x, y), canvas).contains { abs($0 - $1) > 60 } } }
        let line = try #require((height / 2..<height).first { let c = color(30, $0); return c[1] > 180 && c[0] < 120 })
        let artist = try #require((0..<line - 2).last(where: hasSomething))
        let last = try #require((0..<height).last(where: hasSomething))
        #expect(line - artist <= 30, "\(line - artist)")
        #expect((30...40).contains(height - last), "\(height - last)")
    }

    /// The line that is sung, between the cover and the title. Song 7 waits for a decision and needs more room.
    @Test(arguments: [1, 7], [DynamicTypeSize.large, .accessibility5])
    func lyricsInThePlayer(song: Int, size: DynamicTypeSize) async throws {
        let lines = [(0, "The first words"), (50_000, "Paper boats along the harbor wall, waiting for the evening tide"), (70_000, "Short one"), (80_000, "")]
        let answer = lines.map { #"{"start_ms":\#($0.0),"text":"\#($0.1)"}"# }.joined(separator: ",")
        let stage = try await Stage(pages: ["/api/client/lyrics": #"[{"synced":true,"lines":[\#(answer)]}]"#])
        await stage.services.edits.refresh()
        stage.load(song: song)
        let settings = stage.services.connection.settings
        try await stage.show(NowPlayingScreen(tint: RGB(0x30B0C7)) { _ in }.padding(.top, 12), size: size, most: 10)
        let id = try #require(stage.services.shown.currentSong?.id)
        #expect(stage.services.lyrics.timed(for: id) != nil)
        let without = try stage.pixels().bytes
        settings.showsLyricsInPlayer = true
        for (name, place) in [("long", 60.0), ("short", 71), ("music", 81)] {
            stage.services.player.seek(to: place)
            // The new line slides in.
            try await Task.sleep(for: .milliseconds(700))
            try await stage.settle(most: 6)
            #expect(try stage.pixels().bytes != without)
            let overflow = try stage.overflow()
            #expect(overflow.width <= 0.5)
            if size == .large { #expect(overflow.height <= 0.5, "It must fit without scrolling.") }
            try stage.save("player-lyrics-\(song)-\(name)-\(size)")
        }
    }

    /// Only the cover makes room for the line. Song 7 waits for a decision.
    @Test(arguments: [0, 7], [DynamicTypeSize.large, .accessibility2])
    func turningLyricsOnMovesNothing(song: Int, size: DynamicTypeSize) async throws {
        let answer = #"[{"synced":true,"lines":[{"start_ms":0,"text":"Paper boats along the harbor wall, waiting for the evening tide"}]}]"#
        let stage = try await Stage(pages: ["/api/client/lyrics": answer]) { $0.songs[song].title = "Short" }
        await stage.services.edits.refresh()
        stage.load(song: song)
        try await stage.show(NowPlayingScreen(tint: nil) { _ in }, size: size, most: 10)
        let off = try stage.pixels()
        stage.services.connection.settings.showsLyricsInPlayer = true
        try await Task.sleep(for: .milliseconds(700))
        try await stage.settle(most: 6)
        let on = try stage.pixels()
        // From the title to the last button. The green line of the song's progress is the landmark.
        func color(_ x: Int, _ y: Int) -> [Int] { (0..<3).map { Int(off.bytes[(y * off.width + x) * 4 + $0]) } }
        let line = try #require((off.height / 4..<off.height).first { let c = color(30, $0); return c[1] > 180 && c[0] < 120 && c[2] < 200 })
        let title = (line - (size == .large ? 60 : 80)) * off.width * 4
        #expect(on.bytes[title...] == off.bytes[title...], "Something moved.")
        #expect(on.bytes[..<title] != off.bytes[..<title])
    }

    /// The name stands at the top, on the button and in Devices, like that of a Cast speaker.
    @Test(arguments: [(AVAudioSession.Port.airPlay, "Living Room HomePod"), (.bluetoothA2DP, "Alice’s AirPods Pro")])
    func thePlayerNamesTheSpeaker(type: AVAudioSession.Port, name: String) async throws {
        let stage = try await Stage()
        let services = stage.services
        stage.load(song: 1)
        try await stage.show(NowPlayingScreen(tint: RGB(0x30B0C7)) { _ in }.padding(.top, 12), most: 10)
        #expect(services.place.alone == nil && services.otherDeviceName == nil)
        stage.outputs.now = [(type, name)]
        NotificationCenter.default.post(name: AVAudioSession.routeChangeNotification, object: nil)
        for _ in 0..<100 where services.route.speaker == nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(services.otherDeviceName == name && services.place.alone == "Paused on \(name)")
        services.player.resume()
        try await stage.settle(most: 6)
        #expect(services.place.alone == "Playing on \(name)")
        try stage.save("speaker-\(type == .airPlay ? "airplay" : "bluetooth")-player")
        try await stage.show(DevicesScreen(), most: 10)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("speaker-\(type == .airPlay ? "airplay" : "bluetooth")-devices")
    }

    /// Two rows at the usual size. The words that do not fit are left out, without dots.
    @Test func aLongLineEndsAfterTwoRows() async throws {
        let words = "Paper boats along the harbor wall, waiting for the evening tide and all the"
        var pictures: [[UInt8]] = []
        for text in [words, words + " lanterns on the water that nobody ever counted before the morning came"] {
            let stage = try await Stage()
            stage.load(song: 1)
            let lyrics = try #require(Lyrics(text: "[00:00.00]\(text)"))
            try await stage.show(PlayerLyricsLine(lyrics: lyrics) {}.padding(.horizontal, 24))
            let (bytes, width, height) = try stage.pixels()
            let rows = (0..<height).filter { y in (24..<width - 24).contains { bytes[(y * width + $0) * 4 + 1] > 160 } }
            let (first, last) = (try #require(rows.first), try #require(rows.last))
            #expect((30...50).contains(last - first), "\(last - first)")
            pictures.append(bytes)
            try stage.save("player-lyrics-cut-\(pictures.count)")
        }
        #expect(pictures[0] == pictures[1])
    }

    /// The player tells its place only now and then. The line does not wait for that.
    @Test func theLineMovesOnWhileMusicPlays() async throws {
        let stage = try await Stage()
        stage.load(song: 1)
        let lyrics = try #require(Lyrics(text: "[00:00.00]One\n[01:05.00]Two\n[01:10.00]Three"))
        // Outside of an app, a view is in the background.
        try await stage.show(PlayerLyricsLine(lyrics: lyrics) {}.environment(\.scenePhase, .active))
        let first = try stage.pixels().bytes
        stage.services.player.resume()
        try await stage.settle()
        #expect(try stage.services.player.isActive && stage.pixels().bytes == first)
        stage.engine.position = 66
        try await Task.sleep(for: .milliseconds(600))
        try await stage.settle()
        let second = try stage.pixels().bytes
        #expect(stage.services.player.state == .playing && stage.services.player.position < 65)
        #expect(second != first)
        stage.engine.position = 71
        try await Task.sleep(for: .milliseconds(600))
        try await stage.settle()
        #expect(try ![first, second].contains(stage.pixels().bytes))
    }

    /// Only for songs that have times.
    @Test(arguments: [true, false])
    func theMenuOffersTimedLyrics(isTimed: Bool) async throws {
        let line = isTimed ? #"{"start_ms":0,"text":"Hello"}"# : #"{"text":"Hello"}"#
        let stage = try await Stage(look: .classic, pages: ["/api/client/lyrics": #"[{"synced":\#(isTimed),"lines":[\#(line)]}]"#])
        let song = stage.core.answers.songs[1]
        func height(isInPlayer: Bool = true) async throws -> CGFloat {
            try await stage.show(
                FloatingMenu(button: CGRect(x: 340, y: 620, width: 44, height: 44)) { SongMenu(song: song, isInPlayer: isInPlayer) { _ in } })
            func all(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(all) }
            let window = try #require(stage.window)
            return try #require(all(window).compactMap { $0 as? UIScrollView }.first).contentSize.height
        }
        let (before, elsewhere) = (try await height(), try await height(isInPlayer: false))
        await stage.services.lyrics.show(song)
        #expect((try await height() - before > 30) == isTimed)
        #expect(try await height(isInPlayer: false) == elsewhere)
        try stage.save("menu-lyrics-\(isTimed)")
    }

    /// Without playlists, the forms, and a new playlist without songs.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func playlists(look: Look, size: DynamicTypeSize) async throws {
        let access = #"{"navidrome":{"username":"alice","subsonic_salt":"a","subsonic_token":"b","api_version":"1","client_name":"c"}}"#
        let known = #"{"subsonic-response":{"playlists":{"playlist":[{"id":"Late Drive","public":true}]}}}"#
        let pages = ["/api/client/bootstrap": access, "/api/navidrome-proxy/rest/getPlaylists": known]
        let stage = try await Stage(look: look, pages: pages) {
            $0.playlists = [.own("Late Drive", songs: 0)]
            $0.members[.playlist(id: "Late Drive")] = []
        }
        func page(_ name: String, _ view: some View) async throws {
            try await stage.show(view, size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("playlists-\(name)-\(look)-\(size)")
        }
        let playlist = stage.core.answers.playlists[0]
        #expect(stage.services.playlists.canEdit(playlist))
        try await page("no-songs", NavigationStack { PlaylistScreen(id: playlist.id, name: playlist.name) })
        try await page("create", PlaylistDetails(playlist: nil) { _ in })
        try await page("change", PlaylistDetails(playlist: playlist) { _ in })
        #expect(stage.services.playlists.isPublic(playlist) == true)
        stage.core.answers.playlists = []
        try await page("none", NavigationStack { PlaylistsList().pageTop("Playlists") })
    }

    /// The questions before a file is deleted, and Undo after it.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func deleting(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(
            look: look,
            pages: [
                "/api/curation/album-guard-preview/album0": DeletingTests.album(free: 8, shared: 2),
                "/api/curation/guard-preview/s1": DeletingTests.shared,
            ], deleteUndoTime: .seconds(600))
        let song = try #require(stage.core.answers.songs.first { $0.id == "s1" })
        let album = try #require(stage.core.answers.albums.first)
        let deleting = stage.services.deleting
        func question() async throws {
            for _ in 0..<100 where deleting.question == nil { try await Task.sleep(for: .milliseconds(20)) }
            #expect(deleting.question != nil)
        }
        func page(_ name: String) async throws {
            let page = NavigationStack { AlbumScreen(id: album.id) }.overlay(alignment: .bottom) { NoticeView() }.editQuestions()
            try await stage.show(page, size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("deleting-\(name)-\(look)-\(size)")
        }
        deleting.ask(album)
        try await question()
        try await page("album")
        deleting.answer(true)
        try await page("undo")
        #expect(deleting.leaving != nil)
        deleting.undo()
        #expect(deleting.leaving == nil)
        deleting.ask(song)
        try await question()
        try await page("hide")
        deleting.answer(false)
    }

    /// Without sound analysis, with all of it, and when nothing matches.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func moods(look: Look, size: DynamicTypeSize) async throws {
        for (name, tier, count) in [("simple", "library_only", 120), ("full", "full_audio", 0)] {
            let stage = try await Stage(
                look: look, pages: ["/api/vibe/capabilities": MoodTests.lists(tier), "/api/vibe/preview": MoodTests.preview(count)])
            let moods = stage.services.moods
            await moods.load()
            moods.filter.toggle(style: "Rock")
            if tier == "full_audio" {
                moods.filter.toggle(feel: "chill")
                moods.filter.setEnergy(max: 45)
            }
            try await showMoods(stage, size: size, count: count)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("moods-\(name)-\(look)-\(size)")
        }
    }

    /// The page can stand still before its count is there.
    private func showMoods(_ stage: Stage, size: DynamicTypeSize, count: Int) async throws {
        try await stage.show(NavigationStack { MoodScreen() }, size: size, most: 20)
        for _ in 0..<200 where stage.services.moods.count != count { try await Task.sleep(for: .milliseconds(20)) }
        #expect(stage.services.moods.count == count)
        try await stage.settle(most: 20)
    }

    private func moodStage(_ look: Look) async throws -> (stage: Stage, quick: [String: MoodLists.Quick]) {
        let preview = MoodTests.preview(120, ["s1", "s2", "s3"])
        let stage = try await Stage(look: look, pages: ["/api/vibe/capabilities": MoodTests.lists("full_audio"), "/api/vibe/preview": preview])
        await stage.services.moods.load()
        let quick = try #require(stage.services.moods.lists).quick
        return (stage, Dictionary(uniqueKeysWithValues: quick.map { ($0.id, $0) }))
    }

    /// One mood is selected, and another one plays.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func aMoodPlaysBesideTheSelectedOne(look: Look, size: DynamicTypeSize) async throws {
        let (stage, quick) = try await moodStage(look)
        let services = stage.services
        let selected = try #require(quick["late_night_calm"]), playing = try #require(quick["focus_instrumental"])
        services.moods.choose(selected)
        services.press(playing)
        for _ in 0..<200 where services.sign(of: playing) != .pause { try await Task.sleep(for: .milliseconds(20)) }
        #expect(services.sign(of: playing) == .pause && services.sign(of: selected) == .play)
        #expect(services.moods.filter == selected.filter)
        try await showMoods(stage, size: size, count: 120)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("moods-playing-\(look)-\(size)")
        guard size.isAccessibilitySize else { return }
        // Large text leaves no room for all of them.
        for part in 1...3 {
            try stage.scroll(down: 250)
            try await stage.settle(most: 8)
            try stage.save("moods-playing-\(look)-\(size)-\(part)")
        }
    }

    /// The disc plays a mood, and the rest of its card selects it.
    @Test(arguments: Look.allCases)
    func aMoodIsACardAndADisc(look: Look) async throws {
        try nameButtons(true)
        defer { try? nameButtons(false) }
        let (stage, quick) = try await moodStage(look)
        let services = stage.services
        try await stage.show(NavigationStack { MoodScreen() }, most: 20)
        let window = try #require(stage.window)
        let disc = try #require(element(in: window) { $0.accessibilityLabel == "Play Focus Instrumental" })
        #expect(disc.accessibilityActivate())
        for _ in 0..<200 where services.player.state != .playing { try await Task.sleep(for: .milliseconds(20)) }
        #expect(services.player.state == .playing && services.moods.filter == MoodFilter())
        let card = try #require(element(in: window) { $0.accessibilityLabel?.hasPrefix("Deep Cuts") == true })
        #expect(card.accessibilityActivate())
        #expect(services.moods.filter == quick["deep_cuts"]?.filter && services.player.currentSong?.id == "s1")
        try await stage.settle(most: 20)
        let chosen = element(in: window) { $0.accessibilityLabel?.hasPrefix("Deep Cuts") == true }
        #expect(chosen?.accessibilityTraits.contains(.selected) == true)
        #expect(element(in: window) { $0.accessibilityLabel == "Pause Focus Instrumental" } != nil)
        #expect(element(in: window) { $0.accessibilityLabel == "Play Deep Cuts" } != nil)
    }

    /// The large button of a page, before and while its songs play.
    @Test(arguments: Look.allCases)
    func theButtonOfAPagePauses(look: Look) async throws {
        try nameButtons(true)
        defer { try? nameButtons(false) }
        let stage = try await Stage(look: look)
        let (services, answers) = (stage.services, stage.core.answers)
        let album = answers.albums[0], playlist = try #require(answers.playlists.first { $0.id == "Road Trip" })
        let pages = [
            ("album", AnyView(NavigationStack { AlbumScreen(id: album.id) })),
            ("playlist", AnyView(NavigationStack { PlaylistScreen(id: playlist.id, name: playlist.name) })),
        ]
        for (name, page) in pages {
            services.player.close()
            try await stage.show(page, most: 8)
            let window = try #require(stage.window)
            func button(_ word: String) throws -> NSObject { try #require(element(in: window) { $0.accessibilityLabel == word }) }
            let play = try button("Play")
            let place = play.accessibilityFrame
            let shuffle = try button("Shuffle").accessibilityFrame
            try stage.save("page-\(name)-\(look)")
            #expect(play.accessibilityActivate())
            for _ in 0..<200 where services.player.state != .playing { try await Task.sleep(for: .milliseconds(20)) }
            try await stage.settle(most: 8)
            let pause = try button("Pause")
            #expect(pause.accessibilityFrame == place, "\(name)")
            #expect(try button("Shuffle").accessibilityFrame == shuffle, "\(name)")
            try stage.save("page-\(name)-playing-\(look)")
            #expect(pause.accessibilityActivate())
            #expect(services.player.state == .paused, "\(name)")
        }
        // The playlist has lost its songs, but they are still in the player.
        stage.core.answers.members[.playlist(id: playlist.id)] = []
        services.library.changed()
        let window = try #require(stage.window)
        func find(_ word: String, isOff: Bool) -> NSObject? {
            element(in: window) { $0.accessibilityLabel == word && $0.accessibilityTraits.contains(.notEnabled) == isOff }
        }
        for _ in 0..<200 where find("Shuffle", isOff: true) == nil { try await Task.sleep(for: .milliseconds(20)) }
        #expect(find("Shuffle", isOff: true) != nil)
        let play = try #require(find("Play", isOff: false))
        #expect(play.accessibilityActivate())
        #expect(services.player.isActive)
        try await stage.settle(most: 8)
        #expect(find("Pause", isOff: false) != nil)
        try stage.save("page-empty-playing-\(look)")
    }

    /// One mix of new songs, and the rows in Settings.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func mixSettings(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) { $0.mixSettings = .fake() }
        await stage.services.mixSettings.load()
        let mix = try #require(stage.services.mixSettings.known?.mixes.first)
        func page(_ name: String, _ view: some View) async throws {
            try await stage.show(NavigationStack { view }, size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("mixes-\(name)-\(look)-\(size)")
        }
        try await page("one", MixPage(mix: mix))
        var short = mix
        (short.days, short.name) = (7, " ")
        try await page("wrong", MixPage(mix: short))
        await stage.services.mixSettings.turn(.mix("balanced"), on: false)
        try await page("last", DiscoverySettings())
        stage.core.answers.mixReadError = .Http(detail: "")
        try await page("failed", DiscoverySettings())
        try await page("one-failed", MixPage(mix: mix))
    }

    /// What a screen reader finds, and can press.
    private func element(in parent: NSObject, _ fits: @escaping (NSObject) -> Bool) -> NSObject? {
        if parent.isAccessibilityElement, fits(parent) { return parent }
        let inside = (parent.accessibilityElements as? [NSObject] ?? []) + ((parent as? UIView)?.subviews ?? [])
        return inside.lazy.compactMap { element(in: $0, fits) }.first
    }

    /// Also when nothing would be lost: signing in again takes a moment.
    @Test(arguments: Look.allCases, [0, 2])
    func disconnectingAsksFirst(look: Look, downloads: Int) async throws {
        try nameButtons(true)
        defer { try? nameButtons(false) }
        let stage = try await Stage(look: look) { $0.downloads = downloads }
        try await stage.show(NavigationStack { AccountSettings(account: stage.account) })
        let window = try #require(stage.window)
        let button = try #require(element(in: window) { $0.accessibilityLabel == SettingsWord.disconnect.text })
        #expect(button.accessibilityActivate())
        try await stage.settle()
        #expect(stage.services.session.state == .signedIn(stage.account))
        try stage.save("disconnect-\(downloads)-\(look)")
        let windows = (window.windowScene?.windows ?? [window]).reversed()
        #expect(windows.contains { element(in: $0) { $0.accessibilityLabel == SettingsWord.aboutDisconnect.text } != nil })
        let leave = try #require(windows.lazy.compactMap { element(in: $0) { $0.accessibilityLabel == SettingsWord.disconnectNow.text && $0.accessibilityTraits.contains(.button) } }.first)
        #expect(leave.accessibilityActivate())
        for _ in 0..<200 where stage.services.session.state != .signedOut { try await Task.sleep(for: .milliseconds(20)) }
        #expect(stage.services.session.state == .signedOut)
    }

    /// The words of a mix lead to its page. Its switch asks before it stops the mix.
    @Test(arguments: Look.allCases)
    func aMixHasAPageAndASwitch(look: Look) async throws {
        try nameButtons(true)
        defer { try? nameButtons(false) }
        let stage = try await Stage(look: look) { $0.mixSettings = .fake() }
        await stage.services.mixSettings.load()
        try await stage.show(NavigationStack { DiscoverySettings() })
        func stack(in controller: UIViewController?) -> UINavigationController? {
            controller as? UINavigationController ?? controller?.children.lazy.compactMap(stack).first
        }
        let window = try #require(stage.window)
        let pages = try #require(stack(in: window.rootViewController))
        let words = try #require(element(in: window) { $0.accessibilityLabel?.hasPrefix("Fresh Mix, 10 songs") == true })
        #expect(words.accessibilityActivate())
        try await stage.settle()
        #expect(pages.viewControllers.count == 2 && pages.topViewController?.navigationItem.title == "Fresh Mix")
        pages.popViewController(animated: false)
        try await stage.settle()
        let choice = try #require(element(in: window) { $0.accessibilityLabel == "Fresh Mix" })
        #expect(choice.accessibilityActivate())
        try await stage.settle()
        #expect(pages.viewControllers.count == 1 && stage.core.answers.sentMixes.isEmpty)
        try stage.save("mixes-question-\(look)")
        let windows = (window.windowScene?.windows ?? [window]).reversed()
        let stop = try #require(windows.lazy.compactMap { element(in: $0) { $0.accessibilityLabel == SettingsWord.turnOff.text && $0.accessibilityTraits.contains(.button) } }.first)
        #expect(stop.accessibilityActivate())
        for _ in 0..<100 where stage.core.answers.sentMixes.isEmpty { try await Task.sleep(for: .milliseconds(20)) }
        #expect(stage.core.answers.sentMixes.first?.updated.mixes.map(\.enabled) == [true, false, false])
    }

    /// Choosing a playlist for songs, and one with songs that can be taken out.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func playlistSongs(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        func page(_ name: String, _ view: some View) async throws {
            try await stage.show(view, size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("playlists-\(name)-\(look)-\(size)")
        }
        stage.services.choices.setPinned(true, playlist: "For the Long Way Home")
        let song = stage.core.answers.songs[0]
        try await page("picker", PlaylistPicker(adding: SongsToAdd(songs: [song], name: song.title)))
        try await page("songs", NavigationStack { PlaylistScreen(id: "Road Trip", name: "Road Trip") })
    }

    /// The page with all imports, one of them, a song's details, and a new one.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func imports(look: Look, size: DynamicTypeSize) async throws {
        typealias Example = ImportExamples
        let songs = Example.detail(
            [
                Example.item("a", "failed", "01 Kestrel.flac", failure: Example.failure("import_target_unwritable", "import", "Permission denied")),
                Example.item("b", "needs_decision", "02 Echo.flac"),
            ], mode: "tag_in_place")
        let stage = try await Stage(
            look: look,
            pages: [
                "/api/library-import/batches": "[\(Example.batch(mode: "tag_in_place")),\(Example.batch("i2", status: "running", failed: 0, open: 0))]",
                "/api/playlists/import/jobs": Example.jobs, "/api/library-import/batches/i1": songs, "/api/library-import/scan": Example.scan,
            ]
        ) {
            $0.diagnoses["j3"] = FfiDiagnosis(
                failure: .init(stage: .sourceSearch, code: "x", said: "No results", advice: .otherQuery, action: nil, actionPlace: nil),
                attempts: [.init(attempt: 1, source: "peer", service: "Soulseek", seconds: 4, outcome: "failed", said: "Timed out")],
                search: .init(query: "Static Harbor Echo", responses: 3, files: 12, locked: 0, belowFloor: 0, notAudio: 0, rejected: [], closest: []),
                timeline: [])
        }
        func page(_ name: String, _ view: some View) async throws {
            try await stage.show(view, size: size, most: 12)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("imports-\(name)-\(look)-\(size)")
        }
        let services = stage.services
        await services.activity.load(.imports)
        try await page("list", NavigationStack { ImportsList().pageTop("Activity", .first) })
        let rows = try #require(services.activity.imports.rows)
        await services.imports.loadSongs(of: rows[0])
        try await page("one", ImportScreen(opened: rows[0]))
        try await page("running", ImportScreen(opened: rows[1]))
        try await page("details", PlaylistSongScreen(song: try #require(services.activity.playlistSongs?.first { $0.id == "j3" })))
        let new = services.imports.newImport(userID: "u1")
        await new.scan()
        new.mode = .tagAndOrganize
        try await page("new", NewImportScreen(new: new))
        let other = services.imports.newImport(userID: "u1")
        other.usesOtherFolder = true
        try await page("other", NewImportScreen(new: other))
    }

    /// Every step of an import.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func playlistImport(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(
            look: look,
            pages: [
                "/api/playlists/import/preview": PlaylistImporterTests.preview, "/api/playlists/import/commit": PlaylistImporterTests.result,
            ])
        let importer = stage.services.importer
        // Closing the page would forget everything, so it stays.
        try await stage.show(PlaylistImportScreen { _ in }, size: size, most: 8)
        func picture(_ name: String) async throws {
            try await stage.settle(most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("import-\(name)-\(look)-\(size)")
        }
        importer.link = "https://example.org/a-playlist-with-a-long-address"
        try await picture("link")
        await importer.look()
        #expect(importer.preview != nil)
        try await picture("review")
        await importer.start()
        #expect(importer.result != nil)
        try await picture("done")
    }

    /// Care with something of everything, its pages, and a library without faults.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func care(look: Look, size: DynamicTypeSize) async throws {
        func open(run: String) async throws -> Stage {
            let stage = try await Stage(
                look: look,
                pages: [
                    "/api/library-care/audit": CareServerTests.audit, "/api/library-care/duplicates": CareServerTests.duplicates,
                    "/api/library-care/low-bitrate": CareServerTests.low, "/api/library-care/backfill/status": run,
                ])
            await stage.services.care.scan()
            #expect(stage.services.care.audit.known != nil && stage.services.care.duplicates.known != nil)
            return stage
        }
        func page(_ name: String, _ view: some View, on stage: Stage) async throws {
            try await stage.show(NavigationStack { view }, size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("care-\(name)-\(look)-\(size)")
        }
        let stage = try await open(run: "null")
        try await page("found", CareScreen().pageTop("Care"), on: stage)
        for (name, part) in [("duplicates", CarePart.duplicates), ("quality", .quality), ("files", .files), ("unmatched", .unmatched)] {
            try await page(name, CarePage(part: part), on: stage)
        }
        try await page("running", CareScreen().pageTop("Care"), on: try await open(run: CareServerTests.run))
    }

    /// The pages that change something: the review of copies, the files to replace, and a song's details.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func careChanges(look: Look, size: DynamicTypeSize) async throws {
        let care = "/api/library-care"
        let stage = try await Stage(
            look: look,
            pages: [
                "\(care)/duplicates/preview-delete": DuplicateReviewTests.reviewed, "\(care)/replace/review": ReplacementReviewTests.files,
                "\(care)/inspect/s1": SongDetailsTests.song, "\(care)/retag": SongDetailsTests.found,
            ])
        func page(_ name: String, _ view: some View) async throws {
            try await stage.show(view, size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("care-\(name)-\(look)-\(size)")
        }
        let server = CareServer(stage.services)
        let copies = DuplicateReview(
            groups: [DuplicateReviewTests.group([DuplicateReviewTests.copy("a", "flac"), DuplicateReviewTests.copy("s2")])], server: server) {}
        copies.toggle("s2")
        await copies.check()
        try #require(copies.preview != nil)
        try await page("review", DeleteReview(review: copies))

        let files = ReplacementReview(server: server, folder: nil, onStarted: { _ in }, onUnsure: {})
        try await page("replace", ReplacementScreen(review: files))
        await files.check()
        files.ticked = ["1"]
        try await page("replace-files", ReplacementScreen(review: files))

        let details = SongDetails(songID: "s1", server: server) {}
        await details.load()
        details.fields[.year] = "1997"
        try await page("details", SongDetailsScreen(details: details))
        details.tab = .match
        await details.findMatches()
        details.picked = details.matches?.first
        try await page("match", SongDetailsScreen(details: details))
    }

    /// With figures, before anything was played, and with a tap on a song.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func stats(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) {
            $0.insights = .fake(tracks: 12_345, rated: 6789, plays: 98_765)
            $0.insights.genres.append(FfiCounted(name: "A Very Long Genre That Does Not Fit Beside Its Number", count: 3))
        }
        func page(_ name: String) async throws {
            try await stage.show(NavigationStack { StatsPage().pageTop("Stats") }, size: size, most: 8)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("stats-\(name)-\(look)-\(size)")
        }
        try await page("top")
        _ = try stage.coveredAtTheEnd()
        try await stage.settle(most: 6)
        try stage.save("stats-end-\(look)-\(size)")
        stage.core.answers.insights = .fake(rated: 0, average: 0, ratings: [0, 0, 0, 0, 0], plays: 0)
        stage.core.answers.insights.topArtists = []
        stage.core.answers.insights.topSongs = []
        stage.core.answers.insights.genres = []
        try await page("new")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func serverLists(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(
            look: look,
            pages: [
                "/api/library-import/batches": ServerExamples.imports, "/api/playlists/import/jobs": ServerExamples.jobs,
                "/api/archival-upgrades": ServerExamples.upgrades, "/api/navidrome/deletion-history": ServerExamples.deletions,
                "/api/shares/history": ServerExamples.shares([1, 2], next: "50"),
            ])
        for section in [ActivitySection.imports, .upgrades, .history] {
            await stage.services.activity.load(section)
            try await stage.show(activityPage(section), size: size)
            #expect(try stage.overflow().width <= 0.5, "\(section)")
            try stage.save("server-\(section)-\(look)-\(size)")
        }
        let failed = try await Stage(look: look)
        await failed.services.activity.load(.imports)
        try await failed.show(activityPage(.imports), size: size)
        try failed.save("server-failed-\(look)-\(size)")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func phoneDownloads(look: Look, size: DynamicTypeSize) async throws {
        let songs = FfiPinTarget.playlist(id: "Songs")
        let stage = try await Stage(look: look) {
            $0.members[songs] = $0.songs.map(\.id)
            $0.pins = [songs]
            $0.paused = ["s4"]
            $0.holdsDownloads = true
        }
        let downloads = stage.services.downloads
        await downloads.refresh()
        for _ in 0..<200 where downloads.loading.count < 2 { try await Task.sleep(for: .milliseconds(10)) }
        #expect(downloads.loading.count == 2)
        try await stage.show(activityPage(.downloads), size: size)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("downloads-\(look)-\(size)")
        stage.core.answers.pins = []
        stage.core.answers.holdsDownloads = false
        for _ in 0..<200 where !downloads.loading.isEmpty { try await Task.sleep(for: .milliseconds(10)) }
        await downloads.refresh()
        try await stage.settle()
        try stage.save("downloads-none-\(look)-\(size)")
    }

    /// A row that is swiped to pin must not take the swipe from the edge.
    @Test(arguments: Look.allCases)
    func theEdgeGoesBack(look: Look) async throws {
        let stage = try await Stage(look: look)
        try await stage.show(
            NavigationStack(path: .constant([1])) {
                Text("Home").navigationDestination(for: Int.self) { _ in SectionList(section: .playlists).pageTop("Playlists") }
            })
        func stack(in controller: UIViewController?) -> UINavigationController? {
            controller as? UINavigationController ?? controller?.children.lazy.compactMap(stack).first
        }
        let edge = try #require(stack(in: stage.window?.rootViewController)?.interactivePopGestureRecognizer)
        let rules = try #require(edge.delegate)
        #expect(rules.gestureRecognizerShouldBegin?(edge) == true)
        #expect(rules.gestureRecognizer?(edge, shouldBeRequiredToFailBy: UIPanGestureRecognizer()) == true)
        #expect(rules.gestureRecognizer?(edge, shouldBeRequiredToFailBy: UITapGestureRecognizer()) == false)
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func pinnedPlaylists(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        for id in ["For the Long Way Home", "gone", "drive"] { stage.services.choices.setPinned(true, playlist: id) }
        try await stage.show(NavigationStack { SectionList(section: .playlists).pageTop("Playlists") }, size: size)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("pins-\(look)-\(size)")
    }

    @Test(arguments: Look.allCases)
    func license(look: Look) async throws {
        let parts = LicenseScreen.parts
        #expect(parts.allSatisfy { $0.text.count > 500 }, "A file is missing.")
        #expect(
            parts.map(\.title) == [
                "Soulbeet for iPhone by Rizwan Ahsan", "Built on Soulbeet by Terry Raimondo", "Icons: Lucide", "Font: Space Grotesk",
                "Font: Commit Mono",
            ])
        let mine = try #require(parts.first).text
        #expect(mine.components(separatedBy: "\n\n").contains("Copyright (c) 2026 Rizwan Ahsan") && !mine.contains("Raimondo"))
        #expect(parts[1].text.contains("Copyright (c) 2025 Terry Raimondo"))
        let stage = try await Stage(look: look)
        try await stage.show(NavigationStack { LicenseScreen() })
        try stage.save("license-\(look)")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func settings(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) {
            $0.mixSettings = .fake()
            $0.history = FfiDiscoveryHistory(server: "", userId: "u1", sessionId: "s", enabled: false, generation: 1)
            $0.endlessState = FfiEndlessState(
                settings: FfiEndlessSettings(
                    enabled: true, feel: .balanced, batchSize: 5, triggerRemaining: 2, includeDiscovery: false), sync: .conflict)
        }
        let pages: [(String, AnyView)] = [
            ("home", AnyView(SettingsScreen(account: stage.account))),
            ("search", AnyView(SettingsScreen(account: stage.account, words: "down"))),
            ("nothing", AnyView(SettingsScreen(account: stage.account, words: "xylophone"))),
            ("general", AnyView(NavigationStack { GeneralSettings() })), ("library", AnyView(NavigationStack { LibrarySettings() })),
            ("downloads", AnyView(NavigationStack { DownloadSettings() })),
            ("discovery", AnyView(NavigationStack { DiscoverySettings() })),
            ("history", AnyView(NavigationStack { HistorySettings() })),
            ("account", AnyView(NavigationStack { AccountSettings(account: stage.account) })),
            ("password", AnyView(NavigationStack { PasswordScreen() })),
            ("volume", AnyView(NavigationStack { VolumeSettings() })), ("queue", AnyView(NavigationStack { QueueSettings() })),
            ("advanced", AnyView(NavigationStack { AdvancedSettings() })), ("about", AnyView(NavigationStack { AboutPage() })),
        ]
        for (name, page) in pages {
            try await stage.show(page, size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("settings-\(name)-\(look)-\(size)")
        }
        for (name, sync) in [("fine", FfiEndlessSync.current), ("offline", .offline), ("failed", .failed)] {
            stage.core.answers.endlessState.sync = sync
            for (page, view) in [("general", AnyView(NavigationStack { GeneralSettings() })), ("queue", AnyView(NavigationStack { QueueSettings() }))] {
                try await stage.show(view, size: size)
                #expect(try stage.overflow().width <= 0.5, "\(page) \(name)")
                try stage.save("settings-\(page)-\(name)-\(look)-\(size)")
            }
        }
        try await stage.show(NavigationStack { AdvancedSettings(changedOnly: true) }, size: size)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("settings-advanced-unchanged-\(look)-\(size)")
        stage.services.connection.settings.balance = .album
        stage.services.connection.settings.followsDevices = true
        try await stage.show(NavigationStack { AdvancedSettings(changedOnly: true) }, size: size)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("settings-advanced-changed-\(look)-\(size)")
        stage.services.connection.settings.balance = .automatic
        stage.services.connection.settings.followsDevices = false
        stage.alerts.allows = false
        await stage.services.alerts.turn(on: true)
        try await stage.show(NavigationStack { GeneralSettings() }, size: size)
        #expect(try stage.overflow().width <= 0.5)
        // With usual text the page fits.
        if size > .large { _ = try stage.coveredAtTheEnd() }
        try stage.save("settings-general-end-\(look)-\(size)")
        for (name, balance) in [("adjusted", Balance.album), ("off", .off)] {
            stage.services.connection.settings.balance = balance
            stage.services.connection.settings.volumeAdjustment = 2.5
            try await stage.show(NavigationStack { VolumeSettings() }, size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("settings-volume-\(name)-\(look)-\(size)")
        }
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func changePassword(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        let answers: [(String, Result<String?, FfiError>)] = [
            ("wrong", .failure(.ServerHttp(status: 409, body: "Wrong password."))), ("lost", .failure(.Http(detail: ""))), ("done", .success("fresh")),
        ]
        for (name, answer) in answers {
            let change = PasswordChange()
            (change.current, change.new, change.again) = ("yesterday", "tomorrow", "tomorrow")
            stage.core.answers.password = answer
            _ = await change.send(with: stage.services.session)
            try await stage.show(NavigationStack { // iOS leaves hidden passwords out of pictures.
                PasswordScreen(change: change, isShown: true) }, size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("settings-password-\(name)-\(look)-\(size)")
        }
        stage.services.sync.setOfflineOnly(true)
        try await stage.show(NavigationStack { AccountSettings(account: stage.account) }, size: size)
        try stage.save("settings-account-offline-\(look)-\(size)")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func linkDevice(look: Look, size: DynamicTypeSize) async throws {
        typealias Tests = DeviceLinkTests
        let pending = #"{"state":"pending"}"#
        let states: [(String, [String: String], [String: StubServer.Reply])] = [
            ("live", [Tests.create: Tests.code(), Tests.status: pending], [:]),
            ("warnings", [Tests.create: Tests.code(server: "http://localhost:9765", lasts: 20, isOpen: true), Tests.status: pending], [:]),
            ("linked", [Tests.create: Tests.code(), Tests.status: #"{"state":"redeemed","redeemed_device_name":"Living room TV"}"#], [:]),
            ("expired", [Tests.create: Tests.code(lasts: 1), Tests.status: #"{"state":"expired"}"#], [:]),
            ("cancelled", [Tests.create: Tests.code(), Tests.status: #"{"state":"revoked"}"#], [:]),
            ("wait", [:], [Tests.create: .init(status: 429, body: #"{"data":{"ServerError":{"details":{"reason":"wait","seconds":300}}}}"#)]),
        ]
        for (name, pages, refusals) in states {
            let stage = try await Stage(look: look, pages: pages.merging([Tests.revoke: "null"]) { $1 }, refusals: refusals)
            let link = stage.services.deviceLink
            link.open()
            let isThere = { switch name { case "live", "warnings": link.code != nil; default: link.code == nil && link.phase != .creating } }
            for _ in 0..<300 where !isThere() { try await Task.sleep(for: .milliseconds(10)) }
            try await stage.show(NavigationStack { LinkDeviceScreen(username: "alice") }, size: size, most: 8)
            #expect(isThere(), "\(name)")
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("settings-link-\(name)-\(look)-\(size)")
            link.close()
        }
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func tasteAndHistory(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look, pages: ["/api/discovery/culture-profile": TasteSettingsTests.profile()])
        func show(_ name: String, _ page: some View) async throws {
            try await stage.show(NavigationStack { page }, size: size, most: 12)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("settings-\(name)-\(look)-\(size)")
        }
        await stage.services.taste.load()
        try await show("taste", TasteSettingsPage())
        await stage.services.weather.turn(on: true)
        try await show("taste-live", TasteSettingsPage())
        stage.places.permission = .denied
        try await show("taste-blocked", TasteSettingsPage())
        stage.places.permission = .allowed
        stage.places.place = nil
        stage.services.weather.close()
        await stage.services.weather.turn(on: true)
        try await show("taste-no-place", TasteSettingsPage())
        try await show("countries", CountryList(chosen: .constant("FR")))
        try await show("history-old-server", HistorySettings())
        stage.core.answers.history = FfiDiscoveryHistory(server: "", userId: "u1", sessionId: "s", enabled: true, generation: 1)
        try await show("history-on", HistorySettings())
        stage.core.answers.historyReadError = .Http(detail: "")
        try await show("history-failed", HistorySettings())
        try await show("discovery-failed", DiscoverySettings())
        stage.services.sync.setOfflineOnly(true)
        try await show("taste-offline", TasteSettingsPage())
        stage.services.taste.close()
        try await show("taste-away", TasteSettingsPage())
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func librarySettingsWithProblems(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) { $0.oneStarRead = true }
        func show(_ name: String) async throws {
            try await stage.show(NavigationStack { LibrarySettings() }, size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("settings-library-\(name)-\(look)-\(size)")
        }
        try await show("fine")
        stage.core.answers.oneStarRefusal = (.Http(detail: ""), nil)
        await stage.services.libraryPreferences.set(.oneStar, false)
        try await show("unsure")
        stage.core.answers.waiting = [.fake(1), .fake(2), .fake(3, failed: true)]
        stage.core.answers.preferenceError = .Http(detail: "")
        stage.core.answers.syncs = [.failure(.ServerHttp(status: 500, body: ""))]
        await stage.services.sync.syncNow()
        try await show("failed")
        stage.services.sync.setOfflineOnly(true)
        try await show("offline")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func downloadSettingsWithALimit(look: Look, size: DynamicTypeSize) async throws {
        let album = FfiPinTarget.album(id: "x")
        let stage = try await Stage(look: look) {
            $0.songs = [.fake("a"), .fake("b")]
            $0.members = [album: ["a", "b"]]
            $0.downloadErrors = ["b": [.AudioStorageFull]]
        }
        let downloads = stage.services.downloads
        try await downloads.setLimit(8)
        try await downloads.download(album)
        for _ in 0..<300 where downloads.pause == nil { try await Task.sleep(for: .milliseconds(10)) }
        #expect(downloads.pause == .limitReached)
        for (name, page) in [("downloads", AnyView(DownloadSettings())), ("library", AnyView(LibrarySettings()))] {
            try await stage.show(NavigationStack { page }, size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("settings-\(name)-full-\(look)-\(size)")
        }
        try await stage.show(SettingsScreen(account: stage.account), size: size)
        #expect(try stage.overflow().width <= 0.5, "home")
        try stage.save("settings-home-full-\(look)-\(size)")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func queueSettingsThatAreNotAsAtFirst(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) {
            $0.holdsEndlessSettings = true
            $0.endlessState = FfiEndlessState(
                settings: FfiEndlessSettings(enabled: true, feel: .balanced, batchSize: 9, triggerRemaining: 4, includeDiscovery: false), sync: .current)
        }
        func show(_ name: String, _ page: QueueSettings) async throws {
            try await stage.show(NavigationStack { page }, size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("settings-queue-\(name)-\(look)-\(size)")
        }
        try await show("loading", QueueSettings())
        stage.core.answers.holdsEndlessSettings = false
        await stage.services.endlessSettings.load()
        try await show("changed", QueueSettings())
        try await show("restore", QueueSettings(isAskingToRestore: true))
    }

    /// Without the account's answer there is nothing to choose, only Retry.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func queueSettingsThatCannotLoad(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) { $0.endlessState.sync = .unavailable }
        func rows(in view: UIView?) -> [Int]? {
            (view as? UICollectionView).map { list in (0..<list.numberOfSections).map(list.numberOfItems) }
                ?? view?.subviews.lazy.compactMap(rows).first
        }
        try await stage.show(NavigationStack { QueueSettings() }, size: size)
        #expect(try stage.overflow().width <= 0.5)
        #expect(rows(in: stage.window) == [1])
        try stage.save("settings-queue-unavailable-\(look)-\(size)")
        try await stage.show(NavigationStack { GeneralSettings() }, size: size)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("settings-general-unavailable-\(look)-\(size)")
        stage.core.answers.endlessState = FfiEndlessState(
            settings: FfiEndlessSettings(enabled: true, feel: .balanced, batchSize: 5, triggerRemaining: 2, includeDiscovery: false),
            sync: .current)
        await stage.services.endlessSettings.load(replay: true)
        try await stage.show(NavigationStack { QueueSettings() }, size: size)
        #expect(rows(in: stage.window) == [3])
    }

    /// Each row leads to its own page, also after a search.
    @Test(arguments: [("", 0, SettingsPage.general), ("", 1, .library), ("", 2, .discovery), ("", 3, .account), ("", 4, .advanced), ("", 5, .about), ("down", 0, .downloads)])
    func aSettingsRowOpensItsPage(words: String, row: Int, page: SettingsPage) async throws {
        let stage = try await Stage()
        try await stage.show(SettingsScreen(account: stage.account, words: words))
        func stack(in controller: UIViewController?) -> UINavigationController? {
            controller as? UINavigationController ?? controller?.children.lazy.compactMap(stack).first
        }
        func list(in view: UIView) -> UICollectionView? { view as? UICollectionView ?? view.subviews.lazy.compactMap(list).first }
        let pages = try #require(stack(in: stage.window?.rootViewController))
        let rows = try #require(list(in: pages.view))
        let place = IndexPath(item: 0, section: row)
        rows.selectItem(at: place, animated: false, scrollPosition: [])
        rows.delegate?.collectionView?(rows, didSelectItemAt: place)
        try await stage.settle()
        #expect(pages.viewControllers.count == 2 && pages.topViewController?.navigationItem.title == page.title)
    }

    /// A line that wraps needs the same room above and below as a short one.
    @Test(arguments: [DynamicTypeSize.large, .accessibility3])
    func lyricsLinesAreEvenlyApart(size: DynamicTypeSize) {
        func height(_ view: some View) -> CGFloat {
            let page = UIHostingController(rootView: view.environment(\.dynamicTypeSize, size))
            return page.sizeThatFits(in: CGSize(width: 340, height: CGFloat.infinity)).height
        }
        let texts = ["Low tide", "and a very long line that does not fit into one row of the page"]
        let rooms = texts.map { height(LyricsLine(text: $0, isCurrent: false)) - height(Text($0).role(.title)) }
        #expect(abs(rooms[0] - rooms[1]) < 0.5 && rooms[0] >= 20, "\(rooms)")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func lyrics(look: Look, size: DynamicTypeSize) async throws {
        let words = ["Lanterns on the water", "and a very long line that does not fit into one row of the page", "", "Low tide, slow light"]
        let timed = (0..<24).map { #"{"start_ms":\#($0 * 5000),"text":"\#(words[$0 % 4])"}"# }.joined(separator: ",")
        let plain = words.map { #"{"text":"\#($0)"}"# }.joined(separator: ",")
        let answers = [
            "timed": #"[{"synced":true,"lines":[\#(timed)]}]"#, "plain": #"[{"synced":false,"lines":[\#(plain)]}]"#, "none": "[]",
        ]
        for (name, answer) in answers {
            let stage = try await Stage(look: look, pages: ["/api/client/lyrics": answer])
            // At 60 seconds, which is the 13th line.
            stage.load(song: 0)
            await stage.services.lyrics.show(stage.core.answers.songs[0])
            try await stage.show(LyricsScreen(), size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("lyrics-\(name)-\(look)-\(size)")
            guard name == "none" else { continue }
            try stage.services.lyrics.use(words.joined(separator: "\n"), for: stage.core.answers.songs[0])
            try await stage.settle()
            #expect(stage.services.lyrics.isPicked)
            try stage.save("lyrics-picked-\(look)-\(size)")
        }
    }

    /// The button stands left of Close, only for lyrics without times. Without lyrics, the page itself has one.
    @Test(arguments: Look.allCases)
    func lyricsCanBeReplaced(look: Look) async throws {
        func corner(_ answer: String) async throws -> [UInt8] {
            let stage = try await Stage(look: look, pages: ["/api/client/lyrics": answer])
            stage.load(song: 0)
            await stage.services.lyrics.show(stage.core.answers.songs[0])
            try await stage.show(LyricsScreen())
            let (bytes, width, _) = try stage.pixels()
            return (56..<112).flatMap { row in bytes[(row * width + width - 104) * 4..<(row * width + width - 64) * 4] }
        }
        let none = try await corner("[]")
        #expect(try await corner(#"[{"synced":false,"lines":[{"text":"Hello"}]}]"#) != none)
        #expect(try await corner(#"[{"synced":true,"lines":[{"start_ms":0,"text":"Hello"}]}]"#) == none)
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func lyricsSearch(look: Look, size: DynamicTypeSize) async throws {
        func entry(_ id: Int, _ title: String, _ album: String, _ seconds: Int, _ text: String) -> String {
            #"{"id":\#(id),"trackName":"\#(title)","artistName":"Static Harbor","albumName":"\#(album)","duration":\#(seconds),"plainLyrics":"\#(text)"}"#
        }
        let found = [
            entry(1, "Morning Tide", "Glass Atlas", 151, "[00:01.00] low water"),
            entry(2, "Morning Tide", "A Very Long Album Name That Does Not Fit on One Line at All", 158, "low water\\n\\nslow light"),
            entry(3, "Morning Tide (Live at the Old Harbor With Everybody Singing)", "Night Owls", 3725, "[00:02.00] low water"),
        ]
        let answers: [(String, StubServer.Reply)] = [
            ("found", .init(body: "[\(found.joined(separator: ","))]")), ("nothing", .init(body: "[]")), ("failed", .init(status: 500)),
        ]
        let stage = try await Stage(look: look)
        let song = stage.core.answers.songs[0]
        for (name, answer) in answers {
            let search = LyricsSearch(
                song: song, server: Lrclib(server: StubServer(answer).url, configuration: StubServer.configuration),
                connection: stage.services.connection)
            await search.search()
            try await stage.show(LyricsSearchScreen(search: search), size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("lyrics-search-\(name)-\(look)-\(size)")
            guard case .found(let list) = search.state else { continue }
            try await stage.show(NavigationStack { LyricsPreview(found: list[1], song: song) {} }, size: size)
            #expect(try stage.overflow().width <= 0.5)
            try stage.save("lyrics-search-preview-\(look)-\(size)")
        }
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func notifications(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) {
            $0.notifications = [
                .share("a", isAlbum: true, songs: 9, cover: "cover2"), .share("b", songs: 3, cover: "cover1"),
                .share("c", isRead: true),
            ]
            $0.shares["batch"] = .fake(
                [
                    .fake("s1", title: "Morning Tide"), .fake("s2", title: "Echo"), .fake("x", title: "Kestrel", status: .indexing),
                    .fake("y", title: "Under Glass", status: .removed),
                ], isAlbum: true)
        }
        await stage.services.inbox.refresh()
        let shared = NavigationStack { SharedMusicScreen(batchID: "batch") {} }
        for (name, page) in [("notifications", AnyView(NotificationsScreen())), ("shared", AnyView(shared))] {
            try await stage.show(page, size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("\(name)-\(look)-\(size)")
        }
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func otherPages(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        stage.load(song: 1)
        let signIn = stage.services.signIn
        let lost = SignInModel(session: stage.services.session) {
            SignInClient(server: $0, configuration: StubServer.configuration)
        }
        await lost.choose(typed: "nobody.example.com")
        #expect(lost.error != nil && lost.server == nil)
        let changes = [
            WaitingChange(id: 1, songID: "s1", text: "Added to favorites", hasFailed: true),
            WaitingChange(id: 2, songID: "s2", text: "Rated 4 stars", hasFailed: false),
        ]
        let pages: [(String, AnyView)] = [
            ("queue", AnyView(QueueScreen())), ("settings", AnyView(SettingsScreen(account: stage.account))),
            ("signin", AnyView(SignInScreen(model: signIn))), ("signin-error", AnyView(SignInScreen(model: lost))),
            ("who", AnyView(NavigationStack { SignInForm(model: signIn) })),
            ("scanner", AnyView(LinkSheet(model: signIn, address: .constant(""), way: .scan) { _ in })),
            ("pairing", AnyView(LinkSheet(model: signIn, address: .constant("music.example.com"), way: .type) { _ in })),
            ("again", AnyView(NavigationStack { SignInForm(model: signIn) {} })), ("broken", AnyView(CannotOpenScreen(text: "The file is damaged."))),
            ("changes", AnyView(NavigationStack { WaitingChangesScreen(changes: changes) {} })),
            ("sent", AnyView(NavigationStack { WaitingChangesScreen(changes: []) {} })),
        ]
        for (name, page) in pages {
            try await stage.show(page, size: size)
            #expect(try stage.overflow().width <= 0.5, "\(name)")
            try stage.save("\(name)-\(look)-\(size)")
        }
    }

    /// Nothing to read or tap stands where an error comes, so nothing moves when it does.
    @Test(arguments: Look.allCases)
    func aSignInErrorMovesNothing(look: Look) async throws {
        let stage = try await Stage(look: look)
        let lost = SignInModel(session: stage.services.session) {
            SignInClient(server: $0, configuration: StubServer.configuration)
        }
        await lost.choose(typed: "nobody.example.com")
        func page(_ name: String, _ model: SignInModel) -> AnyView {
            name == "signin" ? AnyView(SignInScreen(model: model)) : AnyView(NavigationStack { SignInForm(model: model) })
        }
        for name in ["signin", "who"] {
            try await stage.show(page(name, lost))
            try stage.save("\(name)-error-\(look)")
            let withError = try stage.pixels().bytes
            try await stage.show(page(name, stage.services.signIn))
            #expect(try stage.brightPointsFromTheFirstChange(to: withError) == 0, "\(name)")
        }
    }

    /// SwiftUI tells the names of its buttons only while a service like VoiceOver is on. This is the one for tests.
    private func nameButtons(_ isOn: Bool) throws {
        let (path, root) = ("/usr/lib/libAccessibility.dylib", ProcessInfo.processInfo.environment["IPHONE_SIMULATOR_ROOT"] ?? "")
        let library = try #require(dlopen(path, RTLD_NOW) ?? dlopen(root + path, RTLD_NOW))
        let set = try #require(dlsym(library, "_AXSSetAutomationEnabled"))
        unsafeBitCast(set, to: (@convention(c) (Int32) -> Void).self)(isOn ? 1 : 0)
    }

    /// The simulator has no camera, so the scanner offers to type the code.
    @Test(arguments: Look.allCases)
    func typingTheCodeSlidesIn(look: Look) async throws {
        let stage = try await Stage(look: look)
        try await stage.show(LinkSheet(model: stage.services.signIn, address: .constant("music.example.com"), way: .scan) { _ in })
        func stack(in controller: UIViewController?) -> UINavigationController? {
            controller as? UINavigationController ?? controller?.children.lazy.compactMap(stack).first
        }
        func button(in element: NSObject) -> NSObject? {
            if element.accessibilityLabel == SignInWord.enterCodeInstead.text { return element }
            let inside = (element.accessibilityElements as? [NSObject] ?? []) + ((element as? UIView)?.subviews ?? [])
            return inside.lazy.compactMap(button).first
        }
        try nameButtons(true)
        defer { try? nameButtons(false) }
        let window = try #require(stage.window)
        let scanner = try #require(stack(in: window.rootViewController))
        #expect(scanner.viewControllers.count == 1)
        for _ in 0..<400 where button(in: window) == nil { try await Task.sleep(for: .milliseconds(5)) }
        let enterCode = try #require(button(in: window))
        #expect(enterCode.accessibilityActivate())
        for _ in 0..<100 where scanner.transitionCoordinator == nil { try await Task.sleep(for: .milliseconds(5)) }
        #expect(scanner.transitionCoordinator?.isAnimated == true)
        try await stage.settle()
        #expect(stack(in: window.rootViewController) === scanner && scanner.viewControllers.count == 2)
        try stage.save("scanner-pairing-\(look)")
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func controls(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        let page = NavigationStack {
            CardList {
                Switch("On", isOn: .constant(true))
                Switch("Off, with a Longer Name", isOn: .constant(false))
                Switch("Not Possible Now", isOn: .constant(true)).disabled(true)
                ChoiceRow(title: "Mobile Data Quality", selection: .constant(1), options: [(1, "MP3, 320 kbps"), (2, "Original")])
                SegmentedChoice(title: "Direction", selection: .constant(1), options: [(1, "All"), (2, "Received"), (3, "Sent")])
                LevelSlider(value: .constant(0.4))
            }
            .pageTop("Controls")
        }
        try await stage.show(page, size: size)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("controls-\(look)-\(size)")
        #expect(try stage.drawnByIOS() == (look == .glass ? ["UISegmentedControl", "UISlider", "UISwitch"] : []))
        #expect(try stage.otherFonts() == [])
    }

    /// iOS makes a black check mark of its own button, on a circle that Classic does not have.
    @Test(arguments: Look.allCases, [EditMode.inactive, .active])
    func queueCanBeEdited(look: Look, mode: EditMode) async throws {
        let stage = try await Stage(look: look)
        stage.load(song: 1)
        try await stage.show(QueueScreen(editMode: mode))
        try stage.save("queue-\(mode == .active ? "editing" : "still")-\(look)")
        #expect(try stage.brightPointsBesideTheTitle() > 20)
    }

    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func queueWithEndless(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look) {
            $0.endlessState.settings = FfiEndlessSettings(
                enabled: true, feel: .balanced, batchSize: 5, triggerRemaining: 2, includeDiscovery: false)
        }
        await stage.services.endlessSettings.load()
        let songs = stage.core.answers.songs
        var queue = PlayQueue()
        queue.start(songs[0..<3].map(\.id), at: 1, shuffled: false)
        queue.appendEndless(songs[4..<6].map { ($0.id, "Similar to \(songs[0].title)") })
        stage.services.player.restore(queue, songs: songs, position: 60)
        try await stage.show(QueueScreen(), size: size)
        #expect(try stage.overflow().width <= 0.5)
        try stage.save("queue-endless-\(look)-\(size)")
    }

    @Test(arguments: Look.allCases)
    func queueCanBeCleared(look: Look) async throws {
        let stage = try await Stage(look: look)
        stage.load(song: 3)
        stage.services.player.clearNext()
        try await stage.show(QueueScreen())
        try stage.save("queue-cleared-\(look)")
        #expect(stage.services.player.cleared != nil)
        let songs = SongsToAdd(songs: stage.services.player.queuedSongs, name: "Queue, 26 December")
        try await stage.show(PlaylistDetails(playlist: nil, adding: songs, name: songs.name) { _ in })
        try stage.save("queue-save-\(look)")
    }

    /// With everything that a menu can hold.
    @Test(arguments: [DynamicTypeSize.large, .accessibility5])
    func classicMenu(size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: .classic)
        let song = stage.core.answers.songs[7]
        for (name, button) in [("top", CGRect(x: 340, y: 70, width: 44, height: 44)), ("bottom", CGRect(x: 340, y: 700, width: 44, height: 44))] {
            let menu = FloatingMenu(button: button) {
                if name == "top" {
                    Button("Play Next", systemImage: "text.line.first.and.arrowtriangle.forward") {}
                    Button("Not Possible Now", systemImage: "globe") {}.disabled(true)
                    SortOptions(list: .songs)
                    Section { Button("Delete Playlist", systemImage: "trash", role: .destructive) {} }
                } else {
                    SongMenu(song: song) { _ in }
                }
            }
            try await stage.show(menu, size: size)
            try stage.save("menu-\(name)-\(size)")
        }
    }

    /// Play Next, Add to Queue, Favorite and Rate make no sense there, or have their own buttons.
    @Test func thePlayersMenuIsShorter() async throws {
        let stage = try await Stage(look: .classic)
        let song = stage.core.answers.songs[7]
        func height(_ name: String, @ViewBuilder _ entries: () -> some View) async throws -> CGFloat {
            try await stage.show(FloatingMenu(button: CGRect(x: 340, y: 620, width: 44, height: 44)) { entries() })
            func all(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(all) }
            try stage.save("menu-\(name)")
            let window = try #require(stage.window)
            let menu = try #require(all(window).compactMap { $0 as? UIScrollView }.first)
            return menu.contentSize.height
        }
        let everywhere = try await height("of-a-song") { SongMenu(song: song) { _ in } }
        let inPlayer = try await height("in-the-player") { SongMenu(song: song, isInPlayer: true) { _ in } }
        let one = try await height("one") { Button("One", systemImage: "star") {} }
        let five = try await height("five") { ForEach(0..<5) { _ in Button("One", systemImage: "star") {} } }
        #expect(abs(everywhere - inPlayer - (five - one)) < 1, "\(everywhere) \(inPlayer) \(five) \(one)")
    }

    /// iOS lets a scrolling view near the top of the screen draw beyond its edge.
    @Test func aScrolledMenuStaysInItsCard() async throws {
        let stage = try await Stage(look: .classic)
        let song = stage.core.answers.songs[7]
        try await stage.show(FloatingMenu(button: CGRect(x: 340, y: 520, width: 44, height: 44)) { SongMenu(song: song) { _ in } })
        func all(_ view: UIView) -> [UIView] { [view] + view.subviews.flatMap(all) }
        let window = try #require(stage.window)
        let menu = try #require(all(window).compactMap { $0 as? UIScrollView }.first)
        #expect(menu.contentSize.height > menu.bounds.height + 20)
        menu.contentOffset.y = 26
        try await stage.settle()
        try stage.save("menu-scrolled")
        // Next to the bar at the top, iOS makes the view itself reach under it.
        let card = menu.convert(menu.bounds.inset(by: menu.adjustedContentInset), to: window)
        try #require(card.minY > 20, "\(card)")
        let (bytes, width, _) = try stage.pixels()
        // The shadow is darker than the page, never brighter.
        let bright = (0..<Int(card.minY) - 2).reduce(0) { sum, y in
            sum + (Int(card.minX)..<Int(card.maxX)).count { x in bytes[(y * width + x) * 4] > 90 }
        }
        #expect(bright == 0, "\(card)")
    }

    /// One that iOS draws would be an alert.
    @Test(arguments: Look.allCases, [DynamicTypeSize.large, .accessibility5])
    func questions(look: Look, size: DynamicTypeSize) async throws {
        let stage = try await Stage(look: look)
        let shown = Binding.constant(true)
        let long = "This deletes the library, downloads and unsent changes on this iPhone. Your music on the server stays."
        let pages: [(String, AnyView)] = [
            ("delete", AnyView(Color.clear.question("Delete “A Playlist with a Rather Long Name”?", isPresented: shown) {
                Button("Cancel", role: .cancel) {}
                Button("Delete Playlist", role: .destructive) {}
            } message: { Text(long) })),
            ("rename", AnyView(Color.clear.question("Rename This iPhone", isPresented: shown) {
                TextField("Name", text: .constant("iPhone"))
            } actions: {
                Button("Cancel", role: .cancel) {}
                Button("Save") {}
            } message: { Text("Your other devices show this name.") })),
            ("options", AnyView(Color.clear.options("An Album", isPresented: shown) {
                Button("Try Again") {}
                Button("Stop and Remove Download", role: .destructive) {}
            } message: { Text("2 songs could not be downloaded") })),
            ("told", AnyView(Color.clear.question("Could Not Sign Out", isPresented: shown) {} message: { Text("There is no connection.") })),
        ]
        for (name, page) in pages {
            try await stage.show(page, size: size, most: 12)
            let front = try #require(stage.window?.rootViewController?.presentedViewController, "\(name)")
            #expect((front is UIAlertController) == (look == .glass), "\(name)")
            try stage.save("question-\(name)-\(look)-\(size)")
        }
    }
}
