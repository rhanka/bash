//! `complete` and `compopt` builtins (L6b-1 S6, spec section 5.7): the
//! completion-spec registry only stores specs; nothing here ever runs one.
use super::completion::COMPLETE_OPTS;
use super::xform::quote_shell_word;
use super::*;
use crate::mem::{Budget, KBox, KBytes, KVec, MemResult, TryClone};
use crate::util::bytes_in;

/// The registry pair a subshell saves aside: named specs in registration
/// order and the `-D` spec.
pub(super) type CompRegistry = (KVec<(KBytes, CompSpec)>, Option<KBox<CompSpec>>);

fn opt_valid(name: &[u8]) -> bool {
    let mut rest = COMPLETE_OPTS;
    while !rest.is_empty() {
        match rest.iter().position(|&b| b == 0) {
            Some(i) => {
                if rest.get(..i) == Some(name) {
                    return true;
                }
                rest = rest.get(i + 1..).unwrap_or(b"");
            }
            None => return rest == name,
        }
    }
    false
}

/// One `-p` line: `complete` fields in `-o`/`-A`/`-W`/`-F`/`-C` order (Case 44),
/// then the quoted name, or ` -D` for the default spec.
fn spec_line(name: Option<&[u8]>, spec: &CompSpec, line: &mut KBytes) -> Result<(), Fail> {
    line.try_extend_from_slice(b"complete")?;
    for o in spec.options.iter() {
        line.try_extend_from_slice(b" -o ")?;
        quote_shell_word(o, &mut line)?;
    }
    let field = |line: &mut KBytes, flag: &[u8], v: &Option<KBytes>| -> Result<(), Fail> {
        if let Some(v) = v {
            line.try_extend_from_slice(flag)?;
            quote_shell_word(v, line)?;
        }
        Ok(())
    };
    field(&mut line, b" -A ", &spec.action)?;
    field(&mut line, b" -W ", &spec.wordlist)?;
    field(&mut line, b" -F ", &spec.function)?;
    field(&mut line, b" -C ", &spec.command)?;
    match name {
        Some(n) => {
            line.try_push(b' ')?;
            quote_shell_word(n, &mut line)?;
        }
        None => line.try_extend_from_slice(b" -D")?,
    }
    line.try_push(b'\n')?;
    Ok(())
}

/// One stored completion spec (§4.2): the last `-W`/`-F`/`-C`/`-A` values and
/// every `-o` in registration order. `-G`/`-X`/`-P`/`-S` are never stored.
pub(super) struct CompSpec {
    pub(super) wordlist: Option<KBytes>,
    pub(super) function: Option<KBytes>,
    pub(super) command: Option<KBytes>,
    pub(super) action: Option<KBytes>,
    pub(super) options: KVec<KBytes>,
}

impl CompSpec {
    pub(super) fn new_in(live: &Budget) -> Self {
        CompSpec { wordlist: None, function: None, command: None, action: None, options: KVec::new_in(live) }
    }
}

impl TryClone for CompSpec {
    fn try_clone(&self) -> MemResult<Self> {
        let field = |f: &Option<KBytes>| -> MemResult<Option<KBytes>> {
            f.as_ref().map(|b| b.try_clone()).transpose()
        };
        let mut options = KVec::new_in(self.options.budget());
        for o in self.options.iter() {
            options.try_push(o.try_clone()?)?;
        }
        Ok(CompSpec {
            wordlist: field(&self.wordlist)?,
            function: field(&self.function)?,
            command: field(&self.command)?,
            action: field(&self.action)?,
            options,
        })
    }
}

impl CompSpec {
    /// Work units of cloning this spec (subshell save, §4.3).
    fn cost(&self) -> u64 {
        let bytes = |b: &KBytes| 1 + (b.len() / BYTE_CHUNK) as u64;
        let field = |f: &Option<KBytes>| f.as_ref().map_or(0, bytes);
        1 + field(&self.wordlist) + field(&self.function) + field(&self.command) + field(&self.action)
            + self.options.iter().map(bytes).sum::<u64>()
    }
}

impl Fiber {
    /// Work units of cloning the whole registry (subshell save, §4.3).
    pub(super) fn comp_cost(&self) -> u64 {
        let mut cost = self.vm.comp_default.as_ref().map_or(0, |d| d.cost());
        for (name, spec) in self.vm.comps.iter() {
            cost += 1 + (name.len() / BYTE_CHUNK) as u64 + spec.cost();
        }
        cost
    }

    /// Clones the registry aside for a subshell boundary (Case 48: pipeline
    /// stages and substitutions share the live registry instead).
    pub(super) fn save_comps(&self) -> Result<CompRegistry, Fail> {
        let mut comps = KVec::with_capacity_in(self.vm.comps.len(), &self.live)?;
        for (name, spec) in self.vm.comps.iter() {
            comps.try_push((name.try_clone()?, spec.try_clone()?))?;
        }
        let default = self.vm.comp_default.as_ref().map(|d| d.try_clone()).transpose()?;
        Ok((comps, default))
    }

    /// Index of `name` in the registry, charging one work unit per entry
    /// examined (registries are script-sized; the scan is linear).
    fn comp_find(&self, name: &[u8]) -> Result<Option<usize>, Fail> {
        for (i, (n, _)) in self.vm.comps.iter().enumerate() {
            self.charge_work(1 + n.len() as u64 / BYTE_CHUNK as u64)?;
            if n.as_slice() == name {
                return Ok(Some(i));
            }
        }
        Ok(None)
    }

    /// Inserts `spec` under `name`; replacement keeps the original position.
    fn register_spec(&mut self, name: &[u8], spec: CompSpec) -> Result<(), Fail> {
        match self.comp_find(name)? {
            Some(i) => {
                if let Some(entry) = self.vm.comps.get_mut(i) {
                    entry.1 = spec;
                }
                Ok(())
            }
            None => Ok(self.vm.comps.try_push((bytes_in(name, &self.live)?, spec))?),
        }
    }

    /// Drops `name` from the registry, if present.
    fn unregister_spec(&mut self, name: &[u8]) {
        let mut i = 0;
        while i < self.vm.comps.len() {
            if self.vm.comps.get(i).map(|e| e.0.as_slice()) == Some(name) {
                drop(self.vm.comps.remove(i));
            } else {
                i += 1;
            }
        }
    }

    fn comp_diag(&mut self, parts: &[&[u8]], code: i32) -> Result<(), Fail> {
        for p in parts {
            self.write_out(Chan::Stderr, p)?;
        }
        self.write_out(Chan::Stderr, b"\n")?;
        self.last_exit = code;
        Ok(())
    }

    /// `complete -p` printing: borrow each spec only to build its line, then
    /// write it out, so no whole listing is ever materialised (§4.3).
    fn print_comps(&mut self, args: &[KBytes], names: &[usize]) -> Result<(), Fail> {
        let mut line = KBytes::new_in(&self.scratch);
        if names.is_empty() {
            let mut pos = 0;
            while pos < self.vm.comps.len() {
                line.clear();
                let ready = match self.vm.comps.get(pos) {
                    Some((name, spec)) => {
                        spec_line(Some(name), spec, &mut line)?;
                        true
                    }
                    None => false,
                };
                pos += 1;
                if ready {
                    self.charge_work(1 + line.len() as u64 / BYTE_CHUNK as u64)?;
                    self.write_out(Chan::Stdout, &line)?;
                }
            }
            line.clear();
            let has_def = match self.vm.comp_default.as_ref() {
                Some(def) => {
                    spec_line(None, def, &mut line)?;
                    true
                }
                None => false,
            };
            if has_def {
                self.write_out(Chan::Stdout, &line)?;
            }
            self.last_exit = 0;
            return Ok(());
        }
        for &idx in names {
            let name = args.get(idx).map(KBytes::as_slice).unwrap_or(b"");
            let found = self.comp_find(name)?;
            line.clear();
            match found.and_then(|i| self.vm.comps.get(i)) {
                Some((n, spec)) => spec_line(Some(n), spec, &mut line)?,
                None => {
                    self.comp_diag(&[b"complete: ", name, b": no completion specification"], 1)?;
                    return Ok(());
                }
            }
            self.write_out(Chan::Stdout, &line)?;
        }
        self.last_exit = 0;
        Ok(())
    }

    /// `compopt`: apply the scanned `-o`/`+o` edits to each named spec.
    fn exec_compopt(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let mut ops: KVec<(bool, usize)> = KVec::new_in(&self.scratch);
        let mut names: KVec<usize> = KVec::new_in(&self.scratch);
        let mut end_of_opts = false;
        let mut i = 0;
        while let Some(arg) = args.get(i) {
            let a = arg.as_slice();
            self.charge_work(1 + a.len() as u64 / BYTE_CHUNK as u64)?;
            i += 1;
            if end_of_opts {
                names.try_push(i - 1)?;
            } else if a == b"--" {
                end_of_opts = true;
            } else if a == b"-o" || a == b"+o" {
                let Some(v) = args.get(i) else {
                    return self.comp_diag(&[b"compopt: ", a, b": option requires an argument"], 2);
                };
                if !opt_valid(v) {
                    return self.comp_diag(&[b"compopt: ", v, b": invalid option name"], 2);
                }
                ops.try_push((a == b"-o", i))?;
                i += 1;
            } else if a.first() == Some(&b'-') {
                // Any other dash word is ignored (Case 47: `-onospace`, `-p`).
            } else {
                names.try_push(i - 1)?;
            }
        }
        if names.is_empty() {
            return self.comp_diag(&[b"compopt: not currently executing completion function"], 1);
        }
        for &idx in &names {
            let name = args.get(idx).map(KBytes::as_slice).unwrap_or(b"");
            self.charge_work(1 + name.len() as u64 / BYTE_CHUNK as u64)?;
            if self.comp_find(name)?.is_none() {
                self.register_spec(name, CompSpec::new_in(&self.live))?;
            }
            let Some(at) = self.comp_find(name)? else { continue };
            let (_key, mut spec) = self.vm.comps.remove(at);
            for &(add, v_idx) in ops.iter() {
                let Some(v) = args.get(v_idx).map(KBytes::as_slice) else { continue };
                if add {
                    if !spec.options.iter().any(|o| o.as_slice() == v) {
                        spec.options.try_push(bytes_in(v, &self.live)?)?;
                    }
                } else {
                    let mut j = 0;
                    while j < spec.options.len() {
                        if spec.options.get(j).map(KBytes::as_slice) == Some(v) {
                            drop(spec.options.remove(j));
                        } else {
                            j += 1;
                        }
                    }
                }
            }
            self.vm.comps.try_insert(at, (bytes_in(name, &self.live)?, spec))?;
        }
        self.last_exit = 0;
        Ok(())
    }

    /// `complete` (spec section 5.7.1 as pinned by Cases 44–46): exact
    /// two-byte value words consume the next argument; exact `-p`/`-r` set
    /// the mode (remove beats print); `-D` flags the default spec; every
    /// other dash word is ignored and registration proceeds.
    #[inline(never)]
    pub(super) fn exec_complete_builtin(&mut self, args: &[KBytes], compopt: bool) -> Result<(), Fail> {
        if compopt {
            return self.exec_compopt(args);
        }
        let mut spec = CompSpec::new_in(&self.live);
        let mut names: KVec<usize> = KVec::new_in(&self.scratch);
        let (mut print, mut remove, mut default, mut seen_f, mut end_of_opts) = (false, false, false, false, false);
        let mut i = 0;
        while let Some(arg) = args.get(i) {
            let a = arg.as_slice();
            self.charge_work(1 + a.len() as u64 / BYTE_CHUNK as u64)?;
            i += 1;
            if end_of_opts {
                names.try_push(i - 1)?;
                continue;
            }
            match a {
                b"--" => end_of_opts = true,
                b"-p" => print = true,
                b"-r" => remove = true,
                b"-D" => default = true,
                b"-E" | b"-I" => {}
                b"-W" | b"-F" | b"-C" | b"-A" | b"-G" | b"-X" | b"-P" | b"-S" | b"-o" => {
                    let Some(v) = args.get(i).map(KBytes::as_slice) else {
                        return self.comp_diag(&[b"complete: ", a, b": option requires an argument"], 2);
                    };
                    i += 1;
                    match a.get(1) {
                        Some(b'W') => spec.wordlist = Some(bytes_in(v, &self.live)?),
                        Some(b'F') => {
                            spec.function = Some(bytes_in(v, &self.live)?);
                            seen_f = true;
                        }
                        Some(b'C') => spec.command = Some(bytes_in(v, &self.live)?),
                        Some(b'A') => spec.action = Some(bytes_in(v, &self.live)?),
                        Some(b'o') => {
                            if !opt_valid(v) {
                                return self.comp_diag(&[b"complete: ", v, b": invalid option name"], 2);
                            }
                            spec.options.try_push(bytes_in(v, &self.live)?)?;
                        }
                        _ => {} // `-G`/`-X`/`-P`/`-S` consume and vanish.
                    }
                }
                _ if a.first() == Some(&b'-') => {}
                _ => names.try_push(i - 1)?,
            }
        }
        if remove {
            if names.is_empty() {
                self.vm.comps.clear();
                self.vm.comp_default = None;
            } else {
                for &idx in &names {
                    if let Some(n) = args.get(idx).map(KBytes::as_slice) {
                        self.unregister_spec(n);
                    }
                }
            }
            self.last_exit = 0;
            return Ok(());
        }
        if print {
            return self.print_comps(args, &names);
        }
        if default {
            self.vm.comp_default = Some(KBox::try_new_in(spec, &self.live).map_err(|(_, e)| e)?);
            self.last_exit = 0;
            return Ok(());
        }
        if names.is_empty() {
            if seen_f {
                return self.comp_diag(&[b"complete: -F: option requires a command name"], 2);
            }
            self.last_exit = 0;
            return Ok(());
        }
        let total = names.len();
        for (pos, &idx) in names.iter().enumerate() {
            let Some(name) = args.get(idx) else { continue };
            self.charge_work(1 + name.len() as u64 / BYTE_CHUNK as u64)?;
            let value = if pos + 1 == total {
                core::mem::replace(&mut spec, CompSpec::new_in(&self.live))
            } else {
                spec.try_clone()?
            };
            self.register_spec(name, value)?;
        }
        self.last_exit = 0;
        Ok(())
    }
}
