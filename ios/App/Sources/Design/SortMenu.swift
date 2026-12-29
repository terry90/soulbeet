import SwiftUI

/// What a list is sorted by, as a part of the menu at the top right.
struct SortOptions: View {
    let list: SortedList
    @Environment(AppServices.self) private var services

    var body: some View {
        let order = services.choices.order(of: list)
        Section("Sort by") {
            ForEach(list.options, id: \.self) { key in
                let isChosen = key == order.key
                // Choosing the same one again turns the order around.
                MenuChoice(
                    title: key.title, detail: isChosen ? order.isReversed ? "Reversed" : "Choose again to reverse" : nil,
                    isChosen: isChosen
                ) { services.choices.choose(key, for: list) }
            }
        }
    }
}

/// The button of pages that have nothing else in their menu.
struct SortMenu: View {
    let list: SortedList

    var body: some View {
        ActionMenu("More", systemImage: "ellipsis") { SortOptions(list: list) }
    }
}
