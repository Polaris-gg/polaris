import Foundation
import Observation
import PolarisLink

/// The thread on show, put together from what its computer tells.
struct OpenThread: Equatable {
    private(set) var info: ThreadInfo
    private(set) var waits: Waits
    /// The place in the thread of the first message there is here.
    private(set) var start: Int
    private(set) var messages: [Message]
    /// Counts what came, for views that follow the end.
    private(set) var version = 0

    init(_ change: Change) {
        (info, waits, start, messages) = (change.info, change.waits, Int(change.start), change.messages)
    }

    /// From a place on, the messages are others now.
    mutating func take(_ change: Change) {
        let at = Int(change.from) - start
        if change.info.id == info.id, Int(change.start) == start, messages.indices.contains(at) || at == messages.count {
            messages.replaceSubrange(at..., with: change.messages)
        } else {
            (start, messages) = (Int(change.start), change.messages)
        }
        (info, waits) = (change.info, change.waits)
        version += 1
    }

    mutating func takeEarlier(_ earlier: [Message], from place: Int) {
        guard place + earlier.count == start else { return }
        messages.insert(contentsOf: earlier, at: 0)
        start = place
    }
}

/// One computer: what goes on there, and what the user has done there.
@MainActor @Observable
final class Desk: Identifiable {
    let id: String
    let name: String
    /// Another one each time a computer is turned to, even if it is the same computer.
    let visit = UUID()
    private(set) var standing = Standing.connecting
    private(set) var overview = Overview(projects: [], threads: [])
    /// The id of the thread on show, and the thread once it is here.
    private(set) var shown: String?
    private(set) var open: OpenThread?
    private(set) var gone = false
    /// What could not be done, until the user has read it.
    var problem: String?
    /// Why the computer sends no notifications, though this device wants them.
    private(set) var silent: String?
    /// Where they go. The computer hears it with each connection, as it may be another place.
    @ObservationIgnored var inbox: Inbox? {
        didSet {
            if inbox != oldValue { tellInbox() }
        }
    }

    @ObservationIgnored private var start: (() throws -> Computer)?
    @ObservationIgnored private var line: Computer?
    @ObservationIgnored private var hearing: Task<Void, Never>?

    init(_ computer: Known, as device: String) {
        (id, name) = (computer.id, computer.name)
        let ear = Ear()
        start = { try Computer.open(keyBytes: Vault.key(), name: device, place: Vault.place(of: computer.id), screen: ear) }
        connect()
        hearing = Task { [weak self] in
            // One after the other, in the order the computer told.
            for await news in ear.news {
                self?.take(news)
            }
        }
    }

    /// For previews and tests: nothing is behind it.
    init(name: String, overview: Overview, standing: Standing) {
        (id, self.name, self.overview, self.standing) = (name, name, overview, standing)
    }

    /// The keychain is closed while the device is locked, and iOS may start the app then: what did
    /// not work is tried again.
    private func connect() {
        guard line == nil, let start else { return }
        do {
            line = try start()
            if let shown { line?.watch(thread: shown) }
        } catch {
            standing = .away(why: words(error))
        }
    }

    func close() {
        hearing?.cancel()
        (start, line) = (nil, nil)
    }

    /// This device forgets the computer, and wants nothing from it any more.
    func leave() {
        let last = line
        close()
        Task { try? await last?.ask(command: .notify(token: nil, sandbox: false)) }
    }

    private func tellInbox() {
        guard let line, let inbox, level != nil else { return }
        Task {
            do {
                _ = try await line.ask(command: .notify(token: inbox.token, sandbox: inbox.sandbox))
                silent = nil
            } catch {
                silent = inbox.token == nil ? nil : words(error)
            }
        }
    }

    func wake() {
        connect()
        line?.wake()
    }

    func rest() { line?.rest() }

    /// Turns to a thread, or away from it.
    func show(_ thread: String?) {
        guard shown != thread else { return }
        (shown, open, gone) = (thread, nil, false)
        line?.watch(thread: thread)
    }

    func take(_ news: News) {
        switch news {
        case let .standing(now):
            let before = level
            standing = now
            if before == nil { tellInbox() }
        case let .place(place):
            // What cannot be kept is told again with the next connection.
            try? Vault.keep(place: place, of: id)
        case let .overview(now): overview = now
        case let .thread(change):
            guard change.info.id == shown else { return }
            gone = false
            if open?.take(change) == nil { open = OpenThread(change) }
        case let .earlier(thread, start, messages):
            if thread == shown { open?.takeEarlier(messages, from: Int(start)) }
        case let .gone(thread):
            if thread == shown { (open, gone) = (nil, true) }
        }
    }

    /// Has something done, once: the outcome, or `nil` when it was not done and `problem` says why.
    @discardableResult
    func ask(_ command: Command) async -> String?? {
        guard let line else {
            problem = "This device is not connected to \(name)."
            return nil
        }
        do {
            return .some(try await line.ask(command: command))
        } catch {
            problem = words(error)
            return nil
        }
    }

    var level: Level? {
        if case let .connected(_, level) = standing { level } else { nil }
    }

    /// Whether this device may write there, and answer.
    var mayReply: Bool { level == .reply || level == .full }
    var mayChangeAccess: Bool { level == .full }

    func project(_ id: String) -> String {
        overview.projects.first { $0.id == id }?.name ?? "Unknown project"
    }
}

/// Hears a line on whatever thread it speaks, and passes it on in order.
private final class Ear: Screen {
    let news: AsyncStream<News>
    private let on: AsyncStream<News>.Continuation

    init() {
        (news, on) = AsyncStream.makeStream()
    }

    func news(news: News) {
        on.yield(news)
    }
}
