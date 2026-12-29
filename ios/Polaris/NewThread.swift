import PolarisLink
import SwiftUI

/// Starts a thread on the computer.
struct NewThread: View {
    let desk: Desk
    /// It was started. Its id, if the computer told it.
    let made: (String?) -> Void

    @Environment(\.dismiss) private var dismiss
    @State private var project: String
    @State private var text = ""
    @State private var sending = false
    @State private var isOpen = true
    @FocusState private var writing: Bool
    private let last: String?

    init(desk: Desk, made: @escaping (String?) -> Void) {
        self.desk = desk
        self.made = made
        let last = UserDefaults.standard.string(forKey: Self.key(desk))
        self.last = last
        let projects = desk.overview.projects
        let first = projects.first { $0.id == last } ?? projects.first
        _project = State(initialValue: first?.id ?? "")
    }

    /// The one that was used last comes first.
    private var projects: [Project] {
        let all = desk.overview.projects
        return all.filter { $0.id == last } + all.filter { $0.id != last }
    }

    private var message: String { text.trimmingCharacters(in: .whitespacesAndNewlines) }

    private var isReady: Bool {
        !sending && !message.isEmpty && projects.contains { $0.id == project }
    }

    var body: some View {
        NavigationStack {
            Form {
                projectPart
                messagePart
                if let problem = desk.problem {
                    Section {
                        Label(problem, systemImage: "exclamationmark.triangle")
                            .font(.subheadline)
                            .foregroundStyle(Look.red)
                    }
                }
            }
            .scrollContentBackground(.hidden)
            .background(Look.ground)
            .navigationTitle("New thread")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    // What was sent cannot be taken back here.
                    Button(sending ? "Close" : "Cancel") { leave() }
                }
                ToolbarItem(placement: .confirmationAction) { startButton }
            }
            .onAppear { writing = true }
        }
        .interactiveDismissDisabled(sending || !message.isEmpty)
    }

    private var projectPart: some View {
        Section {
            if projects.isEmpty {
                Text("There are no projects on \(desk.name) yet. Add one in Polaris there.")
                    .foregroundStyle(.secondary)
            } else {
                Picker("Project", selection: $project) {
                    ForEach(projects, id: \.id) { Text($0.name).tag($0.id) }
                }
                .pickerStyle(.navigationLink)
            }
        }
        .disabled(sending)
    }

    private var messagePart: some View {
        Section {
            TextField("What should the agent do?", text: $text, axis: .vertical)
                .lineLimit(5...14)
                .focused($writing)
                .disabled(sending)
                .accessibilityIdentifier("message")
        } footer: {
            VStack(alignment: .leading, spacing: 6) {
                Text("The agent works on \(desk.name), not on this device.")
                if desk.level != .full {
                    Text("This device does not have Full access there, so the thread begins as Supervised: its agent asks before commands and file changes.")
                }
            }
        }
    }

    private var startButton: some View {
        Button(action: start) {
            if sending {
                ProgressView().accessibilityLabel("Starting")
            } else {
                Text("Start").fontWeight(.semibold)
            }
        }
        .disabled(!isReady)
        .accessibilityIdentifier("start")
    }

    private func start() {
        guard isReady else { return }
        sending = true
        desk.problem = nil
        let used = project
        let command = Command.newThread(project: used, text: message)
        Task {
            let outcome = await desk.ask(command)
            sending = false
            guard let thread = outcome else { return }
            UserDefaults.standard.set(used, forKey: Self.key(desk))
            // Closed before the answer came, the user is somewhere else by now.
            guard isOpen else { return }
            dismiss()
            made(thread)
        }
    }

    private func leave() {
        if !sending {
            desk.problem = nil
        }
        isOpen = false
        dismiss()
    }

    private static func key(_ desk: Desk) -> String { "project of \(desk.id)" }
}
