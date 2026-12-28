import XCTest

/// Pictures of the app with made-up threads (launch argument `-demo`), dark and light.
@MainActor
final class PictureTests: XCTestCase {
    private let app = XCUIApplication()

    override func setUp() async throws {
        continueAfterFailure = false
        app.launchArguments = ["-demo"]
    }

    override func tearDown() async throws {
        XCUIDevice.shared.appearance = .unspecified
    }

    func testDark() {
        look(.dark, "dark")
    }

    func testLight() {
        look(.light, "light")
    }

    private func look(_ appearance: XCUIDevice.Appearance, _ name: String) {
        XCUIDevice.shared.appearance = appearance
        app.launch()
        for thread in ["limits", "totals", "offline", "search", "login", "images"] {
            let row = app.descendants(matching: .any)["thread-\(thread)"].firstMatch
            // A row below the edge is not there before the list is scrolled.
            if thread != "limits", !row.waitForExistence(timeout: 5) {
                app.collectionViews.firstMatch.swipeUp()
            }
            XCTAssert(row.waitForExistence(timeout: 30), "\(thread) is in the list")
            if thread == "limits" {
                picture("\(name) list")
            }
            row.tap()
            XCTAssert(app.descendants(matching: .any)["timeline"].firstMatch.waitForExistence(timeout: 10))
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

    private func picture(_ name: String) {
        // What moves comes to rest first.
        Thread.sleep(forTimeInterval: 0.7)
        let shot = XCTAttachment(screenshot: XCUIScreen.main.screenshot())
        shot.name = name
        shot.lifetime = .keepAlways
        add(shot)
    }
}
