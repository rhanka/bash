//! `type` builtin (L6b-2).
use super::*;

const KEYWORDS: &[u8] = b"if\0then\0else\0elif\0fi\0case\0esac\0for\0while\0until\0do\0done\0{\0}\0!\0[[\0]]\0function\0select\0time\0in";

fn is_keyword(name: &[u8]) -> bool {
    super::opts::nul_lookup(KEYWORDS, name).is_some()
}

impl Fiber {
    fn type_probe(&self, entry: &[u8], name: &[u8], hits: &mut KVec<KBytes>) -> Result<(), Fail> {
        if entry.is_empty() {
            return Ok(());
        }
        let dir = self.resolve_path(&self.cwd, entry)?;
        let cand = self.resolve_path(&dir, name)?;
        if let Ok(st) = self.shell.root.stat_normalized(&cand) {
            if st.kind == Kind::File && self.file_dispatch(&cand, name, st.mode).is_some() {
                let mut disp = KBytes::new_in(&self.live);
                disp.try_extend_from_slice(entry)?;
                disp.try_push(b'/')?;
                disp.try_extend_from_slice(name)?;
                hits.try_push(disp)?;
            }
        }
        Ok(())
    }

    fn type_files(&self, name: &[u8], all: bool) -> Result<KVec<KBytes>, Fail> {
        let mut hits = KVec::new_in(&self.live);
        let mut entries: KVec<KBytes> = KVec::new_in(&self.scratch);
        let path_val = self.env.get(b"PATH").map(|e| e.value.as_slice());
        if path_val.is_none() || (all && path_val.is_some_and(|v| v.is_empty())) {
            entries.try_push(bytes_in(b"/usr/bin", &self.scratch)?)?;
            entries.try_push(bytes_in(b"/bin", &self.scratch)?)?;
        } else if let Some(v) = path_val {
            let path = bytes_in(v, &self.scratch)?;
            for entry in path.split(|&b| b == b':') {
                if !entry.is_empty() {
                    entries.try_push(bytes_in(entry, &self.scratch)?)?;
                }
            }
        }
        for i in 0..entries.len() {
            let entry = bytes_in(&entries[i], &self.scratch)?;
            self.type_probe(&entry, name, &mut hits)?;
        }
        if !all && hits.is_empty() && self.active_command(name).is_some() {
            let mut disp = KBytes::new_in(&self.live);
            disp.try_extend_from_slice(b"/usr/bin/")?;
            disp.try_extend_from_slice(name)?;
            hits.try_push(disp)?;
        }
        Ok(hits)
    }

    fn func_source(&self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        let Some(fb) = self.vm.functions.get(name) else { return Ok(None); };
        let prog = &fb.prog;
        let ast = &prog.ast;
        let mut inner = KBytes::new_in(&self.live);
        let body = match &ast.commands[fb.body.0 as usize] {
            Command::Group { body, .. } | Command::Subshell { body, .. } => Some(*body),
            _ => None,
        };
        if let Some(body) = body {
            for (i, &sid) in ast.stmt_lists[body.range()].iter().enumerate() {
                if i > 0 {
                    inner.try_extend_from_slice(b"; ")?;
                }
                let span = ast.stmts[sid.0 as usize].source_span;
                inner.try_extend_from_slice(&prog.source[span.range()])?;
            }
        }
        Ok(Some(inner))
    }

    pub(super) fn exec_type(&mut self, args: &[KBytes]) -> Result<(), Fail> {
        enum Hit {
            Keyword,
            Function(KBytes),
            Builtin,
            File(KBytes),
        }
        let (mut all, mut tflag, mut pflag, mut pbig) = (false, false, false, false);
        let mut idx = 0usize;
        while let Some(a) = args.get(idx) {
            let s = a.as_slice();
            if s == b"--" {
                idx += 1;
                break;
            }
            if s.len() > 1 && s[0] == b'-' {
                for &c in &s[1..] {
                    match c {
                        b'a' => all = true,
                        b't' => tflag = true,
                        b'p' => pflag = true,
                        b'P' => pbig = true,
                        _ => {}
                    }
                }
                idx += 1;
                continue;
            }
            break;
        }
        let names = &args[idx..];
        if names.is_empty() {
            self.last_exit = 0;
            return Ok(());
        }
        let mut failed = false;
        let mut found_any = false;
        for name_arg in names {
            let name = bytes_in(name_arg, &self.scratch)?;
            if name.contains(&b'/') {
                let resolved = self.resolve_path(&self.cwd, &name)?;
                let stat = self.shell.root.stat_normalized(&resolved);
                let exec = stat.as_ref().is_ok_and(|st| {
                    st.kind == Kind::File && self.file_dispatch(&resolved, &name, st.mode).is_some()
                });
                if exec {
                    found_any = true;
                    if pflag || pbig {
                        self.write_parts(Chan::Stdout, &[&name, b"\n"])?;
                    } else if tflag {
                        self.write_out(Chan::Stdout, b"file\n")?;
                    } else {
                        self.write_parts(Chan::Stdout, &[&name, b" is ", &name, b"\n"])?;
                    }
                } else {
                    failed = true;
                    if stat.is_err() && !tflag && !pflag && !pbig {
                        self.diag(&[b"type: ", &name, b": not found"], 1)?;
                    }
                }
                continue;
            }
            let files = self.type_files(&name, all)?;
            let func = self.func_source(&name)?;
            let mut hits: KVec<Hit> = KVec::new_in(&self.scratch);
            if pbig {
                for f in files.iter() {
                    hits.try_push(Hit::File(bytes_in(f, &self.scratch)?))?;
                }
            } else if all {
                // `-a` reports every category: keyword, function, builtin, then files.
                if is_keyword(&name) {
                    hits.try_push(Hit::Keyword)?;
                }
                if let Some(inner) = &func {
                    hits.try_push(Hit::Function(bytes_in(inner, &self.scratch)?))?;
                }
                if super::builtins::lookup(&name).is_some() {
                    hits.try_push(Hit::Builtin)?;
                }
                for f in files.iter() {
                    hits.try_push(Hit::File(bytes_in(f, &self.scratch)?))?;
                }
            } else if is_keyword(&name) {
                hits.try_push(Hit::Keyword)?;
            } else if let Some(inner) = &func {
                hits.try_push(Hit::Function(bytes_in(inner, &self.scratch)?))?;
            } else if super::builtins::lookup(&name).is_some() {
                hits.try_push(Hit::Builtin)?;
            } else if let Some(f) = files.first() {
                hits.try_push(Hit::File(bytes_in(f, &self.scratch)?))?;
            }
            if hits.is_empty() {
                failed = true;
                if !tflag && !pflag && !pbig {
                    self.diag(&[b"type: ", &name, b": not found"], 1)?;
                }
                continue;
            }
            found_any = true;
            let limit = if all { hits.len() } else { 1 };
            let mut printed_file = false;
            for hit in hits.iter().take(limit) {
                match hit {
                    Hit::Keyword => {
                        if tflag && !pflag && !pbig {
                            self.write_out(Chan::Stdout, b"keyword\n")?;
                        } else if !pflag && !pbig {
                            self.write_parts(Chan::Stdout, &[&name, b" is a shell keyword\n"])?;
                        }
                    }
                    Hit::Function(inner) => {
                        if tflag && !pflag && !pbig {
                            self.write_out(Chan::Stdout, b"function\n")?;
                        } else if !pflag && !pbig {
                            self.write_parts(Chan::Stdout, &[&name, b" is a function\n", &name, b" () \n{ \n    ", inner, b"\n}\n"])?;
                        }
                    }
                    Hit::Builtin => {
                        if tflag && !pflag && !pbig {
                            self.write_out(Chan::Stdout, b"builtin\n")?;
                        } else if !pflag && !pbig {
                            self.write_parts(Chan::Stdout, &[&name, b" is a shell builtin\n"])?;
                        }
                    }
                    Hit::File(path) => {
                        if pflag || pbig {
                            if all || !printed_file {
                                self.write_parts(Chan::Stdout, &[path, b"\n"])?;
                                printed_file = true;
                            }
                        } else if tflag {
                            self.write_out(Chan::Stdout, b"file\n")?;
                        } else {
                            self.write_parts(Chan::Stdout, &[&name, b" is ", path, b"\n"])?;
                        }
                    }
                }
            }
            if (pflag || pbig) && !all {
                // Plain `-p`/`-P` prints at most the first file hit, already handled above.
            }
        }
        self.last_exit = if pbig {
            i32::from(failed)
        } else if pflag {
            i32::from(!found_any)
        } else {
            i32::from(failed)
        };
        Ok(())
    }
}

