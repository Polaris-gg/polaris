import Observation
import PolarisLink
import SwiftUI

/// A thread's messages, the latest at the end.
struct ThreadTimeline: View {
    let open: OpenThread
    let desk: Desk
    /// Counts what was sent from here: whoever sends wants to see the end.
    let sent: Int

    @State private var look = Reading()
    @State private var track = Track()
    @State private var news = false
    @State private var fetching = false
    @Environment(\.accessibilityReduceMotion) private var still

    private static let end = "end"

    init(open: OpenThread, desk: Desk, sent: Int) {
        self.open = open
        self.desk = desk
        self.sent = sent
    }

    var body: some View {
        let rows = Row.rows(of: open)
        // Taken before earlier messages push it down.
        let held = track.held
        ScrollViewReader { proxy in
            ScrollView {
                list(rows)
                    .onGeometryChange(for: Extent.self) { geo in
                        Extent(geo)
                    } action: { extent in
                        moved(to: extent, proxy)
                    }
            }
            .defaultScrollAnchor(.bottom)
            .scrollDismissesKeyboard(.interactively)
            .clearOfTitle()
            .accessibilityIdentifier("timeline")
            .overlay(alignment: .bottomTrailing) {
                if !look.following {
                    toTheEnd(proxy)
                }
            }
            .onChange(of: open.version) {
                if look.following {
                    proxy.scrollTo(Self.end, anchor: .bottom)
                } else {
                    news = true
                }
            }
            .onChange(of: open.start) {
                fetching = false
                if look.following {
                    proxy.scrollTo(Self.end, anchor: .bottom)
                } else if let held, let row = rows.last(where: { $0.id <= held.row }) {
                    proxy.scrollTo(row.id, anchor: held.anchor)
                }
            }
            .onChange(of: sent) {
                look.following = true
                proxy.scrollTo(Self.end, anchor: .bottom)
            }
        }
    }

    private func list(_ rows: [Row]) -> some View {
        LazyVStack(alignment: .leading, spacing: 14) {
            if open.start > 0 {
                earlier
            }
            ForEach(rows) { row in
                let id = row.id
                RowView(row: row, thread: open.info.id, desk: desk, look: look)
                    .onGeometryChange(for: Held?.self) { geo in
                        Held(row: id, geo)
                    } action: { held in
                        if let held { track.held = held }
                    }
            }
            if open.info.status == .working {
                Working()
            }
            Color.clear
                .frame(height: 8)
                .accessibilityHidden(true)
                .id(Self.end)
        }
        .padding(.horizontal, 16)
        .padding(.top, 12)
        .frame(maxWidth: 760)
        .frame(maxWidth: .infinity)
    }

    private var earlier: some View {
        Button {
            fetching = true
            Task {
                await desk.ask(.earlier)
                fetching = false
            }
        } label: {
            HStack(spacing: 8) {
                if fetching {
                    ProgressView()
                }
                Text("Earlier messages")
            }
        }
        .buttonStyle(SideButton())
        .disabled(fetching || desk.level == nil)
        .frame(maxWidth: .infinity)
        .accessibilityIdentifier("earlier")
    }

    private func toTheEnd(_ proxy: ScrollViewProxy) -> some View {
        Button {
            withAnimation(still ? nil : .snappy) {
                look.following = true
                proxy.scrollTo(Self.end, anchor: .bottom)
            }
        } label: {
            Image(systemName: "arrow.down")
                .font(.body.weight(.semibold))
                .foregroundStyle(Color.primary)
                .frame(width: 44, height: 44)
                .background(Look.raised, in: .circle)
                .overlay { Circle().strokeBorder(Look.line) }
                .overlay(alignment: .topTrailing) {
                    if news {
                        Circle().fill(Look.green).frame(width: 12, height: 12)
                    }
                }
                .shadow(color: .black.opacity(0.15), radius: 8, y: 2)
        }
        .buttonStyle(.plain)
        .padding(16)
        .accessibilityLabel("To the end")
        .accessibilityValue(news ? "New messages" : "")
        .accessibilityIdentifier("to-end")
    }

    /// Something was scrolled or has another size now.
    private func moved(to extent: Extent, _ proxy: ScrollViewProxy) {
        let old = track.extent
        track.extent = extent
        if extent.below < 24 {
            if !look.following { look.following = true }
            if news { news = false }
        } else if look.following {
            if extent.top >= old.top - 0.5 {
                // Something grew, or the keyboard came.
                proxy.scrollTo(Self.end, anchor: .bottom)
            } else if extent.height == old.height {
                // The user went up. With another height it may be the rows that settle.
                look.following = false
            }
        }
    }
}

/// How the user looks at a thread: what is unfolded, and whether they follow its end.
@MainActor @Observable
private final class Reading {
    /// What can be unfolded, by its place in the thread.
    enum Fold: Hashable {
        case run(Int), step(Int), files(Int)
    }

    var following = true
    private(set) var unfolded: Set<Fold> = []

    func toggle(_ fold: Fold) {
        if unfolded.remove(fold) == nil {
            unfolded.insert(fold)
            // They want to see what they unfolded, not what comes at the end.
            following = false
        }
    }
}

/// What changes with every bit that is scrolled, so no view may depend on it.
@MainActor
private final class Track {
    var extent = Extent()
    var held: Held?
}

/// How high the messages are, how far they are scrolled, and how much there is below the screen.
private struct Extent: Equatable {
    var height: CGFloat = 0
    var top: CGFloat = 0
    var below: CGFloat = 0

    init() {}

    init(_ geo: GeometryProxy) {
        guard let seen = geo.bounds(of: .scrollView) else { return }
        height = geo.size.height
        top = seen.minY
        below = height - seen.maxY
    }
}

/// A row near the top edge of the screen, and where it stands there.
private struct Held: Equatable {
    let row: Int
    let top: CGFloat
    let height: CGFloat
    let room: CGFloat

    init?(row: Int, _ geo: GeometryProxy) {
        guard let seen = geo.bounds(of: .scrollView), seen.minY > -100, seen.minY < geo.size.height else { return nil }
        self.row = row
        top = -seen.minY
        height = geo.size.height
        room = seen.height
    }

    /// The point that, on the same height in the row and on screen, puts the row where it stood.
    var anchor: UnitPoint {
        let left = room - height
        // For a row about as high as the screen there is no such point.
        return abs(left) > room * 0.4 ? UnitPoint(x: 0, y: top / left) : .top
    }
}

// MARK: - Rows

/// What is shown as one: a message, or all steps between two of them.
private struct Row: Identifiable, Equatable {
    struct Step: Identifiable, Equatable {
        let id: Int
        let message: Message
    }

    enum Content: Equatable {
        case message(Message)
        case steps([Step])
    }

    /// The place in the thread of its first message.
    let id: Int
    let content: Content

    static func rows(of open: OpenThread) -> [Row] {
        var rows: [Row] = []
        var steps: [Step] = []

        func endSteps() {
            guard let first = steps.first else { return }
            rows.append(Row(id: first.id, content: .steps(steps)))
            steps = []
        }

        for (index, message) in open.messages.enumerated() {
            let place = open.start + index
            switch message {
            case .thinking, .tool:
                steps.append(Step(id: place, message: message))
            case .unknown:
                break
            case let .assistant(text) where text.isEmpty:
                break
            case let .changes(files, more) where files.isEmpty && more == 0:
                // A turn that has just ended: its files are still being counted.
                break
            default:
                endSteps()
                rows.append(Row(id: place, content: .message(message)))
            }
        }
        endSteps()
        return rows
    }
}

private struct RowView: View {
    let row: Row
    let thread: String
    let desk: Desk
    let look: Reading

    var body: some View {
        switch row.content {
        case let .steps(steps):
            if steps.count > 1 {
                RunView(id: row.id, steps: steps, look: look)
            } else if let step = steps.first {
                StepView(step: step, look: look)
            }
        case let .message(message):
            MessageView(place: row.id, message: message, thread: thread, desk: desk, look: look)
        }
    }
}

private struct MessageView: View {
    let place: Int
    let message: Message
    let thread: String
    let desk: Desk
    let look: Reading

    var body: some View {
        switch message {
        case let .user(text, files, steer):
            Bubble(text: text, files: files, steer: steer)
        case let .assistant(text):
            MarkdownText(text)
        case let .plan(id, text, waits):
            PlanCard(id: id, text: text, waits: waits, thread: thread, desk: desk)
        case let .error(text):
            ErrorCard(text: text)
        case let .changes(files, more):
            ChangesCard(place: place, files: files, more: Int(more), look: look)
        case let .worked(secs, stopped):
            WorkedLine(secs: secs, stopped: stopped)
        case .thinking, .tool, .unknown:
            EmptyView()
        }
    }
}

/// What the user wrote.
private struct Bubble: View {
    let text: String
    let files: [String]
    let steer: Bool

    var body: some View {
        VStack(alignment: .trailing, spacing: 6) {
            VStack(alignment: .leading, spacing: 8) {
                if !text.isEmpty {
                    Text(verbatim: text).textSelection(.enabled)
                }
                ForEach(Array(files.enumerated()), id: \.offset) { file in
                    Label { Text(verbatim: file.element) } icon: { Image(systemName: "paperclip") }
                        .font(.footnote)
                        .foregroundStyle(.secondary)
                        .lineLimit(1)
                        .truncationMode(.middle)
                }
            }
            .padding(.horizontal, 14)
            .padding(.vertical, 10)
            .background(Look.green.opacity(0.16), in: .rect(cornerRadius: 18))
            if steer {
                Text("Steered").font(.caption).foregroundStyle(.secondary)
            }
        }
        .padding(.leading, 48)
        .frame(maxWidth: .infinity, alignment: .trailing)
    }
}

private struct PlanCard: View {
    let id: String
    let text: String
    let waits: Bool
    let thread: String
    let desk: Desk
    @State private var busy = false

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            Label("Plan", systemImage: "list.bullet.clipboard")
                .font(.caption.weight(.semibold))
                .foregroundStyle(Look.violet)
            MarkdownText(text)
            if waits {
                Divider()
                Button("Implement") {
                    busy = true
                    Task {
                        // Done: it stays off until the plan does not wait any more.
                        busy = await desk.ask(.implement(thread: thread, plan: id)) != nil
                    }
                }
                .buttonStyle(MainButton())
                .disabled(busy || !desk.mayReply)
                .accessibilityIdentifier("implement")
                Text("To change the plan, write a message.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            }
        }
        .card()
    }
}

private struct ErrorCard: View {
    let text: String

    var body: some View {
        HStack(alignment: .firstTextBaseline, spacing: 10) {
            Image(systemName: "exclamationmark.triangle.fill")
                .foregroundStyle(Look.red)
                .accessibilityLabel("Error")
            Text(verbatim: text)
                .font(.subheadline)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
        }
        .padding(14)
        .background(Look.red.opacity(0.1), in: .rect(cornerRadius: Look.corner))
        .overlay { RoundedRectangle(cornerRadius: Look.corner).strokeBorder(Look.red.opacity(0.3)) }
    }
}

private struct ChangesCard: View {
    let place: Int
    let files: [File]
    let more: Int
    let look: Reading

    private static let few = 6

    var body: some View {
        let count = files.count + more
        let all = look.unfolded.contains(.files(place))
        VStack(alignment: .leading, spacing: 10) {
            Text(verbatim: count == 1 ? "1 changed file" : "\(count) changed files")
                .font(.subheadline.weight(.semibold))
            ForEach(Array(files.prefix(all ? files.count : Self.few).enumerated()), id: \.offset) { file in
                FileLine(file: file.element)
            }
            if files.count > Self.few {
                Button(all ? "Show fewer" : "Show \(files.count - Self.few) more") {
                    look.toggle(.files(place))
                }
                .buttonStyle(SideButton())
            }
            if more > 0, all || files.count <= Self.few {
                Text(verbatim: "and \(more) more").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .card()
    }
}

private struct FileLine: View {
    let file: File

    var body: some View {
        HStack(spacing: 8) {
            Text(verbatim: file.path)
                .font(.system(.footnote, design: .monospaced))
                .lineLimit(1)
                .truncationMode(.head)
                .frame(maxWidth: .infinity, alignment: .leading)
            Text(verbatim: "+\(file.added)").foregroundStyle(Look.green)
            Text(verbatim: "-\(file.removed)").foregroundStyle(Look.red)
        }
        .font(.system(.footnote, design: .monospaced))
        .accessibilityElement(children: .ignore)
        .accessibilityLabel(Text(verbatim: "\(file.path), \(file.added) lines added, \(file.removed) removed"))
    }
}

private struct WorkedLine: View {
    let secs: UInt64
    let stopped: Bool

    var body: some View {
        HStack(spacing: 10) {
            line
            Text(verbatim: "\(stopped ? "Stopped after" : "Worked for") \(time)")
                .font(.caption)
                .foregroundStyle(.secondary)
                .fixedSize()
            line
        }
        .accessibilityElement(children: .combine)
    }

    private var line: some View {
        Rectangle().fill(Look.line).frame(height: 1)
    }

    private var time: String {
        let (hours, minutes, seconds) = (secs / 3600, secs / 60 % 60, secs % 60)
        if hours > 0 { return "\(hours)h \(minutes)m" }
        return minutes > 0 ? "\(minutes)m \(seconds)s" : "\(seconds)s"
    }
}

/// The agent is at it.
private struct Working: View {
    @Environment(\.accessibilityReduceMotion) private var still

    var body: some View {
        words
            .foregroundStyle(.secondary)
            .overlay {
                if !still {
                    TimelineView(.animation(minimumInterval: 1.0 / 30)) { time in
                        let part = time.date.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 2) / 2
                        LinearGradient(colors: [.clear, Look.green, .clear], startPoint: .leading, endPoint: .trailing)
                            .frame(width: 60)
                            .offset(x: CGFloat(part) * 200 - 100)
                            .frame(maxWidth: .infinity, maxHeight: .infinity)
                            .mask { words }
                    }
                    .accessibilityHidden(true)
                }
            }
            .frame(minHeight: 28)
    }

    private var words: some View {
        Text("Working").font(.subheadline.weight(.medium)).fixedSize()
    }
}

// MARK: - Steps

/// What an agent thought and did in a row: the last of it, until it is unfolded.
private struct RunView: View {
    let id: Int
    let steps: [Row.Step]
    let look: Reading

    var body: some View {
        let open = look.unfolded.contains(.run(id))
        VStack(alignment: .leading, spacing: 0) {
            if let last = steps.last {
                StepLine(words: StepWords(last.message), count: steps.count, open: open) {
                    look.toggle(.run(id))
                }
            }
            if open {
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(steps) { step in
                        StepView(step: step, look: look)
                    }
                }
                .padding(.leading, 14)
                .overlay(alignment: .leading) {
                    Rectangle().fill(Look.line).frame(width: 1)
                }
            }
        }
    }
}

/// One step, with what came of it when it is unfolded.
private struct StepView: View {
    let step: Row.Step
    let look: Reading

    var body: some View {
        let open = look.unfolded.contains(.step(step.id))
        VStack(alignment: .leading, spacing: 6) {
            StepLine(words: StepWords(step.message), count: 1, open: open) {
                look.toggle(.step(step.id))
            }
            if open {
                inside.padding(.bottom, 8)
            }
        }
    }

    @ViewBuilder private var inside: some View {
        switch step.message {
        case let .thinking(text):
            MarkdownText(text)
                .font(.subheadline)
                .foregroundStyle(.secondary)
        case let .tool(_, _, summary, output, isError):
            if summary.utf8.count > 40 {
                TextBox(text: summary)
            }
            if let output, !output.isEmpty {
                TextBox(text: output, color: isError ? Look.red : Color.primary)
            } else {
                Text("No output").font(.footnote).foregroundStyle(.secondary)
            }
        default:
            EmptyView()
        }
    }
}

/// What the line of a step says.
private struct StepWords: Equatable {
    let name: String
    let summary: String
    let symbol: String
    let isError: Bool

    init(_ message: Message) {
        switch message {
        case let .tool(_, name, summary, _, isError):
            self.name = name
            self.summary = Self.line(summary)
            self.symbol = isError ? "exclamationmark.triangle" : "terminal"
            self.isError = isError
        case let .thinking(text):
            name = "Thinking"
            summary = Self.line(text).replacingOccurrences(of: "**", with: "")
            symbol = "lightbulb"
            isError = false
        default:
            name = ""
            summary = ""
            symbol = "circle"
            isError = false
        }
    }

    /// The start of a text, in one line.
    private static func line(_ text: String) -> String {
        text.prefix(200).split(whereSeparator: { $0.isWhitespace }).joined(separator: " ")
    }
}

private struct StepLine: View {
    let words: StepWords
    let count: Int
    let open: Bool
    let toggle: () -> Void

    var body: some View {
        Button(action: toggle) {
            HStack(spacing: 8) {
                Image(systemName: words.symbol)
                    .font(.footnote)
                    .frame(width: 18)
                Text(verbatim: words.name)
                    .fontWeight(.medium)
                    .layoutPriority(1)
                Text(verbatim: words.summary)
                    .foregroundStyle(words.isError ? Look.red : Color.secondary)
                    .truncationMode(.tail)
                Spacer(minLength: 0)
                if count > 1 {
                    Text(verbatim: "\(count) steps")
                        .foregroundStyle(.secondary)
                        .fixedSize()
                }
                Image(systemName: "chevron.right")
                    .font(.caption2.weight(.semibold))
                    .foregroundStyle(.secondary)
                    .rotationEffect(.degrees(open ? 90 : 0))
            }
            .font(.subheadline)
            .lineLimit(1)
            .foregroundStyle(words.isError ? Look.red : Color.primary)
            .frame(minHeight: 44)
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityElement(children: .ignore)
        .accessibilityAddTraits(.isButton)
        .accessibilityAction { toggle() }
        .accessibilityLabel(Text(verbatim: label))
        .accessibilityValue(open ? "Unfolded" : "Folded")
    }

    private var label: String {
        var parts = [words.name, words.summary]
        if words.isError { parts.insert("Failed", at: 0) }
        if count > 1 { parts.append("\(count) steps") }
        return parts.filter { !$0.isEmpty }.joined(separator: ", ")
    }
}

/// A long text as a machine wrote it, in a box of its own that scrolls.
struct TextBox: View {
    let text: String
    var color = Color.primary
    var limit: CGFloat = 240

    var body: some View {
        ScrollView {
            Text(verbatim: text)
                .font(.system(.footnote, design: .monospaced))
                .foregroundStyle(color)
                .textSelection(.enabled)
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(12)
        }
        .scrollBounceBehavior(.basedOnSize)
        // As high as its text, up to the limit.
        .frame(maxHeight: limit)
        .fixedSize(horizontal: false, vertical: true)
        .background(Color.primary.opacity(0.05), in: .rect(cornerRadius: 10))
    }
}
