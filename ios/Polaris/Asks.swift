import PolarisLink
import SwiftUI

/// What a thread's agent waits for: leave to do something, or answers.
struct Asks: View {
    let desk: Desk
    let thread: String
    let asks: [Ask]

    var body: some View {
        VStack(spacing: 10) {
            ForEach(asks, id: \.id) { ask in
                if ask.questions.isEmpty {
                    LeaveCard(desk: desk, thread: thread, ask: ask)
                } else {
                    QuestionsCard(desk: desk, thread: thread, ask: ask)
                }
            }
        }
    }
}

/// A request for leave.
private struct LeaveCard: View {
    let desk: Desk
    let thread: String
    let ask: Ask
    /// It is on its way, or was taken there.
    @State private var busy = false
    /// The answer the agent warns of, until the user is sure.
    @State private var unsure: Offer?

    private var off: Bool { busy || ask.answered || !desk.mayReply }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            VStack(alignment: .leading, spacing: 2) {
                Text(verbatim: ask.title)
                    .font(.headline)
                    .accessibilityAddTraits(.isHeader)
                if !ask.tool.isEmpty {
                    Text(verbatim: ask.tool).font(.footnote).foregroundStyle(.secondary)
                }
            }
            if !ask.detail.isEmpty {
                TextBox(text: ask.detail.plain, limit: 160)
            }
            if ask.cut {
                Label("This is not all of it. What you allow is more than you see here.", systemImage: "exclamationmark.triangle.fill")
                    .font(.footnote.weight(.medium))
                    .foregroundStyle(Look.amber)
                    .accessibilityIdentifier("cut")
            }
            if ask.offers.isEmpty {
                Text("This cannot be answered here. Answer it on your computer.")
                    .font(.footnote)
                    .foregroundStyle(.secondary)
            } else {
                ViewThatFits(in: .horizontal) {
                    HStack(spacing: 8) { offers }
                    VStack(alignment: .leading, spacing: 8) { offers }
                }
                .disabled(off)
            }
            if ask.answered {
                Text("Answered").font(.footnote).foregroundStyle(.secondary)
            }
        }
        .card()
        .alert(
            unsure?.label ?? "",
            isPresented: Binding(get: { unsure != nil }, set: { if !$0 { unsure = nil } }),
            presenting: unsure
        ) { offer in
            Button(offer.label) { answer(offer.decision) }
            Button("Back", role: .cancel) {}
        } message: { offer in
            Text(verbatim: offer.warning)
        }
    }

    @ViewBuilder private var offers: some View {
        ForEach(Array(ask.offers.enumerated()), id: \.offset) { item in
            let offer = item.element
            if offer.decision == .approve {
                button(offer).buttonStyle(MainButton())
            } else {
                button(offer).buttonStyle(SideButton())
            }
        }
    }

    private func button(_ offer: Offer) -> some View {
        Button {
            if offer.warning.isEmpty {
                answer(offer.decision)
            } else {
                unsure = offer
            }
        } label: {
            Text(verbatim: offer.label)
        }
        .accessibilityIdentifier(name(offer.decision))
    }

    private func name(_ decision: Decision) -> String {
        switch decision {
        case .approve: "approve"
        case .approveForSession: "approve-for-session"
        case .decline: "decline"
        case .cancel: "cancel"
        }
    }

    private func answer(_ decision: Decision) {
        guard !off else { return }
        busy = true
        Task {
            // Done: it stays off until the agent has taken it in.
            busy = await desk.ask(.answer(thread: thread, ask: ask.id, decision: decision)) != nil
        }
    }
}

private extension String {
    /// With the signs written out that nobody sees, but that could make a command read as another.
    var plain: String {
        var text = ""
        for sign in unicodeScalars {
            switch sign.value {
            case 0x200B...0x200F, 0x2028...0x202E, 0x2066...0x2069, 0xFEFF:
                text += "\\u{\(String(sign.value, radix: 16))}"
            default:
                text.unicodeScalars.append(sign)
            }
        }
        return text
    }
}

/// An agent's questions, answered all at once.
private struct QuestionsCard: View {
    let desk: Desk
    let thread: String
    let ask: Ask
    @State private var busy = false
    /// The options that were picked and the user's own words, by the question's place.
    @State private var picked: [Int: Set<Int>] = [:]
    @State private var own: [Int: String] = [:]

    private var off: Bool { busy || ask.answered || !desk.mayReply }

    var body: some View {
        let answers = self.answers
        VStack(alignment: .leading, spacing: 18) {
            ForEach(Array(ask.questions.enumerated()), id: \.offset) { question in
                QuestionView(
                    question: question.element,
                    picked: Binding(get: { picked[question.offset] ?? [] }, set: { picked[question.offset] = $0 }),
                    own: Binding(get: { own[question.offset] ?? "" }, set: { own[question.offset] = $0 })
                )
            }
            HStack(spacing: 12) {
                Button(ask.questions.count == 1 ? "Send answer" : "Send answers") {
                    send(answers)
                }
                .buttonStyle(MainButton())
                .disabled(answers.contains { $0.answers.isEmpty })
                .accessibilityIdentifier("send-answers")
                if ask.answered {
                    Text("Answered").font(.footnote).foregroundStyle(.secondary)
                }
            }
        }
        .disabled(off)
        .card()
    }

    private var answers: [Picked] {
        ask.questions.enumerated().map { place, question in
            // The options may have become fewer since they were picked.
            var answers = (picked[place] ?? []).sorted().filter { question.options.indices.contains($0) }.map { question.options[$0].label }
            let words = (own[place] ?? "").trimmingCharacters(in: .whitespacesAndNewlines)
            if !question.choicesOnly, !words.isEmpty {
                answers.append(words)
            }
            return Picked(question: question.question, answers: answers)
        }
    }

    private func send(_ answers: [Picked]) {
        guard !off else { return }
        busy = true
        Task {
            busy = await desk.ask(.questions(thread: thread, ask: ask.id, answers: answers)) != nil
        }
    }
}

private struct QuestionView: View {
    let question: Question
    @Binding var picked: Set<Int>
    @Binding var own: String

    var body: some View {
        VStack(alignment: .leading, spacing: 8) {
            if !question.header.isEmpty {
                Text(verbatim: question.header)
                    .font(.caption.weight(.semibold))
                    .foregroundStyle(Look.violet)
            }
            Text(verbatim: question.question)
                .font(.subheadline.weight(.semibold))
                .fixedSize(horizontal: false, vertical: true)
                .accessibilityAddTraits(.isHeader)
            ForEach(Array(question.options.enumerated()), id: \.offset) { option in
                ChoiceRow(choice: option.element, multi: question.multi, isPicked: picked.contains(option.offset)) {
                    pick(option.offset)
                }
            }
            if !question.choicesOnly {
                TextField(question.options.isEmpty ? "Your answer" : "Your own words", text: $own, axis: .vertical)
                    .font(.subheadline)
                    .lineLimit(1...5)
                    .padding(12)
                    .frame(minHeight: 44)
                    .background(Color.primary.opacity(0.05), in: .rect(cornerRadius: 10))
                    .onChange(of: own) {
                        // One answer: it is either an option or the user's own words.
                        if !question.multi, !own.isEmpty { picked = [] }
                    }
            }
        }
    }

    private func pick(_ option: Int) {
        if question.multi {
            picked.formSymmetricDifference([option])
        } else {
            picked = picked == [option] ? [] : [option]
            own = ""
        }
    }
}

private struct ChoiceRow: View {
    let choice: Choice
    let multi: Bool
    let isPicked: Bool
    let pick: () -> Void

    private var symbol: String {
        if multi { return isPicked ? "checkmark.square.fill" : "square" }
        return isPicked ? "largecircle.fill.circle" : "circle"
    }

    var body: some View {
        Button(action: pick) {
            HStack(alignment: .firstTextBaseline, spacing: 10) {
                Image(systemName: symbol)
                    .foregroundStyle(isPicked ? Look.green : Color.secondary)
                VStack(alignment: .leading, spacing: 2) {
                    Text(verbatim: choice.label).font(.subheadline.weight(.medium))
                    if !choice.description.isEmpty {
                        Text(verbatim: choice.description).font(.footnote).foregroundStyle(.secondary)
                    }
                }
                .multilineTextAlignment(.leading)
                Spacer(minLength: 0)
            }
            .padding(.horizontal, 12)
            .padding(.vertical, 10)
            .frame(minHeight: 44)
            .background(isPicked ? Look.green.opacity(0.12) : Color.primary.opacity(0.05), in: .rect(cornerRadius: 10))
            .contentShape(.rect)
        }
        .buttonStyle(.plain)
        .accessibilityAddTraits(isPicked ? .isSelected : [])
    }
}
