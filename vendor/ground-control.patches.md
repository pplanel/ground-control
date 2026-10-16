# Ground Control local patches

Changes made on top of the code copied from herdr. Re-apply them when
updating `vendor/`.

## Ghostty's source is downloaded, not vendored

files: `ghostty-vt/build.rs`, `ghostty-vt/Cargo.toml`, `ghostty-vt/src/lib.rs`

herdr keeps Ghostty's patched source in its repository (22 MB). Here
`build.rs` downloads the commit herdr vendored, checks it, applies
herdr's patches from `patches/libghostty-vt/` and writes the `VERSION`
file herdr's dist archive carried; `GHOSTTY_SOURCE` can point at a local
unpatched checkout instead. The prepared source lives in `OUT_DIR`, stamped
with a hash of the commit and the patches, so it is prepared again only
when either changes. Build dependencies: `ureq`, `flate2`, `tar`, `sha2`.

`lib.rs` read Ghostty's table of Kitty placeholder diacritics from the
vendored tree with `include_str!`; `build.rs` now copies that file into
`OUT_DIR` and `lib.rs` includes it from there.

## `Terminal::snapshot_vt`

file: `ghostty-vt/src/lib.rs`

The binding only formatted selections, with every extra off. A terminal
holder needs the whole active screen plus the state to redraw it
elsewhere (modes, scrolling region, tabstops, keyboard modes, cursor,
style, hyperlink, charsets, pwd), so whoever attaches sees what the
process sees. The palette is left out: written to a real terminal, it
would replace that terminal's colors. The C API already does this with a
`NULL` selection; the patch adds `snapshot_vt()` for it and moves the
formatter call that both share into `run_formatter`.
