# winit 0.30.13, patched for Polaris

Copied from crates.io (`winit` 0.30.13, Apache-2.0; the license file is kept here) and used
through `[patch.crates-io]` in `rust/Cargo.toml`, next to the `cosmic-text` patch.

Upstream winit 0.30 never emits dropped-file events on Wayland (its Wayland backend binds no
`wl_data_device`), which forced Polaris's window through XWayland just to receive files dragged
onto it. The change adds the receiving side of Wayland drag and drop:

- `src/platform_impl/linux/wayland/seat/dnd.rs` (new): binds the seat's `wl_data_device` through
  smithay-client-toolkit's `DataDeviceManagerState`, accepts `text/uri-list` offers with the Copy
  action only, reads the list off a calloop source (capped at 16 MiB), and reports
  `HoveredFile`/`DroppedFile`/`HoveredFileCancelled` like the X11 backend. Drag position is
  reported as `CursorMoved` because `wl_pointer` gets no events during a drag.
- `state.rs` and `seat/mod.rs`: the manager state, per-seat data devices, and
  `sctk::delegate_data_device!(WinitState)`.

It also lets a window come to the front on Wayland, where that takes a token of the compositor:

- `src/platform/wayland.rs`: `hand_activation_token` takes one, as it comes with a press on a
  notification (`polaris-core/src/system_notes.rs`).
- `src/platform_impl/linux/wayland/window/mod.rs`: `focus_window` uses it. Upstream does nothing.

And quitting a program on macOS (⌘Q, the menu, the Dock, the end of the session) asks its windows
first. Upstream leaves `applicationShouldTerminate:` out, so AppKit ends the process on the spot:
nothing is saved and nobody is told.

- `src/platform_impl/macos/app_state.rs`: `applicationShouldTerminate:` sends every window a
  `CloseRequested` and has the system wait. The program then ends its process itself (the event
  loop cannot be left while the system waits), or says that it stays.
- `src/platform/macos.rs`: `asked_to_quit` and `stay`, for the program's side of it.

Last, a program that draws its title bar on macOS can say where the window's own buttons stand
(`with_fullsize_content_view`; upstream leaves them where AppKit puts them):

- `src/platform_impl/macos/buttons.rs` (new): `place_buttons`, and putting them there again
  whenever AppKit has laid out its bar (`window_delegate.rs`).
- `view.rs`: AppKit does not move the window then, whatever is pressed in the bar.
- `window_delegate.rs`: a `Resized` once full screen has begun or ended, for `fullscreen()` tells
  the truth only then.

These four functions are the only change of the public API. The approach of the drops follows the
`wl_data_device` patch for winit 0.30 described in storytold/photocraft#386 (Apache-2.0) and
emilk/egui#8805; the code here is written against 0.30.13 and smithay-client-toolkit 0.19.2.

Examples, tests and benches of the original crate are left out (their `[[example]]`/`[[test]]`
sections are stripped from `Cargo.toml`). To update: copy the new release's `src`, `Cargo.toml`,
`build.rs` and license file, strip the target sections again, and re-apply the edits above.
