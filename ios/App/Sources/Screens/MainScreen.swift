import SoulbeetCore
import SwiftUI

/// The pages that can be opened from more than one place.
enum Route: Hashable {
    case section(LibrarySection)
    case moments
    case moods
    case album(id: String)
    /// From a song, with its album: not every artist of a song has a page.
    case artist(id: String, albumID: String? = nil)
    case playlist(id: String, name: String)
    /// Of the online catalog.
    case onlineArtist(id: String, name: String)
    case onlineAlbum(FfiOnlineAlbumMatch)
    /// A part of Care with a page of its own.
    case care(CarePart)
}

@MainActor
@Observable
final class Navigator {
    enum Area: CaseIterable {
        case home, discover, search, library, activity

        /// In Liquid Glass, search stands apart at the end. Classic has the order of Soulbeet's website.
        static func order(in look: Look) -> [Area] {
            switch look {
            case .glass: [.home, .discover, .library, .activity, .search]
            case .classic: [.home, .discover, .search, .library, .activity]
            }
        }
    }
    private(set) var area = Area.home
    private var paths: [Area: [Route]] = [:]

    func path(of area: Area) -> [Route] { paths[area] ?? [] }
    func setPath(_ path: [Route], of area: Area) { paths[area] = path }

    /// The open tab goes back to its first page.
    func select(_ area: Area) {
        if area == self.area { paths[area] = [] } else if area == .activity { openBusySection() }
        self.area = area
    }

    /// What Activity shows.
    var activity = ActivitySection.transfers
    /// The songs on their way to this iPhone, and those on their way to the server.
    @ObservationIgnored var activityCounts: () -> (phone: Int, server: Int) = { (0, 0) }

    /// The number on the tab must not lead to an empty page.
    private func openBusySection() {
        let (phone, server) = activityCounts()
        if activity == .transfers, server == 0, phone > 0 { activity = .downloads }
        if activity == .downloads, phone == 0, server > 0 { activity = .transfers }
    }

    func showTransfers() {
        activity = .transfers
        show(.activity)
    }

    func showSearch() { show(.search) }

    private func show(_ area: Area) {
        paths[area] = []
        self.area = area
    }

    /// In the tab that is open.
    func open(_ route: Route) { paths[area, default: []].append(route) }
}

struct MainScreen: View {
    let account: Account
    @Environment(AppServices.self) private var services
    @State private var navigator: Navigator
    @State private var isShowingPlayer = false
    @State private var isShowingDevices = false
    @State private var openedShare: ShareAlerts.OpenedShare?
    @State private var tint: RGB?

    private struct Place: Equatable {
        let area: Navigator.Area
        let path: [Route]
    }

    init(account: Account, navigator: Navigator = Navigator()) {
        self.account = account
        _navigator = State(initialValue: navigator)
        UITabBar.colorCounts()
    }

    var body: some View {
        let look = services.connection.settings.look
        TabView(selection: Binding { navigator.area } set: { navigator.select($0) }) {
            ForEach(Navigator.Area.order(in: look), id: \.self) { area in
                Tab(area.title, systemImage: area.icon, value: area, role: look == .glass && area == .search ? .apart : nil) {
                    NavigationStack(path: Binding { navigator.path(of: area) } set: { navigator.setPath($0, of: area) }) {
                        firstPage(area).routes()
                    }
                    .aboveTabs(tint: tint, open: openPlayer)
                }
                .badge(area == .activity ? countText(services.activityCount).map { Text($0) } : nil)
            }
        }
        .shrinkingBar(look == .glass)
        .miniPlayer(isShown: services.showsPlayer && look == .glass, open: openPlayer)
        .sourceSheet()
        .sheet(isPresented: $isShowingDevices) { DevicesScreen() }
        .sheet(item: $openedShare) { NotificationsScreen(opened: $0) }
        .onChange(of: services.alerts.opened, initial: true) {
            guard let share = services.alerts.opened else { return }
            services.alerts.opened = nil
            Task {
                // Only one page at a time can be over the others.
                await closeSheets()
                openedShare = share
            }
        }
        .sheet(isPresented: $isShowingPlayer) {
            NowPlayingScreen(tint: tint) { route in
                isShowingPlayer = false
                navigator.open(route)
            }
        }
        .onChange(of: Place(area: navigator.area, path: navigator.path(of: navigator.area))) { services.clips.leave() }
        .onChange(of: services.player.notice) {
            if let notice = services.player.notice { AccessibilityNotification.Announcement(notice).post() }
        }
        .onChange(of: services.edits.dropped?.id) {
            if let song = services.edits.dropped {
                AccessibilityNotification.Announcement(droppedText(song) + " Undo is possible for 5 seconds.").post()
            }
        }
        .onChange(of: services.deleting.leaving) {
            if let leaving = services.deleting.leaving {
                AccessibilityNotification.Announcement(leavingText(leaving) + " Undo is possible for 5 seconds.").post()
            }
        }
        .editQuestions(isInFront: !isShowingPlayer)
        .playlistForms(isInFront: !isShowingPlayer) { navigator.open($0) }
        .songDetails(isInFront: !isShowingPlayer)
        .environment(navigator)
        .onAppear {
            services.requests.openTransfers = { [weak navigator] in navigator?.showTransfers() }
            navigator.activityCounts = { [weak services] in (services?.downloads.remaining ?? 0, services?.transfers.badge ?? 0) }
        }
        .task { await services.libraryOpened() }
        .task(id: services.shown.currentSong?.coverArtId) {
            tint = await services.artwork.tint(id: services.shown.currentSong?.coverArtId)
        }
        .task(id: services.sync.lastSync) { await services.libraryChanged() }
        // Another account starts at the top.
        .id(account)
    }

    /// Without a song, there is nothing to show but the devices.
    private func openPlayer() {
        if services.shown.queue.current == nil { isShowingDevices = true } else { isShowingPlayer = true }
    }

    @ViewBuilder private func firstPage(_ area: Navigator.Area) -> some View {
        switch area {
        case .home: HomeScreen(account: account)
        case .discover: DiscoverScreen(account: account)
        case .search: SearchScreen()
        case .library: LibraryScreen(account: account)
        case .activity: ActivityScreen()
        }
    }
}

/// Whatever page opened them.
@MainActor
func closeSheets() async {
    let windows = UIApplication.shared.connectedScenes.compactMap { ($0 as? UIWindowScene)?.keyWindow }
    for page in windows.compactMap(\.rootViewController) where page.presentedViewController != nil {
        await withCheckedContinuation { done in page.dismiss(animated: true) { done.resume() } }
    }
}

extension UITabBar {
    /// The number on a tab is red otherwise. SwiftUI has no color for it, and `badgeColor` of the items does nothing here.
    fileprivate static func colorCounts() {
        let bar = UITabBarAppearance()
        for layout in [bar.stackedLayoutAppearance, bar.inlineLayoutAppearance, bar.compactInlineLayoutAppearance] {
            for state in [layout.normal, layout.selected, layout.focused] {
                state.badgeBackgroundColor = UIColor(Palette.greenSolid)
                state.badgeTextAttributes = [.foregroundColor: UIColor(Palette.greenInk)]
            }
        }
        appearance().standardAppearance = bar
        appearance().scrollEdgeAppearance = bar
    }
}

extension TabRole {
    /// On the right, on its own. Since iOS 27, `search` stands with the others.
    fileprivate static var apart: TabRole { if #available(iOS 27, *) { .prominent } else { .search } }
}

extension Navigator.Area {
    var title: String {
        switch self {
        case .home: "Home"
        case .discover: "Discover"
        case .search: "Search"
        case .library: "Library"
        case .activity: "Activity"
        }
    }

    fileprivate var icon: String {
        switch self {
        case .home: "house.fill"
        case .discover: "sparkles"
        case .search: "magnifyingglass"
        case .library: "square.stack.fill"
        case .activity: "waveform.path.ecg"
        }
    }
}

extension View {
    /// Scrolling down leaves the open tab, the player and search. Before iOS 26.1, the player is the app's own and would stay.
    @ViewBuilder
    fileprivate func shrinkingBar(_ isOn: Bool) -> some View {
        if #available(iOS 26.1, *) { tabBarMinimizeBehavior(isOn ? .onScrollDown : .never) } else { self }
    }

    fileprivate func routes() -> some View {
        navigationDestination(for: Route.self) { route in
            switch route {
            case .section(let section): SectionList(section: section).pageTop(section.title)
            case .moments: MomentsScreen()
            case .moods: MoodScreen()
            case .album(let id): AlbumScreen(id: id)
            case .artist(let id, let albumID): ArtistScreen(id: id, albumID: albumID)
            case .playlist(let id, let name): PlaylistScreen(id: id, name: name)
            case .onlineArtist(let id, let name): OnlineArtistScreen(id: id, name: name)
            case .onlineAlbum(let album): OnlineAlbumScreen(album: album)
            case .care(let part): CarePage(part: part)
            }
        }
    }
}
