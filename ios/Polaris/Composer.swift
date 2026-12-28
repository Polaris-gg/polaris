import Observation
import PolarisLink
import SwiftUI

/// What was written to threads and is not sent yet. It is kept while the app runs.
@MainActor @Observable
private final class Drafts {
    static let all = Drafts()

    private var texts: [String: String] = [:]
    /// The threads a message is on its way to.
    private var sending: Set<String> = []

    func text(_ thread: String) -> String { texts[thread] ?? "" }
    func write(_ text: String, _ thread: String) { texts[thread] = text }
    func isSending(_ thread: String) -> Bool { sending.contains(thread) }

    /// Whether it was sent. If not, the text stays.
    func send(_ thread: String, by send: (String) async -> Bool) async -> Bool {
        let draft = text(thread)
        let message = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !message.isEmpty, sending.insert(thread).inserted else { return false }
        let done = await send(message)
        sending.remove(thread)
        if done {
            // What was written in the meantime stays, too.
            let now = text(thread)
            write(now.hasPrefix(draft) ? String(now.dropFirst(draft.count)) : now, thread)
        }
        return done
    }
}

/// Where the user writes to a thread's agent, and what waits for it there.
struct Composer: View {
    let desk: Desk
    let info: ThreadInfo
    let waits: Waits
    let sent: () -> Void

    @State private var stopping = false
    @FocusState private var focused: Bool

    init(desk: Desk, info: ThreadInfo, waits: Waits, sent: @escaping () -> Void) {
        self.desk = desk
        self.info = info
        self.waits = waits
        self.sent = sent
    }

    private var key: String { "\(desk.id) \(info.id)" }

    /// A turn runs: a message steers it, or waits behind it.
    private var running: Bool {
        info.status == .working || info.status == .approval || info.status == .input
    }

    private var ready: Bool {
        desk.mayReply && !Drafts.all.isSending(key) && Drafts.all.text(key).contains { !$0.isWhitespace }
    }

    var body: some View {
        VStack(alignment: .leading, spacing: 10) {
            if waits.held || !waits.queued.isEmpty {
                Queue(desk: desk, thread: info.id, waits: waits)
            }
            if desk.level == .view {
                Label("This device may only look.", systemImage: "eye")
                    .font(.subheadline)
                    .foregroundStyle(.secondary)
                    .frame(maxWidth: .infinity, minHeight: 44)
                    .accessibilityIdentifier("view-only")
            } else {
                box
            }
        }
    }

    private var box: some View {
        VStack(spacing: 0) {
            HStack(alignment: .bottom, spacing: 4) {
                field
                if !running {
                    Button { send(steer: false) } label: {
                        RoundLabel(symbol: "arrow.up", color: Look.green)
                    }
                    .buttonStyle(.plain)
                    .disabled(!ready)
                    .opacity(ready ? 1 : 0.4)
                    .keyboardShortcut(.return, modifiers: .command)
                    .accessibilityLabel("Send")
                    .accessibilityIdentifier("send")
                    .padding(6)
                }
            }
            if running {
                HStack(spacing: 8) {
                    stop
                    Spacer(minLength: 0)
                    Button("Queue") { send(steer: false) }
                        .buttonStyle(SideButton())
                        .disabled(!ready)
                        .accessibilityHint("Sent after this turn")
                        .accessibilityIdentifier("queue")
                    Button("Steer") { send(steer: true) }
                        .buttonStyle(MainButton())
                        .disabled(!ready)
                        .keyboardShortcut(.return, modifiers: .command)
                        .accessibilityHint("Sent now, into the running turn")
                        .accessibilityIdentifier("steer")
                }
                .padding(6)
            }
        }
        .background(Look.raised, in: .rect(cornerRadius: 28))
        .overlay {
            RoundedRectangle(cornerRadius: 28).strokeBorder(focused ? Look.green.opacity(0.6) : Look.line)
        }
    }

    private var field: some View {
        TextField(
            "Write to \(info.agent)",
            text: Binding(get: { Drafts.all.text(key) }, set: { Drafts.all.write($0, key) }),
            axis: .vertical
        )
        .lineLimit(1...8)
        .focused($focused)
        .padding(.leading, 18)
        .padding(.trailing, running ? 18 : 0)
        .padding(.vertical, 17)
        .contentShape(.rect)
        .onTapGesture { focused = true }
        .accessibilityIdentifier("composer")
    }

    private var stop: some View {
        Button {
            stopping = true
            Task {
                await desk.ask(.stop(thread: info.id))
                stopping = false
            }
        } label: {
            RoundLabel(symbol: "stop.fill", color: Look.red)
        }
        .buttonStyle(.plain)
        .disabled(stopping || !desk.mayReply)
        .opacity(stopping || !desk.mayReply ? 0.4 : 1)
        .accessibilityLabel("Stop")
        .accessibilityIdentifier("stop")
    }

    private func send(steer: Bool) {
        desk.problem = nil
        let thread = info.id
        Task {
            let done = await Drafts.all.send(key) { message in
                await desk.ask(.send(thread: thread, text: message, steer: steer)) != nil
            }
            guard done else { return }
            sent()
            // The keyboard makes room for the reply. An iPad has that room, and often a keyboard
            // of its own, which would write nowhere.
            if UIDevice.current.userInterfaceIdiom == .phone { focused = false }
        }
    }
}

private struct RoundLabel: View {
    let symbol: String
    let color: Color

    var body: some View {
        Image(systemName: symbol)
            .font(.body.weight(.semibold))
            .foregroundStyle(color)
            .frame(width: 44, height: 44)
            .background(color.opacity(0.14), in: .circle)
            .contentShape(.circle)
    }
}

/// The messages that wait behind the turn.
private struct Queue: View {
    let desk: Desk
    let thread: String
    let waits: Waits
    @State private var busy = false

    private static let few = 3

    var body: some View {
        let more = max(0, waits.queued.count - Self.few) + Int(waits.moreQueued)
        VStack(alignment: .leading, spacing: 8) {
            HStack {
                Text(waits.held ? "The queue waits" : "Queued")
                    .font(.footnote.weight(.semibold))
                    .foregroundStyle(waits.held ? Look.amber : Color.secondary)
                Spacer()
                if waits.held {
                    Button("Resume") {
                        busy = true
                        Task {
                            await desk.ask(.resume(thread: thread))
                            busy = false
                        }
                    }
                    .buttonStyle(SideButton())
                    .disabled(busy || !desk.mayReply)
                    .accessibilityIdentifier("resume")
                }
            }
            ForEach(Array(waits.queued.prefix(Self.few).enumerated()), id: \.offset) { message in
                Text(verbatim: message.element)
                    .font(.subheadline)
                    .lineLimit(2)
            }
            if more > 0 {
                Text(verbatim: "and \(more) more")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
        .card(padding: 12)
    }
}
