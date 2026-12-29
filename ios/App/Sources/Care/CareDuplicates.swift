import SwiftUI

/// Songs that are there more than once. Copies go only after a review and a last question.
struct DuplicateList: View {
    @Environment(AppServices.self) private var services
    @State private var review: DuplicateReview?

    var body: some View {
        let care = services.care
        Group {
            if let review {
                PlainList {
                    Group {
                        Text("Choose the copies you don’t need, up to \(DuplicateReview.most) at a time. Nothing is removed before you have reviewed it.")
                            .role(.small).foregroundStyle(Palette.textSecondary)
                        if let result = review.result { Text(result).role(.small, weight: .semibold).foregroundStyle(Palette.green) }
                        if let problem = review.problem, review.preview == nil {
                            Text(problem).role(.small).foregroundStyle(Palette.gold)
                        }
                        if care.isScanning {
                            HStack(spacing: 8) {
                                ProgressView().controlSize(.small)
                                Text("Scanning…").role(.small).foregroundStyle(Palette.textSecondary)
                            }
                        } else if let failure = care.duplicates.failure {
                            NoticeCard(title: "Couldn’t Check", text: failure, isAway: true, retry: { Task { await care.scan() } })
                        } else if review.groups.isEmpty {
                            Text("No duplicate songs.").role(.small).foregroundStyle(Palette.textSecondary)
                        } else if review.hasLowerQuality {
                            SmallButton(title: "Select Lower-Quality Copies") { review.chooseLowerQuality() }
                        }
                        ForEach(review.groups) { DuplicateCard(group: $0, review: review) }
                    }
                    .listRowSeparator(.hidden)
                }
                .disabled(care.isScanning)
                .safeAreaInset(edge: .bottom, spacing: 0) { if !review.chosen.isEmpty { bar(review) } }
                .sheet(isPresented: Binding { review.preview != nil } set: { if !$0 { review.leaveReview() } }) { DeleteReview(review: review) }
            } else {
                // Without anything in it, the page would never appear.
                Color.clear
            }
        }
        .onAppear {
            guard review == nil else { return }
            review = DuplicateReview(
                groups: care.duplicates.known?.groups ?? [], folder: care.folder, server: CareServer(services)
            ) { [services] in
                Task {
                    async let scan: Void = services.care.scan()
                    async let sync: Void = services.sync.syncNow()
                    _ = await (scan, sync)
                }
            }
        }
        .onChange(of: care.duplicates.known) { review?.show($1?.groups ?? []) }
    }

    private func bar(_ review: DuplicateReview) -> some View {
        HStack(spacing: 12) {
            Button("Clear") { review.clear() }.role(.body, weight: .semibold).foregroundStyle(Palette.textSecondary)
                .frame(minHeight: 44).disabled(review.isBusy)
            Button { Task { await review.check() } } label: {
                HStack(spacing: 8) {
                    if review.isChecking { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                    Text(review.isChecking ? "Checking…" : "Review \(many(review.chosen.count, "Copy", "Copies"))").frame(maxWidth: .infinity)
                }
            }
            .buttonStyle(FilledButton()).disabled(review.isBusy)
        }
        .bottomBar()
    }
}

private struct DuplicateCard: View {
    let group: DuplicateGroup
    let review: DuplicateReview

    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text(group.title).role(.body, weight: .semibold).foregroundStyle(Palette.text)
            Text(group.artist).role(.small).foregroundStyle(Palette.textSecondary)
            if group.sameRecording != true {
                Text(group.sameRecording == false ? "Different recordings" : "May be different versions. Listen before you remove one.")
                    .role(.small).foregroundStyle(Palette.gold)
            }
            ForEach(group.copies) { row($0) }
        }
        .padding(14).frame(maxWidth: .infinity, alignment: .leading).card()
    }

    private func row(_ copy: DuplicateCopy) -> some View {
        let isChosen = review.chosen[copy.songId] != nil
        let isBest = group.sameRecording == true && copy.isOwnFolder && copy.songId == group.recommendedKeepSongId
        let isElsewhere = !review.isInReach(copy)
        return Button { review.toggle(copy.songId) } label: {
            HStack(alignment: .top, spacing: 12) {
                Image(systemName: isChosen ? "checkmark.square.fill" : "square").font(.system(size: 20))
                    .foregroundStyle(isChosen ? Palette.red : Palette.textMuted).opacity(isElsewhere ? 0 : 1).accessibilityHidden(true)
                VStack(alignment: .leading, spacing: 2) {
                    Text(facts(copy)).role(.small, weight: .semibold).foregroundStyle(Palette.text)
                    Text([copy.album, copy.folderLabel].compactMap { $0?.unlessBlank }.joined(separator: " · ")).role(.small)
                        .foregroundStyle(Palette.textSecondary)
                    if let marks = marks(copy) { Text(marks).role(.small).foregroundStyle(Palette.textSecondary) }
                    if isBest { Text("Best copy").role(.small, weight: .semibold).foregroundStyle(Palette.green) }
                    if isElsewhere { Text("In another folder").role(.small).foregroundStyle(Palette.textMuted) }
                }
                Spacer(minLength: 0)
            }
            .multilineTextAlignment(.leading).padding(.vertical, 6).frame(minHeight: 44).contentShape(.rect)
        }
        .buttonStyle(.plain)
        .disabled(!review.canChoose(copy.songId))
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(isChosen ? .isSelected : [])
    }

    private func facts(_ copy: DuplicateCopy) -> String {
        [audioText(copy.format, copy.bitrateKbps), copy.fileSizeBytes.map(sizeText)].compactMap(\.self).joined(separator: " · ")
    }

    private func marks(_ copy: DuplicateCopy) -> String? {
        [
            copy.starred ? "Favorite" : nil, copy.rating > 0 ? many(copy.rating, "star") : nil,
            copy.playCount > 0 ? many(copy.playCount, "play") : nil,
        ].compactMap(\.self).joined(separator: " · ").unlessBlank
    }
}

private func audioText(_ format: String?, _ rate: Int?) -> String {
    guard let format = format?.unlessBlank?.uppercased() else { return "Audio" }
    return rate.map { $0 > 0 ? "\(format) \($0) kbps" : format } ?? format
}

func sizeText(_ bytes: Int64) -> String { bytes.formatted(.byteCount(style: .file)) }

/// What would go and what stays, before anything is removed.
struct DeleteReview: View {
    let review: DuplicateReview
    @State private var isAsking = false

    var body: some View {
        NavigationStack {
            if let preview = review.preview {
                let going = preview.entries.filter(\.isGoing)
                let staying = preview.entries.filter { !$0.isGoing }
                PlainList {
                    if let problem = review.problem { Text(problem).role(.small).foregroundStyle(Palette.gold).listRowSeparator(.hidden) }
                    if !going.isEmpty {
                        part("Will Remove", "Frees \(sizeText(preview.reclaimableBytes)) on your server.")
                        ForEach(going) { row($0) }
                    }
                    if !staying.isEmpty {
                        part("Protected", "These copies stay where they are.")
                        ForEach(staying) { row($0) }
                    }
                    if preview.confirmable == nil {
                        part("Nothing to Remove", going.isEmpty ? "None of these copies can be removed." : "The review is not clear. Go back and review the copies again.")
                    }
                }
                .safeAreaInset(edge: .bottom, spacing: 0) {
                    if preview.confirmable != nil {
                        Button { isAsking = true } label: {
                            HStack(spacing: 8) {
                                if review.isRemoving { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                                Text(review.isRemoving ? "Removing…" : "Remove \(many(going.count, "Copy", "Copies"))").frame(maxWidth: .infinity)
                            }
                        }
                        .buttonStyle(FilledButton()).disabled(review.isBusy).bottomBar()
                    }
                }
                .question("Remove \(many(going.count, "Copy", "Copies"))?", isPresented: $isAsking) {
                    Button("Cancel", role: .cancel) {}
                    Button("Remove", role: .destructive) { Task { await review.remove() } }
                } message: {
                    Text("They are permanently deleted from your server. This can’t be undone.")
                }
                .pageTop("Review Copies", .sheet) { Button("Close", systemImage: "xmark") { review.leaveReview() }.disabled(review.isRemoving) }
            }
        }
        .interactiveDismissDisabled(review.isRemoving)
    }

    private func part(_ title: String, _ text: String) -> some View {
        VStack(alignment: .leading, spacing: 4) {
            Heading(title)
            Text(text).role(.small).foregroundStyle(Palette.textSecondary)
        }
        .padding(.top, 8).listRowSeparator(.hidden)
    }

    private func row(_ entry: DeletePreview.Entry) -> some View {
        let lists = entry.guard.ownPlaylists?.count ?? 0
        return VStack(alignment: .leading, spacing: 2) {
            Text(entry.title).role(.body).foregroundStyle(Palette.text)
            Text("\(entry.artist) · \(entry.album)").role(.small).foregroundStyle(Palette.textSecondary)
            Text("\(audioText(entry.format, entry.bitrateKbps)) · \(sizeText(entry.fileSizeBytes))").role(.small)
                .foregroundStyle(Palette.textSecondary)
            if let reason = entry.reason { Text(reason).role(.small).foregroundStyle(Palette.gold) }
            if entry.isGoing, lists > 0 { Text("In \(many(lists, "playlist")) of yours").role(.small).foregroundStyle(Palette.gold) }
        }
        .accessibilityElement(children: .combine)
    }
}
