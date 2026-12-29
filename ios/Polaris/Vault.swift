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

/// This device's key, by which computers know it. It stays in the keychain of this device and gets
/// into no backup.
enum Vault {
    private static let item: [String: Any] = [
        kSecClass as String: kSecClassGenericPassword,
        kSecAttrService as String: "polaris-link",
        kSecAttrAccount as String: "key",
    ]

    /// The key, made the first time.
    static func key() throws -> Data {
        var find = item
        find[kSecReturnData as String] = true
        var found: CFTypeRef?
        let status = SecItemCopyMatching(find as CFDictionary, &found)
        if status == errSecSuccess, let key = found as? Data {
            return key
        }
        // Any other error may pass, and a new key would lock this device out everywhere.
        guard status == errSecItemNotFound else {
            throw Problem("The keychain cannot be read now (\(status)).")
        }
        var add = item
        let key = newKey()
        add[kSecValueData as String] = key
        add[kSecAttrAccessible as String] = kSecAttrAccessibleWhenUnlockedThisDeviceOnly
        let saved = SecItemAdd(add as CFDictionary, nil)
        guard saved == errSecSuccess else {
            throw Problem("This device's key cannot be kept in the keychain (\(saved)).")
        }
        return key
    }
}
