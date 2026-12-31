# AGENTS.md — Polaris

Polaris is a personal **hard fork** of T3 Code (MIT), a GUI that wraps coding-agent CLIs. `main` is the native app for Linux, macOS and Windows, written in Rust. The earlier TypeScript/Electron app is the reference for behavior and looks; paths such as `apps/web/...` in code comments and docs refer to that codebase.

Read this file first, then `rust/README.md` (what the app does and where).

## Commands

Run from `rust/`. Rust 1.95 or later (`merman`, which draws diagrams, needs it).

| Command                                  | What it does                      |
| ---------------------------------------- | --------------------------------- |
| `cargo test --workspace`                 | All tests                         |
| `cargo clippy --workspace --all-targets` | Lint                              |
| `cargo run -p polaris-app --release`     | Run the app (see "Dev isolation") |
| `cargo build --release -p polaris-app`   | The one binary, `polaris`         |

CI is `.github/workflows/rust.yml`: clippy, test, build and package on Linux, macOS and Windows. A pull request is tested everywhere but on Windows on ARM and packaged for Linux only; the rest follows after the merge. Linux and Windows run on Blacksmith's machines, macOS on GitHub's: the repository variable `RUNNERS` set to `blacksmith` moves macOS there too, `github` brings everything back. Keep platform differences in `polaris-core/src/platform.rs` or a clearly gated block.

## Layout

- `rust/polaris-core`: no UI. State, agent drivers, sandbox, SSH, usage, pull requests, schedules, SnapShots, themes, agent setup.
- `rust/polaris-link`: connections to your other devices. Knows nothing of the other crates, so that the phone app can use it.
- `ios`: the app for iPhone and iPad (SwiftUI), on top of `rust/polaris-link`. Needs a Mac; `.github/workflows/ios.yml` builds and tests it.
- `rust/polaris-app`: the Iced 0.14 UI.
- `rust/tools`: offline asset tools.
- `relay/`: how to run a relay of your own for Polaris Link. `relay/push` is the service that has Apple show notifications on phones: a Rust workspace of its own, tested by `.github/workflows/push-service.yml`.

## Dev isolation (rule)

Every dev or screenshot run uses a temp state folder: `POLARIS_HOME=/tmp/<unique>`, with `POLARIS_NO_DESKTOP_ENTRY=1`. Never point a dev run at `~/.polaris`, never write to another app's files (`~/.t3`, OpenCode's, the agent CLIs' history), and never stop a process you did not start. Never kill by name pattern.

## Rules

- Small diffs. One feature per branch. Update docs in the same change.
- Add or update a test with every behavior change.
- Ask first: adding a dependency, changing the state format incompatibly, touching more than one provider driver, or anything new that sends data off the user's machine.
- Never commit secrets, tokens or API keys. Never put repo, thread or file names into Discord presence unless the user turned that on.
- Keep upstream's `LICENSE` and attribution. Check the license before copying a shader, asset or component, and keep its notice next to it.
- Keep colors and fonts customizable: use theme tokens and `uifont::text`.
