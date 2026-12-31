# Installing Polaris

The [readme](../README.md#get-polaris) has the short version. This page has the rest.

## Which file to take

| System | Files |
| --- | --- |
| Windows, x64 and ARM64 | `-setup.exe`, or a `.zip` with `polaris.exe` |
| macOS 11 or later | `.dmg` or `.zip`, for Intel and Apple silicon |
| Linux, x86_64 and ARM64 | `.AppImage` for any distribution, `.deb`, or `.tar.gz` |

The [latest release](https://github.com/polaris-gg/polaris/releases/latest) is the calm choice. [`rust-latest`](https://github.com/polaris-gg/polaris/releases/tag/rust-latest) is built from every change to `main`; its title and notes name the commit.

## Windows

The installer puts Polaris into your user folder, with shortcuts in the Start menu and on the desktop. It needs no admin rights. When SmartScreen says "Windows protected your PC", click **More info**, then **Run anyway**.

## macOS

Drag **Polaris Rust** to Applications, right-click it and choose **Open**. If macOS says it is damaged, run:

```sh
xattr -dr com.apple.quarantine "/Applications/Polaris Rust.app"
```

## Linux

One line installs the latest release as `polaris` in `~/.local/bin`:

```sh
curl -fsSL https://raw.githubusercontent.com/polaris-gg/polaris/main/rust/packaging/install.sh | sh
```

It takes options after `sh -s --`: `--deb`, `--appimage`, `--dir DIR`, `--version TAG` (`rust-latest` is the newest build of `main`) and `--uninstall`. The script is [`rust/packaging/install.sh`](../rust/packaging/install.sh).

The builds need glibc 2.35 or later. An AppImage has to be made executable first (`chmod +x`). A working graphics driver helps, but Polaris also draws without one.

When you start `polaris` for the first time, it adds itself to your app menu (`~/.local/share/applications/polaris-rust.desktop`) with its icon, and the window carries the same app id (`polaris-rust`), so the launcher, the taskbar and the task manager show it as "Polaris" with its icon. No extra command is needed. After a move or update it rewrites the entry to point at the current binary. Set `POLARIS_NO_DESKTOP_ENTRY=1` to turn this off; builds run from a `target/` folder are skipped.

If typing `polaris` in a terminal starts a different app, run `type -a polaris`: another `polaris` earlier in your `PATH` wins. Use `~/.cargo/bin/polaris`, or open it from the menu entry.

## Updating

**Settings → Updates** does it for you: when a newer version is ready, press **Update**, then **Restart now**. A small sign at the foot of the sidebar tells you when there is one. Your threads and settings stay.

- You get the numbered releases. If you want every change as soon as it is in, set _Updates from_ to _Every change_.
- The `.deb` and installations for all users belong to your system, so Polaris cannot replace them itself. Download the new one and install it over the old one, or run the line for Linux again.
- Version 0.1.0 and builds from before 31 December 2026 cannot do this yet: download the new one once by hand.
- With Rust on your computer you can also build the newest state yourself, together with open pull requests: _Build it yourself_ on the same page.

## What differs between systems

- **Isolation** of agents is there on Linux only.
- **Pasting** pictures and files from the clipboard works on Linux only. Drop or attach them elsewhere.
- **macOS** shows no limits for Claude, because Claude Code keeps its sign-in in the Keychain, which Polaris does not read.
- **Windows** takes SnapShots of the whole screen only, and installing OpenCode needs Node.js.

## Agents by hand

**Settings → Providers** installs agents and signs you in. If you would rather do it in a terminal:

- [Claude Code](https://claude.com/claude-code), then `claude auth login`
- [Codex CLI](https://developers.openai.com/codex/cli), then `codex login`
- [Antigravity CLI](https://antigravity.google/docs/cli/install) (`agy`), then `agy login`
- [OpenCode](https://opencode.ai), then `opencode auth login`

## If you installed Polaris before 28 December 2026

Polaris moved from `staraepp/polaris` to `polaris-gg/polaris`, and GitHub does not forward the old address. Older copies look for updates in the wrong place. Download the newest one once, and it finds them again. In a clone of your own, run `git remote set-url origin https://github.com/polaris-gg/polaris`.

## Build it yourself (Linux)

You need Rust 1.95 or later and these packages:

| Distro          | Packages                                                                                                                                                   |
| --------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Arch / CachyOS  | `sudo pacman -S --needed rustup base-devel git curl fontconfig vulkan-icd-loader libxkbcommon wayland` then `rustup default stable`                        |
| Debian / Ubuntu | `sudo apt install build-essential git curl fontconfig libvulkan1 libxkbcommon0 libwayland-client0 pkg-config` and Rust from [rustup.rs](https://rustup.rs) |
| Fedora          | `sudo dnf install gcc git curl fontconfig vulkan-loader libxkbcommon wayland-devel pkgconf` and Rust from [rustup.rs](https://rustup.rs)                   |

The window is drawn with wgpu (Vulkan, falling back to software rendering) and runs on Wayland or X11. A working GPU driver is recommended.

Then:

```sh
git clone https://github.com/polaris-gg/polaris
cd polaris/rust
cargo install --path polaris-app --locked   # writes ~/.cargo/bin/polaris
polaris                                     # or: polaris /path/to/repo
```

The first build takes a few minutes. Make sure `~/.cargo/bin` is on your `PATH`. To update, pull and run the same `cargo install` line again. To try a change, use `cargo run -p polaris-app --release` and `cargo test`.

What else Polaris can use, such as the folder dialogs of your desktop, is listed in [`rust/README.md`](../rust/README.md#install-on-linux), together with where its data lives and how to remove it.
