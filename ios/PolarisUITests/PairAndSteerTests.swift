import XCTest

/// With a computer that has stand-in agents: `../ui-test.sh` starts one, passes its pairing link,
/// and allows this device. An agent there asks for leave when a message has "approve" in it, has a
/// question at "question", and plans first at "plan".
@MainActor
final class PairAndSteerTests: XCTestCase {
    private let app = XCUIApplication()

    override func setUp() async throws {
        continueAfterFailure = false
    }

    func testPairingAndSteering() throws {
        let given = ProcessInfo.processInfo.environment["POLARIS_LINK"] ?? ""
        guard let link = URL(string: given), !given.isEmpty else {
            throw XCTSkip("There is no computer to pair with: run ios/ui-test.sh.")
        }
        // Some systems ask whether the app may look for devices in the local network.
        addUIInterruptionMonitor(withDescription: "Leave") { alert in
            let allow = alert.buttons["Allow"].firstMatch
            guard allow.exists else { return false }
            allow.tap()
            return true
        }
        app.launch()
        XCTAssert(app.buttons["scan"].waitForExistence(timeout: 30))
        picture("1 welcome")

        // The link was opened from outside, so the user is asked first.
        app.open(link)
        tap(app.buttons["allow-link"])
        XCTAssert(element("thread-t0").waitForExistence(timeout: 60), "the computer let this device in")
        picture("2 threads")

        tap(app.buttons["new-thread"])
        write("Run it, I will approve", into: element("message"))
        picture("3 new thread")
        tap(app.buttons["start"])
        XCTAssert(app.buttons["approve"].firstMatch.waitForExistence(timeout: 30))
        picture("4 approval")
        tap(app.buttons["approve"])
        wait(for: "The answer was: Approve.")
        XCTAssert(app.buttons["approve"].waitForNonExistence(timeout: 10), "what was answered is asked no more")

        say("hello from the phone")
        wait(for: "word by word.")
        picture("5 reply")

        say("I have a question")
        XCTAssert(app.staticTexts["Which color?"].firstMatch.waitForExistence(timeout: 30))
        picture("6 question")
        // A turn that waits can be stopped, too.
        tap(app.buttons["stop"])
        XCTAssert(app.staticTexts["Which color?"].waitForNonExistence(timeout: 30))

        say("make a plan first")
        XCTAssert(app.buttons["Implement"].firstMatch.waitForExistence(timeout: 30))
        picture("7 plan")
        tap(app.buttons["Implement"])
        wait(for: "You said: Do it.")
    }

    // MARK: Hands and eyes

    private func element(_ id: String) -> XCUIElement {
        app.descendants(matching: .any)[id].firstMatch
    }

    private func tap(_ any: XCUIElement, line: UInt = #line) {
        // The first one ends the search, so it does not go through every key of the keyboard: on a
        // slow machine that takes longer than a test may.
        let button = any.firstMatch
        XCTAssert(button.waitForExistence(timeout: 30), "\(button) is not there", line: line)
        button.tap()
    }

    /// Into an empty field. A slow machine loses letters on the way, so the field is looked at, and
    /// typed into once more when it does not have them all.
    private func write(_ text: String, into field: XCUIElement, line: UInt = #line) {
        XCTAssert(field.waitForExistence(timeout: 30), line: line)
        field.tap()
        _ = app.keyboards.firstMatch.waitForExistence(timeout: 10)
        var there = ""
        for _ in 0..<3 {
            field.typeText(String(repeating: XCUIKeyboardKey.delete.rawValue, count: there.count) + text)
            let whole = XCTNSPredicateExpectation(predicate: NSPredicate(format: "value ==[c] %@", text), object: field)
            if XCTWaiter.wait(for: [whole], timeout: 15) == .completed { return }
            there = field.value as? String ?? ""
        }
        XCTFail("The field has only \"\(there)\"", line: line)
    }

    private func say(_ text: String) {
        write(text, into: element("composer"))
        tap(app.buttons["send"])
        XCTAssert(app.keyboards.firstMatch.waitForNonExistence(timeout: 30), "the keyboard makes room for the reply")
    }

    /// Replies are made of several texts, so any that has the words will do.
    private func wait(for words: String, line: UInt = #line) {
        let found = element("timeline").descendants(matching: .any).matching(NSPredicate(format: "label CONTAINS %@", words)).firstMatch
        XCTAssert(found.waitForExistence(timeout: 60), "\"\(words)\" did not come", line: line)
    }

    private func picture(_ name: String) {
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }
}
