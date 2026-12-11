//! `complete` and `compopt` builtins (L6b-1 S6, spec section 5.7): the
//! completion-spec registry only stores specs; nothing here ever runs one.
//!
//! Storage shape (size gate r10: zero new drop-glue types): the registry is
//! a `KVec<(KBytes, KBytes)>` of command name to encoded spec blob, plus one
//! encoded blob for the `-D` default (empty bytes = no default spec). A blob
//! is the four optional fields (`action`, `wordlist`, `function`, `command`;
//! flag byte, length, bytes) then every `-o` option (count, length, bytes).
use super::completion::COMPLETE_OPTS;
use super::xform::quote_shell_word;
use super::*;
use crate::mem::{KBytes, KVec, TryClone};
use crate::util::bytes_in;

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

/// Renders the stored suffix of a `-p` line in print order (`-o` options,
/// then `-A`, `-W`, `-F`, `-C`) so printing is a plain concatenation.
/// Validated `-o` names are bare words and need no quoting.
fn render_spec(
    out: &mut KBytes,
    options: &KVec<KBytes>,
    action: Option<&[u8]>,
    wordlist: Option<&[u8]>,
    function: Option<&[u8]>,
    command: Option<&[u8]>,
) -> Result<(), Fail> {
    for o in options.iter() {
        out.try_extend_from_slice(b" -o ")?;
        out.try_extend_from_slice(o)?;
    }
    let field = |out: &mut KBytes, flag: &[u8], v: Option<&[u8]>| -> Result<(), Fail> {
        if let Some(v) = v {
            out.try_extend_from_slice(flag)?;
            quote_shell_word(v, out)?;
        }
        Ok(())
    };
    field(out, b" -A ", action)?;
    field(out, b" -W ", wordlist)?;
    field(out, b" -F ", function)?;
    field(out, b" -C ", command)?;
    Ok(())
}

fn put_len(out: &mut KBytes, n: usize) -> Result<(), Fail> {
    Ok(out.try_extend_from_slice(&(n as u32).to_le_bytes())?)
}

fn get_len(b: &[u8], pos: &mut usize) -> usize {
    let mut v = 0usize;
    for i in 0..4 {
        v |= (*b.get(*pos + i).unwrap_or(&0) as usize) << (8 * i);
    }
    *pos += 4;
    v
}

/// Borrowed view of one encoded spec blob (no owned parts).
struct SpecView<'a> {
    wordlist: Option<&'a [u8]>,
    function: Option<&'a [u8]>,
    command: Option<&'a [u8]>,
    action: Option<&'a [u8]>,
    opts: &'a [u8],
}

fn enc_field(out: &mut KBytes, v: Option<&[u8]>) -> Result<(), Fail> {
    match v {
        None => out.try_push(0)?,
        Some(b) => {
            out.try_push(1)?;
            put_len(out, b.len())?;
            out.try_extend_from_slice(b)?;
        }
    }
    Ok(())
}

fn enc_spec(
    out: &mut KBytes,
    action: Option<&[u8]>,
    wordlist: Option<&[u8]>,
    function: Option<&[u8]>,
    command: Option<&[u8]>,
    options: &KVec<KBytes>,
) -> Result<(), Fail> {
    enc_field(out, action)?;
    enc_field(out, wordlist)?;
    enc_field(out, function)?;
    enc_field(out, command)?;
    put_len(out, options.len())?;
    for o in options.iter() {
        put_len(out, o.len())?;
        out.try_extend_from_slice(o)?;
    }
    Ok(())
}

fn dec_field<'a>(b: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let flag = b.get(*pos).copied().unwrap_or(0);
    *pos += 1;
    if flag == 0 {
        return None;
    }
    let n = get_len(b, pos);
    let s = b.get(*pos..*pos + n).unwrap_or(b"");
    *pos += n;
    Some(s)
}

fn spec_view(blob: &[u8]) -> SpecView<'_> {
    let mut pos = 0;
    let action = dec_field(blob, &mut pos);
    let wordlist = dec_field(blob, &mut pos);
    let function = dec_field(blob, &mut pos);
    let command = dec_field(blob, &mut pos);
    SpecView { wordlist, function, command, action, opts: blob.get(pos..).unwrap_or(b"") }
}

/// Sequential walk over the encoded options (count, then length+bytes each):
/// one pass, no repeated scans.
fn opts_walk(opts: &[u8], mut f: impl FnMut(&[u8]) -> Result<(), Fail>) -> Result<(), Fail> {
    let mut p = 0;
    let count = get_len(opts, &mut p);
    for _ in 0..count {
        let n = get_len(opts, &mut p);
        f(opts.get(p..p + n).unwrap_or(b""))?;
        p += n;
    }
    Ok(())
}

/// One `-p` line: `complete` fields in `-o`/`-A`/`-W`/`-F`/`-C` order (Case 44),
/// then the quoted name, or ` -D` for the default spec.
fn spec_line(name: Option<&[u8]>, view: &SpecView<'_>, out: &mut KBytes) -> Result<(), Fail> {
    out.try_extend_from_slice(b"complete")?;
    opts_walk(view.opts, |o| {
        out.try_extend_from_slice(b" -o ")?;
        quote_shell_word(o, out)
    })?;
    let field = |out: &mut KBytes, flag: &[u8], v: Option<&[u8]>| -> Result<(), Fail> {
        if let Some(v) = v {
            out.try_extend_from_slice(flag)?;
            quote_shell_word(v, out)?;
        }
        Ok(())
    };
    field(out, b" -A ", view.action)?;
    field(out, b" -W ", view.wordlist)?;
    field(out, b" -F ", view.function)?;
    field(out, b" -C ", view.command)?;
    match name {
        Some(n) => {
            out.try_push(b' ')?;
            quote_shell_word(n, out)?;
        }
        None => out.try_extend_from_slice(b" -D")?,
    }
    out.try_push(b'\n')?;
    Ok(())
}

impl Fiber {
    /// Work units of cloning the whole registry (subshell save, §4.3).
    pub(super) fn comp_cost(&self) -> u64 {
        let mut cost = 1 + (self.vm.comp_default.len() / BYTE_CHUNK) as u64;
        for (name, blob) in self.vm.comps.iter() {
            cost += 1 + (name.len() / BYTE_CHUNK) as u64 + (blob.len() / BYTE_CHUNK) as u64;
        }
        cost
    }

    /// Clones the registry into caller-provided storage for a subshell
    /// boundary (Case 48: pipeline stages and substitutions share the live
    /// registry instead).
    pub(super) fn save_comps(&self, comps: &mut KVec<(KBytes, KBytes)>, def: &mut KBytes) -> Result<(), Fail> {
        for (name, blob) in self.vm.comps.iter() {
            comps.try_push((name.try_clone()?, blob.try_clone()?))?;
        }
        *def = self.vm.comp_default.try_clone()?;
        Ok(())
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

    /// Stores `blob` under `name`; replacement keeps the original position.
    fn register_blob(&mut self, name: &[u8], blob: &[u8]) -> Result<(), Fail> {
        match self.comp_find(name)? {
            Some(i) => {
                let encoded = bytes_in(blob, &self.live)?;
                if let Some(entry) = self.vm.comps.get_mut(i) {
                    entry.1 = encoded;
                }
                Ok(())
            }
            None => Ok(self.vm.comps.try_push((bytes_in(name, &self.live)?, bytes_in(blob, &self.live)?))?),
        }
    }

    /// Stores the empty spec under `name` (compopt creation path).
    fn register_empty(&mut self, name: &[u8]) -> Result<(), Fail> {
        self.register_blob(name, b"")
    }

    /// Drops `name` from the registry, if present, charging prospectively
    /// for each entry examined.
    fn unregister_spec(&mut self, name: &[u8]) -> Result<(), Fail> {
        let mut i = 0;
        while i < self.vm.comps.len() {
            let Some((n, b)) = self.vm.comps.get(i) else { break };
            self.charge_work(1 + (n.len() + b.len()) as u64 / BYTE_CHUNK as u64)?;
            if n.as_slice() == name {
                drop(self.vm.comps.remove(i));
            } else {
                i += 1;
            }
        }
        Ok(())
    }

    fn comp_diag(&mut self, parts: &[&[u8]], code: i32) -> Result<(), Fail> {
        for p in parts {
            self.write_out(Chan::Stderr, p)?;
        }
        self.write_out(Chan::Stderr, b"\n")?;
        self.last_exit = code;
        Ok(())
    }

    /// `complete -p` printing: borrow each blob only to build its line, then
    /// write it out, so no whole listing is ever materialised (§4.3).
    fn print_comps(&mut self, args: &[KBytes], names: &[usize]) -> Result<(), Fail> {
        let mut line = KBytes::new_in(&self.scratch);
        if names.is_empty() {
            let mut pos = 0;
            while pos < self.vm.comps.len() {
                line.clear();
                let ready = match self.vm.comps.get(pos) {
                    Some((name, blob)) => {
                        self.charge_work(1 + (name.len() + blob.len()) as u64 / BYTE_CHUNK as u64)?;
                        line.try_extend_from_slice(b"complete")?;
                        line.try_extend_from_slice(blob)?;
                        line.try_push(b' ')?;
                        quote_shell_word(name, &mut line)?;
                        line.try_push(b'\n')?;
                        true
                    }
                    None => false,
                };
                pos += 1;
                if ready {
                    self.write_out(Chan::Stdout, &line)?;
                }
            }
            if !self.vm.comp_default.is_empty() {
                self.charge_work(1 + self.vm.comp_default.len() as u64 / BYTE_CHUNK as u64)?;
                line.clear();
                line.try_extend_from_slice(b"complete")?;
                line.try_extend_from_slice(self.vm.comp_default.get(1..).unwrap_or(b""))?;
                line.try_extend_from_slice(b" -D\n")?;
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
                Some((n, blob)) => {
                    self.charge_work(1 + (n.len() + blob.len()) as u64 / BYTE_CHUNK as u64)?;
                    line.try_extend_from_slice(b"complete")?;
                    line.try_extend_from_slice(blob)?;
                    line.try_push(b' ')?;
                    quote_shell_word(n, &mut line)?;
                    line.try_push(b'\n')?;
                }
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
                self.charge_work(1 + v.len() as u64 / BYTE_CHUNK as u64)?;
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
                self.register_empty(name)?;
            }
            let Some(at) = self.comp_find(name)? else { continue };
            let mut blob = KBytes::new_in(&self.live);
            {
                let Some((_, entry_blob)) = self.vm.comps.get(at) else { continue };
                let mut options: KVec<KBytes> = KVec::new_in(&self.live);
                let mut pos = 0;
                while entry_blob.get(pos..).is_some_and(|r| r.starts_with(b" -o ")) {
                    self.charge_work(1)?;
                    let start = pos + 4;
                    let end = entry_blob
                        .get(start..)
                        .and_then(|r| r.iter().position(|&c| c == b' '))
                        .map_or(entry_blob.len(), |e| start + e);
                    options.try_push(bytes_in(entry_blob.get(start..end).unwrap_or(b""), &self.live)?)?;
                    pos = end;
                }
                let rest = entry_blob.get(pos..).unwrap_or(b"");
                for &(add, v_idx) in ops.iter() {
                    let Some(v) = args.get(v_idx).map(KBytes::as_slice) else { continue };
                    self.charge_work(1 + v.len() as u64 / BYTE_CHUNK as u64)?;
                    if add {
                        let mut present = false;
                        for o in options.iter() {
                            self.charge_work(1)?;
                            if o.as_slice() == v {
                                present = true;
                                break;
                            }
                        }
                        if !present {
                            options.try_push(bytes_in(v, &self.live)?)?;
                        }
                    } else {
                        let mut j = 0;
                        while j < options.len() {
                            self.charge_work(1)?;
                            if options.get(j).map(KBytes::as_slice) == Some(v) {
                                drop(options.remove(j));
                            } else {
                                j += 1;
                            }
                        }
                    }
                }
                for o in options.iter() {
                    blob.try_extend_from_slice(b" -o ")?;
                    blob.try_extend_from_slice(o)?;
                }
                blob.try_extend_from_slice(rest)?;
            }
            self.register_blob(name, &blob)?;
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
        let (mut wordlist, mut function, mut command, mut action): (Option<KBytes>, Option<KBytes>, Option<KBytes>, Option<KBytes>) =
            (None, None, None, None);
        let mut options: KVec<KBytes> = KVec::new_in(&self.live);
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
                    self.charge_work(1 + v.len() as u64 / BYTE_CHUNK as u64)?;
                    i += 1;
                    match a.get(1) {
                        Some(b'W') => wordlist = Some(bytes_in(v, &self.live)?),
                        Some(b'F') => {
                            function = Some(bytes_in(v, &self.live)?);
                            seen_f = true;
                        }
                        Some(b'C') => command = Some(bytes_in(v, &self.live)?),
                        Some(b'A') => action = Some(bytes_in(v, &self.live)?),
                        Some(b'o') => {
                            if !opt_valid(v) {
                                return self.comp_diag(&[b"complete: ", v, b": invalid option name"], 2);
                            }
                            options.try_push(bytes_in(v, &self.live)?)?;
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
                self.charge_work(self.comp_cost())?;
                self.vm.comps.clear();
                self.vm.comp_default.clear();
            } else {
                for &idx in &names {
                    if let Some(n) = args.get(idx).map(KBytes::as_slice) {
                        self.unregister_spec(n)?;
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
            self.vm.comp_default.clear();
            self.vm.comp_default.try_push(1)?;
            render_spec(
                &mut self.vm.comp_default,
                &options,
                action.as_ref().map(KBytes::as_slice),
                wordlist.as_ref().map(KBytes::as_slice),
                function.as_ref().map(KBytes::as_slice),
                command.as_ref().map(KBytes::as_slice),
            )?;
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
        let mut blob = KBytes::new_in(&self.live);
        render_spec(
            &mut blob,
            &options,
            action.as_ref().map(KBytes::as_slice),
            wordlist.as_ref().map(KBytes::as_slice),
            function.as_ref().map(KBytes::as_slice),
            command.as_ref().map(KBytes::as_slice),
        )?;
        for &idx in &names {
            let Some(name) = args.get(idx) else { continue };
            self.charge_work(1 + name.len() as u64 / BYTE_CHUNK as u64)?;
            self.register_blob(name, &blob)?;
        }
        self.last_exit = 0;
        Ok(())
    }
}
