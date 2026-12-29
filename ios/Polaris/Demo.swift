import Foundation
import PolarisLink

/// Made-up data for pictures of the app. Nothing here is connected to anything.
@MainActor
enum Demo {
    /// Apart from the real one, so that no real computer shows up.
    static var shelf: UserDefaults { UserDefaults(suiteName: "demo") ?? .standard }

    static func desk() -> Desk {
        Desk(name: name, overview: Overview(projects: projects, threads: threads), standing: .connected(host: name, level: .full))
    }

    static var computers: [Known] {
        let place = "{\"id\":\"\(name)\",\"at\":[]}"
        return [try? Known(Paired(host: name, level: .full, place: place))].compactMap { $0 }
    }

    /// A thread with its messages.
    static func change(_ id: String) -> Change? {
        guard let info = threads.first(where: { $0.id == id }) else { return nil }
        return Change(info: info, waits: waits(id), start: 0, from: 0, messages: messages(id))
    }

    private static let name = "Studio"

    private static let projects: [Project] = [
        Project(id: "shop", name: "Flower shop"),
        Project(id: "weather", name: "Weather map"),
        Project(id: "notes", name: "Notes"),
    ]

    private static let threads: [ThreadInfo] = [
        thread("limits", "Rate limits for the order API", in: "shop", agent: "Claude", .approval, minutes: 1, access: "supervised"),
        thread("totals", "Round totals the same way everywhere", in: "shop", agent: "Codex", .input, minutes: 6),
        thread("offline", "Keep the last map for when there is no network", in: "weather", agent: "Claude", .plan, minutes: 14),
        thread("search", "Make search faster on long lists", in: "notes", agent: "Claude", .working, minutes: 2),
        thread("search-tests", "Tests for the new index", in: "notes", agent: "Codex", .working, minutes: 3, lead: "search"),
        thread("login", "Fix the login test that fails now and then", in: "shop", agent: "Codex", .done, minutes: 48),
        thread("wind", "Draw wind as moving lines", in: "weather", agent: "Claude", .idle, minutes: 190),
        thread("images", "Move product pictures to the new storage", in: "shop", agent: "OpenCode", .failed, minutes: 1500),
        thread("export", "Export notes as Markdown", in: "notes", agent: "Claude", .idle, minutes: 4400, settled: true),
        thread("icons", "New icons for rain and snow", in: "weather", agent: "Codex", .idle, minutes: 8700, settled: true),
    ]

    private static func thread(
        _ id: String, _ title: String, in project: String, agent: String, _ status: Status, minutes: UInt64,
        access: String = "auto_edits", lead: String? = nil, settled: Bool = false
    ) -> ThreadInfo {
        let now = UInt64(Date.now.timeIntervalSince1970)
        return ThreadInfo(
            id: id, lead: lead, project: project, title: title, agent: agent, model: nil, access: access,
            status: status, updatedAt: now - minutes * 60, settled: settled
        )
    }

    private static func waits(_ id: String) -> Waits {
        let asks: [Ask] = switch id {
        case "limits": [leave]
        case "totals": [questions]
        default: []
        }
        let queued = id == "search" ? ["Measure it with ten thousand notes, too."] : []
        return Waits(queued: queued, moreQueued: 0, held: false, asks: asks)
    }

    private static let leave = Ask(
        id: "leave", title: "Run a command", tool: "Bash", detail: "npm install rate-limiter-flexible",
        offers: [
            Offer(decision: .approve, label: "Approve", warning: ""),
            Offer(decision: .approveForSession, label: "Approve for this thread", warning: ""),
            Offer(decision: .decline, label: "Decline", warning: ""),
        ],
        questions: [], answered: false, cut: false
    )

    private static let questions = Ask(
        id: "questions", title: "Question", tool: "", detail: "", offers: [],
        questions: [
            Question(
                header: "Rounding", question: "How should half a cent be rounded?",
                options: [
                    Choice(label: "To the even cent", description: "What the bank does. Errors even out over many orders."),
                    Choice(label: "Always up", description: "What the old invoices do."),
                ],
                multi: false, choicesOnly: false
            ),
        ],
        answered: false, cut: false
    )

    private static func messages(_ id: String) -> [Message] {
        switch id {
        case "limits": limits
        case "totals": totals
        case "offline": offline
        case "search": search
        case "images": images
        default: short(id)
        }
    }

    private static let limits: [Message] = [
        .user(text: "Add rate limits to the order API: 60 requests a minute for each customer.", files: [], steer: false),
        .thinking(text: "The API has one place all requests go through. A limit belongs there."),
        .tool(id: "1", name: "Read", summary: "src/api/middleware.ts", output: "export const chain = [log, auth, parse]", isError: false),
        .tool(id: "2", name: "Edit", summary: "src/api/limit.ts", output: nil, isError: false),
        .assistant(text: "The limit sits right after `auth`, so it knows the customer. I need one package for it:\n\n- counts in memory for tests\n- counts in Redis when the shop runs"),
    ]

    private static let totals: [Message] = [
        .user(text: "Totals differ by a cent between the cart and the invoice. Find out why and fix it.", files: ["invoice-1042.pdf"], steer: false),
        .tool(id: "1", name: "Grep", summary: "Math.round", output: "src/cart/total.ts:18\nsrc/invoice/lines.ts:42", isError: false),
        .assistant(text: "The cart rounds the sum, and the invoice rounds each line. Both should do the same, so I have a question first."),
    ]

    private static let offline: [Message] = [
        .user(text: "Show the last map when there is no network.", files: [], steer: false),
        .plan(
            id: "plan",
            text: "## Keep the last map\n\n1. Save the map and its time after each update.\n2. Show it at once when the app opens.\n3. Say how old it is while there is no network.",
            waits: true
        ),
    ]

    private static let search: [Message] = [
        .user(text: "Search takes seconds with long lists. Make it fast.", files: [], steer: false),
        .assistant(text: "Every key press reads all notes again. I am building an index that is kept up to date, and Codex writes the tests."),
        .tool(id: "1", name: "Edit", summary: "src/search/index.ts", output: nil, isError: false),
        .tool(id: "2", name: "Bash", summary: "npm test -- search", output: "12 passed", isError: false),
        .thinking(text: "The index is there. Now the list has to use it."),
    ]

    private static let images: [Message] = [
        .user(text: "Move the product pictures to the new storage.", files: [], steer: false),
        .tool(id: "1", name: "Bash", summary: "node scripts/move-images.js", output: "403 Forbidden", isError: true),
        .error(text: "The new storage does not let the script in."),
    ]

    private static func short(_ id: String) -> [Message] {
        [
            .user(text: threads.first { $0.id == id }?.title ?? "", files: [], steer: false),
            .assistant(text: "Done. The tests pass, and nothing else had to change."),
            .changes(files: [File(path: "src/main.ts", added: 24, removed: 9), File(path: "test/main.test.ts", added: 31, removed: 0)], more: 0),
            .worked(secs: 96, stopped: false),
        ]
    }
}
