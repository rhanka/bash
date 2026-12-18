//! `complete` and `compopt` builtins (L6b-1 S6, spec section 5.7): the
//! completion-spec registry only stores specs; nothing here ever runs one.
//!
//! Storage shape (size gate r10: zero new drop-glue types): the registry is
//! a flat `KVec<KBytes>` of alternating command name and rendered spec
//! suffix (its `-p` line without the name, in print order), plus one such
//! suffix for the `-D` default prefixed with a sentinel byte (empty bytes =
//! no default spec, so a registered empty default stays distinguishable).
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
/// then every `-A` action in scan order, `-W`, `-F`, `-C`) so printing is a
/// plain concatenation. Validated `-o` names are bare words and need no
/// quoting. Repeated `-A` values accumulate (oracle-pinned; `-W`/`-F`/`-C`
/// keep only their last value).
fn render_spec(
    out: &mut KBytes,
    args: &[KBytes],
    options: &[usize],
    actions: &[usize],
    wordlist: Option<&[u8]>,
    function: Option<&[u8]>,
    command: Option<&[u8]>,
) -> Result<(), Fail> {
    for &idx in options {
        out.try_extend_from_slice(b" -o ")?;
        out.try_extend_from_slice(args.get(idx).map(KBytes::as_slice).unwrap_or(b""))?;
    }
    for &idx in actions {
        out.try_extend_from_slice(b" -A ")?;
        match args.get(idx) {
            Some(v) => quote_shell_word(v, out)?,
            None => quote_shell_word(b"", out)?,
        }
    }
    for (flag, v) in [(b" -W " as &[u8], wordlist), (b" -F ", function), (b" -C ", command)] {
        if let Some(v) = v {
            out.try_extend_from_slice(flag)?;
            quote_shell_word(v, out)?;
        }
    }
    Ok(())
}

#[inline(never)]
fn arg_at<'a>(args: &'a [KBytes], o: Option<usize>) -> Option<&'a [u8]> {
    o.and_then(|i| args.get(i)).map(KBytes::as_slice)
}

impl Fiber {
    /// Prospective work charge for touching `b` (§4.3).
    #[inline(never)]
    fn ch(&self, b: &[u8]) -> Result<(), Fail> {
        self.charge_work(1 + b.len() as u64 / BYTE_CHUNK as u64)
    }

    /// Work units of cloning the whole registry (subshell save, §4.3).
    pub(super) fn comp_cost(&self) -> u64 {
        let mut cost = 1 + (self.vm.comp_default.len() / BYTE_CHUNK) as u64;
        for e in self.vm.comps.iter() {
            cost += 1 + (e.len() / BYTE_CHUNK) as u64;
        }
        cost
    }

    /// Clones the registry into caller-provided storage for a subshell
    /// boundary (Case 48: pipeline stages and substitutions share the live
    /// registry instead).
    pub(super) fn save_comps(&self, comps: &mut KVec<KBytes>, def: &mut KBytes) -> Result<(), Fail> {
        for e in self.vm.comps.iter() {
            comps.try_push(e.try_clone()?)?;
        }
        *def = self.vm.comp_default.try_clone()?;
        Ok(())
    }

    /// Pair index of `name` in the registry (name at `2*i`, blob at
    /// `2*i + 1`), charging one work unit per entry examined.
    fn comp_find(&self, name: &[u8]) -> Result<Option<usize>, Fail> {
        let mut i = 0;
        while let Some(n) = self.vm.comps.get(i) {
            self.ch(n)?;
            if n.as_slice() == name {
                return Ok(Some(i / 2));
            }
            i += 2;
        }
        Ok(None)
    }

    /// Stores `blob` under `name`; replacement keeps the original position.
    fn register_blob(&mut self, name: &[u8], blob: &[u8]) -> Result<(), Fail> {
        match self.comp_find(name)? {
            Some(p) => {
                let encoded = bytes_in(blob, &self.live)?;
                if let Some(slot) = self.vm.comps.get_mut(2 * p + 1) {
                    *slot = encoded;
                }
                Ok(())
            }
            None => {
                let n = bytes_in(name, &self.live)?;
                let b = bytes_in(blob, &self.live)?;
                self.vm.comps.try_reserve(2)?;
                self.vm.comps.try_push(n)?;
                self.vm.comps.try_push(b)?;
                Ok(())
            }
        }
    }

    /// Stores the empty spec under `name` (compopt creation path).
    #[inline(never)]
    fn register_empty(&mut self, name: &[u8]) -> Result<(), Fail> {
        self.register_blob(name, b"")
    }

    /// Drops `name` from the registry, if present, charging prospectively
    /// for each entry examined (before the name comparison) and for the
    /// registry bytes the two removals shift (before mutating).
    #[inline(never)]
    fn unregister_spec(&mut self, name: &[u8]) -> Result<(), Fail> {
        let mut i = 0;
        while i + 1 < self.vm.comps.len() {
            let (nl, bl) = match (self.vm.comps.get(i), self.vm.comps.get(i + 1)) {
                (Some(n), Some(b)) => (n.len(), b.len()),
                _ => break,
            };
            self.charge_work(1 + (nl + bl) as u64 / BYTE_CHUNK as u64)?;
            let hit = self.vm.comps.get(i).is_some_and(|n| n.as_slice() == name);
            if hit {
                let mut shift = 0u64;
                for e in self.vm.comps.iter().skip(i + 2) {
                    shift += 1 + (e.len() / BYTE_CHUNK) as u64;
                }
                self.charge_work(2 * shift)?;
                drop(self.vm.comps.remove(i + 1));
                drop(self.vm.comps.remove(i));
            } else {
                i += 2;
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

    /// Charges prospectively for entry `at`, builds its `-p` line in `line`,
    /// and writes it out.
    #[inline(never)]
    fn print_entry(&mut self, line: &mut KBytes, at: usize) -> Result<(), Fail> {
        line.clear();
        let (Some(name), Some(blob)) = (self.vm.comps.get(2 * at), self.vm.comps.get(2 * at + 1)) else { return Ok(()) };
        self.charge_work(1 + (name.len() + blob.len()) as u64 / BYTE_CHUNK as u64)?;
        line.try_extend_from_slice(b"complete")?;
        line.try_extend_from_slice(blob)?;
        line.try_push(b' ')?;
        // Oracle-pinned: a dash-led target name prints after a `--`
        // separator (`complete -- -p`, `complete -- '-a b'`).
        if name.as_slice().first() == Some(&b'-') {
            line.try_extend_from_slice(b"-- ")?;
        }
        quote_shell_word(name, line)?;
        line.try_push(b'\n')?;
        self.write_out(Chan::Stdout, line)
    }

    /// `complete -p` printing: borrow each blob only to build its line, then
    /// write it out, so no whole listing is ever materialised (§4.3).
    #[inline(never)]
    fn print_comps(&mut self, args: &[KBytes], names: &[usize]) -> Result<(), Fail> {
        let mut line = KBytes::new_in(&self.scratch);
        if names.is_empty() {
            let mut pos = 0;
            while 2 * pos + 1 < self.vm.comps.len() {
                self.print_entry(&mut line, pos)?;
                pos += 1;
            }
            if !self.vm.comp_default.is_empty() {
                self.ch(&self.vm.comp_default)?;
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
            match self.comp_find(name)? {
                Some(at) => self.print_entry(&mut line, at)?,
                None => {
                    self.comp_diag(&[b"complete: ", name, b": no completion specification"], 1)?;
                    return Ok(());
                }
            }
        }
        self.last_exit = 0;
        Ok(())
    }

    /// `compopt`: apply the scanned `-o`/`+o` edits to each named spec.
    #[inline(never)]
    fn exec_compopt(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let mut ops: KVec<(bool, usize)> = KVec::new_in(&self.scratch);
        let mut names: KVec<usize> = KVec::new_in(&self.scratch);
        let mut end_of_opts = false;
        let mut i = 0;
        while let Some(arg) = args.get(i) {
            let a = arg.as_slice();
            self.ch(a)?;
            i += 1;
            if end_of_opts {
                names.try_push(i - 1)?;
            } else if a == b"--" {
                end_of_opts = true;
            } else if a == b"-o" || a == b"+o" {
                let Some(v) = args.get(i) else {
                    return self.comp_diag(&[b"compopt: ", a, b": option requires an argument"], 2);
                };
                self.ch(v)?;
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
            self.ch(name)?;
            if self.comp_find(name)?.is_none() {
                self.register_empty(name)?;
            }
            let Some(at) = self.comp_find(name)? else { continue };
            // Oracle-pinned: any compopt touch rebuilds the `-o` prefix as
            // an ordered set (first occurrence wins), even with no edits.
            let mut pos = 0usize;
            loop {
                let seg = {
                    let Some(blob) = self.vm.comps.get(2 * at + 1) else { break };
                    let Some(rest) = blob.get(pos..) else { break };
                    if !rest.starts_with(b" -o ") {
                        break;
                    }
                    let start = pos + 4;
                    let end = blob
                        .get(start..)
                        .and_then(|r| r.iter().position(|&c| c == b' '))
                        .map_or(blob.len(), |e| start + e);
                    let mut dup = false;
                    let mut q = 0usize;
                    while q < pos {
                        let qs = q + 4;
                        let qe = blob
                            .get(qs..)
                            .and_then(|r| r.iter().position(|&c| c == b' '))
                            .map_or(blob.len(), |e| qs + e);
                        if blob.get(qs..qe) == blob.get(start..end) {
                            dup = true;
                            break;
                        }
                        q = qe;
                    }
                    (start, end, dup, blob.len())
                };
                let (start, end, dup, blen) = seg;
                self.charge_work(1)?;
                if dup {
                    self.charge_work(1 + (blen - end) as u64 / BYTE_CHUNK as u64)?;
                    let Some(blob) = self.vm.comps.get_mut(2 * at + 1) else { break };
                    let len = blob.len();
                    blob.copy_within(end..len, start - 4);
                    blob.truncate(len - (end - (start - 4)));
                } else {
                    pos = end;
                }
            }
            for &(add, v_idx) in ops.iter() {
                let Some(v) = args.get(v_idx).map(KBytes::as_slice) else { continue };
                self.ch(v)?;
                loop {
                    let (prefix_end, hit, blen) = {
                        let Some(blob) = self.vm.comps.get(2 * at + 1) else { break };
                        let mut pos = 0;
                        let mut hit = None;
                        while blob.get(pos..).is_some_and(|r| r.starts_with(b" -o ")) {
                            self.charge_work(1)?;
                            let start = pos + 4;
                            let end = blob
                                .get(start..)
                                .and_then(|r| r.iter().position(|&c| c == b' '))
                                .map_or(blob.len(), |e| start + e);
                            if hit.is_none() && blob.get(start..end) == Some(v) {
                                hit = Some((pos, end));
                            }
                            pos = end;
                        }
                        (pos, hit, blob.len())
                    };
                    match (add, hit) {
                        (true, Some(_)) => break,
                        (true, None) => {
                            self.charge_work(1 + (blen - prefix_end) as u64 / BYTE_CHUNK as u64)?;
                            let Some(blob) = self.vm.comps.get_mut(2 * at + 1) else { break };
                            let sl = 4 + v.len();
                            let old = blob.len();
                            blob.try_resize(old + sl, 0)?;
                            blob.copy_within(prefix_end..old, prefix_end + sl);
                            blob[prefix_end..prefix_end + 4].copy_from_slice(b" -o ");
                            blob[prefix_end + 4..prefix_end + sl].copy_from_slice(v);
                            break;
                        }
                        (false, None) => break,
                        (false, Some((s, e))) => {
                            self.charge_work(1 + (blen - e) as u64 / BYTE_CHUNK as u64)?;
                            let Some(blob) = self.vm.comps.get_mut(2 * at + 1) else { break };
                            let len = blob.len();
                            blob.copy_within(e..len, s);
                            blob.truncate(len - (e - s));
                        }
                    }
                }
            }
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
        let (mut wordlist, mut function, mut command): (Option<usize>, Option<usize>, Option<usize>) = (None, None, None);
        let mut actions: KVec<usize> = KVec::new_in(&self.scratch);
        let mut options: KVec<usize> = KVec::new_in(&self.scratch);
        let mut names: KVec<usize> = KVec::new_in(&self.scratch);
        let (mut print, mut remove, mut default, mut end_of_opts) = (false, false, false, false);
        let mut i = 0;
        while let Some(arg) = args.get(i) {
            let a = arg.as_slice();
            self.ch(a)?;
            i += 1;
            if end_of_opts {
                names.try_push(i - 1)?;
                continue;
            }
            match a {
                b"--" => end_of_opts = true,
                [b'-', flag] => match flag {
                    b'p' => print = true,
                    b'r' => remove = true,
                    b'D' => default = true,
                    b'E' | b'I' => {}
                    b'W' | b'F' | b'C' | b'A' | b'G' | b'X' | b'P' | b'S' | b'o' => {
                        let Some(v) = args.get(i).map(KBytes::as_slice) else {
                            return self.comp_diag(&[b"complete: ", a, b": option requires an argument"], 2);
                        };
                        self.ch(v)?;
                        match flag {
                            b'W' => wordlist = Some(i),
                            b'F' => function = Some(i),
                            b'C' => command = Some(i),
                            b'A' => actions.try_push(i)?,
                            b'o' => {
                                if !opt_valid(v) {
                                    return self.comp_diag(&[b"complete: ", v, b": invalid option name"], 2);
                                }
                                options.try_push(i)?;
                            }
                            _ => {} // `-G`/`-X`/`-P`/`-S` consume and vanish.
                        }
                        i += 1;
                    }
                    _ => {}
                },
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
            render_spec(&mut self.vm.comp_default, args, &options, &actions, arg_at(args, wordlist), arg_at(args, function), arg_at(args, command))?;
            self.last_exit = 0;
            return Ok(());
        }
        if names.is_empty() {
            if function.is_some() {
                return self.comp_diag(&[b"complete: -F: option requires a command name"], 2);
            }
            self.last_exit = 0;
            return Ok(());
        }
        let mut blob = KBytes::new_in(&self.live);
        render_spec(&mut blob, args, &options, &actions, arg_at(args, wordlist), arg_at(args, function), arg_at(args, command))?;
        for &idx in &names {
            let Some(name) = args.get(idx) else { continue };
            self.ch(name)?;
            self.ch(&blob)?;
            self.register_blob(name, &blob)?;
        }
        self.last_exit = 0;
        Ok(())
    }
}
