import PolarisLink
import SwiftUI
import UIKit

struct SettingsView: View {
    /// The computer this device looks at.
    let desk: Desk?
    let computers: [Known]

    @Environment(Home.self) private var home
    @Environment(\.dismiss) private var dismiss

    var body: some View {
        @Bindable var home = home
        NavigationStack {
            Form {
                Section("Computers") {
                    ForEach(computers) { computer in
                        NavigationLink {
                            ComputerPage(computer: computer, level: level(of: computer))
                        } label: {
                            ComputerRow(computer: computer, level: level(of: computer))
                        }
                    }
                    Button("Add a computer", systemImage: "plus") { home.adding = Adding() }
                }
                Section {
                    TextField("Name", text: $home.deviceName)
                        .submitLabel(.done)
                } header: {
                    Text("This device")
                } footer: {
                    Text("The name your computers show for this device. A new name counts for computers you add from now on.")
                }
                NoticesSection(desk: desk)
                Section("Privacy") {
                    Text("What this device and your computer say is encrypted between the two. They connect directly, or through a relay of your own if you set one up on the computer, which cannot read it.")
                        .font(.subheadline)
                        .foregroundStyle(.secondary)
                }
                Section {
                    LabeledContent("Version", value: version)
                }
            }
            .scrollContentBackground(.hidden)
            .background(Look.ground)
            .navigationTitle("Settings")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .confirmationAction) {
                    Button("Done") { dismiss() }
                }
            }
        }
    }

    /// Only the computer this device is connected to tells it.
    private func level(of computer: Known) -> Level? {
        desk?.id == computer.id ? desk?.level : nil
    }

    private var version: String {
        let info = Bundle.main.infoDictionary
        let version = info?["CFBundleShortVersionString"] as? String ?? "unknown"
        guard let build = info?["CFBundleVersion"] as? String else { return version }
        return "\(version) (\(build))"
    }
}

private struct NoticesSection: View {
    let desk: Desk?

    @Environment(Notices.self) private var notices
    @Environment(\.openURL) private var openURL

    var body: some View {
        Section {
            Toggle("When an agent is done or needs you", isOn: Binding(get: { notices.on }, set: { notices.want($0) }))
            if notices.on, notices.barred, let settings = URL(string: UIApplication.openNotificationSettingsURLString) {
                Button("Allow them in iOS Settings") { openURL(settings) }
            }
        } header: {
            Text("Notifications")
        } footer: {
            Text(about)
        }
    }

    private var about: String {
        if notices.on {
            if notices.barred {
                return "iOS does not let Polaris show notifications."
            }
            if let trouble = notices.trouble {
                return "Apple sends none to this device: \(trouble)"
            }
            if let desk, desk.level != nil, let silent = desk.silent {
                return "\(desk.name): \(silent)"
            }
        }
        return "They come while nobody is at the computer, and say nothing about your code or threads. The computer sends them through a small service on a server of yours."
    }
}

private struct ComputerRow: View {
    let computer: Known
    let level: Level?

    var body: some View {
        VStack(alignment: .leading, spacing: 2) {
            Text(computer.name)
            Text(level?.allows ?? "Not connected")
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
        .frame(minHeight: 44)
        .accessibilityElement(children: .combine)
    }
}

private struct ComputerPage: View {
    let computer: Known
    let level: Level?

    @Environment(Home.self) private var home
    @Environment(Notices.self) private var notices
    @Environment(\.dismiss) private var dismiss
    @State private var asking = false

    var body: some View {
        Form {
            Section {
                LabeledContent("Access", value: level?.allows ?? "Not connected")
            } footer: {
                VStack(alignment: .leading, spacing: 6) {
                    if let level {
                        Text(level.meaning)
                    }
                    Text("It is changed on the computer, under Settings > Connections > Your devices.")
                }
            }
            Section {
                Button("Forget this computer", role: .destructive) { asking = true }
            }
        }
        .scrollContentBackground(.hidden)
        .background(Look.ground)
        .navigationTitle(computer.name)
        .navigationBarTitleDisplayMode(.inline)
        .confirmationDialog("Forget \(computer.name)?", isPresented: $asking, titleVisibility: .visible) {
            Button("Forget", role: .destructive) {
                home.forget(computer.id)
                dismiss()
            }
        } message: {
            Text(parting)
        }
    }

    private var parting: String {
        let stays = "This device stays in the list on \(computer.name) until it is removed there."
        // Connected, it is told that this device wants none.
        return notices.on && level == nil ? stays + " Until then, notifications may still come from it." : stays
    }
}

private extension Level {
    /// As it is called on the computer.
    var allows: String {
        switch self {
        case .view: "View only"
        case .reply: "Reply and approve"
        case .full: "Full access"
        }
    }

    var meaning: String {
        switch self {
        case .view: "This device reads threads there and changes nothing."
        case .reply: "This device reads threads there, writes to agents, starts threads and answers what agents ask."
        case .full: "This device steers threads there as the computer itself does, and can let agents act without asking."
        }
    }
}
