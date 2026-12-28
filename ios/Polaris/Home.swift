import Foundation
import Observation
import PolarisLink
import SwiftUI
import UIKit

/// A computer this device was paired with.
struct Known: Codable, Identifiable, Equatable {
    /// Its public key: a computer that is paired again is the same one.
    let id: String
    var name: String
    /// Where it was last. It goes back to the line as it came.
    var place: String

    init(_ paired: Paired) throws {
        struct Place: Decodable { let id: String }
        id = try JSONDecoder().decode(Place.self, from: Data(paired.place.utf8)).id
        name = paired.host
        place = paired.place
    }
}

/// The computers this device knows, and the one it looks at.
@MainActor @Observable
final class Home {
    private(set) var computers: [Known]
    private(set) var desk: Desk?
    /// The user is adding a computer.
    var adding: Adding?
    /// What this device is called on the computers it is paired with from now on.
    var deviceName: String {
        didSet { shelf.set(deviceName, forKey: "name") }
    }

    @ObservationIgnored private let shelf: UserDefaults
    @ObservationIgnored private var awake = false

    init(shelf: UserDefaults = .standard) {
        self.shelf = shelf
        computers = (shelf.data(forKey: "computers")).flatMap { try? JSONDecoder().decode([Known].self, from: $0) } ?? []
        deviceName = shelf.string(forKey: "name") ?? UIDevice.current.name
        look(at: shelf.string(forKey: "computer") ?? computers.first?.id)
    }

    /// Turns to a computer.
    func look(at id: String?) {
        let computer = computers.first { $0.id == id } ?? computers.first
        guard desk?.id != computer?.id else { return }
        desk?.close()
        desk = computer.map { computer in
            Desk(computer, as: deviceName) { [weak self] place in self?.moved(computer.id, to: place) }
        }
        shelf.set(computer?.id, forKey: "computer")
        if awake { desk?.wake() }
    }

    /// A computer was paired, for the first time or again.
    func add(_ paired: Paired) throws {
        let new = try Known(paired)
        computers.removeAll { $0.id == new.id }
        computers.insert(new, at: 0)
        keep()
        if desk?.id == new.id {
            desk?.close()
            desk = nil
        }
        look(at: new.id)
    }

    /// Forgets a computer. There, this device stays in the list until it is removed.
    func forget(_ id: String) {
        computers.removeAll { $0.id == id }
        keep()
        if desk?.id == id {
            look(at: nil)
        }
    }

    /// The app is looked at, or not any more.
    func phase(_ phase: ScenePhase) {
        switch phase {
        case .active:
            awake = true
            desk?.wake()
        case .background:
            awake = false
            desk?.rest()
        default: break
        }
    }

    /// A pairing link was opened from somewhere else: the user is asked first.
    func open(_ url: URL) {
        if isPairingLink(text: url.absoluteString) {
            adding = Adding(link: url.absoluteString, sure: false)
        }
    }

    private func moved(_ id: String, to place: String) {
        guard let at = computers.firstIndex(where: { $0.id == id }), computers[at].place != place else { return }
        computers[at].place = place
        keep()
    }

    private func keep() {
        shelf.set(try? JSONEncoder().encode(computers), forKey: "computers")
    }
}

/// A computer is being added.
struct Adding: Identifiable {
    let id = UUID()
    /// The pairing link, if there is one already.
    var link: String?
    /// The user brought it here: no need to ask whether it is theirs.
    var sure = true
}
