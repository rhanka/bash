use std::{env, fs, io, path::PathBuf};

#[allow(dead_code)]
#[path = "../build.rs"]
mod build;

struct Fixture(PathBuf);

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn discovers_private_modules_in_order_and_gates_yq_parts() -> io::Result<()> {
    let scratch = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../tmp")
        .join(format!("l6b3-parts-{}", std::process::id()));
    fs::create_dir_all(&scratch)?;
    let fixture = Fixture(scratch.canonicalize()?);
    let cmd = &fixture.0;
    let parts = cmd.join("parts");
    let mut output = String::new();
    assert!(build::write_parts(cmd, &mut output)?.is_empty());
    let missing = output.clone();
    fs::create_dir(&parts)?;
    output.clear();
    assert!(build::write_parts(cmd, &mut output)?.is_empty());
    assert_eq!(output, missing);

    for file in ["y_xt.rs", "y_ic.rs", "y_helper.rs", "alpha.rs", "skip.txt"] {
        fs::write(parts.join(file), "")?;
    }
    fs::create_dir(parts.join("nested.rs"))?;
    output.clear();
    assert_eq!(build::write_parts(cmd, &mut output)?, ["y_ic", "y_xt"]);
    let declarations = output.lines().filter(|line| line.contains("mod "));
    assert_eq!(
        declarations.collect::<Vec<_>>(),
        [
            "mod parts {",
            "    pub(super) mod alpha;",
            "    pub(super) mod y_helper;",
            "    pub(super) mod y_ic;",
            "    pub(super) mod y_xt;",
        ]
    );
    for name in ["y_helper", "y_ic", "y_xt"] {
        let path = parts.join(format!("{name}.rs"));
        assert!(output.contains(&format!("    #[cfg(test)]\n    #[path = {path:?}]")));
    }
    assert_eq!(output.matches("#[cfg(test)]").count(), 3);
    assert!(output.contains(&format!("#[path = {:?}]", parts.join("alpha.rs"))));

    fs::write(cmd.join("yq.rs"), "")?;
    output.clear();
    assert_eq!(build::write_parts(cmd, &mut output)?, ["y_ic", "y_xt"]);
    assert!(!output.contains("#[cfg(test)]"));

    fs::write(parts.join("invalid-stem.rs"), "")?;
    assert_eq!(
        build::write_parts(cmd, &mut output)
            .err()
            .map(|error| error.kind()),
        Some(io::ErrorKind::InvalidData)
    );
    Ok(())
}
