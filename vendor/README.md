# Vendored code

## libghostty-vt, through herdr's binding and patches

Copied from [herdr](https://github.com/herdrdev/herdr) at commit `241b99cd`
(2026-10-13), Apache-2.0 (see `ghostty-vt/LICENSE`):

- `ghostty-vt/`: herdr's Rust binding to Ghostty's terminal emulation
  library, libghostty-vt (Ghostty is MIT).
- `patches/libghostty-vt/` and `libghostty-vt.patches.md`: herdr's patches
  to the library, and why each exists.

Ghostty's source itself isn't kept here. `ghostty-vt/build.rs` downloads
it from GitHub at the commit herdr vendored (`44f2a44d`), checks the
sha256 of the uncompressed tarball, applies the patches with `git apply`,
and builds the library with Zig 0.16 (`zig build -Demit-lib-vt`), linking
it statically. That tree is the same as herdr's vendored one, file for
file (checked on 2026-10-16). Zig fetches the library's own dependencies
on the first build.

Building without network (Nix): set `GHOSTTY_SOURCE` to an unpatched
checkout of that commit (`fetchFromGitHub`), and prefetch Zig's
dependencies as herdr's `nix/package.nix` does (`build.zig.zon.nix`,
`LIBGHOSTTY_VT_ZIG_SYSTEM_DIR`).

Why this and not the `libghostty-vt` crate on crates.io: that crate pins
an older Ghostty that needs Zig 0.15.2, carries none of herdr's patches,
and its bindings don't match this source (`ghostty_terminal_new` takes an
options struct there; `ghostty_terminal_mode_get` is gone here).

To update: copy the same paths from a newer herdr, set the commit, version
and hash at the top of `ghostty-vt/build.rs` to the ones its
`vendor/libghostty-vt.vendor.json` names, and re-apply the changes in
`ground-control.patches.md`.

## Ground Control's own patches

See `ground-control.patches.md`.
