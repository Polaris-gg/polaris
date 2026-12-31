# cosmic-text 0.15.0, patched for Polaris

Copied from crates.io (`cosmic-text` 0.15.0, MIT OR Apache-2.0, by the Pop!_OS / System76 team; the
license files are kept here) and used through `[patch.crates-io]` in `rust/Cargo.toml`.

The first of two changes: `set_smoothing` in `src/lib.rs`, and in `src/swash.rs` the `.embolden(...)`
line with `is_turned`. With smoothing on, glyph outlines are thickened by 0.018 px per px of font size when
rasterized, as macOS font smoothing does. iced otherwise draws text thinner and greyer-edged than
Chrome, which reads as blurry on 1x displays. The strength was measured by comparing the ink in the
same text rendered by Chrome and by Polaris.

`is_turned` finds the glyphs that swash 0.2 would thin instead, because it gets their direction
wrong: 169 of the 1875 Latin, Greek and Cyrillic ones in Consolas ("ü", "à", "É"), 48 in Inter ("ž",
"½", "‰").

The second one: `Buffer::hit` in `src/buffer.rs` looks at the letters of a ligature from its right in
text that is read from right to left. Before, a press on the lam of an Arabic "لا" was taken for one
on the alef, in fonts that draw both as one glyph.

Tests and benches of the original crate are left out. To update: copy the new release's `src`,
`Cargo.toml` and license files, drop the `[[test]]`/`[[bench]]` sections and re-apply the edits.
