# Push notifications for Polaris Link

Shows a notification on your iPhone when an agent needs you while the app is closed. Apple takes these only from somebody with a key of the app's developer, and that key does not belong on every computer: so it is on a server of yours, with this small service. A computer tells it which phone and what happened, and it has Apple show one of these, under the title _Polaris_:

- An agent needs your approval.
- An agent has a question.
- An agent is done.
- An agent ran into an error.
- Notifications from this computer work. (You pressed _Test_.)

There is no room for more: no code, prompts, thread names or project names. Computers reach it as your devices reach them, over an encrypted connection between two keys, so there is no certificate and no password. It works only for the computers its config names.

The steps are for Ubuntu 24.04. Replace `relay.example.com`, and `com.example.polaris` with the phone app's bundle id. It needs UDP port 47812, and has to reach Apple at TCP port 443.

## 1. The key from Apple

On developer.apple.com, under _Certificates, Identifiers & Profiles_:

- _Identifiers_: the app has the capability _Push Notifications_.
- _Keys_: add one with _Apple Push Notifications service (APNs)_, for sandbox and production. Download it, which works only once: `AuthKey_ABC123DEFG.p8`. The ten characters are the key's id.

The team's id is under _Membership details_.

## 2. Build

With Rust 1.91 or later from rustup.rs (Ubuntu's own is older), in this folder of the repository:

```sh
sudo apt install build-essential
cargo build --release --locked
sudo install -m 755 target/release/polaris-push /usr/local/bin/
```

Or build it on another computer with Ubuntu 24.04 and the same kind of processor, and copy `target/release/polaris-push`. For x86_64 GitHub has built it already: it is at the bottom of each run of the workflow _Push service_, as `polaris-push-ubuntu-24.04-x86_64` (a zip, kept for 90 days, for people who are signed in).

## 3. Settings

```sh
sudo install -d -m 755 /etc/polaris-push
sudo install -m 400 AuthKey_ABC123DEFG.p8 /etc/polaris-push/apns.p8 && rm AuthKey_ABC123DEFG.p8
sudo install -m 644 polaris-push.service /etc/systemd/system/
sudo nano /etc/polaris-push/polaris-push.toml
```

```toml
# The public keys of the computers that may send.
computers = ["<public key>"]
port = 47812
# Not the file above, which only root can read: systemd gives the service a copy here.
key_file = "/run/credentials/polaris-push.service/apns.p8"
key_id = "ABC123DEFG"
team_id = "DEF123GHIJ"
topic = "com.example.polaris"
```

Polaris has the computer's public key under **Settings → Connections → Notifications → Set up**: _Copy this computer's key_. ("Your devices" has to be on.)

## 4. Firewall

Allow **UDP 47812** from everywhere in the firewall of your server's provider, if it has one. If `ufw` is on:

```sh
sudo ufw allow 47812/udp
```

## 5. Start

```sh
sudo systemctl daemon-reload
sudo systemctl enable --now polaris-push
journalctl -u polaris-push
```

The log starts with `public key …, UDP port 47812`. The service makes the key at its first start and keeps it in `/var/lib/polaris-push`. If something is wrong with the settings there is one line about it instead, and the service stays off.

After a change to the settings: `sudo systemctl restart polaris-push`.

## 6. Polaris

Back under **Settings → Connections → Notifications → Set up**, type `relay.example.com:47812` and the service's public key. (A name that leads to a Cloudflare tunnel does not lead here, as tunnels carry no UDP: type the server's own address then, as in `203.0.113.7:47812`.) On the phone, turn notifications on in Polaris's settings and leave the app. Then press _Test_ on the computer: the phone shows it within seconds, and Polaris says so or what went wrong.

## 7. If nothing comes

Without Polaris and a phone, from another machine, in this folder, with the public key from the log:

```sh
cargo run --example notice -- /tmp/computer '<public key>' relay.example.com:47812
```

It says a public key of its own first, and that the service does not know it. Add that key to `computers`, restart the service and try again. It sends a notice for a phone that does not exist, so the log has to say `Done: 400 BadDeviceToken`: the way to Apple works, and Apple takes your key. Take the key out of `computers` again.

The log has a line for each notice, with Apple's answer and never a token or a key:

| Line                               | What it means                                                                        |
| ---------------------------------- | ------------------------------------------------------------------------------------ |
| `Done: 200`                        | Apple has it.                                                                        |
| `Done: 410 Unregistered`           | The app is gone from that phone. The computer forgets the phone's token.             |
| `Done: 400 BadDeviceToken`         | No such phone, or the notice is wrong about whether its app comes from Xcode.        |
| `Done: 400 DeviceTokenNotForTopic` | `topic` is not the bundle id of the app on the phone.                                |
| `Done: 403 InvalidProviderToken`   | `key_id`, `team_id` and the key do not belong together.                              |
| `Done: Apple was not reached: …`   | The server gets no answer from Apple at port 443.                                    |
| `Done: not sent, …`                | The computer sent 60 in a minute, which is the most.                                 |

No line: the port is closed, or the computer is not in `computers`.

## Update

Repeat step 2, then `sudo systemctl restart polaris-push`.

## Remove everything

```sh
sudo systemctl disable --now polaris-push
sudo rm /etc/systemd/system/polaris-push.service /usr/local/bin/polaris-push /var/lib/polaris-push
sudo rm -r /etc/polaris-push /var/lib/private/polaris-push
sudo systemctl daemon-reload
```

Delete the firewall rule (`sudo ufw delete allow 47812/udp`), and revoke the key on developer.apple.com.
