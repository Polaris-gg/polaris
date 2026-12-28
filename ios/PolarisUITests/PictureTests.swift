import XCTest

/// Pictures of the app with made-up threads (launch argument `-demo`), dark and light.
@MainActor
final class PictureTests: XCTestCase {
    private let app = XCUIApplication()

    override func setUp() async throws {
        continueAfterFailure = false
    }

    func testDark() {
        look("dark")
    }

    func testLight() {
        look("light")
    }

    private func look(_ name: String) {
        // Not XCUIDevice's appearance: the simulators of Xcode 26 stay light.
        app.launchArguments = ["-demo", "-\(name)"]
        app.launch()
        for thread in ["limits", "totals", "offline", "search", "login", "images"] {
            let row = app.descendants(matching: .any)["thread-\(thread)"].firstMatch
            rest()
            // A row below the edge is not there before the list is scrolled, and one behind the
            // search field at the bottom does not get the tap.
            for _ in 0..<3 where !(row.waitForExistence(timeout: 5) && row.isHittable && row.frame.maxY < app.frame.maxY - 150) {
                app.collectionViews.firstMatch.swipeUp()
            }
            XCTAssert(row.waitForExistence(timeout: 30), "\(thread) is in the list")
            if thread == "limits" {
                picture("\(name) list")
            }
            let timeline = app.descendants(matching: .any)["timeline"].firstMatch
            row.tap()
            // A tap on a list that still moves only stops it.
            if !timeline.waitForExistence(timeout: 10), row.isHittable {
                row.tap()
            }
            XCTAssert(timeline.waitForExistence(timeout: 20), "\(thread) opens")
            picture("\(name) \(thread)")
            // On an iPad the list stays.
            let back = app.navigationBars.buttons.firstMatch
            if !row.isHittable, back.exists {
                back.tap()
            }
        }
        app.buttons["settings"].firstMatch.tap()
        picture("\(name) settings")
    }

    /// What moves comes to rest.
    private func rest() {
        Thread.sleep(forTimeInterval: 0.7)
    }

    private func picture(_ name: String) {
        rest()
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }
}
