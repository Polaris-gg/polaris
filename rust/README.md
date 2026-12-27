# Polaris (Rust, native)

A native rewrite of Polaris in Rust, with no webview and no Node. The earlier TypeScript/Electron app is the reference for behavior and looks; `apps/...` paths below refer to that codebase. What the native app lacks is listed in the [main README](../README.md) and under _Not ported yet_. Screenshots of the current app are in the [main README](../README.md#screenshots).

## Install on Linux

Polaris builds from source into one binary, `polaris`, and needs no Node or webview. Checked on Arch (CachyOS) with Rust 1.99; any Rust new enough for edition 2024 (1.85 or later) works.

**Install a release (no build tools needed)**

```sh
curl -fsSL https://polaris.sstarvfx.com/install.sh | sh
```

That downloads the newest `main` build (the rolling `rust-latest` release) and puts `polaris` in `~/.local/bin`. `sh -s -- --help` lists `--deb`, `--appimage`, `--dir DIR`, `--version TAG` and `--uninstall`; `POLARIS_DOWNLOAD_BASE` points it at a mirror. The script is [`packaging/install.sh`](./packaging/install.sh), served at that URL on the Polaris server; it only downloads from GitHub releases otherwise.

**Or build from source**

**1. Build tools and libraries**

| Distro          | Packages                                                                                                                                                   |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Arch / CachyOS  | `sudo pacman -S --needed rustup base-devel git curl fontconfig vulkan-icd-loader libxkbcommon wayland` then `rustup default stable`                        |
| Debian / Ubuntu | `sudo apt install build-essential git curl fontconfig libvulkan1 libxkbcommon0 libwayland-client0 pkg-config` and Rust from [rustup.rs](https://rustup.rs) |
| Fedora          | `sudo dnf install gcc git curl fontconfig vulkan-loader libxkbcommon wayland-devel pkgconf` and Rust from [rustup.rs](https://rustup.rs)                   |

On aarch64 or without building yourself, use the release install above or download the files from the `rust-latest` release.

The window is drawn with wgpu (Vulkan, falling back to software rendering). It runs on Wayland when available, else X11, and files can be dragged onto the window either way; set `POLARIS_X11=1` to force X11 on a Wayland session. A working GPU driver is recommended.

**2. Build and install**

```sh
git clone https://github.com/staraepp/polaris && cd polaris/rust
cargo install --path polaris-app --locked                  # writes ~/.cargo/bin/polaris
polaris                                                    # or: polaris /path/to/repo
```

The first build takes a few minutes. Make sure `~/.cargo/bin` is on your `PATH`. To update, pull and run the same `cargo install` line again. To install somewhere else, add `--root ~/.local` (the binary goes to `~/.local/bin`).

**3. App menu and taskbar (automatic)**

The first start of `polaris` writes `~/.local/share/applications/polaris-rust.desktop` and the icon `~/.local/share/icons/hicolor/256x256/apps/polaris-rust.png`, and the window uses the app id `polaris-rust`, so the launcher, taskbar and task manager show "Polaris Rust" with its icon. It follows the binary when you move or update it (also with `--root`). `POLARIS_NO_DESKTOP_ENTRY=1` turns it off; builds run from a `target/` folder are skipped. If typing `polaris` starts a different app, run `type -a polaris`: another `polaris` earlier in your `PATH` wins.

**4. Tools Polaris calls (install the ones you need)**

| Tool                                                                          | For                                                                        |
| ----------------------------------------------------------------------------- | -------------------------------------------------------------------------- |
| `claude` ([Claude Code](https://claude.com/claude-code)), `codex`, `opencode` | the agents themselves; Settings → Providers installs, updates and signs in |
| `git`                                                                         | branch and changes in the project panel, cloning projects                  |
| `curl`                                                                        | usage limits and the model price list                                      |
| `agy` ([Antigravity CLI](https://antigravity.google/docs/cli/install))        | the Antigravity agent, its models and its usage                            |
| `opencode`                                                                    | its usage in Tools → Usage                                                 |
| `fc-list` (fontconfig)                                                        | the installed-font picker in Settings → Appearance                         |
| xdg portal (`xdg-desktop-portal`), else `kdialog` or `zenity`               | "Choose folder", font, theme and background dialogs                        |
| `gio` (GLib), else `xdg-open`                                                 | opening folders, files and links                                           |
| `bwrap` (bubblewrap)                                                          | isolated projects                                                          |
| `gh` (GitHub CLI), signed in                                                  | pull requests (listing and creating)                                       |
| `fj` (Forgejo CLI), signed in                                                 | pull requests on a Forgejo server ([docs/forgejo.md](../docs/forgejo.md))  |
| `wl-clipboard` (`wl-paste`) or `xclip`                                       | pasting into text fields and the composer                                  |
| `grim` and `slurp`, `spectacle` or `gnome-screenshot`                         | SnapShots                                                                  |
| `ssh`                                                                         | projects on other machines                                                 |
| Discord desktop app                                                           | the Rich Presence card; Polaris connects to it by itself when it runs      |

**Where things live:** state is `~/.polaris/rust-state.json`; uploaded fonts, the background picture, waiting SnapShots and the cached price list are next to it (override with `POLARIS_HOME`). One window runs for each such folder, as two would save over each other's work (`polaris-core/src/instance.rs`, which locks `polaris.lock` there): starting Polaris again brings that window to the front, and `polaris /path/to/repo` opens the folder in it. Importing from other apps is described below.

**Uninstall:** `cargo uninstall polaris-app`, then remove `~/.local/share/applications/polaris-rust.desktop`, `~/.local/share/icons/hicolor/256x256/apps/polaris-rust.png` and, if you want your data gone too, `~/.polaris/rust-state.json` and `~/.polaris/fonts/`.

## macOS and Windows

`polaris-core/src/platform.rs` holds what differs: home folder, finding programs (`.exe`, `.cmd`), opening links, file dialogs (`osascript`, PowerShell), font list and time zone. Discord uses a named pipe on Windows. Agent setup uses each maker's PowerShell installer on Windows (OpenCode: `npm`). SnapShots use `screencapture` on macOS and PowerShell on Windows (whole screen). Isolation (bubblewrap), the app-menu entry and clipboard attachments are Linux only. Packaging is in `packaging/`: `linux.sh` builds the `.AppImage` (with `appimagetool`, downloaded at a pinned version and checked by SHA-256), `.deb` and `.tar.gz`; `macos.sh` the universal `.dmg` and `.zip`; `windows.iss` the Inno Setup `-setup.exe`; and `install.sh` is the Linux one-line installer shown above. CI builds Linux (x86_64, ARM64), a universal macOS app and Windows (x64, ARM64), refreshes the rolling `rust-latest` release on every push to `main`, and a `rust-v*` tag collects them into a draft release. Sections below describe Linux unless they say otherwise.

## Run from a checkout

```sh
cd rust
cargo run -p polaris-app --release            # or: ... -- /path/to/repo to open a folder
POLARIS_THEME=light cargo run -p polaris-app  # dark is the default
cargo test
cargo run -p polaris-core --example turn -- claude /path/to/repo 1 "your prompt"   # drive a provider without the UI
```

State is one JSON file, `$POLARIS_HOME/rust-state.json` (default `~/.polaris`).

## Layout

- `polaris-core`: no UI. `model`/`store` (projects, threads, messages), `provider/{claude,codex,opencode}` (drivers → `AgentEvent`), `sandbox` (bubblewrap), `remote` (ssh), `history` (usage), `pulls`, `schedule`, `snapshot`, `themes`.
- `polaris-app`: Iced 0.14 UI. `theme.rs` holds the design tokens copied from `apps/web/src/index.css` (oklch converted at startup), `app.rs` state and updates, `view.rs` drawing.

## Providers

- **Claude Code**: `claude -p --output-format stream-json --include-partial-messages`, prompt over stdin, one process per turn, continued with `--resume <session>`. The model list is read from the catalog Claude Code caches in `~/.claude/cache/model-catalog/*-cc.json` (or under `CLAUDE_CONFIG_DIR`), read-only, when the CLI is found: every model it lists except disabled ones, the newest version first. Without that file the built-in `catalog::MODELS` is used.
- **Codex**: `codex app-server` (JSON-RPC over stdio): `initialize` → `thread/start` or `thread/resume` → `turn/start`. Written from the generated schema in `packages/effect-codex-app-server`; started against a real Codex inside isolation, but **a complete turn is not yet confirmed** (the test account was out of usage). Approvals are off (`approvalPolicy: never`). The model list is asked from the signed-in account's app-server (`model/list`, hidden models left out) at startup, not built in, and each model's offered reasoning levels come from the same reply.
- **Antigravity**: `agy acp`, the CLI's own Agent Client Protocol server (`provider/acp.rs`, a generic ACP client, and `provider/antigravity.rs`): `initialize` → `authenticate` (`oauth-personal`, the `agy login` sign-in; no browser flow here) → `session/new` or `session/resume` → model → `session/prompt`, with `session/update` turned into the same events as the other agents. No runtime is downloaded: it uses the `agy` you installed. Models come from `agy models` (asked once per run, when the model picker opens); each carries its effort in its id (`…-high`), so an effort you pick in the composer moves the model to that variant when the account has it. Polaris has no approval dialog, so a permission request is answered from the thread's access level: Full and Auto allow, Auto-accept edits allows edits only, Supervised refuses, and an agent question is cancelled. Not done: ACP `terminal` and file-system methods (not offered to the agent), and reading Antigravity's own approval prompts. Its Cost and Tokens come from its conversation databases (`agy_usage.rs`, after the Electron server's `antigravityUsageReader.ts`; copies are read, never the live files); limits come from `agy usage --json`. Isolated runs mount `~/.gemini`, with what configures it read-only.
- **OpenCode**: the OpenCode tab always lists OpenCode's own models (`opencode/…`: Big Pickle and the free ones, `catalog::OPENCODE_MODELS`; locked until the CLI is found); a thread with no pick runs without `--model`, so OpenCode uses what it has chosen, and a pick is passed as `--model` for that thread. Polaris finds the CLI itself (`PATH`, `~/.opencode/bin`, ...), runs `opencode models` at startup, in Settings → Providers and each time the model picker opens, and adds the result, except `anthropic/` and `openai/` models, which belong to Claude Code and Codex. Reasoning effort uses each model’s reported variants and maps to `--variant` (1.x) or `model#variant` (2.x, which also gets `--standalone`); the Access picker maps to OpenCode's `permission` config (`OPENCODE_CONFIG_CONTENT`: Supervised denies edits and commands, Auto-accept edits allows edits only, Auto and Full allow both). Model pickers lock every model whose CLI is not on PATH. Turns run `opencode run --format json [--session id] [--model provider/model] [--variant v] -- <prompt>`, one JSON event per stdout line (`text`, `reasoning`, `tool_use`, `step_finish`, `error`); the session id comes from `sessionID`. **Stop** sends the turn SIGTERM (to `opencode` itself, past bubblewrap when isolated) and kills it only if it is still running 5 seconds later (`platform::terminate`): OpenCode 2.x resumes every session still marked as running when its server next starts, so a killed turn would otherwise run again after a restart. Checked with real turns on OpenCode 2.4.5; the stop with 2.6.4.

## Projects folder

New and cloned projects go in Polaris's own folder, `~/Documents/Polaris` (or `~/Polaris`; Settings → General → **Projects folder**, `Settings.projects_in`; unset picks Documents when there is one), each as `<name>-#<n>` with the smallest free number (`clone::projects_root`, `clone::numbered_dest`), so two projects with one name never share a folder. Add project always opens on that folder and shows the folder the project will get; _Change…_ picks another parent for that one project. _Open a folder_ adds a folder where it is.

**Import active projects** (same card) moves the projects that have a thread not settled (not snoozed away either) into the projects folder as `<name>-#<n>`, after a confirmation that names them (`App::import_candidates`, `Store::move_project_into`). It is a rename, so nothing is copied; a folder on another drive is left where it is and the notice says so. Projects inside a moved folder and worktrees in it follow; a project with an agent at work is skipped. Settled, hidden and remote projects stay where they are. Claude Code files its sessions by folder, so a Claude thread in a moved project may not resume its old session.

## Project menu (right-click a project)

New thread, Duplicate in a new thread, Rename, Isolate (or turn isolation off), Copy path, Open folder, Create pull request (see below), Hide/Show, Delete. Hidden projects keep their threads and sit under "Hidden" in the sidebar. Delete removes the project and its threads from Polaris only; it never touches files on disk.

**Duplicate in a new thread** copies the project folder, everything in it including its git history, to the projects folder as the next `<name>-#<n>` (`polaris-#1` → `polaris-#2`; `clone::duplicate`), adds the copy as a project with the original's isolation and opens a new thread in it. On Linux the copy is `cp -a --reflink=auto`, so on Btrfs or XFS even a large folder copies at once; elsewhere it goes file by file. A copy that fails half-way is removed.

## Wiping Polaris's data

Settings → Storage → **Wipe Polaris data** (`Store::wipe`), after a confirmation, then Polaris restarts. _Keep projects_ (the default) removes the settings, themes, fonts, docs, scheduled tasks, usage history, SnapShots and caches and keeps the projects and their threads with their attachments and worktrees; _Everything_ removes those too, and git forgets the removed worktrees (`git worktree prune`). Only what Polaris itself keeps in its data folder is removed, by name; project folders on disk are never touched. Refused while an agent works.

## Agent setup

Settings → Providers (`polaris-core/src/setup.rs`) shows each CLI's version and sign-in state from its own status command, never an address or key. **Install** shows the maker's installer command (`claude.ai/install.sh`, `chatgpt.com/codex/install.sh`, `opencode.ai/install`) and runs it only after a second click, with the output on the card and a ten-minute limit. **Update** runs the CLI's own updater. **Sign in** opens a terminal. CLIs are found on `PATH` and in the usual per-user folders, including nvm, fnm, Volta, pnpm, asdf and mise; the program's folder is added to the agent's `PATH`.

## Isolation

Off unless you turn it on: per project (the composer's button, the project menu or Settings) or for new projects (Settings → General). An isolated turn runs in bubblewrap (`polaris-core/src/sandbox.rs`): a read-only system, an empty home, a private `/tmp` and the project folder (read-only too under Supervised access, unless the agent asks first: see _Approvals_). The network stays on, and the agents' own data (`~/.claude`, `~/.codex`, `~/.gemini` and so on) stays writable so login and history work. Your home folder, or one around it, cannot be isolated: the agent could still change everything in it. Inside the sandbox Codex runs without its own sandbox, which cannot nest.

What an isolated agent writes should not make anything run outside the sandbox:

- **In the agents' data**, the files known to make a CLI run something are read-only: its program, settings, hooks, plugins, skills, commands and agents, and the scripts its settings name. Polaris creates missing ones empty so they can be locked. A turn does not start when one of them is a link (into a dotfiles folder, say), which the sandbox cannot protect. Left out are the sockets and passwords of background services, the shell setup of other sessions, and the copies of other projects that some CLIs keep (worktrees, snapshots). `~/.claude.json`, which also holds MCP servers, is a copy, and changes to it are dropped.
- **In the project**, the settings and hooks of its git repository are read-only. Polaris's own git (status, checkpoints, worktrees, commits) runs in a sandbox too, because a repository can name commands for git to run; commit hooks and signing then have neither your home folder nor the network. Those commands can also change what git says, so files that it lists are read and removed in the sandbox as well (outside, only their lines are counted). Push and fetch need your sign-ins, so they run outside, in a repository of Polaris's own that has nothing of the project's but its commits and files (`git::Relay`, in `~/.polaris/relay` while it is needed): git goes by your own settings there, not by the project's, and runs no hooks. A push goes only to the repository that the dialog shows, and only with files that the sandbox has too: they are copied there first, which takes a while for a very large repository. `gh` does not start in the project either: it gets the addresses of the remotes and what `gh repo set-default` picked, and no other setting of the project. Use a terminal for Git LFS and, when the project is a folder of a larger repository, to switch to a branch that changes files outside it.

Limits: the agent reaches the internet and servers on this computer, and can read the sign-ins in the agents' data. Only files we know of are locked: not a list of allowed commands that a CLI rewrites itself (`~/.cursor/cli-config.json`), nor a new `~/.gemini/.env`. Two CLIs can also take commands from their sign-ins and sessions, which stay writable: Pi from a key that starts with `!` (`~/.pi/agent/auth.json`, read-only unless it has an OAuth sign-in that Pi renews), OpenCode from the settings that a server named in its database sends. A locked settings file is open for the rest of the turn once a program outside saves it. And what the agent leaves in the project runs with your rights when you use it outside: scripts, builds, git in a terminal, your own settings where they are links into it (a dotfiles project), or any agent after you turn isolation off. It can also make git hang, and Polaris with it. Git does not work in an isolated project whose repository is elsewhere (`--separate-git-dir`, a link) or lacks files it would get from another (`--shared`, `--filter`), and the agent has none in a worktree.

## Several agents in one thread

**Add agent** in a chat's header (or _Add to this thread_ in the panel's Agents section) adds another agent, any installed CLI, to the thread on screen. Each agent keeps its own session, model, reasoning level, draft and turns (it is a thread of its own whose `lead` field, in the state file, names the thread it joined; `polaris-app/src/crew.rs`). The chat shows them as tabs over the timeline, each in its own colour (the theme's primary, then its hue turned by the golden angle, `theme::lane`), with a spinner while it works; the composer names the agent it sends to, and the **×** on an added agent's tab removes that agent. The sidebar, palette and dashboard list the thread once, with the number of agents and their marks; it moves up and comes back to the inbox when any of its agents works, and opens on the tab seen last. Deleting the thread deletes its agents. The briefing below always includes the thread's other agents, however long ago they worked.

## Project panel

The panel-right button in a chat's header shows or hides a tall panel beside the chat (`polaris-app/src/panel.rs`).

- **Top**: the project's bot, name and path (`~` for the home folder), chips for the branch (with commits ahead ↑ and behind ↓ its upstream, from the last fetch; nothing is fetched), Computer, Remote, Isolated and Hidden, **Open folder** (the system's file manager: `gio open`, then the `org.freedesktop.FileManager1` D-Bus service, then `xdg-open`; `xdg-open` outside a desktop it knows, such as Hyprland, misreads a quoted `Exec=` line and hands folders to the web browser; a failure is shown) and **Copy path** (says "Copied"), **Pull request** (see [Pull requests](#pull-requests); local projects only), and three tiles: **Agents** (how many, how many work), **Changes** (files, lines added and removed) and **Context** (how full); a tile opens its section. The buttons beside the name fold or unfold every section and read everything again.

Each section below folds, with a badge for what is going on (agents working, changed files, context, live steps):

- **Agents**: this thread's agents (each in its tab colour) and, under _Elsewhere in this project_, the other threads working now or in the last two hours, with what each is doing; a click switches to it. _Add to this thread_ adds an agent (see above). With _Tell each agent what the others are doing_ on (default), each prompt starts with a short briefing (`polaris-core/src/team.rs`): who else works in the folder, what they were asked, which files they changed, and to leave their work alone (no reverting, no discarding git commands). When agents ran at the same time, a turn's changed-files card keeps only the files its own tool calls named.
- **Files**: _Find a file_ searches the whole folder by name (`files::search`: skips `.git`, `node_modules`, `target` and other build folders, stops after 60 000 entries); a found file opens, a found folder opens in the tree. The tree lists folders first, `.git` left out, with guides for depth, and is read in the background and again after each turn; one button closes every open folder. A click opens a file with its default program; launchers, scripts and executables open their folder instead, so nothing runs by accident.
- **Git**: the branch, with a list of local branches to switch to (`git switch`; refused while an agent works in the project, and git's own message is shown when it refuses), uncommitted changes (a click shows the whole diff) with each changed file and its lines (a click shows that file's diff), and the last 8 commits, _Show all_ for 25 (a click shows the commit).
- **Context**: context usage, with a bar when the window size is known (Claude Code reports usage on each message and OpenCode, including Go, reports token counts after each step or reply), the model, the reasoning level it runs with, whether the session continues, and tiles for messages, tool calls, files changed and attachments, and a button for a new chat with fresh context. Local OpenCode 2.x sessions also show the model window from the CLI catalog and the session’s prompt cache hit rate, calculated as cached reads divided by all prompt tokens.
- **Activity**: every command and tool call of the thread, newest first, updated live, with how many are done, failed and running; running, done or failed per step; _Failed only_ hides the rest; a click shows its output.

A narrow chat (the panel open on a small window) shows the composer's access and effort as icons only.

## Updates

Settings → Updates (`polaris-core/src/update.rs`) checks GitHub (`https://github.com/staraepp/polaris.git`) when you press _Check for updates_: a private clone in `<home>/source` (no file history) is fetched and compared with the commit this build came from (`polaris-core/build.rs` records it as `POLARIS_COMMIT`). _Update_ asks first, then resets that clone to `origin/main`, builds it with your `cargo` (output on the card, up to 40 minutes), and moves the new `polaris` over the running one (Windows moves the old one aside first). _Restart now_ saves, starts the new program with the same arguments and quits; it waits while an agent works. The AppImage and the macOS app are not replaced: download those again.

## Pull requests

**Tools → Pull requests** lists GitHub pull requests of your projects through your `gh` sign-in (`polaris-core/src/pulls.rs`): details, diff, comment, approve, merge, close, reopen, check out (refused with uncommitted changes). Actions that change GitHub ask first. _Review in a thread_ fills the composer and does not send.

**Forgejo** (and Gitea): a project whose `origin` is on a server the Forgejo CLI (`fj`) is signed in to lists, reads and acts on that server's pull requests the same way, through its REST API (`/api/v1`) with `curl` (`polaris-core/src/forgejo.rs`). Polaris reads the token `fj auth login` saved (`~/.local/share/forgejo-cli/keys.json`, `platform::fj_keys_path`) and never writes that file; when the server refuses an expired sign-in, it runs `fj -H host whoami` once so `fj` refreshes it, then retries. The token goes to curl in a config on stdin, never on the command line, and only over HTTPS. Merge uses a merge commit; approve posts an `APPROVED` review; check out fetches `refs/pull/N/head` into the pull request's branch (made when new, else moved forward only). New pull requests push the branch and open it with `POST repos/owner/name/pulls`; when git has no working HTTPS sign-in for the server, the push (and the check out's fetch) is tried again with `fj`'s token, handed to a one-off credential helper through the environment (`forgejo::git_sign_in`); a draft gets a `WIP:` title. Forks are not made for you on Forgejo: when you cannot push to the repository the dialog says so. Commit names and emails are not filled in from the account. Setup: [docs/forgejo.md](../docs/forgejo.md).

**New pull request** (**Pull request** beside _Open folder_ and _Copy path_ at the top of the project panel, or _Create pull request_ in a project's menu; `polaris-app/src/new_pull.rs`, `pulls::outline` and `pulls::create`) opens a dialog for a project on this computer. The dialog belongs to one project; the picker at its top (_project / folder_) offers only git repositories: the project folder when it is one, and the repositories in the folders under it (up to three levels down, skipping hidden, build and dependency folders; `pulls::repos_in`). The project folder comes first unless it has no remote and others were found (a `git init` folder the real checkouts were cloned into). Choosing another starts the form over from that one. It reads, with git only and nothing fetched, the branch, the remote's default branch as the base (any branch on the remote can be picked), the commits the base lacks with the files they change, and the uncommitted changes. **Repository** names the GitHub repository the pull request goes to, linked to its page: by default the one the folder was cloned from (its `origin`, `Outline::origin_repo`). _Change_ takes `owner/name` or a github.com address (`pulls::parse_repo_input`). Each pick is checked through `gh api` before _Create_ is allowed (`pulls::check_repo`): it must exist and be visible to your sign-in, be neither archived nor empty, be in the same fork network as the repository your branch is pushed to, and have the commit your branch starts from (so it holds this project's history); the reason is shown when one fails. Its branches then fill the base list, its default branch first. When your GitHub account may not push to the repository the branch goes to (someone else's project), the dialog says so and the branch goes to your fork instead: GitHub's fork API (`gh api -X POST repos/owner/name/forks`, which returns your existing fork if you have one) makes it if you have none, a `fork` remote is added for it (named after your login if `fork` is taken), and the push is retried for a few seconds while a new fork gets ready. Git uses your `gh` sign-in for pushes when `gh auth setup-git` has been run. The pull request is opened with `gh pr create --repo owner/name`, from `you:branch` when the branch is pushed to a fork. Title and description start from the commits and can be edited; _Draft_ opens it as a draft. **Write with AI** beside _Description_ asks an agent you pick (any installed model; the open thread's is preselected) to write the description: one turn with Supervised access, so it can read the project but not change it, given the branch, commits and diff against the base (plus the uncommitted changes when they will be committed; `pulls::describe_diff`, cut at 60 000 characters) and asked for the description only (`pulls::describe_prompt`). Its reply streams into the field, a reply wrapped in a code block is unwrapped, and _Stop_ ends the turn and keeps what it wrote; closing the dialog stops it too. The branch it goes from can always be renamed: on the base branch itself it asks for a new branch name (suggested from the title), and a name other than the checked-out branch's starts a new branch with that name where the checked-out one is (`git switch -c`), carrying its commits and your work. Uncommitted changes in the project's folder are listed by name and committed first, with the title as the message, unless that is switched off. The commit holds exactly the listed files (`pulls::commit_files`): not a file made after the list was read, and nothing from elsewhere in the repository or from a repository inside the folder, staged or not; the dialog says how many of those stay uncommitted, and refuses to commit while a merge is unfinished; when git has no name and email to sign that commit with, the dialog asks for them, filled in from the GitHub account (`gh api user`: its name and private `…@users.noreply.github.com` address), and by default saves them with `git config --global`; everything that can be checked is checked before the branch is started, and a failure after it says which branch you are on; both are refused while an agent works in the project. When the branch has got other commits since the dialog read it, nothing is done but reading it again. **Create pull request** then pushes the branch (`git push -u`, no password prompts) and runs `gh pr create`, and shows the new pull request's link. Pressing it again after a failure carries on where it stopped: the commit is skipped when nothing is left to commit, the dialog re-reads the project after a failure, and git's own message (from its output, not only its errors) is shown. Without `gh` the dialog says the GitHub CLI wasn't found and the button stays off.

## Scheduled tasks

Settings → Scheduled Tasks: a prompt run in a project every so often or at set times (`polaris-core/src/schedule.rs`). Tasks run only while Polaris is open; a run missed by more than 10 minutes is skipped.

## SnapShots

Off by default (Settings → SnapShots). The composer's camera button captures a region. For a global shortcut, bind `polaris --snapshot window|region|screen` (`polaris-rust` for the installed build) (the page shows the exact command) in your desktop's keyboard settings; Polaris never binds keys itself. That command captures with `grim`/`slurp` (Hyprland, wlroots; the active window needs Hyprland), Spectacle or GNOME Screenshot, leaves the picture in `<home>/snapshots/`, and the running app attaches it to the open thread. Captures not picked up within 10 minutes are deleted. The Electron app's accessibility text, flash and animation are not ported.

## Connections (SSH)

Settings → Connections adds SSH hosts and projects on them (`polaris-core/src/remote.rs`). Turns run as `ssh -T -o BatchMode=yes … sh -c …`: keys only, host trust as you set it up, agent forwarding off. The remote machine needs a POSIX `sh` and the agent CLI, signed in there. A watcher in the remote script stops the agent when the connection closes. Remote projects have no git panel, file changes, attachments or isolation. Tested with real Claude and OpenCode turns through a local stand-in for `ssh`, **not yet against a second machine**. Pairing, network access and T3 Connect are not part of this app.

## Look

Modeled on the Electron app and checked against a screenshot of it (dark): one rounded window with the sidebar (#0c0c0c) and the page (#121212) split by a hairline, a green glow with faint blueprint art over the sidebar header, borderless thread cards (selected = soft fill), the header bot, a centered "What should we build in …?" with the composer for new threads, the composer card (#171717, model · effort · access separated by hairlines, a gray "Isolated" button) with the checkout / ref strip under it, the project panel docked on the right (see below) and the footer icons (Settings, Home, Workspace, Tools, refresh). `icons.rs` has Lucide icons as inline SVGs (ISC, `assets/lucide-NOTICE.md`). Settings has the Electron app's sections; what a section leaves out is said above or below.

### Matugen wallpaper colors

Add the [Matugen template](packaging/matugen/polaris.json) to your Matugen configuration and set its output path to `~/.cache/matugen/polaris-theme.json` (use `$XDG_CACHE_HOME/matugen/polaris-theme.json` if you set a different cache directory). Run Matugen once, then select **Matugen (live)** under **Settings → Appearance → Themes**. Polaris checks the file at startup and every five seconds. It keeps both light and dark palettes in sync with Matugen and keeps the previous colors if the file temporarily disappears or contains invalid JSON.

## Motion

`anim.rs` holds the animation widgets; each keeps its clock in the widget tree and only redraws while it moves. `SmoothScroll`: a wheel notch glides 110 px in 200 ms (fixed length, so it never trails behind), touchpads scroll 1:1, the scrollbar fades and can be dragged. `Hover` fades hover and selected backgrounds (every flat button goes through `.flat(...)` in `view.rs`). `Reveal` raises pages and new messages in; `Grow` unfolds "Worked for" groups; `Switch` is the settings toggle; `Sweep` carries a band of light across the running step and across "Thinking" in the timeline (the web's `live-tool-shine` and `live-activity-focus`, one pass in 2.2 s); `Shimmer` sweeps the word beside the pet. Bots (`bot.rs`) are the real `bot-avatars` library the Electron app uses, rendered ahead of time: `python3 -I rust/tools/bake-bots/bake.py` (needs Firefox, curl and Pillow) draws them in a headless browser and writes `polaris-app/assets/bots/`. Each shape is stored in one reference colour and recoloured by a luminance table; Orbie's brand green is stored as rendered. Only live bots animate, and below 22 px they are smooth stills. The activity orb (`orb.rs`, `orb_view.rs`; its source is named in `assets/thinking-orbs-NOTICE.md`) stands beside "Working" and "Thinking" in the timeline, and the dashboard's _Last 30 days_ (`activity.rs`) is a port of `ActivityTile.tsx`.

Pop-ups move as the Electron app's do, by what they are there (`apps/web/src/components/ui`): its menus, selects and comboboxes have no transition, so the reasoning, access, branch, checkout and tool menus, the thread details and every right-click menu are there at once and their rows light without a fade; its popovers grow from 98 % and clear to whole in 150 ms, so the model picker and the usage card do (`Reveal::popover`, away from the corner nearest their button); its dialogs do the same in 200 ms about their middle (`Reveal::pop`) over a dim that takes as long. The curve is the stylesheet's `cubic-bezier(0.4, 0, 0.2, 1)` (`anim::ease_css`). Closing is at once; the Electron app fades tooltips and dialogs out, which is not ported, and tooltips appear without the 150 ms fade.

Menus take the keyboard (`anim::Keys`, around every menu made with `ui::menu` and every composer pop-up): the down and up arrows light the rows one after the other and go round the ends, starting from the row under the mouse or the choice in effect; Enter runs the lit row; a list that scrolls follows it; moving the mouse takes the highlight back. A row is whatever `ui::item` or `popups::menu_row` builds. Escape closes the topmost thing open over the window, in the order `view.rs` stacks them (`App::escape`): the command palette, a dialog, a pop-up, a menu. A dialog that is at work stays.

Iced's quad shader replaces the fill with the border color instead of blending, so translucent borders punched dark rings into rounded corners; `theme::edge` composites them first. Use it for every border.

For screenshots without a screen grabber: `POLARIS_HOME=/tmp/copy POLARIS_SHOT=/tmp/x.rgba [POLARIS_SHOT_PAGE=chat] cargo run --release` captures the window after 2.5 s to `"<w> <h>\n"` + RGBA and quits (`shot.rs`). `POLARIS_SHOT_SCALE=1.5` draws it as a 150 % screen would, to check that pictures stay sharp there.

## Composer pop-ups and usage

One click on the composer's model button opens the model list with the **Reasoning effort** slider under it, in one pop-up over the button (under it when there is no room above, as on a new thread). Picking a model keeps it open so the effort can be set for the new model; a click outside closes it. Codex and OpenCode use the tiers their CLIs report, including **Off** where offered. With no adjustable tiers, the popover shows the model setting without a slider. Claude uses the built-in tiers for each model family, including its Ultrathink and Ultracode options where supported. On Codex models that report a Fast service tier, the lightning button toggles it for the thread. The selected effort reads, for example, **Medium, Fast** while Fast is on. The gauge button before Send is **Usage**: it reads the Claude 5-hour and weekly limits (`polaris-core/src/usage.rs`, the same endpoint Claude Code's `/usage` uses, via `curl`, token over stdin, read-only) when opened, on **Refresh**, at startup and every 5 minutes, so the composer knows the limits without the pop-up open (still read-only, and only the usage endpoint is called). Under 20 % left the composer shows "NN% left" in place of the gauge (amber under 20 %, red under 5 %); Settings → Appearance → _Always show usage left_ shows it all the time. The same pop-up, the dashboard and **Tools → Usage** also show Antigravity (`agy usage --json`) and OpenCode (`opencode stats` for the last 30 days, plus the Go plan limits when an OpenCode Go API key is stored); see `polaris-core/src/quota.rs`. Codex's limits come from `codex app-server`'s `account/rateLimits/read` (as the Electron app's probe; Codex asks OpenAI itself), read with the others. In a thread, the pop-up shows only that thread's agent, and the "NN% left" warning counts only the limits its model runs into: Claude's session and weekly plus the Opus or Sonnet weekly for that model, Codex's, and OpenCode Go's for `opencode-go/` models (OpenCode's free models have none). When the thread's limit is at 0 % or its last turn ended on a limit error, a bar over the composer says when it resets and has **Continue**, which sends "Continue where you left off." in the same session.

**Model picker**: Opening the picker subtly highlights the model pill over the composer, including with translucent theme accents. A filled star pins a model to the Starred tab and to the top of its agent's tab. OpenCode models show their maker's logo (Gemini, DeepSeek, Grok, Qwen, ...: `catalog::model_logo`, the SVGs in `assets/models/` from [Lobe Icons](https://github.com/lobehub/lobe-icons), MIT, notice next to them), also on the composer's model button.

**Paste**: Ctrl+V in the composer reads the clipboard through `wl-paste` (Wayland) or `xclip` (X11), since the window library's own clipboard misses what many Wayland apps copy: copied files are attached, then text is typed in (it wins over a picture offered beside it, as a spreadsheet's cells come with one), then a lone image is attached (`attachment::from_clipboard`). With neither tool, text comes from the window's clipboard. In every other text field (clone address, search boxes, settings, dialogs) the window catches Ctrl+V, Ctrl+Shift+V and Shift+Insert itself (`fields::root`): it reads the clipboard the same way (`attachment::clipboard_text_blocking`, one second at most, else the window's clipboard) and types the text into the focused field, line breaks turned into spaces. It does not rely on the field's own shortcut, which reads iced's clipboard and its own copy of the modifier keys.

**Undo**: Ctrl+Z undoes and Ctrl+Shift+Z (or Ctrl+Y) redoes in every text field and the composer while it has focus (`polaris-app/src/fields.rs`). Typing is grouped into steps by word, by a pause of a second, and by switching between typing and deleting; a paste is a step of its own. Each field keeps 200 steps; the composer keeps one history per thread.

**Drafts and layout**: what you type and do not send stays with its thread (attachments and quoted replies too, until the app closes); switching threads swaps it, and drafts are saved in the state file (`Thread.draft`), so they are back after a restart. The window size, folded panel sections, open folders in the file tree, the Snoozed and Settled sections and the Usage and Import tabs are saved as `layout` in the state file and restored at start.

**Computer threads**: a new thread's "or start a computer thread" moves it, before the first message, to the built-in _Computer_ project (your home folder, `Project.computer`); Ctrl+K → _New computer thread_ makes one directly.

## Added later

- **Import** (`polaris-core/src/import.rs`): **Tools → Import** finds other Polaris and T3 Code instances (`~/.polaris*`, `~/.t3*`: `statev2.sqlite` or `rust-state.json`) and OpenCode's sessions (`~/.local/share/opencode/opencode*.db`), or looks in a folder you choose. On first launch the Electron Polaris is imported by itself. Sources are only read (databases are copied to a private temp folder), SQLite is built in, and running it again only adds what is new. You can go on working meanwhile: what was read is added to the open window's state.
- **Sidebar** (`polaris-app/src/sidebar.rs`): the header artwork (captured from the Electron app for every theme, `assets/header/`), the inbox of threads with **Settle** on hover, and **Snoozed** and **Settled** sections. Right-click a thread to settle, snooze (the Electron app's presets) or delete it. Quiet threads settle by themselves after 3 days (Settings → General). The rules are in `polaris-core/src/settle.rs`; sending a message brings a thread back.
- **Usage, Import, Skills** (`pages.rs`, `skills_view.rs`): Usage has Cost, Tokens and Limits views. Import's first tab brings in Claude Code, Codex and OpenCode sessions folder by folder (`~/.claude/projects`, `~/.codex/sessions`, OpenCode's database; read only, and they arrive settled); the second reads other Polaris and T3 Code instances. Skills reads repository, personal and built-in skills and ships Polaris's templates (`assets/skills/`).
- **Look**: icons are Lucide (`icons.rs`, generated from the `lucide-react` version the Electron app uses), agent logos and the six themes come from the Electron source (`assets/providers/`, `palettes.rs`), and the mark is the green star (`assets/logo.svg`). Settings → Appearance picks System, Light or Dark and a theme. _Your themes_ copies a theme into an editable one and imports or exports the Electron app's theme files (`themes.rs`; transparency is dropped). _Background_ puts your own still picture behind the window with dim and blur (`looks.rs`; no video, no automatic contrast floor beyond the 30 % minimum).
- **Command palette** (`palette.rs`): Ctrl+K reaches every page and thread.
- **Dashboard** (home): Orbie's greeting, Start and Threads, today's spend with each agent's limits, models used, _Last 30 days_, and models by project. Spend and models come from the agent CLIs' own history on this computer (`history.rs`: Claude Code and Codex transcripts and OpenCode's database, read only), priced with LiteLLM's public list (fetched with `curl`, cached a day); models not on it are named and left unpriced. Until that has loaded, only turns run in this app are shown. Also First steps and pull request tiles.
- **Workspace**: plain-text documents, autosaved in the state file. **Tools** hub and **Skills** list (`~/.claude/skills`, `~/.codex/skills`, project skills).
- **Effects**: effort beam (`fx.rs` ports `composerFx.css`/`beamLooks.ts`; `beam.rs` and `beam.wgsl` draw it), idle beam, Orbie and per-project bots (shape from the same FNV-1a hash as `botLook.ts`, 8 silhouettes for 18 shapes), activity orb. Calm mode turns them off.

## Also in

"Choose folder…" uses the Linux FileChooser portal when it supports folder selection (version 3 or newer). Polaris falls back to `kdialog` or `zenity` if the portal cannot open the dialog. You can also type a path. ✕ deletes a thread, the context menu stays inside the window, and a per-thread model picker (Claude models from Claude Code's cached catalog, else `catalog::MODELS`, Codex models from the app-server's `model/list`, plus Antigravity and OpenCode's discovered models and any ACP agents).

## Work steps and typing

- Click `inline code` in a reply to copy just that text (a toast says so); code blocks keep their Copy button.
- Long commands and thinking previews wrap onto the next lines instead of running under the step's status.
- A turn's thoughts do not stack: the step list shows only its latest one ("+N earlier"); a click opens it with the turn's older thoughts above it.
- A prompt whose turn ended in an error before any answer gets a **Copy** button under it. If a send is refused before it starts (no worktree, an unreachable host), the text and attachments stay in the composer.
- Clone in Add project lists the last 8 clone URLs that worked (`State::recent_clones`); a click puts one in the box.
- Turns fold (`timeline.rs`, the rules of the Electron app's `deriveMessagesTimelineRows`): a finished one shows "Worked for …", a hairline and only its last answer; a click on "Worked for" opens every in-between message and step group (one line each, "Ran 5 commands and read 1 file", which a click lists; a single step is its own line). File changes and errors always show.
- Nothing folds while a turn runs. Under its prompt stands "Working for 12s" with the activity orb; each finished group of steps is one line; the last line says what is happening now, with a band of light crossing it: the step that runs ("Running npm"), the latest thought, or "Thinking" while there is nothing else to tell (also while the answer is written). Calm mode shows the words alone, at rest.
- A step opens to what it was given and what came back (the first 40 lines); a failed one has a faint red icon.
- Printable keys that no focused widget takes, in an open chat with no dialog or pop-up, focus the composer and are typed at the end of the draft (`Msg::TypeAhead`).

## Sidebar and dialogs

- The sidebar is a bar along the left edge with a rounded inner edge and a soft shadow; the search field, thread cards (the open one outlined), section rows and the footer tray are rounded.
- **Banner**: Settings → Appearance → Sidebar takes your own picture (copied to `<home>/banner-<time>.<ext>`) in place of the theme's artwork, 132 px tall and fading into the sidebar over its lower half. _Sidebar artwork_ and Calm mode hide it.
- **Transparent mode** (Settings → Appearance → Transparency, off by default): the page, sidebar and cards let what is behind the window through, as solid as _Opacity_ says (20 to 95 %); dialogs and menus keep solid colors (`Tokens::glass` is only given to the page). It hides the background picture. _Blur what is behind_ is asked of the desktop when the window opens, so it needs a restart: winit can on macOS and KDE Plasma (Wayland); Hyprland blurs see-through windows by its own `decoration:blur`; Windows, GNOME and X11 show them without blur.
- **Dialogs** (New chat, Add project, a diff, the command palette) open with a pop: they grow from 94 % with a slight overshoot while fading in. Behind them the window is blurred: for one frame the dialog is held back while the window is captured (`iced::window::screenshot`), a quarter-size copy is blurred off the UI thread (`app::frost_picture`) and fades in under a dim (`anim::Scrim`). If the capture does not come within 250 ms the dialog opens over the dim alone.

## New chat and custom font

- **New chat** (header button in a thread): opens a fresh thread in the same project with the old context dropped. Choices: _Clean slate_, _Start with /init_ (sends a prompt that has the agent study the project and write CLAUDE.md), or _Carry a summary_ (`polaris-core/src/context.rs` compresses the thread locally, with no model call: recent requests, the last reply to each, changed files; it is stored as `Thread.seed` and sent once ahead of the first prompt).
- **Font** (Settings → Appearance → Typography): pick any installed family (from `fc-list`) or upload a `.ttf`/`.otf` (copied to `<home>/fonts/custom.*`, family name read by `polaris-core/src/font.rs`). It changes at once, no restart: iced fixes its default font at startup, so every `text` goes through `uifont::text`, which sets the current family (`uifont.rs`); inputs, the composer and markdown set it too. The **Code font** setting right below it picks the family for code, tool output and file changes (system monospace unless one is picked; `uifont::code_font`). Use `uifont::text`, not `iced::widget::text`. Only bundle fonts with OFL/Apache licenses; uploaded ones stay on the user's machine.

## Not ported yet

Excalidraw boards and rich-text docs, skills studio (editing), voice, video backgrounds, keyword flames shader, liquid-gooey, Calm mode's palette and shorter wording (Calm mode here only stops the decorative motion), pairing and T3 Connect, SnapShot accessibility text, forges other than GitHub, Forgejo and Gitea, customizing the dashboard, embedded terminal.

## Composer lists and copying

Shift+Enter on a list line (`- `, `* `, `+ `, `- [ ] `, `1. `) starts the next item with the same indent and marker (numbers count up); on an empty item it removes the marker and ends the list (`composer_lists.rs`). Every reply has a **Copy** button for its Markdown text, and every code block in a reply has its own **Copy** button (a custom `markdown::Viewer` in `view.rs`); the button shows "Copied" for the last thing copied.

## Composer glow

The border of the composer (`fx::pick`, drawn by `beam.rs` and `beam.wgsl`) is the Electron app's composer beam: a port of its changed copy of the `border-beam` library as its composer wears it (a border line, a soft glow inside the edge and a bloom on the line). It shows one thing at a time, the most pressing first:

1. a **red ring** that pulses for 4 s when the open thread's usage falls to 20 % left (once per fall; after it the percent beside the usage button is the warning);
2. while a turn runs, the **beam of its reasoning level**: Low breathes in blue and does not turn; Medium turns in gold (1.96 s a lap), High in a sunset (violet, magenta, pink, coral and orange, each next to its neighbours on the colour wheel going round the card, drifting a few degrees of hue; 1.5 s), Extra High in teal (1.3 s) and Max in ice white (1.1 s); a level the app does not know turns in grey, and a level with reasoning off has no beam;
3. while a message is written, a **preview** of the beam it will run with, 2.4 times slower and at 60 % of its strength (Polaris's own: the Electron app has none);
4. with _Idle beam_ on, a slow green line along the bottom edge.

Every beam keeps time by one clock, so a change of look never restarts the lap. A beam fades in over 0.6 s and out over 0.5 s, and one look fades into the next. Light and dark themes have their own colours and strengths, as in the library. The corners are drawn the way the Electron app's browser engine draws them at 100 % scale (each of its clips with its own soft edge, a quarter turn as eight straight pieces), so the two apps match there too. Without a GPU a canvas draws the border line alone. On a dark theme the composer card has no shadow and a faint line of light inside its top edge; on a light one it keeps its shadow. Calm mode turns the beams off, and _Composer beam_ (Settings → Appearance) turns off all but the idle beam. For screenshots, `POLARIS_SHOT_GLOW=low|medium|high|xhigh|max|neutral|typing-<level>|flash|idle` forces a look and `POLARIS_SHOT_BEAM_AT=<seconds>` stops the clock at that moment.

## Sending, steering and stopping

The composer's round button (`send.rs`, after the Electron app's `ComposerPrimaryActions.tsx`) sends, queues, steers or stops. With nothing running it **sends**, as Enter does. While a turn runs and something is typed it **queues** the message behind that turn or **steers** the turn with it, as Enter does then, by the "Follow-up behavior" setting (see "Queued messages" below); steering stops the agent where it is and lets it go on in the same session with what was said. While a turn runs and nothing is typed it **stops** the turn. Its size, place, colours, arrow, its growth under the pointer and the light under its lower edge are the Electron app's. Over that it wears a small night sky of its own: a lit body, a few stars, and two sparkles on its rim (the shape of `assets/sparkle.svg`, in the theme's warning colour) that twinkle while there is something to send. Send has the theme's action colour, Steer its attention colour deepened until white reads on it, Stop its error colour. Calm mode keeps the stars still.

A steered message is part of the turn it steered (`steer` on a user message in the state file, written only when set: a build from before reads it as a plain prompt). The turn keeps its clock, its one "Worked for" line and its list of changed files, and the message says "Steer" above its bubble, as in the Electron app. Every turn has a number (`turns.rs`) that its events carry, so what a stopped or steered turn still says is dropped. Steered before the agent has said anything, what was asked goes along again, because the agent may not have taken it in. Steering needs the agent's session: a provider that cannot go on with a session starts over with only the new message.

For screenshots, `POLARIS_SHOT_ACTS="wait:5000 click:380,422 drag:310,395,600,395"` moves a pointer of its own over the window in place of the real one (`shot::puppet`): steps are `wait:<ms>`, `move:<x>,<y>`, `click`, `double`, `triple` and `right` at a point, `drag:<x0>,<y0>,<x1>,<y1>` and `wheel:<x>,<y>,<lines>`, one act a frame, and a ring marks the pointer. It reaches the view's widgets, so a picture can show what a click opened, a row under the pointer or dragged-over text; it does not reach iced's own overlays (the lists of `pick_list`). `POLARIS_SHOT_RUNNING=1` shows the composer as it is while a turn runs, `POLARIS_SHOT_SEND=<ms>` presses Enter that long after the start, and `POLARIS_SHOT_STEER=<text>` with `POLARIS_SHOT_STEER_AT=<ms>` then steers that turn (with `POLARIS_SHOT_STEER_AS=queue` it is queued behind it instead).

## Queued messages

A message sent while a turn runs waits behind it and goes when the turn has ended, as in the Electron app (`QueuedRunsControl.tsx`; the rules are `polaris-core/src/queue.rs`). **Settings → General → Follow-up behavior** says what sending does while a turn runs: **Queue** (the default, as in the Electron app) or **Steer**. Ctrl+Enter, or a Ctrl-click on the round button (⌘ on a Mac), does the other for one message; with the key held the button shows which.

The queue is a list on the composer's top edge: a header with the count that folds it, and for each message a line with three buttons. The pencil puts the message back in the composer to be rewritten (the button then saves it, "Cancel" leaves it as it was, and what the composer held before comes back either way); **Steer** sends it now as a steer of the running turn; ✕ drops it. Messages go in order, one a turn, each as a turn of its own, in threads that are not on screen too.

The queue waits ("Paused") after a turn that was stopped by hand or that failed, and when the app starts with messages still queued: nothing goes to an agent without somebody there to see it. With nothing typed the round button then shows a play mark and **resumes** the queue. A message that is being rewritten is not sent until that is done. The queue is kept with its thread in the state file (`queued` and `queue_held`, written only when there is something to keep; a build from before ignores them and drops them when it saves).

Not ported: dragging the lines into another order, and the two shortcuts for "steer the next" and "edit the latest".

## Subagents

A turn of Claude Code can hand parts of its work to agents of its own (its `Agent` tool, `Task` in older versions). As in the Electron app (`V2SubagentGroup`, `V2LifecycleRow`), they show as a row among the turn's work: the agents' marks, how many they are, a line for how they are doing ("2 working", "1 failed", "✓ completed") and for how long. Calls that follow one another share a row. A click lists the agents, each with a dot for its state, its title, and what it is doing now or, once it is done, the first line of what it said. A click on an agent opens a tab in the panel at the right, named after it, with what it was asked, its steps and its words. That tab closes with the thread and is not kept with the layout.

What a subagent does stays out of the reply. Claude Code marks it (`parent_tool_use_id` on the agent's frames, and the `task_started`, `task_progress` and `task_notification` notes; `provider/claude.rs`); before, the agent's steps showed as steps of the turn itself. It is kept beside the thread's messages, in `subagents` in the state file, written only when there are some (`polaris-core/src/subagent.rs`). The call that started the agent stays among the messages as the plain step it is, so a build from before shows the turn as it always did, and drops the rest when it saves. An agent still at work when its turn ends, or when the app closes, is marked stopped.

Only Claude Code says what its subagents do so far: with the other providers such a call is a step like any other. Not ported: writing to a subagent, and its own thread in the sidebar.

## Approvals

Under **Supervised** and **Auto-accept edits** access a Claude turn asks before it acts, as in the Electron app (`ComposerPendingApprovalPanel`). The request stands on the composer's top edge: what kind of leave it is (command, file change, file read), the thing itself (the command, the file, what Claude Code says of it), and the answers. **Approve** and **Decline** answer this one request. The button beside them has **Always allow this session**, after which Claude no longer asks for the like of it (the rule Claude Code suggests, or the whole tool), and **Cancel**, which declines and ends the turn. Several requests are answered one after the other ("1/2"). Meanwhile the thread's row in the sidebar says "Pending Approval".

In those two modes Claude Code is started with `--permission-prompt-tool stdio`, the way the Claude Agent SDK starts it, and its input stays open: each question is a `control_request` line on its output, each answer a `control_response` line on its input (`provider/claude.rs`). What was allowed for the session goes to the thread's later turns as `--allowedTools` and is forgotten when the app closes. A turn nobody can answer (the description of a pull request) is started as before, and what would need leave is refused.

Only Claude Code asks so far. With the other providers Supervised still means that what needs leave is refused, and in an isolated project the folder is read-only; a Claude turn that asks first may change what it was allowed to. Not ported: the panel for an agent's own questions (`AskUserQuestion`; the agent is told to ask in its reply), and plan mode.

## Selecting text

Text in the chat can be selected with the mouse, as on a web page (`select.rs`): drag to select, double-click a word, triple-click a paragraph or a line of code, Shift+click to extend, and Ctrl+C (⌘C on a Mac) copies it. On Linux what is selected is also what the middle button pastes. The selection runs through replies (paragraphs, headings, code blocks, table cells), your own messages, opened thinking and tool output, and errors. One-line labels and buttons stay out of it. Copied, blocks are an empty line apart, lines of code and list items one line apart, and the cells of a table's row a tab apart; the fill is the theme's primary at 28 % (`--primary-selection`).

iced's texts cannot be selected, so the chat's texts are a widget of their own (`select::Rich`, adapted from iced's rich text; its notice is `assets/iced-NOTICE.md`). `select::area` around the list keeps the selection as two points in the list, and each text paints the part of itself that lies between the two. That is why scrolling does not move a selection, and also where its limits are: it is forgotten when the list gets another width or another thread opens, a block above it that changes its height moves the text under it, and in a code block whose lines do not wrap it is off by as far as that block is scrolled sideways.

## Forking and replying

Under a finished reply sit **Fork**, **Copy** and **Reply**, then the time it came (the Electron app's `AssistantMessageMeta`).

**Fork from this response** starts a thread named "<title> fork" in the same project, with the same agent, model, reasoning, access and checkout, and opens it. It holds a copy of the conversation up to the end of the turn the reply is in; the source stays as it was (`Store::fork_thread`). The agent in the fork starts a session of its own, and with the first message it is sent what was said before as text (`context::carry`: the prompts, the names of the steps, the answers and the changed files, the latest 24 000 characters of them), so forking works with every provider. A thread notes where it was forked from (`fork: { from, at }` in the state file, written only for forks; a build from before ignores it), and both timelines say so on a line with a button, as the Electron app's `TimelineSystemDivider` does: "Forked from conversation" in the fork, "Conversation fork" in the source. A click opens the other one.

**Reply** quotes the reply in the composer as a chip: its first 400 characters, enough for the agent to tell which reply is meant (it has the whole of it already). The ✕ on a chip drops it. Quotes go ahead of what is typed and can be sent alone. The message carries them as text, the way the Electron app writes citations for plain-text clients, so the state format is as it was:

```
> Assistant quote:
> the quoted lines

what was typed
```

A sent message shows its quotes as chips over its words (`context::split_quotes`), styled after the Electron app's citation chip; pointing at one shows more of the quote.

**Cite** quotes a part of a reply instead of its start: select text in a reply and a small "Cite" button comes up where the pointer let go (the Electron app's `AssistantSelectionToolbar`). A click puts the selected text in the composer as a chip, whole, and takes the selection away. The button waits half a second, so that a double or triple click can finish first, and it goes away when the list is scrolled with the wheel or the mouse is pressed anywhere else. Only text of one reply can be cited: a selection that reaches into another message, or that lies in a message of your own, in thinking or in tool output, gets no button. Beyond 8000 characters the button reads "Shorten selection" and does nothing (`chat::CITE_MAX`, the Electron app's `ASSISTANT_CITATION_MAX_TEXT_LENGTH`).

## Discord Rich Presence

Built in (`polaris-core/src/discord.rs`, after [claude-rpc](https://github.com/rar-file/claude-rpc), MIT): a background thread talks to Discord's local IPC socket, reconnects whenever Discord restarts and re-sends the card every 15 s. The card reads **Working with <model>** / **In a project** (or **In <project>** with _Show the project_ on, and **In <project> / <thread>** with _Show the thread too_; both are off until you turn them on) with Polaris's star awake, and **Idle with <model>** with the star asleep. The model is what the agent reported for the running turn, else the open thread's pick, else what its agent last reported, else the provider's default. The art is the two GIFs in `polaris-app/assets/discord/`, which Discord fetches by URL from this repository (pinned to a commit). It uses claude-rpc's Discord application (`Settings.discord_client_id` overrides the id; the name at the top of the card comes from that application). _Show the project_ also adds a _View on GitHub →_ button when the project's `origin` is on GitHub. Settings → Integrations has these switches, and one that turns the whole card off.

Discord's profile shows one card, so while Polaris shows its own it snoozes a running claude-rpc daemon with claude-rpc's pause marker (`$TMPDIR/claude-rpc/pause.json`, a 60 s lease refreshed every 15 s). `POLARIS_DISCORD_DEBUG=1` prints the IPC conversation to stderr.

### Mascot

Settings → Appearance → Mascot picks one of three (`Settings.mascot`): the **Polaris star** (default), **Orbie** (the Electron app's bots) or **Frogurt** (the 3D frog, `polaris-frog`). The chosen one is the pet sitting on the composer's top edge with the running step beside it (`pet.rs`), the new-thread hero, and the face on every project and on replies (`mascot.rs`: star and frog stills are recoloured to the project's colour with the orbies' luminance ramps). The activity orb (Settings → Appearance → Activity orb) stands beside "Working" and "Thinking" in the timeline whichever mascot is chosen; Calm mode turns it off.

**Sharp pictures**: every bot, star and frog picture is resampled on the CPU to the exact device pixels it covers and drawn on whole pixels, so none of them go soft. The star is drawn by its own model, which sets whole pixels only: each frame is drawn up to three times as large and averaged down (`star::Model::render_smooth`), less on a machine that cannot afford it (`companion::Smoothing`). Icons and logos are vectors (`icons::Vector`): each is rasterized at exactly the device pixels it covers, at any screen scale, where iced's own `svg` widget picks pixels out of a larger picture. A logo with colours of its own (Claude, OpenCode, the Polaris star, the flat model logos) is drawn colour by colour as tinted pictures (`icons::layers`), because iced blends an untinted SVG's soft edges as if they were not already multiplied by their opacity, which darkens them until the logo looks cut out. Logos with gradients (Gemini, Gemma, Meta, MiniMax) cannot be split that way and keep iced's edges. Antigravity's logo is a stored picture, shrunk like the bots.

### Font smoothing

iced draws text thinner than macOS font smoothing (and so Chrome and the Electron app) does, which reads as blurry on 1x displays. `vendor/cosmic-text` is cosmic-text 0.15.0 with one patch (`POLARIS-PATCH.md`): glyph outlines are thickened by 0.018 px per px of size, measured against Chrome rendering the same text. Settings → Appearance → Typography → Font smoothing turns it off (after a restart).

### Polaris star

Click the star on the composer to pet it. Right-click for visibility, motion, particles, ambient gestures, sleep delay and focus. The small star button restores the controls when hidden. Preferences live in `star.preferences` under Polaris's data directory. Calm mode suppresses animation.

For the independent motion studio run `POLARIS_HOME="$(mktemp -d)" POLARIS_NO_DESKTOP_ENTRY=1 POLARIS_STUDIO=1 cargo run -p polaris-app --release` from this directory. Select a state, then trigger a reaction or select another state to check transitions. The displayed time samples CPU rendering before Iced presents the frame. Approval is a preview state because current drivers do not expose a pending approval event.

## Local thread tools

Right-click a local thread to open the system terminal in its checkout. On an empty thread, **Create worktree** starts a new branch from HEAD under the Polaris data directory. Deleting the thread leaves the checkout and branch intact.

**Save checkpoint** replaces the thread’s manual Git snapshot. **Restore checkpoint** asks before replacing tracked files, removing newer untracked files and resetting staging. Ignored files are not saved and not removed. If one is in the place of a saved file, it is replaced and its contents go with the previous ones; a folder with ignored files in that place stops the restore before anything changes. The previous contents are kept under the safety ref shown after restore. These operations affect every thread sharing that checkout.

Under **Settings → ACP Agents**, add a local command or choose a registry entry. The agent appears in the model picker. **Settings → Appearance** includes eight activity states with 15 orb variants and the Frogurt mascot. The frog uses a wgpu renderer with static images for software rendering.

On a new chat, click the project name in the heading to move the draft to another project. The picker preserves unsent text. Threads with an agent session, a worktree, a summary or additional agent tabs stay in their original project. Added agents inherit the lead’s worktree.
