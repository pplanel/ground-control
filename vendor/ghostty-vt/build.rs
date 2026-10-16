use std::env;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::Command;

use sha2::{Digest, Sha256};

fn zig_target(target: &str) -> &str {
    match target {
        "x86_64-unknown-linux-gnu" => "x86_64-linux-gnu",
        "aarch64-unknown-linux-gnu" => "aarch64-linux-gnu",
        "x86_64-unknown-linux-musl" => "x86_64-linux-musl",
        "aarch64-unknown-linux-musl" => "aarch64-linux-musl",
        "x86_64-apple-darwin" => "x86_64-macos",
        "aarch64-apple-darwin" => "aarch64-macos",
        "aarch64-apple-ios" => "aarch64-ios",
        "aarch64-apple-ios-sim" => "aarch64-ios-simulator",
        "x86_64-pc-windows-msvc" => "x86_64-windows-msvc",
        "aarch64-pc-windows-msvc" => "aarch64-windows-msvc",
        other => panic!("unsupported target for libghostty-vt build: {other}"),
    }
}

fn env_bool(name: &str) -> Option<bool> {
    match env::var(name) {
        Ok(value) => match value.to_ascii_lowercase().as_str() {
            "1" | "true" | "yes" | "on" => Some(true),
            "0" | "false" | "no" | "off" => Some(false),
            other => panic!("invalid boolean value for {name}: {other}"),
        },
        Err(env::VarError::NotPresent) => None,
        Err(err) => panic!("failed to read {name}: {err}"),
    }
}

/// The Ghostty commit herdr vendored, and the one its patches apply to.
const GHOSTTY_COMMIT: &str = "44f2a44df7e8c4a0c6df3f7d872ef3d7ead88e51";
/// What libghostty-vt reports as its version (herdr's dist archive had it
/// in a `VERSION` file the git tree doesn't carry).
const GHOSTTY_VERSION: &str = "1.3.2-HEAD-+44f2a44df";
/// sha256 of the *uncompressed* tarball GitHub serves for that commit. The
/// tar comes from `git archive` and is stable; the gzip around it isn't.
const GHOSTTY_TAR_SHA256: &str = "a540c24a553f32d1889c3970340afa84f9fbda3ee1c3488eb78ceb8f31dd9c63";

/// Hashes what is read through it.
struct Hashing<R> {
    inner: R,
    hasher: Sha256,
}

impl<R: Read> Read for Hashing<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.hasher.update(&buf[..n]);
        Ok(n)
    }
}

/// Ghostty's source at [`GHOSTTY_COMMIT`] with herdr's patches applied, in
/// `out_dir`. Taken from `GHOSTTY_SOURCE` (an unpatched checkout, for
/// builds without network such as Nix) or downloaded from GitHub; done
/// once per `out_dir`.
fn ghostty_source(out_dir: &Path, patches: &Path) -> PathBuf {
    let source = out_dir.join(format!("ghostty-{GHOSTTY_COMMIT}"));
    let mut patch_files: Vec<PathBuf> = fs::read_dir(patches)
        .expect("failed to read vendor/patches/libghostty-vt")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "patch"))
        .collect();
    patch_files.sort();
    // The source is ready when it was made from this commit and these patches.
    let mut hasher = Sha256::new();
    hasher.update(GHOSTTY_COMMIT);
    for patch in &patch_files {
        hasher.update(fs::read(patch).expect("failed to read a patch"));
    }
    let stamp = format!("{:x}", hasher.finalize());
    let ready = out_dir.join("ghostty-ready");
    if fs::read_to_string(&ready).is_ok_and(|s| s == stamp) && source.join("build.zig").exists() {
        return source;
    }
    let _ = fs::remove_dir_all(&source);
    let _ = fs::remove_file(&ready);
    if let Some(local) = env::var_os("GHOSTTY_SOURCE") {
        copy_dir(Path::new(&local), &source);
    } else {
        download(out_dir);
    }
    for patch in &patch_files {
        // herdr's patches are relative to its repository root.
        let status = Command::new("git")
            .args(["apply", "-p3", "--whitespace=nowarn"])
            .arg(patch)
            .current_dir(&source)
            .status()
            .expect("git is needed to apply herdr's libghostty-vt patches");
        assert!(status.success(), "failed to apply {}", patch.display());
    }
    fs::write(source.join("VERSION"), format!("{GHOSTTY_VERSION}\n"))
        .expect("failed to write VERSION");
    fs::write(&ready, stamp).expect("failed to mark the source ready");
    source
}

/// Downloads and unpacks Ghostty at [`GHOSTTY_COMMIT`] into `out_dir`,
/// checking it against [`GHOSTTY_TAR_SHA256`].
fn download(out_dir: &Path) {
    let url = format!("https://codeload.github.com/ghostty-org/ghostty/tar.gz/{GHOSTTY_COMMIT}");
    let response = ureq::get(&url)
        .call()
        .unwrap_or_else(|e| panic!("failed to download {url}: {e} (set GHOSTTY_SOURCE to a local checkout to build offline)"));
    let body = response
        .into_body()
        .into_with_config()
        .limit(u64::MAX)
        .reader();
    let mut tar = Hashing {
        inner: flate2::read::GzDecoder::new(body),
        hasher: Sha256::new(),
    };
    tar::Archive::new(&mut tar)
        .unpack(out_dir)
        .unwrap_or_else(|e| panic!("failed to unpack {url}: {e}"));
    // Whatever tar didn't read still counts.
    std::io::copy(&mut tar, &mut std::io::sink()).expect("failed to finish the download");
    let got = format!("{:x}", tar.hasher.finalize());
    if got != GHOSTTY_TAR_SHA256 {
        let _ = fs::remove_dir_all(out_dir.join(format!("ghostty-{GHOSTTY_COMMIT}")));
        panic!("{url} has sha256 {got}, expected {GHOSTTY_TAR_SHA256}");
    }
}

/// Copies the directory `from` to `to`, leaving out `.git` and Zig caches.
fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).expect("failed to create the source directory");
    for entry in fs::read_dir(from).expect("failed to read GHOSTTY_SOURCE") {
        let entry = entry.expect("failed to read GHOSTTY_SOURCE");
        let name = entry.file_name();
        if [".git", ".zig-cache", "zig-out"].iter().any(|n| name == *n) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            copy_dir(&path, &to.join(&name));
        } else {
            fs::copy(&path, to.join(&name)).expect("failed to copy GHOSTTY_SOURCE");
        }
    }
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let patches = manifest_dir.join("../patches/libghostty-vt");
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));

    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed={}", patches.display());
    println!("cargo:rerun-if-env-changed=GHOSTTY_SOURCE");
    let vendored_dir = ghostty_source(&out_dir, &patches);
    // lib.rs reads Ghostty's table of Kitty placeholder diacritics.
    fs::copy(
        vendored_dir.join("src/terminal/kitty/graphics_unicode.zig"),
        out_dir.join("graphics_unicode.zig"),
    )
    .expect("failed to copy graphics_unicode.zig");
    println!("cargo:rerun-if-env-changed=LIBGHOSTTY_VT_OPTIMIZE");
    println!("cargo:rerun-if-env-changed=LIBGHOSTTY_VT_SIMD");
    println!("cargo:rerun-if-env-changed=LIBGHOSTTY_VT_ZIG_SYSTEM_DIR");
    println!("cargo:rerun-if-env-changed=ZIG");
    println!("cargo:rerun-if-env-changed=LIBGHOSTTY_VT_WINDOWS_LIBC");

    let optimize = env::var("LIBGHOSTTY_VT_OPTIMIZE").unwrap_or_else(|_| "ReleaseFast".into());
    let simd = env_bool("LIBGHOSTTY_VT_SIMD").unwrap_or(true);
    let target = env::var("TARGET").expect("TARGET");
    let zig_target = zig_target(&target);
    let version_string = GHOSTTY_VERSION.to_string();

    // Install into this build's OUT_DIR so concurrent builds for different targets
    // from one checkout never link each other's archive.
    let zig_prefix = out_dir.join("zig-out");

    let zig = env::var("ZIG").unwrap_or_else(|_| "zig".into());
    let mut command = Command::new(&zig);
    command
        .arg("build")
        .arg("--prefix")
        .arg(&zig_prefix)
        .arg("-Demit-lib-vt")
        .arg(format!("-Doptimize={optimize}"))
        .arg(format!("-Dsimd={simd}"))
        .arg(format!("-Dtarget={zig_target}"))
        .arg(format!("-Dversion-string={version_string}"))
        .arg("-Demit-xcframework=false");
    if target.ends_with("windows-msvc") {
        if let Some(libc_file) = env::var_os("LIBGHOSTTY_VT_WINDOWS_LIBC") {
            println!(
                "cargo:rerun-if-changed={}",
                PathBuf::from(&libc_file).display()
            );
            command.arg("--libc").arg(libc_file);
        }
    }
    if let Ok(system_dir) = env::var("LIBGHOSTTY_VT_ZIG_SYSTEM_DIR") {
        command.arg("--system").arg(system_dir);
    }

    let status = command
        .current_dir(&vendored_dir)
        .status()
        .unwrap_or_else(|err| {
            if err.kind() == std::io::ErrorKind::NotFound {
                panic!(
                    "zig executable not found (looked for {zig:?}; set the ZIG \
                     environment variable to point at the zig binary). Building \
                     the vendored libghostty-vt requires Zig 0.16.0: install it from \
                     https://ziglang.org/download/, then retry the build"
                );
            }
            panic!("failed to execute zig build for vendored libghostty-vt: {err}");
        });
    assert!(
        status.success(),
        "zig build for vendored libghostty-vt failed: {status}. \
         Building Herdr requires Zig 0.16.0; check `zig version` \
         or set ZIG to the path of a Zig 0.16.0 binary, then retry"
    );

    let mut lib_dir = zig_prefix.join("lib");
    if target.contains("-apple-") {
        // Apple's linker prefers the sibling dylib for `-l`, so search a directory
        // holding only the static archive.
        let static_dir = out_dir.join("lib");
        fs::create_dir_all(&static_dir).expect("failed to create libghostty-vt link directory");
        fs::copy(
            lib_dir.join("libghostty-vt.a"),
            static_dir.join("libghostty-vt.a"),
        )
        .expect("failed to copy libghostty-vt static archive");
        lib_dir = static_dir;
    }
    println!("cargo:rustc-link-search=native={}", lib_dir.display());
    if target.contains("windows-msvc") {
        println!("cargo:rustc-link-lib=static=ghostty-vt-static");
    } else {
        println!("cargo:rustc-link-lib=static=ghostty-vt");
    }
}
