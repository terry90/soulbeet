import SoulbeetCore
import SwiftUI

func storageText(used: UInt64, available: UInt64?) -> String {
    "\(sizeText(used)) used" + (available.map { ". \(sizeText($0)) Available" } ?? "")
}

/// How much room the downloads take, and how much the phone has left.
struct StorageRow: View {
    @Environment(AppServices.self) private var services
    @Environment(\.scenePhase) private var scene
    @State private var available: UInt64?

    private struct Request: Equatable {
        let used: UInt64
        /// The user may have made room in another app.
        let scene: ScenePhase
    }

    var body: some View {
        if let used = services.downloads.stats?.totalAudioBytes {
            Text(storageText(used: used, available: available)).role(.mono)
                .task(id: Request(used: used, scene: scene)) { available = services.downloads.available }
        }
    }
}
