# Polaris

A native home for your coding agents on Linux, macOS and Windows. Polaris runs **Claude Code**, **Codex**, **Google Antigravity** and **OpenCode** side by side with your own subscriptions, in one fast window written in Rust: no Electron, no webview, no Node.

![Polaris home dashboard](docs/screenshots/home.webp)

Polaris is an open-source hard fork of [T3 Code](https://github.com/pingdotgg/t3code) by T3 Tools (MIT). `main` is the native app, in [`rust/`](./rust). The earlier TypeScript/Electron app is no longer part of this repository.

> [!IMPORTANT]
> **This native rewrite does not have all the features of the Electron app.** Missing here:
>
> - **Agents:** Claude Code, Codex, Antigravity, OpenCode, Grok Build, Cursor, Pi and configurable ACP agents. You pick an access level per thread, and where it says so the agent asks before a tool call; Pi and OpenCode 1.x cannot ask.
> - **Workspace:** docs with headings, lists, to-dos, quotes and code. No Excalidraw whiteboards.
> - **Coding tools:** terminals under the chat or beside it, web pages in a tab beside the chat (with a Chrome, Edge, Brave, Chromium or Vivaldi of yours; no recording), _Open in_ your editor (VS Code, Cursor, Zed, JetBrains and more), Git worktrees, a _Diff_ tab beside the chat (the branch, what is not committed, a turn or a commit), _Edit from here_ on a prompt (the files go back only in a thread's own worktree), manual checkpoint restore, and commit, push and pull beside the chat, with messages an agent writes if you like. Pull requests work on GitHub and on Forgejo servers ([setup](docs/forgejo.md)); Forgejo support is new and lightly tested.
> - **Remote:** SSH projects, with no git panel or attachments. No T3 Connect; instead, other devices of yours can be paired to follow and steer threads over your own network (off by default). The [app for iPhone and iPad](ios/README.md) is new, has to be built with Xcode, and has not run on a real device yet.
> - **Look and extras:** no gooey effects. SnapShots carry no app text.
>
> Some newer parts are lightly tested: SSH against a real second machine, a full Codex turn under isolation, the agent installers, the pull request actions that change GitHub, and approvals with the real Claude Code, Codex, Grok Build, Cursor and Antigravity (they ran against stand-in agents; OpenCode's ran with the real one).

## Screenshots

Captured from the native Rust app with synthetic demo data. Above is the **home dashboard**: Orbie's greeting, a new thread button for each project, recent threads, today's spend and remaining limits across Claude, Codex, Antigravity and OpenCode Go, and models used.

| Threads and project panel | Usage limits |
| :---: | :---: |
| [![Polaris chat thread with the project panel open](docs/screenshots/chat.webp)](docs/screenshots/chat.webp) | [![Polaris usage limits](docs/screenshots/limits.webp)](docs/screenshots/limits.webp) |
| **Threads and project panel.** Chat with changed-file cards and composer model, effort and access pickers, plus a project panel with agents, file tree, branch, context and live activity. | **Usage limits.** Claude, Codex, Antigravity and OpenCode Go windows with remaining percentages and reset times. |
| [![Polaris cost and tokens usage page](docs/screenshots/cost.webp)](docs/screenshots/cost.webp) | [![Polaris pull requests with inline diff](docs/screenshots/pull-requests.webp)](docs/screenshots/pull-requests.webp) |
| **Cost and tokens.** Totals, a daily chart and a per-model breakdown across providers, from the last 24 hours to a year. | **Pull requests.** Lists GitHub pull requests through your `gh` sign-in (or Forgejo ones through `fj`), with summary, comments, reviews, changed files and inline diff; review, comment, check out or merge from here. |
| [![Polaris scheduled tasks](docs/screenshots/tasks.webp)](docs/screenshots/tasks.webp) | [![Polaris appearance settings](docs/screenshots/appearance.webp)](docs/screenshots/appearance.webp) |
| **Scheduled tasks.** Prompts that run in a project at fixed times or intervals while Polaris is open. | **Appearance.** Calm mode, mascots, color scheme, themes, and your own font, picture or video in the background. |

More in the app: talking instead of typing (with a transcription server of your choice), pointing at a part of a web page to say what should change there, a composer beam in the colours of the reasoning level while the agent works (and a faint preview of it while you type), steering a running turn by sending a message while it works, a dev server or a long build that goes on after a turn of Claude Code's, Codex's, Grok's or OpenCode's, a key that opens the next thread waiting for you, a card that says what happened in a thread while you were gone, titles for new threads found by a small model, an archive, and Ctrl+Z for a thread settled by mistake, one review of what several threads changed, two threads side by side, a command palette (Ctrl+K) that also finds what was said in any thread and jumps there, Discord Rich Presence, several agents in one thread as tabs, a thread given to another agent that is told what was said, a project panel with branch, changed files and context, files found by name (Ctrl+P) and text in all of them (Ctrl+Shift+F), Mermaid diagrams drawn in replies, imports from the Electron Polaris, T3 Code or OpenCode, isolated projects, pull requests, SnapShots, Calm mode, your own themes and backgrounds, and your own font.

## Downloads

Every push to `main` updates the rolling [`rust-latest` release](https://github.com/polaris-gg/polaris/releases/tag/rust-latest), whose title and notes name the commit its files were built from and list what changed since the last numbered release ([`rust/packaging/release-notes.sh`](./rust/packaging/release-notes.sh)), and the _Rust_ workflow under [Actions](https://github.com/polaris-gg/polaris/actions/workflows/rust.yml); tagged `rust-v*` builds collect into a release there too (the first is [`rust-v0.1.0`](https://github.com/polaris-gg/polaris/releases/tag/rust-v0.1.0)).

| System                       | File                                               |
| ---------------------------- | -------------------------------------------------- |
| Linux, x86_64 and ARM64      | `.AppImage` (any distro), `.deb` or `.tar.gz`      |
| macOS 11 or later, universal | `.dmg` or `.zip` (Intel and Apple silicon)         |
| Windows, x64 and ARM64       | `-setup.exe` installer or `.zip` with `polaris.exe` |

On Linux, one line installs the latest build as `polaris` in `~/.local/bin`:

```sh
curl -fsSL https://polaris.sstarvfx.com/install.sh | sh
```

Pass `--deb`, `--appimage`, `--dir DIR`, `--version TAG` or `--uninstall` through `sh -s --` (for example `curl -fsSL https://polaris.sstarvfx.com/install.sh | sh -s -- --deb`). The script is [`rust/packaging/install.sh`](./rust/packaging/install.sh) and downloads from the `rust-latest` release.

**Polaris moved** from `staraepp/polaris` to `polaris-gg/polaris` on 28 December 2026, and GitHub does not forward the old address. A copy you installed before that looks for updates in the wrong place: download the newest one here once, and it finds them again. In a clone of your own, run `git remote set-url origin https://github.com/polaris-gg/polaris`.

The Linux builds need glibc 2.35 or later. Make the AppImage executable (`chmod +x`) and run it. Nothing is signed by Apple or Microsoft:

- **macOS:** drag **Polaris Rust** to Applications, then right-click it and choose **Open**. If macOS says it is damaged, run `xattr -dr com.apple.quarantine "/Applications/Polaris Rust.app"`.
- **Windows:** the `-setup.exe` installer puts Polaris in your user folder with Start Menu and desktop shortcuts (no admin prompt). SmartScreen shows "Windows protected your PC": click **More info**, then **Run anyway**.

What differs outside Linux: no isolation; no pasting images or files from the clipboard (drop or attach them); on macOS no Claude usage limits (Claude Code keeps that sign-in in the Keychain, which Polaris does not read); on Windows SnapShots capture the whole screen only, and installing OpenCode needs Node.js.

## Build it yourself (Linux)

Polaris builds from source into one binary, `polaris`. Checked on Arch (CachyOS) with Rust 1.99; Rust 1.95 or later works.

**1. Build tools and libraries**

| Distro          | Packages                                                                                                                                                   |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Arch / CachyOS  | `sudo pacman -S --needed rustup base-devel git curl fontconfig vulkan-icd-loader libxkbcommon wayland` then `rustup default stable`                        |
| Debian / Ubuntu | `sudo apt install build-essential git curl fontconfig libvulkan1 libxkbcommon0 libwayland-client0 pkg-config` and Rust from [rustup.rs](https://rustup.rs) |
| Fedora          | `sudo dnf install gcc git curl fontconfig vulkan-loader libxkbcommon wayland-devel pkgconf` and Rust from [rustup.rs](https://rustup.rs)                   |

The window is drawn with wgpu (Vulkan, falling back to software rendering) and runs on Wayland or X11. A working GPU driver is recommended.

**2. Build and install**

```sh
git clone https://github.com/polaris-gg/polaris
cd polaris/rust
cargo install --path polaris-app --locked   # writes ~/.cargo/bin/polaris
polaris                                     # or: polaris /path/to/repo
```

The first build takes a few minutes. Make sure `~/.cargo/bin` is on your `PATH`. To update, pull and run the same `cargo install` line again.

**3. App menu and taskbar (automatic)**

The first time you start `polaris`, it adds itself to your app menu (`~/.local/share/applications/polaris-rust.desktop`) with its icon, and the window carries the same app id (`polaris-rust`), so the launcher, the taskbar and the task manager show it as "Polaris" with its icon. No extra command is needed. After a move or update it rewrites the entry to point at the current binary. Set `POLARIS_NO_DESKTOP_ENTRY=1` to turn this off; builds run from a `target/` folder are skipped.

If typing `polaris` in a terminal starts a different app, run `type -a polaris`: another `polaris` earlier in your `PATH` wins. Use `~/.cargo/bin/polaris`, or open it from the menu entry.

**4. Agents**

Settings → Providers installs, updates and signs in to the agents, and shows what Polaris found. By hand:

- Claude Code: install [Claude Code](https://claude.com/claude-code), then `claude auth login`
- Codex: install the [Codex CLI](https://developers.openai.com/codex/cli), then `codex login`
- Antigravity: install the [Antigravity CLI](https://antigravity.google/docs/cli/install) (`agy`), then `agy login`
- OpenCode: install [OpenCode](https://opencode.ai), then `opencode auth login`

Optional extras (`git`, the xdg portal or `kdialog`/`zenity` for folder dialogs, `xdg-open`, the Discord app) are listed in [`rust/README.md`](./rust/README.md#install-on-linux), together with where data lives and how to uninstall.

## Run from a checkout

```sh
cd rust
cargo run -p polaris-app --release
cargo test
```

## Security and privacy

- State is one file, `~/.polaris/rust-state.json` (override with `POLARIS_HOME`), readable only by you.
- Polaris itself goes online for: your Claude and OpenCode Go usage limits (token over stdin, never on a command line), a public model price list, GitHub through your `gh` sign-in, the server of an organization whose repositories you clone, the SSH hosts you add, and an agent installer or updater when you ask for it. Your agents talk to their own providers.
- Prompts go to the agent over stdin or a protocol, except OpenCode 1.x, which takes them as an argument.
- **Your devices** (Settings → Connections) is off by default. Switched on, Polaris listens on one UDP port, 47811. Only devices you allowed get in, each by a key of its own; connections are encrypted from end to end and go directly from device to device, or through a [relay](relay/README.md) on a server of your own if you set one up, which cannot read them. A device with _Reply and approve_ can approve commands that then run on this computer. Notifications on a phone go through a [small service](relay/push/README.md) on a server of your own and through Apple: they say that an agent is done or needs you, and never name a thread or project.
- Links in agent output open only if they are `http`, `https` or `mailto`.
- Cloning refuses option-like input and blocks command-running git transports.
- Discord Rich Presence talks only to the Discord app on your computer, but anyone who can see your profile sees the card. It shows the model; project and thread names stay off it until you turn them on (Settings → Integrations).
- The access picker matters: _Full access_ runs the agent without permission prompts. Isolation (off unless you turn it on) limits what an agent can see; its limits are in [`rust/README.md`](./rust/README.md).

Found a vulnerability? Please open a private security advisory on GitHub rather than a public issue.

## Repository map

| Path                | What lives there                                  |
| ------------------- | ------------------------------------------------- |
| `rust/polaris-app`  | The native UI (Iced 0.14)                         |
| `rust/polaris-core` | No UI: state, agents, sandbox, usage and the rest |
| `rust/polaris-link` | Connections to your other devices                  |
| `ios`               | The app for iPhone and iPad (SwiftUI)             |
| `relay`             | A relay and notifications, on a server of yours   |
| `docs/screenshots`  | Screenshots                                       |
| `AGENTS.md`         | How to work on this repository                    |

## Credits

- **[T3 Code](https://github.com/pingdotgg/t3code)** by T3 Tools Inc. (MIT): the project Polaris is forked from.
- **Polaris for Electron** by staraepp: the fork of T3 Code this app rewrites in Rust.
- **[arcthurr](https://github.com/arcthurr)**: started the Rust rewrite.
- **[Iced](https://github.com/iced-rs/iced)** (MIT): the Rust GUI toolkit.
- **[Claude Code](https://claude.com/claude-code)** by Anthropic and **[Codex](https://github.com/openai/codex)** by OpenAI: the agents Polaris drives.
- **bot-avatars** by Jakub Antalik (MIT): Orbie and the project bots.
- **[claude-rpc](https://github.com/rar-file/claude-rpc)** (MIT): the idea and the Discord application behind Rich Presence.
- **[Lucide](https://lucide.dev)** (ISC): icons.
- **[@pierre/trees](https://www.npmjs.com/package/@pierre/trees)** (Apache-2.0): the icons of files. See [`NOTICE.md`](./rust/polaris-app/assets/files/NOTICE.md).
- **[merman](https://github.com/Latias94/merman)** (MIT or Apache-2.0): draws the Mermaid diagrams.
- **[alacritty_terminal](https://github.com/alacritty/alacritty)** (Apache-2.0): keeps the screens of the terminals.
- **border-beam** (MIT): the origin of the composer beam. See [`border-beam-NOTICE.md`](./rust/polaris-app/assets/border-beam-NOTICE.md).
- **voice-glow** (MIT): the look of the light in the composer while you talk. See [`voice-glow-NOTICE.md`](./rust/polaris-app/assets/voice-glow-NOTICE.md).

## Contributing

Polaris is a personal project shared in the open. Issues and small pull requests are welcome; read [AGENTS.md](./AGENTS.md) first. For bugs in T3 Code itself, go to [upstream](https://github.com/pingdotgg/t3code).

## License

[MIT](./LICENSE). Copyright T3 Tools Inc. for T3 Code, and staraepp for the Polaris changes. Third-party notices for bundled code are kept next to that code.
