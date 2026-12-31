# Polaris

**One home for all your coding agents.** Run Claude Code, Codex, OpenCode, Cursor, Grok, Antigravity and Pi side by side, with the subscriptions you already have. Polaris is a real native app for Windows, macOS and Linux, written in Rust. No Electron, no browser inside.

![The Polaris dashboard: recent threads, today's spending and what is left of your limits](docs/screenshots/home.webp)

## Get Polaris

| System | Download |
| --- | --- |
| **Windows** | [Installer](https://github.com/polaris-gg/polaris/releases/latest/download/Polaris-windows-x86_64-setup.exe) · [Installer for ARM](https://github.com/polaris-gg/polaris/releases/latest/download/Polaris-windows-aarch64-setup.exe) |
| **macOS 11 or later** | [Disk image](https://github.com/polaris-gg/polaris/releases/latest/download/Polaris-macos-universal.dmg) for Intel and Apple silicon, or the line below |
| **Linux** | [AppImage](https://github.com/polaris-gg/polaris/releases/latest/download/Polaris-linux-x86_64.AppImage) · [`.deb`](https://github.com/polaris-gg/polaris/releases/latest/download/Polaris-linux-x86_64.deb) · or the line below |

On macOS and Linux, one line in a terminal installs Polaris. Run it again to update:

```sh
curl -fsSL https://raw.githubusercontent.com/polaris-gg/polaris/main/rust/packaging/install.sh | sh
```

There is more on the [release page](https://github.com/polaris-gg/polaris/releases/latest): `.deb`, `.zip`, Linux on ARM, checksums. If you like living on the edge, take the [newest build of `main`](https://github.com/polaris-gg/polaris/releases/tag/rust-latest).

Polaris is not signed by Microsoft or Apple, so your system warns you once. On Windows click **More info**, then **Run anyway**. On macOS take the line above, and nothing asks; an app from the disk image is let in under **System Settings → Privacy & Security → Open Anyway**. Stuck? See [Installing Polaris](docs/install.md).

Then open **Settings → Providers**. Polaris finds the agents you have, installs the ones you want and signs you in. From then on it keeps itself up to date, if you let it: **Settings → Updates**.

## What you can do with it

| | |
| :---: | :---: |
| ![A thread with its changes beside it](docs/screenshots/chat.webp) | ![Pointing at a part of a web page](docs/screenshots/web-page.webp) |
| **Chat with any agent.** Its changes, files, terminal and web pages open right beside the thread. | **Point at what is wrong.** Click a part of your page, say what should change, and send it. |
| ![A pull request with its changes](docs/screenshots/pull-requests.webp) | ![A document in the workspace](docs/screenshots/docs.webp) |
| **Get it merged.** Commit, push, open and review pull requests on GitHub, Forgejo or Gitea. | **Write things down.** Plans, notes and to-dos live next to your threads. |
| ![Limits of each provider](docs/screenshots/limits.webp) | ![Themes, fonts and backgrounds](docs/screenshots/appearance.webp) |
| **Know what is left.** Limits, tokens and spending of every provider in one place. | **Make it yours.** Themes, fonts, a picture or video behind it all, or Calm mode for some peace. |

And a few things you will not want to miss:

- **Nothing waits unseen.** Polaris tells you when an agent is done or needs you. `Ctrl+Shift+R` jumps to the next one, and a card says what happened while you were gone.
- **Change your mind.** Steer an agent while it works, go back to an earlier message, fork a thread, or hand it to another agent.
- **Find anything.** `Ctrl+K` searches threads, actions and everything that was ever said.
- **Keep order.** Pin, snooze and settle threads, or put two side by side. Agents can work in Git worktrees of their own, so they stay out of each other's way.
- **Talk instead of typing**, run prompts on a schedule, work on another computer over SSH, or follow along from your [iPhone or iPad](ios/README.md) (new, and you build that app yourself for now).

Coming from T3 Code or the older Electron version of Polaris? **Settings → Storage** brings your projects and threads over.

## Good to know

- **Your agents, your accounts.** They run on your computer with their own sign-in. There is no Polaris account and no tracking. [What Polaris stores and when it goes online](docs/privacy.md)
- **New threads start with _Full access_,** so the agent works without asking. Pick another level below the message field if you want to say yes first.
- **It is young.** Some parts are new and only lightly tested. [What is new, and what is missing](docs/status.md)

## Build it yourself

With [Rust](https://rustup.rs) 1.95 or later:

```sh
git clone https://github.com/polaris-gg/polaris
cd polaris/rust
cargo run -p polaris-app --release
```

Linux needs [a few packages](docs/install.md#build-it-yourself-linux) first. How everything works inside is in [`rust/README.md`](rust/README.md).

## Thanks

Polaris began as a fork of [T3 Code](https://github.com/pingdotgg/t3code) by T3 Tools. [staraepp](https://github.com/staraepp) made Polaris out of it, [arcthurr](https://github.com/arcthurr) started this Rust rewrite, and it stands on the work of [many others](docs/credits.md).

Ideas, bugs and small pull requests are welcome. Have a look at [AGENTS.md](AGENTS.md) first.

[MIT license](LICENSE). Copyright T3 Tools Inc. for T3 Code, and staraepp for the Polaris changes.
