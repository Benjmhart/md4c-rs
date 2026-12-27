//! Compile the unmodified upstream md4c C sources plus the test oracle into a
//! static library used only by the integration tests (feature `c-oracle`, on
//! by default). The safe library never links to it.
//!
//! The C sources are built with the system C compiler and the system headers,
//! nothing else. `CC`, `CFLAGS`, `CPPFLAGS` and `AR` from the environment are
//! honoured, so a hermetic build can point them wherever it needs to; the
//! repository itself carries no header shims.
#![forbid(unsafe_code)]

use std::env;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=tests/support/oracle.c");
    for f in &[
        "md4c.c",
        "md4c.h",
        "md4c-html.c",
        "md4c-html.h",
        "entity.c",
        "entity.h",
    ] {
        println!("cargo:rerun-if-changed=upstream/src/{f}");
    }

    if env::var_os("CARGO_FEATURE_C_ORACLE").is_none() {
        return;
    }

    let manifest = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let cc = env::var("CC").unwrap_or_else(|_| "gcc".to_string());
    let ar = env::var("AR").unwrap_or_else(|_| "ar".to_string());

    let cppflags: Vec<String> = match env::var("CPPFLAGS") {
        Ok(v) if !v.trim().is_empty() => v.split_whitespace().map(str::to_string).collect(),
        _ => Vec::new(),
    };
    let cflags: Vec<String> = match env::var("CFLAGS") {
        Ok(v) if !v.trim().is_empty() => v.split_whitespace().map(str::to_string).collect(),
        _ => vec![
            "-std=c99".to_string(),
            "-Wall".to_string(),
            "-Wextra".to_string(),
            "-O2".to_string(),
        ],
    };

    let include = manifest.join("upstream/src");
    let mut objs = Vec::new();
    for src in [
        "upstream/src/md4c.c",
        "upstream/src/md4c-html.c",
        "upstream/src/entity.c",
        "tests/support/oracle.c",
    ] {
        objs.push(compile(
            &cc, &cppflags, &cflags, &include, &out_dir, src, &manifest,
        ));
    }

    let lib = out_dir.join("libmd4c_oracle.a");
    let out = Command::new(&ar)
        .arg("rcs")
        .arg(&lib)
        .args(&objs)
        .output()
        .unwrap_or_else(|e| panic!("could not run ar {ar:?}: {e}"));
    assert!(
        out.status.success(),
        "C oracle archive failed:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );

    println!("cargo:rustc-link-search=native={}", out_dir.display());
    println!("cargo:rustc-link-lib=static=md4c_oracle");
}

fn compile(
    cc: &str,
    cppflags: &[String],
    cflags: &[String],
    include: &Path,
    out_dir: &Path,
    src: &str,
    manifest: &Path,
) -> PathBuf {
    let obj = out_dir.join(format!("{}.o", src.replace('/', "_")));
    let mut cmd = Command::new(cc);
    cmd.args(cppflags)
        .args(cflags)
        // The archive links into Rust test executables, which may be PIE.
        .arg("-fPIC")
        .arg("-I")
        .arg(include)
        .arg("-c")
        .arg(manifest.join(src))
        .arg("-o")
        .arg(&obj);
    let out = cmd
        .output()
        .unwrap_or_else(|e| panic!("could not run C compiler {cc:?}: {e}"));
    assert!(
        out.status.success(),
        "C oracle compile failed for {src}:\n{}",
        String::from_utf8_lossy(&out.stderr)
    );
    obj
}
