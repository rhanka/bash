//! Directory stack builtins (L6b-2): `dirs`, `pushd`, `popd`.
use super::*;

impl Fiber {
    fn dir_display(&self, path: &[u8], long: bool, out: &mut KBytes) -> Result<(), Fail> {
        if !long {
            if let Some(home) = self.env.get(b"HOME").map(|e| e.value.as_slice()) {
                let home = if home.len() > 1 { home.strip_suffix(b"/").unwrap_or(home) } else { home };
                if !home.is_empty() && home != b"/" {
                    if path == home {
                        out.try_push(b'~')?;
                        return Ok(());
                    }
                    if path.len() > home.len() && &path[..home.len()] == home && path[home.len()] == b'/' {
                        out.try_push(b'~')?;
                        out.try_extend_from_slice(&path[home.len()..])?;
                        return Ok(());
                    }
                }
            }
        }
        out.try_extend_from_slice(path)?;
        Ok(())
    }

    fn print_dirs(&mut self, verbose: bool, long: bool, per_line: bool) -> Result<(), Fail> {
        let mut buf = KBytes::new_in(&self.live);
        if verbose {
            for i in 0..self.dirs.len() {
                buf.clear();
                let mut tmp = [0u8; 10];
                let mut p = 10usize;
                let mut m = i;
                loop {
                    p -= 1;
                    tmp[p] = b'0' + (m % 10) as u8;
                    m /= 10;
                    if m == 0 {
                        break;
                    }
                }
                if i < 10 {
                    buf.try_push(b' ')?;
                }
                buf.try_extend_from_slice(&tmp[p..])?;
                buf.try_extend_from_slice(b"  ")?;
                self.dir_display(&self.dirs[i], long, &mut buf)?;
                buf.try_push(b'\n')?;
                self.write_out(Chan::Stdout, &buf)?;
            }
        } else if per_line {
            for i in 0..self.dirs.len() {
                buf.clear();
                self.dir_display(&self.dirs[i], long, &mut buf)?;
                buf.try_push(b'\n')?;
                self.write_out(Chan::Stdout, &buf)?;
            }
        } else {
            buf.clear();
            for i in 0..self.dirs.len() {
                if i > 0 {
                    buf.try_push(b' ')?;
                }
                self.dir_display(&self.dirs[i], long, &mut buf)?;
            }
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

    pub(super) fn exec_dirs(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        let (mut verbose, mut long, mut per_line, mut clear, mut operands) = (false, false, false, false, 0usize);
        let mut end = false;
        for a in args {
            let a = a.as_slice();
            if end {
                operands += 1;
                continue;
            }
            if a == b"--" {
                end = true;
                continue;
            }
            if a.len() > 1 && a[0] == b'-' {
                for &c in &a[1..] {
                    match c {
                        b'v' => verbose = true,
                        b'l' => long = true,
                        b'p' => per_line = true,
                        b'c' => clear = true,
                        _ => return self.diag(&[b"dirs: -", &[c], b": invalid option"], 2),
                    }
                }
                continue;
            }
            if a == b"-" {
                continue;
            }
            operands += 1;
        }
        if operands > 0 {
            return self.diag(&[b"dirs: too many arguments"], 1);
        }
        self.dirs_sync_top()?;
        if clear {
            self.dirs.truncate(1);
            self.last_exit = 0;
            return Ok(());
        }
        self.print_dirs(verbose, long, per_line)
    }

}
