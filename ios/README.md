# Polaris for iPhone and iPad

See and steer the agents that run in Polaris on your computer: threads, live replies, approvals, questions, plans, new threads. It is a small SwiftUI app on top of `rust/polaris-link`, the same library the desktop app uses, so the connection, the pairing and what a device may do are described in [`rust/README.md`](../rust/README.md#polaris-link).

It connects straight to your computer: in the same network, or wherever both are in the same VPN (Tailscale, for example: the pairing link holds that address, too). With a relay on a server of yours ([`relay/`](../relay/README.md)) it does so from anywhere.

## Build

Needs a Mac with Xcode 16 or later, Rust 1.91 or later, and iOS 17 on the device.

1. `ios/build-link.sh`: builds the Rust library for the device and the simulator and writes its Swift side. Again after each change in `rust/polaris-link`.
2. To run it on a device, create `ios/Local.xcconfig` with your team and a bundle id of your own:

   ```
   DEVELOPMENT_TEAM = ABCDE12345
   POLARIS_BUNDLE_ID = com.example.polaris
   ```

3. Open `ios/Polaris.xcodeproj` and run.

Then switch "Your devices" on in Polaris on the computer (Settings, Connections), press "Show code", scan it, compare the six digits and press Allow on the computer.

## Notifications

Settings has a switch for them: one comes when an agent is done or needs you and nobody is at the computer. They take two more things:

- **The push service** on a server of yours, with a key from Apple: [`relay/push/`](../relay/push/README.md). It is set up on the computer, under Settings, Connections, Notifications.
- **A paid Apple Developer account**, as Apple allows no notifications without. With a free one the app does not build for a device before `ios/Local.xcconfig` has a line `POLARIS_ENTITLEMENTS =`, and everything else works.

The phone tells each computer where Apple reaches it when it connects. A computer it has not connected to since you turned them off may send one more: Apple then says that the phone is gone, and the computer forgets it.

## Tests

`ios/ui-test.sh` builds the app and tests it in the simulator. The computer it pairs with is `rust/polaris-link/examples/host.rs`, whose agents are stand-ins: no real agent runs. Pictures of the screens land in `ios/build/pictures`. GitHub runs the same for each change (`.github/workflows/ios.yml`) and keeps the pictures.

`-demo` as a launch argument shows the app with made-up threads and no computer.

## Where what is

| | |
| --- | --- |
| `PolarisLink/` | The Swift package around the Rust library. `Pair.swift` is written by hand, the rest is made by `build-link.sh`. |
| `Polaris/Home.swift` | The computers this device knows, and which one it looks at. |
| `Polaris/Desk.swift` | One computer: what it tells, and what the user has done there. |
| `Polaris/Vault.swift` | This device's key and where the computers are, in the keychain. |
| `Polaris/Notices.swift`, `Polaris.entitlements` | Notifications: what iOS says, and where Apple brings them. |
| `Polaris/Pairing.swift`, `Scanner.swift` | Adding a computer. |
| `Polaris/ThreadList.swift`, `NewThread.swift`, `SettingsView.swift` | The list and its sheets. |
| `Polaris/ThreadView.swift`, `Timeline.swift`, `Markdown.swift`, `Asks.swift`, `Composer.swift` | A thread. |
| `Polaris/Look.swift` | Colors and buttons. |

What changes something is sent once. When the connection is lost before the computer answered, the app says so and leaves it to you to look and try again.
