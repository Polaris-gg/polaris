import PolarisLink
import SwiftUI

/// The threads of one computer.
struct ThreadList: View {
    let desk: Desk
    let computers: [Known]
    @Binding var selected: String?
    let settings: () -> Void
    let newThread: () -> Void

    @Environment(Home.self) private var home
    @State private var search = ""
    @State private var settledOpen = false
    /// What the banner is about. Nothing while all is well.
    @State private var trouble: Standing? = nil

    init(
        desk: Desk, computers: [Known], selected: Binding<String?>,
        settings: @escaping () -> Void, newThread: @escaping () -> Void
    ) {
        self.desk = desk
        self.computers = computers
        _selected = selected
        self.settings = settings
        self.newThread = newThread
    }

    var body: some View {
        let shelves = Shelves(desk.overview, search: search.trimmingCharacters(in: .whitespaces))
        List(selection: $selected) {
            Group {
                if let trouble {
                    Banner(desk: desk, standing: trouble)
                }
                // An open thread says it itself.
                if selected == nil, let problem = desk.problem {
                    NotDone(why: problem) { desk.problem = nil }
                }
            }
            .listRowBackground(Color.clear)
            .listRowInsets(EdgeInsets(top: 4, leading: 0, bottom: 4, trailing: 0))
            .listRowSeparator(.hidden)
            shelf("Needs you", shelves.needsUser)
            shelf("Working", shelves.working)
            shelf("Recent", shelves.recent)
            if !shelves.settled.isEmpty {
                Section("Settled", isExpanded: search.isEmpty ? $settledOpen : .constant(true)) {
                    ForEach(shelves.settled) { ThreadRow(row: $0) }
                }
            }
        }
        .listStyle(.sidebar)
        .scrollContentBackground(.hidden)
        .background { Backdrop() }
        .overlay {
            if shelves.isEmpty {
                empty
            }
        }
        .searchable(text: $search, prompt: "Title or project")
        .refreshable { await refresh() }
        .navigationTitle(desk.name)
        .toolbar { ToolbarItemGroup(placement: .topBarTrailing) { buttons } }
        .task(id: desk.standing) { await follow() }
    }

    @ViewBuilder
    private func shelf(_ title: String, _ rows: [Shelves.Row]) -> some View {
        if !rows.isEmpty {
            Section(title) {
                ForEach(rows) { ThreadRow(row: $0) }
            }
        }
    }

    @ViewBuilder
    private var empty: some View {
        if !search.isEmpty {
            ContentUnavailableView.search(text: search)
        } else if desk.level != nil {
            ContentUnavailableView {
                Label("No threads yet", systemImage: "text.bubble")
            } description: {
                Text(desk.mayReply ? "Start one here, or in Polaris on \(desk.name)." : "Start one in Polaris on \(desk.name).")
            }
        }
    }

    @ViewBuilder
    private var buttons: some View {
        if computers.count > 1 {
            Menu("Computers", systemImage: "desktopcomputer") {
                ForEach(computers) { computer in
                    Button {
                        home.look(at: computer.id)
                    } label: {
                        if computer.id == desk.id {
                            Label(computer.name, systemImage: "checkmark")
                        } else {
                            Text(computer.name)
                        }
                    }
                }
            }
        }
        Button("Settings", systemImage: "gearshape", action: settings)
            .accessibilityIdentifier("settings")
        if desk.mayReply {
            Button("New thread", systemImage: "square.and.pencil", action: newThread)
                .accessibilityIdentifier("new-thread")
        }
    }

    private func refresh() async {
        desk.wake()
        // Long enough to be seen.
        try? await Task.sleep(for: .milliseconds(500))
    }

    /// A connection that is there in a moment needs no words, and the list no jump.
    private func follow() async {
        let now = desk.standing
        switch now {
        case .resting, .connected:
            trouble = nil
        case .connecting where trouble == nil:
            try? await Task.sleep(for: .milliseconds(700))
            if !Task.isCancelled {
                trouble = now
            }
        case .connecting:
            // The reason stays in sight while it is tried again.
            break
        case .away, .out:
            trouble = now
        }
    }
}

/// The threads by what they need of the user.
private struct Shelves {
    struct Row: Identifiable {
        let thread: ThreadInfo
        let project: String
        /// It belongs to the team of the thread above it.
        let inTeam: Bool

        var id: String { thread.id }
    }

    private enum Shelf {
        case needsUser, working, recent, settled

        init(_ thread: ThreadInfo) {
            if thread.status.needsUser {
                self = .needsUser
            } else if thread.status == .working {
                self = .working
            } else {
                self = thread.settled ? .settled : .recent
            }
        }
    }

    let needsUser: [Row]
    let working: [Row]
    let recent: [Row]
    let settled: [Row]

    var isEmpty: Bool {
        needsUser.isEmpty && working.isEmpty && recent.isEmpty && settled.isEmpty
    }

    init(_ overview: Overview, search: String) {
        var names: [String: String] = [:]
        for project in overview.projects {
            names[project.id] = project.name
        }
        let found = overview.threads.filter { thread in
            search.isEmpty
                || thread.title.localizedStandardContains(search)
                || (names[thread.project] ?? "").localizedStandardContains(search)
        }
        let shelves = Dictionary(grouping: found) { Shelf($0) }
        needsUser = Self.rows(shelves[.needsUser] ?? [], names)
        working = Self.rows(shelves[.working] ?? [], names)
        recent = Self.rows(shelves[.recent] ?? [], names)
        settled = Self.rows(shelves[.settled] ?? [], names)
    }

    /// Those of a team come right under the thread that leads it, if that is here, too.
    private static func rows(_ threads: [ThreadInfo], _ names: [String: String]) -> [Row] {
        let leads = Set(threads.filter { $0.lead == nil }.map(\.id))
        var teams: [String: [Row]] = [:]
        for thread in threads {
            if let lead = thread.lead, leads.contains(lead) {
                teams[lead, default: []].append(row(thread, names, inTeam: true))
            }
        }
        var rows: [Row] = []
        for thread in threads {
            if let lead = thread.lead, leads.contains(lead) { continue }
            rows.append(row(thread, names, inTeam: false))
            rows += teams[thread.id] ?? []
        }
        return rows
    }

    private static func row(_ thread: ThreadInfo, _ names: [String: String], inTeam: Bool) -> Row {
        Row(thread: thread, project: names[thread.project] ?? "Unknown project", inTeam: inTeam)
    }
}

private struct ThreadRow: View {
    let row: Shelves.Row

    @Environment(\.dynamicTypeSize) private var size

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 8) {
            if row.inTeam {
                Image(systemName: "arrow.turn.down.right")
                    .font(.caption)
                    .foregroundStyle(.tertiary)
                    .accessibilityLabel("In a team")
            }
            VStack(alignment: .leading, spacing: 5) {
                HStack(alignment: .firstTextBaseline, spacing: 8) {
                    Text(row.thread.title.isEmpty ? "New thread" : row.thread.title)
                        .font(.body.weight(.medium))
                        .lineLimit(2)
                    Spacer(minLength: 0)
                    TimelineView(.everyMinute) { time in
                        Text(age(at: time.date))
                            .font(.caption)
                            .monospacedDigit()
                            .foregroundStyle(.secondary)
                    }
                    .fixedSize()
                }
                details
            }
        }
        .padding(.leading, row.inTeam ? 12 : 0)
        .padding(.vertical, 4)
        .frame(minHeight: 44)
        .accessibilityElement(children: .combine)
        .accessibilityIdentifier("thread-\(row.thread.id)")
    }

    private var details: some View {
        let layout = size.isAccessibilitySize
            ? AnyLayout(VStackLayout(alignment: .leading, spacing: 6))
            : AnyLayout(HStackLayout(spacing: 8))
        return layout {
            Text("\(row.project) \u{00B7} \(row.thread.agent)")
                .font(.subheadline)
                .foregroundStyle(.secondary)
                .lineLimit(1)
            if !size.isAccessibilitySize {
                Spacer(minLength: 0)
            }
            StatusPill(status: row.thread.status)
        }
    }

    private func age(at now: Date) -> String {
        let passed = Int(now.timeIntervalSince1970) - Int(clamping: row.thread.updatedAt)
        return switch passed {
        case ..<60: "now"
        case ..<3600: "\(passed / 60) min"
        case ..<86400: "\(passed / 3600) h"
        default: "\(passed / 86400) d"
        }
    }
}

private struct NotDone: View {
    let why: String
    let close: () -> Void

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            Label("Not done", systemImage: "exclamationmark.triangle")
                .font(.headline)
                .foregroundStyle(Look.red)
            Text(why)
                .font(.subheadline)
                .foregroundStyle(.secondary)
            Button("OK", action: close)
                .buttonStyle(SideButton())
        }
        .card()
    }
}

/// Says how it stands with the connection, and what can be done.
private struct Banner: View {
    let desk: Desk
    let standing: Standing

    @Environment(Home.self) private var home

    var body: some View {
        switch standing {
        case .resting, .connected:
            EmptyView()
        case .connecting:
            HStack(spacing: 10) {
                ProgressView()
                Text("Connecting to \(desk.name)")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
            .card()
        case let .away(why):
            VStack(alignment: .leading, spacing: 10) {
                Label("Not connected", systemImage: "wifi.slash")
                    .font(.headline)
                    .foregroundStyle(Look.amber)
                Text(why)
                    .font(.subheadline)
                Text("It is tried again by itself.")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                Button("Try now") { desk.wake() }
                    .buttonStyle(SideButton())
            }
            .card()
        case let .out(why):
            VStack(alignment: .leading, spacing: 10) {
                Label("\(desk.name) does not let this device in", systemImage: "lock")
                    .font(.headline)
                    .foregroundStyle(Look.red)
                Text(why)
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                Button("Pair again") { home.adding = Adding() }
                    .buttonStyle(MainButton())
            }
            .card()
        }
    }
}
