use std::{
    env, fs, io,
    path::{Path, PathBuf},
};

const YQ_ADAPTERS: [&str; 2] = ["y_xt", "y_ic"];

fn module_stem(path: &Path) -> io::Result<&str> {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .filter(|stem| {
            *stem != "_"
                && stem.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
                && stem.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        })
        .ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("invalid module stem: {}", path.display()),
            )
        })
}

pub(crate) fn write_parts(cmd_dir: &Path, out: &mut String) -> io::Result<Vec<&'static str>> {
    let mut parts = Vec::new();
    match fs::read_dir(cmd_dir.join("parts")) {
        Ok(entries) => {
            for entry in entries {
                let entry = entry?;
                let path = entry.path();
                if path.extension().is_some_and(|ext| ext == "rs") && entry.file_type()?.is_file() {
                    parts.push(path);
                }
            }
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => {}
        Err(error) => return Err(error),
    }
    parts.sort();

    let yq_registered = cmd_dir.join("yq.rs").is_file();
    let mut adapters = Vec::new();
    out.push_str("#[allow(dead_code, unused_imports)]\nmod parts {\n");
    for path in parts {
        let stem = module_stem(&path)?;
        if stem.starts_with("y_") && !yq_registered {
            out.push_str("    #[cfg(test)]\n");
        }
        out.push_str(&format!(
            "    #[path = {path:?}]\n    pub(super) mod {stem};\n"
        ));
        adapters.extend(YQ_ADAPTERS.into_iter().filter(|&adapter| adapter == stem));
    }
    out.push_str("}\n");
    Ok(adapters)
}

fn field<'a>(entry: &'a str, name: &str) -> &'a str {
    entry
        .split_once(name)
        .expect("missing CommandSpec field")
        .1
        .trim_start()
}

fn quoted(text: &str) -> &str {
    text.strip_prefix('"')
        .and_then(|s| s.split_once('"').map(|(v, _)| v))
        .expect("expected a plain string literal")
}

fn main() -> io::Result<()> {
    println!("cargo:rerun-if-changed=src/cmd");
    let mut modules = fs::read_dir("src/cmd")
        .unwrap()
        .map(|item| item.unwrap().path())
        .filter(|p| p.extension().is_some_and(|ext| ext == "rs") && p.file_stem().unwrap() != "mod")
        .collect::<Vec<_>>();
    modules.sort();
    let mut out = String::new();
    let mut specs = Vec::new();
    for path in modules {
        let stem = module_stem(&path)?;
        out.push_str(&format!("pub mod cmd_{stem} {{ include!(concat!(env!(\"CARGO_MANIFEST_DIR\"), \"/src/cmd/{stem}.rs\")); }}\n"));
        let source = fs::read_to_string(&path).unwrap();
        let (_, declaration) = source.split_once("pub const SPEC").expect("missing SPEC");
        let (_, entries) = declaration.split_once("= &[").expect("expected SPEC slice");
        let (entries, _) = entries.split_once("];").expect("unterminated SPEC slice");
        let mut count = 0;
        for (index, entry) in entries.split("CommandSpec {").skip(1).enumerate() {
            let name = quoted(field(entry, "name:"));
            assert!(
                field(entry, "kind:").starts_with("CommandKind::Standard")
                    || field(entry, "kind:").starts_with("CommandKind::Network")
            );
            let flags = field(entry, "flags:")
                .strip_prefix("&[")
                .unwrap()
                .split_once(']')
                .unwrap()
                .0;
            let flags = flags
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(quoted)
                .map(str::to_owned)
                .collect::<Vec<_>>();
            specs.push((name.to_owned(), stem.to_owned(), index, flags));
            count += 1;
        }
        assert!(count != 0, "empty SPEC in {}", path.display());
    }
    specs.sort_by(|a, b| a.0.cmp(&b.0));
    assert!(
        specs.windows(2).all(|pair| pair[0].0 != pair[1].0),
        "duplicate command name"
    );

    out.push_str("pub static ALL_COMMANDS: &[&CommandSpec] = &[\n");
    for (_, stem, index, _) in &specs {
        out.push_str(&format!("    &cmd_{stem}::SPEC[{index}],\n"));
    }
    out.push_str("];\npub static COVERAGE_FEATURES: &[&str] = &[\n");
    let mut features = Vec::new();
    for (prefix, names) in BASE_FEATURES {
        features.extend(
            names
                .split_ascii_whitespace()
                .map(|n| format!("{prefix}:{n}")),
        );
    }
    for (name, _, _, flags) in &specs {
        features.extend(flags.iter().map(|flag| format!("cmd:flag:{name}:{flag}")));
    }
    // An id merged after a branch owns the tail, so every id the branch inherited keeps its number.
    features.push("cmd:flag:unalias:-a".to_owned());
    assert!(features.len() <= u16::MAX as usize + 1);
    let mut sorted = features.iter().enumerate().collect::<Vec<_>>();
    sorted.sort_by(|a, b| a.1.cmp(b.1));
    assert!(
        sorted.windows(2).all(|pair| pair[0].1 != pair[1].1),
        "duplicate coverage feature"
    );
    for feature in &features {
        out.push_str(&format!("    {feature:?},\n"));
    }
    out.push_str("];\npub static COVERAGE_SORTED: &[u16] = &[");
    for (index, _) in &sorted {
        out.push_str(&format!("{index},"));
    }
    out.push_str("];\npub fn coverage_id(feature: &str) -> Option<u16> {\n    COVERAGE_SORTED.binary_search_by(|&i| COVERAGE_FEATURES[i as usize].cmp(feature)).ok().map(|p| COVERAGE_SORTED[p])\n}\n");
    if env::var_os("CARGO_FEATURE_SPLIT_LOADER").is_some() {
        assert!(
            env::var_os("CARGO_FEATURE_BC2").is_none(),
            "split-loader requires the AST VM and cannot be combined with bc2"
        );
        out.push_str(
            r#"
#[cfg(feature = "split-loader")]
pub(crate) const MODULE_JQ: u32 = 1 << 0;
#[cfg(feature = "split-loader")]
pub(crate) const MODULE_YQ: u32 = 1 << 1;
#[cfg(feature = "split-loader")]
pub(crate) const MODULE_BITS: u32 = MODULE_JQ | MODULE_YQ;
#[cfg(feature = "split-loader")]
pub(crate) fn cmd_module_mask(name: &str) -> u32 {
    match name {
        "jq" => MODULE_JQ,
        "yq" => MODULE_JQ | MODULE_YQ,
        _ => 0,
    }
}
"#,
        );
    }
    for adapter in YQ_ADAPTERS {
        println!("cargo:rustc-check-cfg=cfg({adapter})");
    }
    for adapter in write_parts(&env::current_dir()?.join("src/cmd"), &mut out)? {
        println!("cargo:rustc-cfg={adapter}");
    }
    fs::write(
        PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("registry.rs"),
        out,
    )
}

const BASE_FEATURES: &[(&str, &str)] = &[
    ("bash:cmd", "SimpleCommand If For CStyleFor While Until Case Subshell Group FunctionDef ArithmeticCommand ConditionalCommand"),
    ("bash:builtin", ": true false cd export unset exit local set break continue return eval shift getopts compgen complete compopt pushd popd dirs source . read mapfile readarray declare typeset readonly let command shopt exec test [ echo printf pwd alias unalias type hash ulimit umask trap times wait kill jobs fg bg disown suspend fc history help enable builtin caller"),
    ("bash:expansion", "default_value assign_default error_if_unset use_alternative pattern_removal pattern_replacement length substring case_modification transform indirection array_keys var_name_prefix tilde word_glob word_split"),
    ("awk:stmt", "expr_stmt print printf if while do_while for for_in break continue next nextfile exit return delete block"),
    ("awk:expr", "number string regex field variable array_access binary unary ternary call assignment pre_increment pre_decrement post_increment post_decrement in getline tuple"),
    ("sed:cmd", "substitute print printFirstLine delete deleteFirstLine append insert change hold holdAppend get getAppend exchange next nextAppend quit quitSilent transliterate lineNumber branch branchOnSubst branchOnNoSubst label zap group list printFilename version readFile readFileLine writeFile writeFirstLine execute"),
    ("jq:node", "Identity Field Index Slice Iterate Pipe Comma Literal Array Object Paren BinaryOp UnaryOp Cond Try Call VarBind VarRef Recurse Optional StringInterp UpdateOp Reduce Foreach Label Break Def"),
];
