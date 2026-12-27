import SwiftUI
import XCTest

@testable import Dub

/// `Stored`: a view follows the setting at once, and the setting is saved.
@MainActor
final class StoredTests: XCTestCase {
    private enum Notation: String { case camelot, classic }

    private var suite = ""
    private var defaults = UserDefaults()

    override func setUp() async throws {
        suite = "dub.tests.stored.\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
    }

    override func tearDown() async throws {
        defaults.removePersistentDomain(forName: suite)
    }

    func test_aChangeIsSavedAndEveryViewWithTheKeySeesIt() {
        let store = StoredSettings(defaults)
        let one = Stored(wrappedValue: false, "fold", store: store)
        let other = Stored(wrappedValue: false, "fold", store: store)
        one.wrappedValue = true
        XCTAssertTrue(other.wrappedValue)
        XCTAssertTrue(defaults.bool(forKey: "fold"))
        other.projectedValue.wrappedValue = false
        XCTAssertFalse(one.wrappedValue)
    }

    func test_whatAppStorageSavedIsStillRead() {
        defaults.set("classic", forKey: "notation")
        defaults.set(22.0, forKey: "size")
        let store = StoredSettings(defaults)
        XCTAssertEqual(
            Stored(wrappedValue: Notation.camelot, "notation", store: store).wrappedValue, .classic)
        XCTAssertEqual(Stored(wrappedValue: 18.0, "size", store: store).wrappedValue, 22)
    }

    func test_aCaseIsSavedByItsName() {
        let notation = Stored(
            wrappedValue: Notation.camelot, "notation", store: StoredSettings(defaults))
        notation.wrappedValue = .classic
        XCTAssertEqual(defaults.string(forKey: "notation"), "classic")
    }

    func test_nothingSavedOrNonsenseGivesTheDefault() {
        defaults.set("neither", forKey: "notation")
        let store = StoredSettings(defaults)
        XCTAssertEqual(
            Stored(wrappedValue: Notation.camelot, "notation", store: store).wrappedValue, .camelot)
        XCTAssertEqual(Stored(wrappedValue: "a,b", "columns", store: store).wrappedValue, "a,b")
        XCTAssertNil(defaults.object(forKey: "columns"))
    }

    func test_aValueWrittenElsewhereReachesTheView() {
        let store = StoredSettings(defaults)
        let fold = Stored(wrappedValue: "", "fold", store: store)
        defaults.set("section:dub crates", forKey: "fold")
        XCTAssertEqual(fold.wrappedValue, "section:dub crates")
    }

    /// The fault itself: the view has to be built again by the change
    /// alone, in the same turn, with nothing else moving.
    func test_theViewIsBuiltAgainByTheChangeAlone() {
        let store = StoredSettings(defaults)
        var shown: [Bool] = []
        let host = NSHostingView(rootView: Probe(fold: Stored(wrappedValue: false, "fold", store: store)) {
            shown.append($0)
        })
        host.frame = NSRect(x: 0, y: 0, width: 40, height: 20)
        host.layoutSubtreeIfNeeded()
        XCTAssertEqual(shown.last, false)
        Stored(wrappedValue: false, "fold", store: store).wrappedValue = true
        RunLoop.main.run(until: Date().addingTimeInterval(0.02))
        host.layoutSubtreeIfNeeded()
        XCTAssertEqual(shown.last, true)
    }

    private struct Probe: View {
        @Stored var fold: Bool
        let onBody: (Bool) -> Void

        init(fold: Stored<Bool>, onBody: @escaping (Bool) -> Void) {
            _fold = fold
            self.onBody = onBody
        }

        var body: some View {
            let _ = onBody(fold)
            Color.clear
        }
    }
}
