import PolarisLink
import SwiftUI

/// The welcome screen, or the computer this device looks at.
struct RootView: View {
    let demo: Desk?

    @Environment(Home.self) private var home
    @State private var own: Page? = nil
    @State private var spot: Spot? = nil
    @State private var column = NavigationSplitViewColumn.sidebar

    /// What lies on top. There is one sheet for all, as two at once are not shown.
    private enum Page: Identifiable {
        case adding(Adding)
        case settings
        case newThread

        var id: String {
            switch self {
            case let .adding(adding): adding.id.uuidString
            case .settings: "settings"
            case .newThread: "new-thread"
            }
        }
    }

    /// The thread that was picked. It means nothing on another computer.
    private struct Spot {
        let desk: ObjectIdentifier
        let thread: String
    }

    init(demo: Desk?) {
        self.demo = demo
    }

    private var desk: Desk? { demo ?? home.desk }
    private var computers: [Known] { demo == nil ? home.computers : Demo.computers }

    var body: some View {
        // Read here, so that a link that is opened shows at once.
        let adding = home.adding
        let page = Binding<Page?>(
            get: { adding.map(Page.adding) ?? own },
            set: { if $0 == nil { close() } }
        )
        Group {
            if let desk {
                DeskView(
                    desk: desk,
                    computers: computers,
                    selected: selected(on: desk),
                    column: $column,
                    settings: { own = .settings },
                    newThread: { own = .newThread }
                )
            } else {
                Welcome()
            }
        }
        .sheet(item: page) { content(of: $0).tint(Look.green) }
        .onChange(of: desk.map { ObjectIdentifier($0) }) {
            column = .sidebar
        }
        .onChange(of: demo?.shown) { _, thread in
            if let demo, let change = thread.flatMap({ Demo.change($0) }) {
                demo.take(.thread(change))
            }
        }
    }

    @ViewBuilder
    private func content(of page: Page) -> some View {
        switch page {
        case let .adding(adding):
            PairingSheet(adding)
        case .settings:
            SettingsView(desk: desk, computers: computers)
        case .newThread:
            if let desk {
                NewThread(desk: desk) { thread in
                    guard let thread else { return }
                    selected(on: desk).wrappedValue = thread
                    column = .detail
                }
            }
        }
    }

    private func close() {
        own = nil
        home.adding = nil
    }

    private func selected(on desk: Desk) -> Binding<String?> {
        let here = ObjectIdentifier(desk)
        return Binding(
            get: { spot?.desk == here ? spot?.thread : nil },
            set: { thread in spot = thread.map { Spot(desk: here, thread: $0) } }
        )
    }
}

/// One computer: its threads, and the one on show.
private struct DeskView: View {
    let desk: Desk
    let computers: [Known]
    @Binding var selected: String?
    @Binding var column: NavigationSplitViewColumn
    let settings: () -> Void
    let newThread: () -> Void

    @State private var columns = NavigationSplitViewVisibility.all

    var body: some View {
        NavigationSplitView(columnVisibility: $columns, preferredCompactColumn: $column) {
            ThreadList(desk: desk, computers: computers, selected: $selected, settings: settings, newThread: newThread)
                .id(ObjectIdentifier(desk))
        } detail: {
            NavigationStack {
                if let selected {
                    ThreadView(desk: desk, id: selected).id(selected)
                } else {
                    NoThread()
                }
            }
        }
        .navigationSplitViewStyle(.balanced)
        .onChange(of: selected, initial: true) { _, thread in
            desk.show(thread)
        }
    }
}

private struct NoThread: View {
    var body: some View {
        ContentUnavailableView {
            Label("No thread open", systemImage: "text.bubble")
        } description: {
            Text("Pick one from the list.")
        }
        .background(Look.ground)
    }
}

/// What the list and the welcome screen lie on.
struct Backdrop: View {
    var body: some View {
        ZStack {
            Look.ground.ignoresSafeArea()
            Glow()
        }
    }
}
