import PolarisLink
import SwiftUI

/// One thread: what was said and done there, what its agent waits for, and where to write to it.
struct ThreadView: View {
    let desk: Desk
    let id: String

    /// How high the screen is, without the keyboard.
    @State private var room: CGFloat = 600
    @State private var sent = 0

    init(desk: Desk, id: String) {
        self.desk = desk
        self.id = id
    }

    private var open: OpenThread? {
        desk.open.flatMap { $0.info.id == id ? $0 : nil }
    }

    private var info: ThreadInfo? {
        open?.info ?? desk.overview.threads.first { $0.id == id }
    }

    var body: some View {
        VStack(spacing: 0) {
            Standstill(desk: desk)
            content
        }
        .frame(maxWidth: .infinity, maxHeight: .infinity)
        .background(Look.ground.ignoresSafeArea())
        .onGeometryChange(for: CGFloat.self) { geo in
            geo.size.height
        } action: { height in
            room = height
        }
        .navigationTitle(info?.title ?? "Thread")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            if let info {
                ToolbarItem(placement: .principal) { Heading(desk: desk, info: info) }
                ToolbarItem(placement: .topBarTrailing) { AccessMenu(desk: desk, info: info) }
            }
        }
        .onAppear { desk.show(id) }
        .onChange(of: id) { desk.show(id) }
        .onChange(of: ObjectIdentifier(desk)) { desk.show(id) }
        .onDisappear {
            if desk.shown == id { desk.show(nil) }
        }
    }

    @ViewBuilder private var content: some View {
        if let open {
            ThreadTimeline(open: open, desk: desk, sent: sent).id(id)
            bottom(open)
        } else if desk.gone, desk.shown == id {
            ContentUnavailableView("This thread is gone.", systemImage: "tray")
        } else {
            ProgressView("Loading")
                .frame(maxWidth: .infinity, maxHeight: .infinity)
                .accessibilityIdentifier("loading")
        }
    }

    private func bottom(_ open: OpenThread) -> some View {
        VStack(spacing: 10) {
            if let problem = desk.problem {
                Trouble(words: problem) { desk.problem = nil }
            }
            if !open.waits.asks.isEmpty {
                ScrollView {
                    Asks(desk: desk, thread: id, asks: open.waits.asks)
                }
                .scrollBounceBehavior(.basedOnSize)
                // As high as they are, but the thread and the composer stay in view.
                .frame(maxHeight: max(140, room * 0.5))
                .fixedSize(horizontal: false, vertical: true)
            }
            Composer(desk: desk, info: open.info, waits: open.waits) { sent += 1 }
                .id(id)
        }
        .padding(.horizontal, 12)
        .padding(.vertical, 8)
        .frame(maxWidth: 760)
        .frame(maxWidth: .infinity)
    }
}

/// The thread's title, and whose it is.
private struct Heading: View {
    let desk: Desk
    let info: ThreadInfo

    private var about: String {
        let parts: [String?] = [desk.project(info.project), info.agent, info.model]
        return parts.compactMap { $0 }.joined(separator: " \u{B7} ")
    }

    var body: some View {
        VStack(spacing: 1) {
            Text(verbatim: info.title).font(.subheadline.weight(.semibold))
            Text(verbatim: about).font(.caption2).foregroundStyle(.secondary)
        }
        .lineLimit(1)
        .accessibilityElement(children: .combine)
        .accessibilityAddTraits(.isHeader)
    }
}

/// What a thread's agent may do without asking.
private enum Access: String, CaseIterable, Identifiable {
    case supervised
    case autoEdits = "auto_edits"
    case auto
    case full

    var id: String { rawValue }

    var words: String {
        switch self {
        case .supervised: "Supervised"
        case .autoEdits: "Auto-accept edits"
        case .auto: "Auto"
        case .full: "Full access"
        }
    }

    var symbol: String {
        switch self {
        case .supervised: "lock"
        case .autoEdits: "pencil"
        case .auto: "bolt"
        case .full: "lock.open"
        }
    }
}

/// Shows the access mode to everybody. Who may do so changes it here.
private struct AccessMenu: View {
    let desk: Desk
    let info: ThreadInfo
    @State private var busy = false
    @State private var unsure = false

    private var now: Access? { Access(rawValue: info.access) }

    var body: some View {
        Menu {
            Section("Access") {
                Picker("Access", selection: Binding(get: { info.access }, set: { pick($0) })) {
                    ForEach(Access.allCases) { access in
                        Label(access.words, systemImage: access.symbol).tag(access.rawValue)
                    }
                }
                .pickerStyle(.inline)
                .labelsHidden()
                .disabled(busy || !desk.mayChangeAccess)
            }
        } label: {
            Image(systemName: now?.symbol ?? "lock")
                .foregroundStyle(now == .full ? Look.amber : Color.primary)
                .frame(minWidth: 44, minHeight: 44)
        }
        .accessibilityLabel("Access")
        .accessibilityValue(Text(verbatim: now?.words ?? info.access))
        .accessibilityIdentifier("access")
        .confirmationDialog("Give full access?", isPresented: $unsure, titleVisibility: .visible) {
            Button("Full access", role: .destructive) { change(to: .full) }
            Button("Cancel", role: .cancel) {}
        } message: {
            Text("The agent then runs commands and changes files without asking you.")
        }
    }

    private func pick(_ name: String) {
        guard let access = Access(rawValue: name), name != info.access, desk.mayChangeAccess else { return }
        if access == .full {
            unsure = true
        } else {
            change(to: access)
        }
    }

    private func change(to access: Access) {
        busy = true
        Task {
            await desk.ask(.access(thread: info.id, access: access.rawValue))
            busy = false
        }
    }
}

/// Says that there is no connection. What is on show may be old then.
private struct Standstill: View {
    let desk: Desk

    private var words: String? {
        switch desk.standing {
        case .connected: nil
        case .connecting, .resting: "Connecting to \(desk.name)"
        case .away: "\(desk.name) does not answer"
        case .out: "\(desk.name) does not let this device in"
        }
    }

    /// The user can have it tried now.
    private var waits: Bool {
        switch desk.standing {
        case .away, .out: true
        default: false
        }
    }

    var body: some View {
        if let words {
            HStack(spacing: 8) {
                Image(systemName: "wifi.slash")
                    .font(.footnote)
                    .accessibilityHidden(true)
                Text(verbatim: words)
                    .font(.footnote.weight(.medium))
                    .lineLimit(2)
                Spacer(minLength: 0)
                if waits {
                    Button("Try again") { desk.wake() }
                        .font(.footnote.weight(.semibold))
                        .frame(minHeight: 44)
                }
            }
            .foregroundStyle(Look.amber)
            .padding(.horizontal, 16)
            .frame(maxWidth: .infinity, minHeight: 36, alignment: .leading)
            .background(Look.amber.opacity(0.12))
            .accessibilityIdentifier("not-connected")
        }
    }
}

/// What could not be done, until the user has read it.
private struct Trouble: View {
    let words: String
    let close: () -> Void

    var body: some View {
        HStack(alignment: .top, spacing: 4) {
            Text(verbatim: words)
                .font(.footnote)
                .padding(.vertical, 12)
                .frame(maxWidth: .infinity, alignment: .leading)
            Button(action: close) {
                Image(systemName: "xmark")
                    .font(.footnote.weight(.semibold))
                    .frame(width: 44, height: 44)
                    .contentShape(.rect)
            }
            .buttonStyle(.plain)
            .accessibilityLabel("Close")
        }
        .padding(.leading, 14)
        .background(Look.red.opacity(0.1), in: .rect(cornerRadius: Look.corner))
        .overlay { RoundedRectangle(cornerRadius: Look.corner).strokeBorder(Look.red.opacity(0.3)) }
        .accessibilityIdentifier("problem")
    }
}
