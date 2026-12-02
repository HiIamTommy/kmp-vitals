import XCTest
@testable import VitalsE2E

final class GreetingTests: XCTestCase {
    func testGreetingContainsPlatform() {
        XCTAssertEqual(Greeting.text(platform: "iOS"), "Hello from Vitals E2E (iOS)")
    }

    func testGreetingIsNotEmpty() {
        XCTAssertFalse(Greeting.text(platform: "").isEmpty)
    }
}
