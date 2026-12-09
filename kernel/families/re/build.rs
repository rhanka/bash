use std::{env, fs, path::PathBuf, process::Command};

// The `re` family's sources, compiled with the allocator of `kernel/src/mem/arena.rs` and nothing else from
// the core. They are the kernel's own files where the kernel has one: `mem`, `util` and `regex` are linked
// unchanged (see the `#[path]` staging below), and this crate adds the `grep` front end the kernel keeps
// inside `kernel/src/cmd/grep.rs`, whose frame is bound to the kernel's fiber, vfs and limits.

fn main() {
    // The kernel paths below are repository paths: cargo runs a build script in the crate directory.
    let root = Command::new("git")
        .args(["rev-parse", "--show-toplevel"])
        .current_dir(env::var_os("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"))
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|o| String::from_utf8(o.stdout).expect("utf-8 root").trim().to_owned())
        .expect("repository root (git rev-parse --show-toplevel)");
    let root = PathBuf::from(root);
    env::set_current_dir(&root).expect("repository root");

    // The family module instantiates `kernel/src/mem` itself: that copy takes `family_module`, so it compiles
    // no allocator (this crate's `src/heap.rs` installs the one a family needs) and no panic handler.
    println!("cargo:rustc-cfg=family_module");
    link_from_kernel(&root);
}

/// Stages the kernel modules this family links as `#[path]` modules of its own crate root, so no file below
/// is a copy: `kernel/src/mem` is compiled with the `family` feature (its blocks come from the core arena),
/// `kernel/src/util` and `kernel/src/regex` are the core's sources, and `region` is the shim's `k.*` bindings.
fn link_from_kernel(root: &std::path::Path) {
    for path in [
        "kernel/families/kshim/src/lib.rs",
        "kernel/families/kshim/src/region.rs",
        "kernel/src/mem",
        "kernel/src/regex",
        "kernel/src/util.rs",
        "build.rs",
    ] {
        println!("cargo:rerun-if-changed={path}");
    }
    let stage = PathBuf::from(env::var_os("OUT_DIR").expect("OUT_DIR")).join("stage.rs");
    let mut text = String::from(
        "// The link of the kernel sources this family compiles (`kernel/families/re/build.rs`).\n\
         // Written on every build, never edited by hand.\n\n",
    );
    for (name, path) in [
        ("mem", "kernel/src/mem/mod.rs"),
        ("util", "kernel/src/util.rs"),
        ("regex", "kernel/src/regex/mod.rs"),
        ("region", "kernel/families/kshim/src/region.rs"),
    ] {
        let absolute = fs::canonicalize(root.join(path)).unwrap_or_else(|e| panic!("{path}: {e}"));
        text.push_str(&format!(
            "#[path = {:?}]\npub mod {name};\n\n",
            absolute.to_str().expect("utf-8 path")
        ));
    }
    fs::write(stage, text).expect("write stage.rs");
}
