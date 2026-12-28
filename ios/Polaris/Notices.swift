import Foundation
import Observation
import UIKit
import UserNotifications

/// Where Apple brings this device's notifications.
struct Inbox: Equatable {
    /// None: this device wants no notifications.
    var token: String?
    var sandbox = false
}

/// Whether the user wants to hear when an agent is done or needs them, and what iOS says to that.
/// The computers are told where to (`Desk`), and have it sent by a service of the user's own.
@MainActor @Observable
final class Notices: NSObject, UIApplicationDelegate, UNUserNotificationCenterDelegate {
    private(set) var on = UserDefaults.standard.bool(forKey: "notices")
    /// iOS shows none. Only its own settings change that.
    private(set) var barred = false
    /// Why Apple brings none.
    private(set) var trouble: String?
    private var token: String?

    /// What the computers are told. `nil`: Apple has not said yet.
    var inbox: Inbox? {
        guard on, !barred else { return Inbox() }
        return token.map { Inbox(token: $0, sandbox: Self.sandbox) }
    }

    func want(_ on: Bool) {
        self.on = on
        UserDefaults.standard.set(on, forKey: "notices")
        (token, trouble) = (nil, nil)
        guard on else {
            UIApplication.shared.unregisterForRemoteNotifications()
            return
        }
        Task {
            // The user is asked once. From then on iOS answers with what they said.
            barred = (try? await UNUserNotificationCenter.current().requestAuthorization(options: [.alert, .sound])) != true
            if self.on {
                UIApplication.shared.registerForRemoteNotifications()
            }
        }
    }

    /// The user may have been in iOS's settings.
    func check() async {
        guard on else { return }
        barred = await UNUserNotificationCenter.current().notificationSettings().authorizationStatus == .denied
    }

    // MARK: What iOS says

    func application(_ application: UIApplication, didFinishLaunchingWithOptions options: [UIApplication.LaunchOptionsKey: Any]? = nil) -> Bool {
        UNUserNotificationCenter.current().delegate = self
        // The token may be another one each time.
        if on {
            application.registerForRemoteNotifications()
        }
        return true
    }

    func application(_ application: UIApplication, didRegisterForRemoteNotificationsWithDeviceToken token: Data) {
        (self.token, trouble) = (token.map { String(format: "%02x", $0) }.joined(), nil)
    }

    func application(_ application: UIApplication, didFailToRegisterForRemoteNotificationsWithError error: Error) {
        trouble = error.localizedDescription
    }

    /// While the app is open only a test comes: the computers tell devices that are not connected.
    nonisolated func userNotificationCenter(_ center: UNUserNotificationCenter, willPresent notification: UNNotification, withCompletionHandler done: @escaping (UNNotificationPresentationOptions) -> Void) {
        done([.banner, .sound])
    }

    // MARK: Apple has two services

    /// Copies of the app that Xcode put on the device are known to the one for tests.
    private static let sandbox: Bool = {
        #if targetEnvironment(simulator)
        return true
        #else
        // From the App Store and TestFlight, the app comes without this file.
        let file = Bundle.main.url(forResource: "embedded", withExtension: "mobileprovision")
        return file.flatMap { try? Data(contentsOf: $0) }.map(forTests) ?? false
        #endif
    }()

    /// Whether a provisioning profile is one for tests: a property list, with a signature around it.
    nonisolated static func forTests(_ profile: Data) -> Bool {
        guard let start = profile.range(of: Data("<?xml".utf8)),
              let end = profile.range(of: Data("</plist>".utf8), in: start.lowerBound..<profile.endIndex),
              let list = try? PropertyListSerialization.propertyList(from: Data(profile[start.lowerBound..<end.upperBound]), format: nil) as? [String: Any],
              let allows = list["Entitlements"] as? [String: Any]
        else { return false }
        return allows["aps-environment"] as? String == "development"
    }
}
