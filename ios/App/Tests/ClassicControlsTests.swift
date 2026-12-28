import SwiftUI
import Testing

@testable import Soulbeet

/// The Classic look draws its own menus, questions and switches. Those of iOS are glass since version 26.
@MainActor
struct ClassicControlsTests {
    /// What iOS draws, and the files that may use it, because they have a Classic version beside it.
    private static let systemControls =
        /\bEditButton\(|\bMenu *[({]|\.contextMenu\b|\balert\(|\bconfirmationDialog\(|\bToggle\(|\bPicker\(|\bSlider\(|\bStepper\(|\bDatePicker\(|\.popover\(|\bUIMenu\(|\bShareLink\(|\.searchable\(|\.buttonStyle\(\.(glass|bordered)/
    private static let wrappers = ["ActionMenu.swift", "Question.swift", "Controls.swift", "SectionMenu.swift"]

    @Test func pagesUseNoSystemControlDirectly() throws {
        let sources = URL(filePath: #filePath).deletingLastPathComponent().deletingLastPathComponent().appending(path: "Sources")
        let files = try #require(FileManager.default.enumerator(at: sources, includingPropertiesForKeys: nil))
            .compactMap { $0 as? URL }.filter { $0.pathExtension == "swift" && !Self.wrappers.contains($0.lastPathComponent) }
        #expect(files.count > 50)
        var found: [String] = []
        for file in files {
            for (index, line) in try String(contentsOf: file, encoding: .utf8).split(separator: "\n", omittingEmptySubsequences: false).enumerated()
            where !line.contains("///") && line.contains(Self.systemControls) {
                found.append("\(file.lastPathComponent):\(index + 1) \(line.trimmingCharacters(in: .whitespaces))")
            }
        }
        #expect(found.isEmpty, "\(found.count) places:\n\(found.joined(separator: "\n"))")
    }
}

struct MenuFrameTests {
    private let room = CGRect(x: 0, y: 60, width: 400, height: 740)

    @Test func opensBelowItsButtonAtTheSameEdge() {
        let button = CGRect(x: 340, y: 100, width: 44, height: 44)
        #expect(menuFrame(button: button, size: CGSize(width: 240, height: 300), room: room) == CGRect(x: 144, y: 148, width: 240, height: 300))
    }

    @Test func opensAboveNearTheBottom() {
        let button = CGRect(x: 340, y: 700, width: 44, height: 44)
        #expect(menuFrame(button: button, size: CGSize(width: 240, height: 300), room: room) == CGRect(x: 144, y: 396, width: 240, height: 300))
    }

    @Test func staysInsideTheMargins() {
        let size = CGSize(width: 240, height: 100)
        #expect(menuFrame(button: CGRect(x: 10, y: 100, width: 60, height: 44), size: size, room: room).minX == 16)
        #expect(menuFrame(button: CGRect(x: 356, y: 100, width: 44, height: 44), size: size, room: room).maxX == 384)
    }

    @Test func scrollsWhenItIsTooLongForEitherSide() {
        let button = CGRect(x: 340, y: 300, width: 44, height: 44)
        let frame = menuFrame(button: button, size: CGSize(width: 240, height: 2_000), room: room)
        #expect(frame.minY == 348 && frame.maxY == 784)
    }
}
