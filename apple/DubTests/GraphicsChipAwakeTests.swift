import XCTest

@testable import Dub

/// The fast graphics chip waking up silences a USB interface, so it is kept
/// awake while one is open.
final class GraphicsChipAwakeTests: XCTestCase {

    private final class Count: @unchecked Sendable {
        private let lock = NSLock()
        private var value = 0
        func add() { lock.withLock { value += 1 } }
        var now: Int { lock.withLock { value } }
    }

    func testItIsAwakeBeforeTheInterfaceOpensAndStaysSo() {
        let nudges = Count()
        let chip = GraphicsChipAwake { { nudges.add() } }
        chip.interfaceOpens()
        XCTAssertEqual(nudges.now, 1)
        let again = expectation(description: "a second time by itself")
        DispatchQueue.global().asyncAfter(deadline: .now() + GraphicsChipAwake.every + 0.6) { again.fulfill() }
        wait(for: [again], timeout: 5)
        XCTAssertGreaterThanOrEqual(nudges.now, 2)
    }

    func testOpeningItAgainDoesNotStartItTwice() {
        let nudges = Count()
        let chip = GraphicsChipAwake { { nudges.add() } }
        chip.interfaceOpens()
        chip.interfaceOpens()
        XCTAssertEqual(nudges.now, 1)
    }

    func testItMaySleepOnceTheInterfaceIsClosed() {
        let nudges = Count()
        let chip = GraphicsChipAwake { { nudges.add() } }
        chip.interfaceOpens()
        chip.interfaceClosed()
        let later = expectation(description: "the time it would have come again")
        DispatchQueue.global().asyncAfter(deadline: .now() + GraphicsChipAwake.every + 0.6) { later.fulfill() }
        wait(for: [later], timeout: 5)
        XCTAssertEqual(nudges.now, 1)
    }

    func testAMacWithOneChipHasNothingToDo() {
        let chip = GraphicsChipAwake { nil }
        chip.interfaceOpens()
        chip.interfaceClosed()
    }
}
