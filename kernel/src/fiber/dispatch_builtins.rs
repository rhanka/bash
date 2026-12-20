//! Iterative dispatch for shell command wrappers and command introspection.
use super::*;

#[derive(Default)]
pub(super) struct DispatchMode {
    pub skip_functions: bool,
    pub builtin_only: bool,
    pub default_path: bool,
    pub exec_replace: bool,
    pub query: u8,
    pub no_operand: bool,
    pub query_failed: bool,
}

impl Fiber {
    #[inline(never)]
    pub(super) fn peel_wrappers(
        &mut self, name: &mut KBytes, args: &mut KVec<KBytes>, mode: &mut DispatchMode,
    ) -> Result<(), Fail> {
        let mut idx = 0;
        let mut next = name.as_slice();
        loop {
            if !matches!(next, b"command" | b"builtin" | b"exec")
                || (!mode.skip_functions && !(next == b"exec" && self.opts.posix)
                    && self.vm.functions.contains_key(next))
            {
                break;
            }
            self.charge_work(1)?;
            if let Some(id) = builtins::lookup(next).filter(|_| self.shell.coverage) {
                self.hit_coverage_id(builtins::cov_id(id))?;
            }
            mode.skip_functions = true;
            mode.builtin_only = next == b"builtin";
            if next == b"command" {
                while let Some(arg) = args.get(idx).and_then(|v| v.strip_prefix(b"-")) {
                    idx += 1;
                    if arg == b"-" { break; }
                    for &flag in arg {
                        match flag {
                            b'p' => mode.default_path = true,
                            b'v' => mode.query = mode.query.max(1),
                            b'V' => mode.query = 2,
                            _ => {}
                        }
                    }
                }
                if mode.query != 0 { next = b""; break; }
            } else {
                if args.get(idx).is_some_and(|a| a.as_slice() == b"--") { idx += 1; }
                mode.exec_replace |= next == b"exec" && idx < args.len();
            }
            let Some(arg) = args.get(idx) else { next = b""; mode.no_operand = true; break; };
            next = arg;
            idx += 1;
        }
        if mode.skip_functions {
            let target = if next.is_empty() { KBytes::new_in(&self.live) }
                else { core::mem::replace(&mut args[idx - 1], KBytes::new_in(&self.live)) };
            let remaining = args.len() - idx;
            args.as_mut_slice().rotate_left(idx);
            args.truncate(remaining);
            *name = target;
        }
        Ok(())
    }

    #[inline(always)]
    fn has_bc_fn(&self, _name: &[u8]) -> bool {
        #[cfg(feature = "bc2")]
        { return self.bc_fn(_name).is_some(); }
        #[cfg(not(feature = "bc2"))]
        { false }
    }

    #[inline(never)]
    pub(super) fn query_command(&mut self, args: &[KBytes], search: &mut PathSearch) -> Result<Option<Flow>, Fail> {
        const KEYWORDS: &[&[u8]] = &[
            b"!", b"[[", b"]]", b"{", b"}", b"case", b"coproc", b"do", b"done", b"elif",
            b"else", b"esac", b"fi", b"for", b"function", b"if", b"in", b"select",
            b"then", b"time", b"until", b"while",
        ];
        let verbose = search.mode.query == 2;
        while let Some(name) = args.get(search.query_index) {
            let mut fallback = KBytes::new_in(&self.scratch);
            let description: Option<&[u8]> = if name.is_empty() {
                None
            } else if KEYWORDS.contains(&name.as_slice()) {
                Some(b"a shell keyword")
            } else if builtins::lookup(name).is_some() {
                Some(b"a shell builtin")
            } else if self.vm.functions.contains_key(name.as_slice()) || self.has_bc_fn(name.as_slice()) {
                Some(b"a function")
            } else if name.contains(&b'/') {
                let path = self.resolve_path(&self.cwd, name)?;
                match self.stat_lookup(search, &path)? {
                    Lookup::Suspend(path) => return self.emit_resolve(path),
                    Lookup::Ready(outcome) => self.lookup_outcome(&path, name, outcome).map(|_| name.as_slice()),
                }
            } else {
                match self.find_command(name, search)? {
                    None => return Ok(None),
                    Some(Find::Suspend(path)) => return self.emit_resolve(path),
                    Some(Find::Ready(Some(_))) => {
                        if search.resolve_cache.is_none() {
                            fallback.try_extend_from_slice(b"/usr/bin/")?;
                            fallback.try_extend_from_slice(name)?;
                        }
                        Some(search.resolve_cache.as_ref().map_or(fallback.as_slice(), |(path, _)| path.as_slice()))
                    }
                    Some(Find::Ready(None)) => None,
                }
            };
            if let Some(value) = description {
                let parts: &[&[u8]] = if verbose { &[name, b" is ", value, b"\n"] }
                    else if value.starts_with(b"a ") { &[name, b"\n"] } else { &[value, b"\n"] };
                self.write_parts(Chan::Stdout, parts)?;
            } else {
                search.mode.query_failed = true;
                if verbose && !name.is_empty() {
                    self.write_parts(Chan::Stderr, &[name, b": not found\n"])?;
                }
            }
            search.query_index += 1;
            search.started = false;
            search.start = 0;
            search.end = 0;
            search.candidate = None;
            search.resolve_cache = None;
        }
        self.last_exit = i32::from(search.mode.query_failed);
        Ok(Some(Flow::Next))
    }

    #[inline(never)]
    pub(super) fn exec_resolution_failure(&mut self, replace: bool) -> Result<Flow, Fail> {
        if replace && !(self.shopt.execfail && !self.vm.frames.iter().any(Frame::is_scope_end)) {
            self.unwind_scope_exit()
        } else {
            Ok(Flow::Next)
        }
    }
}
