//! Builds libghostty-vt from the Ghostty source in vendor/ghostty (the
//! vt-1.0.0 tag, a git submodule) with Zig and links it in statically.
//! Its C API, read into Rust, is kept in src/ghostty_sys.rs. Also tells
//! the build which commit it is of, for `jot --version`.

use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::{Path, PathBuf};
use std::process::Command;

use vergen_gitcl::{Emitter, Gitcl};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let git = Gitcl::builder().sha(true).dirty(false).build();
    Emitter::default().add_instructions(&git)?.emit()?;
    // A new commit: the build told again which it is.
    println!("cargo:rerun-if-changed=.git/HEAD");
    println!("cargo:rerun-if-changed=.git/refs/heads");
    // When the commit it is of was made, for how old a jot is (update.rs:
    // "Restart to update" says how old this one is and the new one).
    if let Ok(o) = Command::new("git").args(["log", "-1", "--format=%ct"]).output() {
        let t = String::from_utf8_lossy(&o.stdout).trim().to_string();
        if !t.is_empty() {
            println!("cargo:rustc-env=JOT_COMMIT_TIME={t}");
        }
    }

    let root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    // jot for a browser, as tools/web.sh last built it: given by webhost.rs.
    // Empty when it was not; the page then says so.
    let wasm = root.join("target/web/jot.wasm.gz");
    println!("cargo:rerun-if-changed={}", wasm.display());
    std::fs::write(PathBuf::from(std::env::var("OUT_DIR")?).join("jot.wasm.gz"), std::fs::read(&wasm).unwrap_or_default())?;
    let ghostty = root.join("vendor/ghostty");
    if !ghostty.join("build.zig").exists() {
        panic!("vendor/ghostty is empty: run `git submodule update --init`");
    }
    println!("cargo:rerun-if-changed=vendor/ghostty/include");
    println!("cargo:rerun-if-changed=vendor/ghostty/src");
    println!("cargo:rerun-if-changed=vendor/ghostty/build.zig.zon");

    // For any CPU of its kind, not only this machine's (Zig's default):
    // jot is copied to other machines to run their sessions.
    let mut zig_args = vec!["build", "-Demit-lib-vt=true", "-Doptimize=ReleaseFast", "-Dapp-runtime=none", "-Demit-xcframework=false", "-Dcpu=baseline"];
    // For a browser (web/): made for threads, whose memory is shared.
    let web = std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a == "wasm32");
    if web {
        zig_args.pop();
        zig_args.extend(["-Dtarget=wasm32-freestanding", "-Dcpu=baseline+simd128+atomics+bulk_memory"]);
    }

    // Zig's cache is kept under target/, shared by debug and release, so
    // the library is compiled once (about a minute) and not again until
    // the submodule moves.
    let target_dir = root.join("target");
    let prefix = target_dir.join(if web { "ghostty-vt-web" } else { "ghostty-vt" });

    // `cargo install --git` has a new checkout, so an empty target/, for
    // every commit of jot, and Zig's cache is no use from another path. So
    // the library itself is kept in ~/.cache/jot too, and copied from there.
    let lib = prefix.join("lib/libghostty-vt.a");
    let kept = kept_lib(&ghostty, &zig_args);
    if let Some(kept) = kept.as_ref().filter(|k| k.exists()) {
        std::fs::create_dir_all(prefix.join("lib"))?;
        std::fs::copy(kept, &lib)?;
        link(&prefix);
        return Ok(());
    }

    let status = Command::new("zig")
        .args(&zig_args)
        .arg("--prefix")
        .arg(&prefix)
        .arg("--cache-dir")
        .arg(target_dir.join("zig-cache"))
        .current_dir(&ghostty)
        .status()
        .map_err(|e| format!("zig, needed to build libghostty-vt, did not run: {e}"))?;
    if !status.success() {
        panic!("zig build of libghostty-vt failed");
    }

    if let Some(kept) = kept {
        // Not being able to keep it only makes the next build slower.
        if let Err(e) = keep(&lib, &kept) {
            println!("cargo:warning=libghostty-vt not kept in {}: {e}", kept.display());
        }
    }
    link(&prefix);

    #[cfg(feature = "bindgen")]
    bindings(&prefix)?;
    Ok(())
}

fn link(prefix: &Path) {
    println!("cargo:rustc-link-search=native={}", prefix.join("lib").display());
    println!("cargo:rustc-link-lib=static=ghostty-vt");
}

/// Where the library built from this Ghostty, by this Zig, with these
/// arguments is kept. None, so that Zig builds it, when that cannot be told:
/// a Ghostty with changes not committed, or one that is not a git checkout.
/// None too with `--features bindgen`, which needs the headers Zig installs.
fn kept_lib(ghostty: &Path, zig_args: &[&str]) -> Option<PathBuf> {
    if cfg!(feature = "bindgen") {
        return None;
    }
    let run = |cmd: &str, args: &[&str]| {
        let o = Command::new(cmd).args(args).current_dir(ghostty).output().ok()?;
        o.status.success().then(|| String::from_utf8_lossy(&o.stdout).trim().to_string())
    };
    // Its own repository: in a plain directory git would answer for jot's.
    // Untracked files do not count: cargo leaves a .cargo-ok in its checkouts.
    if !ghostty.join(".git").exists() || !run("git", &["status", "--porcelain", "--untracked-files=no"])?.is_empty() {
        return None;
    }
    let commit = run("git", &["rev-parse", "HEAD"])?;
    let zig = run("zig", &["version"])?;
    let mut h = DefaultHasher::new();
    zig_args.hash(&mut h);
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache")))?;
    let (arch, os) = (std::env::consts::ARCH, std::env::consts::OS);
    Some(cache.join("jot/ghostty-vt").join(format!("{commit}-zig{zig}-{arch}-{os}-{:016x}", h.finish())).join("libghostty-vt.a"))
}

/// Copied under another name and then renamed, so that a build at the same
/// time never finds half of it.
fn keep(lib: &Path, kept: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(kept.parent().unwrap())?;
    let part = kept.with_extension(format!("{}.part", std::process::id()));
    std::fs::copy(lib, &part)?;
    std::fs::rename(&part, kept)
}

/// The C API read into Rust, for src/ghostty_sys.rs: only with
/// `--features bindgen`, which needs libclang.
#[cfg(feature = "bindgen")]
fn bindings(prefix: &std::path::Path) -> Result<(), Box<dyn std::error::Error>> {
    let bindings = bindgen::Builder::default()
        .header(prefix.join("include/ghostty/vt.h").to_string_lossy())
        .clang_arg(format!("-I{}", prefix.join("include").display()))
        .allowlist_function("ghostty_.*")
        .allowlist_type("Ghostty.*")
        .allowlist_var("GHOSTTY_.*")
        .prepend_enum_name(false)
        .layout_tests(false)
        .generate()
        .map_err(|e| format!("bindgen on vt.h: {e}"))?;
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    bindings.write_to_file(out.join("ghostty.rs"))?;
    Ok(())
}
