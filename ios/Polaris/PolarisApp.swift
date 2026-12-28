import SwiftUI

@main
struct PolarisApp: App {
    @UIApplicationDelegateAdaptor(Notices.self) private var notices
    @Environment(\.scenePhase) private var phase
    @State private var home: Home
    /// Made-up data in place of a computer, for pictures of the app (launch argument `-demo`).
    private let demo: Desk?

    init() {
        let pretend = ProcessInfo.processInfo.arguments.contains("-demo")
        _home = State(initialValue: pretend ? Home(shelf: Demo.shelf) : Home())
        demo = pretend ? Demo.desk() : nil
    }

    var body: some Scene {
        WindowGroup {
            RootView(demo: demo)
                .environment(home)
                .environment(notices)
                .tint(Look.green)
                .onOpenURL { home.open($0) }
        }
        .onChange(of: phase) { _, now in
            home.phase(now)
            if now == .active {
                Task { await notices.check() }
            }
        }
    }
}
