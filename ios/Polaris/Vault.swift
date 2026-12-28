import Foundation
import PolarisLink
import Security

/// What went wrong, in words for the user.
struct Problem: LocalizedError {
    let errorDescription: String?

    init(_ words: String) {
        errorDescription = words
    }
}

/// The words of any error.
func words(_ error: Error) -> String {
    if case let LinkError.Failed(why) = error {
        return why
    }
    return error.localizedDescription
}

/// What nobody else may have: this device's key, by which computers know it, and where they are,
/// as the token of a relay can be part of that. It stays in the keychain of this device and gets
/// into no backup.
enum Vault {
    /// The key, made the first time.
    static func key() throws -> Data {
        if let key = try read("key") {
            return key
        }
        let key = newKey()
        try write("key", key)
        return key
    }

    /// Where a computer was last.
    static func place(of computer: String) throws -> String {
        guard let place = try read("place " + computer) else {
            throw Problem("This device does not know any more where the computer is. Pair it again.")
        }
        return String(decoding: place, as: UTF8.self)
    }

    static func keep(place: String, of computer: String) throws {
        try write("place " + computer, Data(place.utf8))
    }

    static func forget(_ computer: String) {
        SecItemDelete(item("place " + computer) as CFDictionary)
    }

    private static func item(_ name: String) -> [String: Any] {
        [
            kSecClass as String: kSecClassGenericPassword,
            kSecAttrService as String: "polaris-link",
            kSecAttrAccount as String: name,
        ]
    }

    /// `nil`: it is not there. Any other error may pass, and a new key would lock this device out
    /// everywhere.
    private static func read(_ name: String) throws -> Data? {
        var find = item(name)
        find[kSecReturnData as String] = true
        var found: CFTypeRef?
        let status = SecItemCopyMatching(find as CFDictionary, &found)
        if status == errSecItemNotFound {
            return nil
        }
        guard status == errSecSuccess, let data = found as? Data else {
            throw Problem("The keychain cannot be read now (\(status)).")
        }
        return data
    }

    private static func write(_ name: String, _ data: Data) throws {
        let new = [kSecValueData as String: data]
        var status = SecItemUpdate(item(name) as CFDictionary, new as CFDictionary)
        if status == errSecItemNotFound {
            var add = item(name).merging(new) { $1 }
            add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
            status = SecItemAdd(add as CFDictionary, nil)
        }
        guard status == errSecSuccess else {
            throw Problem("The keychain does not take what this device has to keep (\(status)).")
        }
    }
}
