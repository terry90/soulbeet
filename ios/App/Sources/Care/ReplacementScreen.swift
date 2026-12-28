import SwiftUI
import UIKit

/// Overwrites covers and lyrics that are there already, picked one by one.
struct ReplacementScreen: View {
    let review: ReplacementReview
    @Environment(\.dismiss) private var dismiss
    @State private var isAsking = false

    var body: some View {
        @Bindable var review = review
        NavigationStack {
            PlainList {
                Group {
                    if let problem = review.problem { Text(problem).role(.small).foregroundStyle(Palette.gold) }
                    if let list = review.list {
                        found(list)
                    } else {
                        Text("Soulbeet looks for new covers and lyrics and puts them in place of the ones you have. First, choose the files.")
                            .role(.small).foregroundStyle(Palette.textSecondary)
                        Switch("Album Covers", isOn: $review.covers).tint(Palette.greenSolid).disabled(review.isBusy)
                        Switch("Lyrics", isOn: $review.lyrics).tint(Palette.greenSolid).disabled(review.isBusy)
                    }
                }
                .role(.body).foregroundStyle(Palette.text).listRowSeparator(.hidden)
            }
            .safeAreaInset(edge: .bottom, spacing: 0) { bar }
            .question("Replace \(review.count)?", isPresented: $isAsking) {
                Button("Cancel", role: .cancel) {}
                Button("Replace", role: .destructive) { Task { await review.replace() } }
            } message: {
                Text("Your current copies are overwritten where something new is found. This can’t be undone.")
            }
            .pageTop("Replace Existing Files", .sheet) {
                Button("Close", systemImage: "xmark") { dismiss() }.disabled(review.isStarting)
            }
        }
        .interactiveDismissDisabled(review.isStarting)
        .onChange(of: review.hasStarted) { if $1 { dismiss() } }
    }

    @ViewBuilder private func found(_ list: ReplacementList) -> some View {
        if list.files.isEmpty {
            Text((list.unsupported ?? 0) > 0 ? "The files here are inside the songs, and can’t be replaced." : "There is nothing to replace.")
                .role(.small).foregroundStyle(Palette.textSecondary)
        } else {
            let all = Set(list.files.map(\.fileId))
            Text("Tick the files to replace.").role(.small).foregroundStyle(Palette.textSecondary)
            if let range = review.range, list.total > list.files.count {
                Text("Files \(range.lowerBound.formatted()) to \(range.upperBound.formatted()) of \(list.total.formatted()).").role(.small)
                    .foregroundStyle(Palette.textSecondary)
                HStack(spacing: 8) {
                    if let previous = review.previous { SmallButton(title: "Previous Files") { Task { await review.show(from: previous) } } }
                    if let next = review.next { SmallButton(title: "Next Files") { Task { await review.show(from: next) } } }
                }
                .disabled(review.isBusy)
            }
            if let more = list.unsupported, more > 0 {
                Text("\(many(more, "more file")) can’t be replaced, because of how \(more == 1 ? "it is" : "they are") stored.").role(.small)
                    .foregroundStyle(Palette.textSecondary)
            }
            SmallButton(title: review.ticked == all ? "Select None" : "Select All") { review.ticked = review.ticked == all ? [] : all }
            ForEach(list.files) { row($0, list) }
        }
    }

    private func row(_ file: ReplacementList.File, _ list: ReplacementList) -> some View {
        let isTicked = review.ticked.contains(file.fileId)
        return Button {
            if isTicked { review.ticked.remove(file.fileId) } else { review.ticked.insert(file.fileId) }
        } label: {
            HStack(spacing: 12) {
                Image(systemName: isTicked ? "checkmark.square.fill" : "square").font(.system(size: 20))
                    .foregroundStyle(isTicked ? Palette.green : Palette.textMuted).accessibilityHidden(true)
                if file.isCover {
                    FileCover(review: list.reviewId ?? "", file: file.fileId)
                } else {
                    Image(systemName: "quote.bubble").font(.system(size: 18)).foregroundStyle(Palette.textSecondary).frame(width: 44, height: 44)
                        .accessibilityHidden(true)
                }
                VStack(alignment: .leading, spacing: 2) {
                    Text(file.isCover ? file.album : file.title).role(.body).foregroundStyle(Palette.text)
                    Text(file.artist).role(.small).foregroundStyle(Palette.textSecondary)
                    Text([file.place, file.fileName].compactMap { $0?.unlessBlank }.joined(separator: " · ")).role(.small)
                        .foregroundStyle(Palette.textMuted)
                }
                Spacer(minLength: 0)
            }
            .multilineTextAlignment(.leading).frame(minHeight: 48).contentShape(.rect)
        }
        .buttonStyle(.plain).disabled(review.isBusy)
        .accessibilityElement(children: .combine)
        .accessibilityLabel("\(file.isCover ? "Cover" : "Lyrics"), \(file.isCover ? file.album : file.title), \(file.artist)")
        .accessibilityAddTraits(isTicked ? .isSelected : [])
    }

    private var bar: some View {
        Button {
            if review.list == nil { Task { await review.check() } } else if review.files.isEmpty { review.back() } else { isAsking = true }
        } label: {
            HStack(spacing: 8) {
                if review.isBusy { ProgressView().controlSize(.small).tint(Palette.greenInk) }
                Text(title).frame(maxWidth: .infinity)
            }
        }
        .buttonStyle(FilledButton())
        .disabled(review.isBusy || (review.list == nil ? !review.covers && !review.lyrics : !review.files.isEmpty && !review.canReplace))
        .bottomBar()
    }

    private var title: String {
        if review.isStarting { return "Starting…" }
        if review.isChecking { return "Looking for Files…" }
        if review.list == nil { return "Show Files" }
        return review.files.isEmpty ? "Back" : review.canReplace ? "Replace \(review.count)" : "Replace"
    }
}

/// The very picture that would be overwritten, not one that only looks like it.
private struct FileCover: View {
    let review, file: String
    @Environment(AppServices.self) private var services
    @State private var image: UIImage?

    var body: some View {
        ZStack {
            Rectangle().fill(Palette.surfaceHighest)
            if let image { Image(uiImage: image).resizable().scaledToFill() }
        }
        .frame(width: 44, height: 44).clipShape(.rect(cornerRadius: Corner.xs)).accessibilityHidden(true)
        .task(id: review + file) {
            guard let data = try? await services.session.get("api/library-care/replace/file/\(review)/\(file)", query: []) else { return }
            image = await UIImage(data: data)?.byPreparingThumbnail(ofSize: CGSize(width: 132, height: 132))
        }
    }
}
