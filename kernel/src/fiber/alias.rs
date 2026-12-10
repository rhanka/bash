//! `alias`/`unalias` builtins and exec-time alias expansion (L6b-1 S3, §5.4, §4.4).
use super::*;
use crate::util::bytes_in;

const ALIAS_PREFIX: &[u8] = b"BASH_ALIAS_";

fn alias_key(name: &[u8], live: &Budget) -> Result<KBytes, Fail> {
    let mut key = KBytes::with_capacity_in(ALIAS_PREFIX.len() + name.len(), live)?;
    key.try_extend_from_slice(ALIAS_PREFIX)?;
    key.try_extend_from_slice(name)?;
    Ok(key)
}

impl Fiber {
    fn alias_set(&mut self, name: &[u8], value: &[u8]) -> Result<(), Fail> {
        let key = alias_key(name, &self.live)?;
        let exported = self.env.get(&key).is_some_and(|e| e.exported);
        self.env.set(&key, value, exported)?;
        Ok(())
    }

    fn alias_print(&mut self, name: &[u8], value: &[u8]) -> Result<(), Fail> {
        self.write_out(Chan::Stdout, b"alias ")?;
        self.write_out(Chan::Stdout, name)?;
        self.write_out(Chan::Stdout, b"='")?;
        let mut rest = value;
        while let Some(pos) = rest.iter().position(|&b| b == b'\'') {
            self.write_out(Chan::Stdout, &rest[..pos])?;
            self.write_out(Chan::Stdout, b"'\\''")?;
            rest = &rest[pos + 1..];
        }
        self.write_out(Chan::Stdout, rest)?;
        self.write_out(Chan::Stdout, b"'\n")
    }

    fn alias_not_found(&mut self, builtin: &[u8], name: &[u8]) -> Result<(), Fail> {
        self.write_out(Chan::Stderr, builtin)?;
        self.write_out(Chan::Stderr, b": ")?;
        self.write_out(Chan::Stderr, name)?;
        self.write_out(Chan::Stderr, b": not found\n")
    }

    /// `alias` (§5.4.1): definitions apply left to right before any lookup prints.
    #[inline(never)]
    pub(super) fn exec_alias(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let dashdash = args.first().is_some_and(|a| a.as_slice() == b"--");
        let rest: &[KBytes] = if dashdash { args.get(1..).unwrap_or(&[]) } else { args };
        if rest.is_empty() {
            self.last_exit = 0;
            if dashdash {
                return Ok(());
            }
            let mut i = 0;
            while i < self.env.len() {
                let (name, value) = match self.env.entry(i) {
                    Some((n, v)) => (bytes_in(n.bytes(), &self.scratch)?, bytes_in(&v.value, &self.scratch)?),
                    None => break,
                };
                i += 1;
                self.charge_work(1 + (name.len() + value.len()) as u64 / BYTE_CHUNK as u64)?;
                if let Some(suffix) = name.as_slice().strip_prefix(ALIAS_PREFIX) {
                    let suffix = bytes_in(suffix, &self.scratch)?;
                    self.alias_print(&suffix, &value)?;
                }
            }
            return Ok(());
        }
        for arg in rest {
            self.charge_work(1 + arg.len() as u64 / BYTE_CHUNK as u64)?;
            if let Some(eq) = arg.iter().position(|&b| b == b'=') {
                let (name, value) = (&arg[..eq], &arg[eq + 1..]);
                // Copy before the env write borrows nothing; alias_set copies again into env.
                let (name, value) = (bytes_in(name, &self.scratch)?, bytes_in(value, &self.scratch)?);
                self.alias_set(&name, &value)?;
            }
        }
        let mut failed = false;
        for arg in rest {
            if arg.iter().any(|&b| b == b'=') {
                continue;
            }
            self.charge_work(1 + arg.len() as u64 / BYTE_CHUNK as u64)?;
            let key = alias_key(arg, &self.live)?;
            let value = self.env.get(&key).and_then(|e| {
                if e.value.is_empty() { None } else { Some(bytes_in(&e.value, &self.scratch)) }
            });
            match value {
                Some(Ok(value)) => self.alias_print(arg, &value)?,
                Some(Err(e)) => return Err(e.into()),
                None => {
                    self.alias_not_found(b"alias", arg)?;
                    failed = true;
                }
            }
        }
        self.last_exit = i32::from(failed);
        Ok(())
    }

    /// `unalias` (§5.4.2 as recorded): `-a` only as the first word clears all and ignores the rest.
    #[inline(never)]
    pub(super) fn exec_unalias(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        if args.is_empty() {
            self.write_out(Chan::Stderr, b"unalias: usage: unalias [-a] name [name ...]\n")?;
            self.last_exit = 1;
            return Ok(());
        }
        self.last_exit = 0;
        if args.first().is_some_and(|a| a.as_slice() == b"-a") {
            let mut i = self.env.len();
            while let Some(pos) = i.checked_sub(1) {
                i = pos;
                let is_alias = self.env.entry(pos).is_some_and(|(n, _)| n.bytes().starts_with(ALIAS_PREFIX));
                self.charge_work(1)?;
                if is_alias {
                    drop(self.env.remove_at(pos));
                }
            }
            return Ok(());
        }
        let names: &[KBytes] = if args.first().is_some_and(|a| a.as_slice() == b"--") { args.get(1..).unwrap_or(&[]) } else { args };
        let mut failed = false;
        for name in names {
            self.charge_work(1 + name.len() as u64 / BYTE_CHUNK as u64)?;
            let key = alias_key(name, &self.live)?;
            match self.env.position(&key) {
                Some(pos) => {
                    drop(self.env.remove_at(pos));
                }
                None => {
                    self.alias_not_found(b"unalias", name)?;
                    failed = true;
                }
            }
        }
        self.last_exit = i32::from(failed);
        Ok(())
    }
}
