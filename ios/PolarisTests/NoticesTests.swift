import XCTest
@testable import Polaris

final class NoticesTests: XCTestCase {
    /// As Xcode writes it: a property list between the bytes of a signature.
    private func profile(_ entitlements: String) -> Data {
        let list = """
        <?xml version="1.0" encoding="UTF-8"?>
        <!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
        <plist version="1.0"><dict><key>Entitlements</key><dict>\(entitlements)</dict></dict></plist>
        """
        return Data([0x30, 0x82, 0xFF, 0x00]) + Data(list.utf8) + Data([0xA0, 0x82, 0x00])
    }

    func testWhichServiceKnowsThisCopy() {
        func push(_ kind: String) -> String { "<key>aps-environment</key><string>\(kind)</string>" }
        XCTAssert(Notices.forTests(profile(push("development"))))
        XCTAssertFalse(Notices.forTests(profile(push("production"))))
        XCTAssertFalse(Notices.forTests(profile("")))
        XCTAssertFalse(Notices.forTests(Data([0x30, 0x82])))
    }
}
