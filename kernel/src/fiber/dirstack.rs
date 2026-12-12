//! Directory stack builtins (L6b-2): `dirs`, `pushd`, `popd`.
use super::*;

impl Fiber {
    fn dir_display(&self, path: &[u8], home: &[u8], out: &mut KBytes) -> Result<(), Fail> {
        if !home.is_empty() && path == home {
            out.try_push(b'~')?;
            return Ok(());
        }
        if !home.is_empty() && path.len() > home.len() && &path[..home.len()] == home && path[home.len()] == b'/' {
            out.try_push(b'~')?;
            out.try_extend_from_slice(&path[home.len()..])?;
            return Ok(());
        }
        out.try_extend_from_slice(path)?;
        Ok(())
    }

    fn print_dirs(&mut self, verbose: bool, long: bool, per_line: bool) -> Result<(), Fail> {
        let home_owned: Option<KBytes> = if long { None } else { self.env.get(b"HOME").map(|e| bytes_in(&e.value, &self.scratch)).transpose()? };
        let home: &[u8] = home_owned.as_deref().unwrap_or(b"");
        let mut buf = KBytes::new_in(&self.live);
        for i in 0..self.dirs.len() {
            if verbose || per_line {
                buf.clear();
            }
            if verbose {
                let mut tmp = [0u8; 20];
                buf.try_push(b' ')?;
                buf.try_extend_from_slice(crate::cmd::support::fmt_u64(i as u64, &mut tmp))?;
                buf.try_extend_from_slice(b"  ")?;
            } else if !per_line && i > 0 {
                buf.try_push(b' ')?;
            }
            self.dir_display(&self.dirs[i], home, &mut buf)?;
            if verbose || per_line {
                buf.try_push(b'\n')?;
                self.write_out(Chan::Stdout, &buf)?;
            }
        }
        if !verbose && !per_line {
            buf.try_push(b'\n')?;
            self.write_out(Chan::Stdout, &buf)?;
        }
        self.last_exit = 0;
        Ok(())
    }

    pub(super) fn exec_dir_stack(&mut self, name: &[u8], args: &[KBytes]) -> Result<(), Fail> {
        match name {
            b"dirs" => self.exec_dirs(args),
            b"pushd" => self.exec_pushd(args),
            _ => self.exec_popd(args),
        }
    }

    fn exec_dirs(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let (mut mask, mut operands, mut stopped) = (0u32, 0usize, false);
        for a in args {
            let s = a.as_slice();
            if stopped {
                operands += 1;
                continue;
            }
            if s == b"--" || s == b"-" {
                continue;
            }
            if s.len() > 1 && s[0] == b'-' {
                for &c in &s[1..] {
                    match c {
                        b'v' => mask |= 1,
                        b'l' => mask |= 2,
                        b'p' => mask |= 4,
                        b'c' => mask |= 8,
                        _ => return self.diag(&[b"dirs: -", &[c], b": invalid option"], 2),
                    }
                }
                continue;
            }
            stopped = true;
            operands += 1;
        }
        if operands > 0 {
            return self.diag(&[b"dirs: too many arguments"], 1);
        }
        self.dirs_sync_top()?;
        if mask & 8 != 0 {
            self.dirs.truncate(1);
            self.last_exit = 0;
            return Ok(());
        }
        self.print_dirs(mask & 1 != 0, mask & 2 != 0, mask & 4 != 0)
    }

    /// Operands of `pushd`/`popd` as (count, first index): any `-x` cluster before `--`
    /// is an invalid option, `--` ends options.
    fn stack_ops(&mut self, cmd: &[u8], args: &[KBytes]) -> Result<Option<(usize, Option<usize>)>, Fail> {
        let (mut count, mut first) = (0usize, None);
        let mut end = false;
        for (i, a) in args.iter().enumerate() {
            let s = a.as_slice();
            if !end && s == b"--" {
                end = true;
                continue;
            }
            if !end && s.len() > 1 && s[0] == b'-' {
                self.diag(&[cmd, b": -", &s[1..2], b": invalid option"], 2)?;
                return Ok(None);
            }
            if first.is_none() {
                first = Some(i);
            }
            count += 1;
        }
        Ok(Some((count, first)))
    }

    fn exec_pushd(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let Some((nops, first)) = self.stack_ops(b"pushd", args)? else { return Ok(()); };
        if nops > 1 {
            return self.diag(&[b"pushd: too many arguments"], 2);
        }
        self.dirs_sync_top()?;
        if nops == 0 {
            if self.dirs.len() < 3 {
                return self.diag(&[b"pushd: no other directory"], 1);
            }
            let top = bytes_in(&self.dirs[2], &self.live)?;
            let first = bytes_in(&top, &self.live)?;
            let again = bytes_in(&top, &self.live)?;
            self.dirs.try_reserve(1)?;
            self.dirs.remove(2);
            self.stack_insert(0, first)?;
            self.stack_insert(2, again)?;
            self.apply_cwd(&top, false)?;
            return self.print_dirs(false, false, false);
        }
        let Some(target) = first.map(|i| args[i].as_slice()) else { return Ok(()); };
        let resolved = self.resolve_path(&self.cwd, target)?;
        if !self.dir_exists(&resolved) {
            let mut msg = bytes_in(target, &self.scratch)?;
            msg.try_extend_from_slice(b": No such file or directory")?;
            self.last_exit = 1;
            return self.write_error(b"pushd", &msg);
        }
        let new_cwd = bytes_in(&resolved, &self.live)?;
        let old_top = bytes_in(&self.dirs[0], &self.live)?;
        self.stack_insert(0, old_top)?;
        self.apply_cwd(&new_cwd, false)?;
        self.print_dirs(false, false, false)
    }

    fn stack_insert(&mut self, at: usize, val: KBytes) -> Result<(), Fail> {
        self.dirs.try_push(KBytes::new_in(&self.live))?;
        for i in (at..self.dirs.len() - 1).rev() {
            self.dirs.as_mut_slice().swap(i, i + 1);
        }
        self.dirs.as_mut_slice()[at] = val;
        Ok(())
    }

    fn exec_popd(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let Some((nops, _)) = self.stack_ops(b"popd", args)? else { return Ok(()); };
        if nops > 0 {
            return self.diag(&[b"popd: too many arguments"], 2);
        }
        self.dirs_sync_top()?;
        if self.dirs.len() < 2 {
            return self.diag(&[b"popd: directory stack empty"], 1);
        }
        self.dirs.remove(0);
        let top = bytes_in(&self.dirs[0], &self.live)?;
        self.apply_cwd(&top, false)?;
        self.print_dirs(false, false, false)
    }

}
