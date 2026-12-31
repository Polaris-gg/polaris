# Privacy and security

- State is one file, `~/.polaris/rust-state.json` (override with `POLARIS_HOME`), readable only by you.
- Polaris itself goes online for: your Claude and OpenCode Go usage limits (token over stdin, never on a command line), a public model price list, GitHub's list of Polaris releases (a minute after the start and every twelve hours, in copies that came from there; **Settings → Updates** switches it off), GitHub through your `gh` sign-in, the server of an organization whose repositories you clone, the SSH hosts you add, and an agent installer or updater when you ask for it. Your agents talk to their own providers.
- Prompts go to the agent over stdin or a protocol, except OpenCode 1.x, which takes them as an argument.
- **Your devices** (Settings → Connections) is off by default. Switched on, Polaris listens on one UDP port, 47811. Only devices you allowed get in, each by a key of its own; connections are encrypted from end to end and go directly from device to device, or through a [relay](../relay/README.md) on a server of your own if you set one up, which cannot read them. A device with _Reply and approve_ can approve commands that then run on this computer. Notifications on a phone go through a [small service](../relay/push/README.md) on a server of your own and through Apple: they say that an agent is done or needs you, and never name a thread or project.
- Links in agent output open only if they are `http`, `https` or `mailto`.
- Cloning refuses option-like input and blocks command-running git transports.
- Discord Rich Presence talks only to the Discord app on your computer, but anyone who can see your profile sees the card. It shows the model; project and thread names stay off it until you turn them on (Settings → Integrations).
- The access picker matters: _Full access_ runs the agent without permission prompts. Isolation (off unless you turn it on) limits what an agent can see; its limits are in [`rust/README.md`](../rust/README.md).

Found a vulnerability? Please open a private security advisory on GitHub rather than a public issue.
