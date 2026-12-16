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

    let mut root = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR")?);
    // Built as android/'s library (jot on Android): the repository is
    // the folder above.
    if !root.join("vendor/ghostty").exists() {
        if let Some(up) = root.parent().filter(|p| p.join("vendor/ghostty").exists()) {
            root = up.to_path_buf();
        }
    }
    let android = std::env::var("CARGO_CFG_TARGET_OS").is_ok_and(|o| o == "android");
    if android {
        // No browser half in the phone's jot.
        std::fs::write(PathBuf::from(std::env::var("OUT_DIR")?).join("jot.wasm.gz"), [])?;
    } else if std::env::var("CARGO_CFG_TARGET_ARCH").is_ok_and(|a| a != "wasm32") {
        browser(&root)?;
    }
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
    // For a phone: Android's ABI, for the phone's kind of CPU.
    let android_target = format!("-Dtarget={}-linux-android", std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default());
    if android {
        zig_args.push(&android_target);
    }

    // Zig's cache is kept under target/, shared by debug and release, so
    // the library is compiled once (about a minute) and not again until
    // the submodule moves.
    let target_dir = root.join("target");
    let prefix = if android {
        target_dir.join(format!("ghostty-vt-android-{}", std::env::var("CARGO_CFG_TARGET_ARCH").unwrap_or_default()))
    } else {
        target_dir.join(if web { "ghostty-vt-web" } else { "ghostty-vt" })
    };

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

const WEB: &str = "wasm32-wasip1-threads";

/// jot for a browser, built into this one, which gives it (webhost.rs):
/// the same source built by the same Cargo for wasm (web/), packed, as
/// jot.wasm.gz. Built again at each commit and when web/ changes, not at
/// every edit of src/: it takes as long as jot does. A debug build takes
/// the last one built, if any; JOT_WEB=0 leaves it out, JOT_WEB=1 builds
/// it whatever the build. When it cannot be built, jot is, without it.
fn browser(root: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let out = PathBuf::from(std::env::var("OUT_DIR")?);
    let packed = out.join("jot.wasm.gz");
    println!("cargo:rerun-if-changed=web");
    println!("cargo:rerun-if-env-changed=JOT_WEB");
    let asked = std::env::var("JOT_WEB").ok();
    // Its own target folder: Cargo holds the one this build is in. From
    // somewhere else (cargo install), one kept, so that the crates are
    // built once and not at every update.
    let dir = match std::env::var_os("HOME").filter(|_| !out.starts_with(root.join("target"))) {
        Some(home) => std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).filter(|p| p.is_absolute()).unwrap_or_else(|| PathBuf::from(home).join(".cache")).join("jot/web-build"),
        None => root.join("target/web-build"),
    };
    let wasm = dir.join(WEB).join("release/jot.wasm");
    let build = match asked.as_deref() {
        Some("0") => {
            std::fs::write(packed, [])?;
            return Ok(());
        }
        Some(_) => true,
        None => std::env::var("PROFILE")? == "release",
    };
    let made = if build { wasm_jot(root, &dir) } else { Ok(()) };
    if let Err(e) = &made {
        println!("cargo:warning=jot is built without its browser half: {e}");
        // Tried again at the next build, whatever changed: a file that is not
        // there is always newer.
        println!("cargo:rerun-if-changed=web/.failed");
    }
    let bytes = match made.is_ok() && wasm.exists() {
        true => Command::new("gzip").args(["-9", "-n", "-c"]).arg(&wasm).output().ok().filter(|o| o.status.success()).map(|o| o.stdout).unwrap_or_default(),
        false => Vec::new(),
    };
    std::fs::write(packed, bytes)?;
    Ok(())
}

fn wasm_jot(root: &Path, dir: &Path) -> Result<(), String> {
    // Rust's library for it, had from rustup when it is not there.
    let rustc = std::env::var("RUSTC").unwrap_or_else(|_| "rustc".into());
    let there = Command::new(&rustc).args(["--print", "target-libdir", "--target", WEB]).output().is_ok_and(|o| Path::new(String::from_utf8_lossy(&o.stdout).trim()).is_dir());
    if !there && !Command::new("rustup").args(["target", "add", WEB]).status().is_ok_and(|s| s.success()) {
        return Err(format!("Rust's {WEB} is not installed (rustup target add {WEB})"));
    }
    // This build's own settings are not that one's.
    let cargo = || {
        let mut c = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()));
        for (k, _) in std::env::vars_os() {
            let k = k.to_string_lossy().into_owned();
            let kept = ["CARGO_HOME", "CARGO_NET_OFFLINE", "CARGO_HTTP_PROXY"].contains(&k.as_str());
            if !kept && (k.starts_with("CARGO_") || ["RUSTFLAGS", "RUSTC_WORKSPACE_WRAPPER", "TARGET", "HOST", "PROFILE", "OPT_LEVEL", "DEBUG", "OUT_DIR", "NUM_JOBS", "MAKEFLAGS", "MFLAGS"].contains(&k.as_str())) {
                c.env_remove(k);
            }
        }
        c
    };
    // Kept for a checkout of cargo's own (cargo install): Cargo takes what
    // is under its home as never changing, and gave the first page ever
    // built there to every update after it. jot's own crates are built anew,
    // the others kept.
    let kept = !dir.starts_with(root.join("target"));
    if kept {
        let mut own = vec!["jot".to_string()];
        for d in std::fs::read_dir(root.join("web")).into_iter().flatten().flatten() {
            let said = std::fs::read_to_string(d.path().join("Cargo.toml")).unwrap_or_default();
            own.extend(said.lines().find_map(|l| l.strip_prefix("name = ")).map(|n| n.trim_matches('"').to_string()));
        }
        for name in own {
            // (One not built there yet is no failure.)
            let _ = cargo().args(["clean", "--release", "--target", WEB, "-p", &name, "--target-dir"]).arg(dir).current_dir(root).output();
        }
    }
    // Its memory: as web/page/page.js makes it, in pages of 64 KB.
    let flags = "-Ctarget-feature=+simd128 -Clink-arg=--initial-memory=67108864 -Clink-arg=--max-memory=2147483648 -Clink-arg=-zstack-size=4194304 -Cstrip=symbols";
    let o = cargo()
        .args(["build", "--release", "--bin", "jot", "--target", WEB, "--target-dir"])
        .arg(dir)
        .env("CARGO_TARGET_WASM32_WASIP1_THREADS_RUSTFLAGS", flags)
        .current_dir(root)
        .output()
        .map_err(|e| e.to_string())?;
    if o.status.success() {
        // Of this commit, or none: an old page is worse than no page.
        let sha = Command::new("git").args(["rev-parse", "--short", "HEAD"]).current_dir(root).output().ok().map(|o| o.stdout.trim_ascii().to_vec()).filter(|s| !s.is_empty());
        let wasm = std::fs::read(dir.join(WEB).join("release/jot.wasm")).unwrap_or_default();
        if kept && sha.is_some_and(|s| !wasm.windows(s.len()).any(|w| w == s)) {
            return Err("the page built is another commit's".into());
        }
        return Ok(());
    }
    let said = String::from_utf8_lossy(&o.stderr).into_owned();
    eprintln!("{said}");
    Err(said.lines().find(|l| l.starts_with("error")).unwrap_or("its build failed").to_string())
}
