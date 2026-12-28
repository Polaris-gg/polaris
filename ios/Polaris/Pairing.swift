import PolarisLink
import SwiftUI
import UIKit

/// What there is to see without a computer.
struct Welcome: View {
    @Environment(Home.self) private var home

    var body: some View {
        GeometryReader { space in
            ScrollView {
                content.frame(maxWidth: .infinity, minHeight: space.size.height)
            }
            .scrollBounceBehavior(.basedOnSize)
        }
        .background { Backdrop() }
    }

    private var content: some View {
        VStack(spacing: 28) {
            VStack(spacing: 12) {
                Image("Logo")
                    .resizable()
                    .scaledToFit()
                    .frame(width: 84, height: 84)
                    .accessibilityHidden(true)
                Text("Polaris")
                    .font(.largeTitle.bold())
                    .accessibilityAddTraits(.isHeader)
                Text("See and steer the agents that run on your computer.")
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
            WhereToFind()
            VStack(spacing: 12) {
                Button {
                    home.adding = Adding()
                } label: {
                    Label("Scan code", systemImage: "qrcode.viewfinder").frame(maxWidth: .infinity)
                }
                .buttonStyle(MainButton())
                .accessibilityIdentifier("scan")
                PasteLink { home.adding = Adding(link: $0) }
            }
        }
        .frame(maxWidth: 440)
        .padding(24)
    }
}

/// The way to the code on the computer.
private struct WhereToFind: View {
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            Text("On your computer, open")
                .font(.footnote)
                .foregroundStyle(.secondary)
            Text("Polaris > Settings > Connections > Your devices > Show code")
                .font(.subheadline.weight(.medium))
                .accessibilityLabel("Polaris, Settings, Connections, Your devices, Show code")
        }
        .card()
    }
}

/// Takes the link from the clipboard. The system asks the user first.
private struct PasteLink: View {
    let found: (String) -> Void
    @State private var nothing = false

    var body: some View {
        VStack(spacing: 8) {
            Button {
                let text = UIPasteboard.general.string ?? ""
                nothing = !isPairingLink(text: text)
                if !nothing {
                    found(text)
                }
            } label: {
                Label("Paste link", systemImage: "doc.on.clipboard").frame(maxWidth: .infinity)
            }
            .buttonStyle(SideButton())
            .accessibilityIdentifier("paste")
            if nothing {
                Text("There is no pairing link to paste. Copy it in Polaris on your computer.")
                    .font(.footnote)
                    .foregroundStyle(Look.red)
                    .multilineTextAlignment(.center)
            }
        }
    }
}

/// Adds a computer: its link, the user's word on it, and the wait for somebody at the computer.
struct PairingSheet: View {
    @Environment(\.dismiss) private var dismiss
    @State private var step: Step

    private enum Step {
        case find
        case confirm(String)
        case join(String)
    }

    init(_ adding: Adding) {
        let first: Step
        if let link = adding.link {
            first = adding.sure ? .join(link) : .confirm(link)
        } else {
            first = .find
        }
        _step = State(initialValue: first)
    }

    var body: some View {
        NavigationStack {
            ScrollView {
                content
                    .frame(maxWidth: 440)
                    .padding(24)
                    .frame(maxWidth: .infinity)
            }
            .background(Look.ground)
            .navigationTitle("Add a computer")
            .navigationBarTitleDisplayMode(.inline)
            .toolbar {
                ToolbarItem(placement: .cancellationAction) {
                    Button("Cancel") { dismiss() }
                }
            }
        }
        .interactiveDismissDisabled(joins)
    }

    private var joins: Bool {
        if case .join = step { true } else { false }
    }

    @ViewBuilder
    private var content: some View {
        switch step {
        case .find:
            FindLink { step = .join($0) }
        case let .confirm(link):
            ConfirmLink { step = .join(link) }
        case let .join(link):
            Join(link: link, done: { dismiss() }, otherLink: { step = .find })
        }
    }
}

private struct FindLink: View {
    let found: (String) -> Void

    var body: some View {
        VStack(spacing: 20) {
            CodeScanner(found: found)
            WhereToFind()
            PasteLink(found: found)
            NameField()
        }
    }
}

/// The system gives apps no better name than "iPhone".
private struct NameField: View {
    @Environment(Home.self) private var home

    var body: some View {
        @Bindable var home = home
        VStack(alignment: .leading, spacing: 6) {
            Text("The computer lists this device as")
                .font(.footnote)
                .foregroundStyle(.secondary)
            TextField("Name", text: $home.deviceName)
                .font(.subheadline.weight(.medium))
                .submitLabel(.done)
                .frame(minHeight: 28)
        }
        .card()
    }
}

/// For a link that was opened from outside: anybody can send one.
private struct ConfirmLink: View {
    let go: () -> Void

    var body: some View {
        VStack(spacing: 20) {
            Image(systemName: "link")
                .font(.largeTitle)
                .foregroundStyle(Look.amber)
                .accessibilityHidden(true)
            Text("Is this link yours?")
                .font(.title2.bold())
                .accessibilityAddTraits(.isHeader)
            Text("A link was opened that connects this device to a computer. Go on only if you made it in Polaris on your own computer. Anybody can send such a link, and whoever made it can read what you write there.")
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            Button(action: go) {
                Text("Connect").frame(maxWidth: .infinity)
            }
            .buttonStyle(MainButton())
            .accessibilityIdentifier("allow-link")
            NameField()
        }
        .padding(.top, 24)
    }
}

/// Asks the computer to let this device in, and waits for somebody there to allow it.
private struct Join: View {
    let link: String
    let done: () -> Void
    let otherLink: () -> Void

    @Environment(Home.self) private var home
    @State private var digits: String? = nil
    @State private var failure: String? = nil
    @State private var tries = 0

    var body: some View {
        VStack(spacing: 24) {
            if let failure {
                Failed(why: failure, again: { tries += 1 }, otherLink: otherLink)
            } else if let digits {
                Compare(digits: digits)
            } else {
                ProgressView().controlSize(.large)
                Text("Looking for the computer")
                    .font(.title3.weight(.semibold))
                Text("It has to be awake with Polaris open, and on the same network as this device, unless it has a relay.")
                    .foregroundStyle(.secondary)
                    .multilineTextAlignment(.center)
            }
        }
        .padding(.top, 32)
        .task(id: tries) { await run() }
    }

    private func run() async {
        digits = nil
        failure = nil
        let typed = home.deviceName.trimmingCharacters(in: .whitespacesAndNewlines)
        let name = typed.isEmpty ? UIDevice.current.name : typed
        do {
            let paired = try await pair(keyBytes: Vault.key(), name: name, link: link, waiting: NumberEar { digits = $0 })
            // After Cancel the computer's answer may still come: it counts no more.
            guard !Task.isCancelled else { return }
            try home.add(paired)
            done()
        } catch {
            guard !Task.isCancelled else { return }
            failure = words(error)
        }
    }
}

/// The number both sides show.
private struct Compare: View {
    let digits: String
    @ScaledMetric(relativeTo: .largeTitle) private var size: CGFloat = 54

    var body: some View {
        VStack(spacing: 24) {
            Text("Compare the numbers")
                .font(.title2.bold())
                .accessibilityAddTraits(.isHeader)
            Text("\(String(digits.prefix(3))) \(String(digits.dropFirst(3)))")
                .font(.system(size: size, weight: .semibold, design: .monospaced))
                .speechSpellsOutCharacters()
                .lineLimit(1)
                .minimumScaleFactor(0.4)
                .foregroundStyle(Look.green)
                .accessibilityIdentifier("digits")
            Text("Your computer has to show the same number. If it does, press Allow there. If not, press Decline.")
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            HStack(spacing: 10) {
                ProgressView()
                Text("Waiting for the computer")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
            }
        }
    }
}

private struct Failed: View {
    let why: String
    let again: () -> Void
    let otherLink: () -> Void

    var body: some View {
        VStack(spacing: 20) {
            Image(systemName: "exclamationmark.triangle")
                .font(.largeTitle)
                .foregroundStyle(Look.amber)
                .accessibilityHidden(true)
            Text("The computer was not added")
                .font(.title2.bold())
                .multilineTextAlignment(.center)
                .accessibilityAddTraits(.isHeader)
            Text(why)
                .foregroundStyle(.secondary)
                .multilineTextAlignment(.center)
            VStack(spacing: 12) {
                Button(action: again) {
                    Text("Try again").frame(maxWidth: .infinity)
                }
                .buttonStyle(MainButton())
                Button(action: otherLink) {
                    Text("Use another code").frame(maxWidth: .infinity)
                }
                .buttonStyle(SideButton())
            }
        }
    }
}

/// Hears the number on whatever thread it is told, and brings it to the screen. `tell` only ever
/// runs there, which the compiler cannot see.
private final class NumberEar: Waiting, @unchecked Sendable {
    private let tell: @MainActor (String) -> Void

    init(_ tell: @escaping @MainActor (String) -> Void) {
        self.tell = tell
    }

    func number(digits: String) {
        Task { @MainActor [tell] in tell(digits) }
    }
}
