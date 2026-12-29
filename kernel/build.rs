use std::{
    collections::{HashMap, HashSet},
    env, fmt::Write, fs, io,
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
        const GROUPS_PATH: &str = "../tools/lazy/groups.json";
        println!("cargo:rerun-if-changed={GROUPS_PATH}");
        let source = fs::read_to_string(GROUPS_PATH).expect("cannot read lazy groups.json");
        write_module_masks(&source, &mut out);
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

// The group schema contains only objects, arrays and strings. Parse it directly so
// the build script needs no JSON dependency. Keep the schema in sync with tools/lazy/groups.mjs.
struct GroupJson<'a> {
    rest: &'a str,
}

impl GroupJson<'_> {
    fn whitespace(&mut self) {
        self.rest = self.rest.trim_start_matches([' ', '\n', '\r', '\t']);
    }

    fn take(&mut self, token: char) -> bool {
        self.whitespace();
        if let Some(rest) = self.rest.strip_prefix(token) {
            self.rest = rest;
            true
        } else {
            false
        }
    }

    fn expect(&mut self, token: char) {
        assert!(self.take(token), "lazy groups.json: expected {token:?}");
    }

    fn next_char(&mut self) -> char {
        let ch = self.rest.chars().next().expect("lazy groups.json: unterminated string");
        self.rest = &self.rest[ch.len_utf8()..];
        ch
    }

    fn hex_quad(&mut self) -> u16 {
        let hex = self.rest.get(..4).expect("lazy groups.json: incomplete Unicode escape");
        assert!(hex.bytes().all(|byte| byte.is_ascii_hexdigit()), "lazy groups.json: invalid Unicode escape");
        self.rest = &self.rest[4..];
        u16::from_str_radix(hex, 16).unwrap()
    }

    fn unicode_escape(&mut self) -> char {
        let high = self.hex_quad();
        let value = if (0xd800..=0xdbff).contains(&high) {
            self.rest = self.rest.strip_prefix("\\u").expect("lazy groups.json: missing low surrogate");
            let low = self.hex_quad();
            assert!((0xdc00..=0xdfff).contains(&low), "lazy groups.json: invalid low surrogate");
            0x10000 + ((u32::from(high) - 0xd800) << 10) + (u32::from(low) - 0xdc00)
        } else {
            u32::from(high)
        };
        char::from_u32(value).expect("lazy groups.json: invalid Unicode scalar")
    }

    fn string(&mut self) -> String {
        self.expect('"');
        let mut value = String::new();
        loop {
            let ch = match self.next_char() {
                '"' => return value,
                '\\' => match self.next_char() {
                    ch @ ('"' | '\\' | '/') => ch,
                    'b' => '\u{08}',
                    'f' => '\u{0c}',
                    'n' => '\n',
                    'r' => '\r',
                    't' => '\t',
                    'u' => self.unicode_escape(),
                    _ => panic!("lazy groups.json: invalid string escape"),
                },
                '\0'..='\u{1f}' => panic!("lazy groups.json: unescaped control character"),
                ch => ch,
            };
            value.push(ch);
        }
    }

    fn entries(&mut self, open: char, close: char, mut entry: impl FnMut(&mut Self)) {
        self.expect(open);
        if self.take(close) {
            return;
        }
        loop {
            entry(self);
            if self.take(close) {
                return;
            }
            self.expect(',');
        }
    }

    fn fields<const N: usize>(&mut self, keys: [&str; N], mut field: impl FnMut(&mut Self, &str)) {
        let mut seen = [false; N];
        self.entries('{', '}', |json| {
            let key = json.string();
            let index = keys.iter().position(|&name| name == key.as_str())
                .unwrap_or_else(|| panic!("lazy groups.json: unknown field {key:?}"));
            assert!(!seen[index], "lazy groups.json: duplicate field {key:?}");
            seen[index] = true;
            json.expect(':');
            field(json, &key);
        });
        assert!(seen.into_iter().all(|present| present), "lazy groups.json: missing fields from {keys:?}");
    }

    fn strings(&mut self) -> Vec<String> {
        let mut values = Vec::new();
        self.entries('[', ']', |json| values.push(json.string()));
        values
    }
}

#[derive(Default)]
struct ModuleGroup {
    name: String,
    commands: Vec<String>,
    prefixes: Vec<String>,
    dependencies: Vec<String>,
}

fn group_name(name: &str) -> bool {
    name.strip_prefix("m-").is_some_and(|tail| {
        tail.split('-').all(|part| {
            !part.is_empty() && part.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    })
}

fn command_name(name: &str) -> bool {
    let alnum = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit();
    name.bytes().next().is_some_and(alnum)
        && name.bytes().all(|b| alnum(b) || b == b'_' || b == b'-')
}

fn read_module_groups(source: &str) -> Vec<ModuleGroup> {
    let mut json = GroupJson { rest: source };
    let mut eager = Vec::new();
    let mut groups = Vec::new();
    json.fields(["eagerPrefixes", "groups"], |json, key| match key {
        "eagerPrefixes" => eager = json.strings(),
        "groups" => json.entries('[', ']', |json| {
            assert!(groups.len() < 32, "lazy groups.json: at most 32 groups");
            let mut group = ModuleGroup::default();
            json.fields(["name", "commands", "symbolPrefixes", "dependsOn"], |json, field| match field {
                "name" => group.name = json.string(),
                "commands" => group.commands = json.strings(),
                "symbolPrefixes" => group.prefixes = json.strings(),
                "dependsOn" => group.dependencies = json.strings(),
                _ => unreachable!(),
            });
            groups.push(group);
        }),
        _ => unreachable!(),
    });
    json.whitespace();
    assert!(json.rest.is_empty(), "lazy groups.json: trailing input");
    assert!(!groups.is_empty(), "lazy groups.json: expected at least one group");

    let mut names = HashSet::new();
    let mut commands = HashSet::new();
    let mut prefixes = eager.iter().map(String::as_str).collect::<Vec<_>>();
    for group in &groups {
        assert!(group_name(&group.name), "lazy groups.json: invalid group name");
        assert!(names.insert(&group.name), "lazy groups.json: duplicate group name {}", group.name);
        assert!(!group.commands.is_empty(), "lazy groups.json: empty commands for {}", group.name);
        for command in &group.commands {
            assert!(command_name(command), "lazy groups.json: invalid command name {command:?}");
            assert!(commands.insert(command), "lazy groups.json: duplicate command name {command}");
        }
        assert!(!group.prefixes.is_empty(), "lazy groups.json: empty symbolPrefixes for {}", group.name);
        prefixes.extend(group.prefixes.iter().map(String::as_str));
        let mut dependencies = HashSet::new();
        for dependency in &group.dependencies {
            assert!(group_name(dependency), "lazy groups.json: invalid dependsOn name {dependency:?}");
            assert!(dependencies.insert(dependency), "lazy groups.json: duplicate dependsOn name {dependency}");
        }
    }
    for prefix in &prefixes {
        assert!(
            !prefix.is_empty() && !prefix.chars().any(|ch| ch.is_whitespace() || ch.is_control() || ch == '\u{feff}'),
            "lazy groups.json: invalid symbol prefix {prefix:?}"
        );
    }
    prefixes.sort_unstable();
    assert!(
        prefixes.windows(2).all(|pair| !pair[1].starts_with(pair[0])),
        "lazy groups.json: overlapping symbol prefixes"
    );
    groups
}

fn dependency_mask(
    groups: &[ModuleGroup],
    indices: &HashMap<&str, usize>,
    masks: &mut [u32],
    index: usize,
    active: u32,
) -> u32 {
    let bit = 1u32 << index;
    assert!(active & bit == 0, "lazy groups.json: dependsOn cycle at {}", groups[index].name);
    if masks[index] != 0 {
        return masks[index];
    }
    let mut mask = bit;
    for dependency in &groups[index].dependencies {
        let target = *indices.get(dependency.as_str())
            .unwrap_or_else(|| panic!("lazy groups.json: unknown dependsOn group {dependency}"));
        mask |= dependency_mask(groups, indices, masks, target, active | bit);
    }
    masks[index] = mask;
    mask
}

fn write_module_masks(source: &str, out: &mut String) {
    let groups = read_module_groups(source);
    let indices = groups.iter().enumerate().map(|(i, group)| (group.name.as_str(), i)).collect();
    let mut masks = vec![0; groups.len()];
    for index in 0..groups.len() {
        dependency_mask(&groups, &indices, &mut masks, index, 0);
    }

    let mut bits = Vec::new();
    for (index, group) in groups.iter().enumerate() {
        let mut named = false;
        for command in &group.commands {
            let constant = match command.as_str() {
                "jq" => "MODULE_JQ",
                "yq" => "MODULE_YQ",
                _ => continue,
            };
            writeln!(out, "#[cfg(feature = \"split-loader\")]\npub(crate) const {constant}: u32 = 1 << {index};").unwrap();
            bits.push(constant.to_owned());
            named = true;
        }
        if !named {
            bits.push(format!("(1 << {index})"));
        }
    }
    writeln!(out, "#[cfg(feature = \"split-loader\")]\npub(crate) const MODULE_BITS: u32 = {};", bits.join(" | ")).unwrap();
    out.push_str("#[cfg(feature = \"split-loader\")]\npub(crate) fn cmd_module_mask(name: &str) -> u32 {\n    match name {\n");
    for (group, mask) in groups.iter().zip(masks) {
        for command in &group.commands {
            writeln!(out, "        {command:?} => {mask},").unwrap();
        }
    }
    out.push_str("        _ => 0,\n    }\n}\n");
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
