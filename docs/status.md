# What is new, and what is missing

Polaris used to be an Electron app. This Rust version has nearly all of it by now, and some things the old one never had.

**Not there yet**

- T3 Connect. To use Polaris from another device of yours there is [Polaris Link](../rust/README.md#polaris-link-your-devices), over your own network or a relay of your own. It is off until you turn it on.
- Whiteboards. They were left out on purpose.
- Text from the app in SnapShots.
- Forges other than GitHub, Forgejo and Gitea.
- Changing the looks of a web page's elements by hand. You can point at them and tell an agent.
- Projects over SSH have no Git panel and no attachments.

**New, and only lightly tested**

- Updates inside the app. Version 0.2.0 is the first one that can do it.
- Approvals, plans and questions of Claude Code, Codex, Grok Build, Cursor and Antigravity. They were tried with stand-in agents; OpenCode's with the real one.
- Pull requests that are merged or changed from Polaris, and [Forgejo servers](forgejo.md).
- SSH against a real second computer, a full Codex turn under isolation, and the installers of the agents.
- The [app for iPhone and iPad](../ios/README.md). You build it with Xcode, and it has not run on a real device yet.
- Voice input with a real microphone.
- The newest parts on macOS and Linux. They were tried on Windows, and only built and tested automatically for the others.

Something is off? [Tell us](https://github.com/polaris-gg/polaris/issues).
