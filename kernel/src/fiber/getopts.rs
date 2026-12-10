//! `getopts optstring name [args ...]` (§5.3): a pure function of the
//! `OPTIND` / `__GETOPTS_CHARINDEX` env vars plus the scanned words. One
//! call consumes at most one option character. Number parsing follows the
//! reference's prefix parse (unset or empty `OPTIND` starts at 1; a value
//! with no digit prefix ends the scan without writing state).
use crate::limits::I_STRING_LENGTH;
use super::expand::number;
use super::syntax::{identifier, utf16_len};
use super::xform::{char_count, char_slice};
use super::*;

#[derive(Clone, Copy, PartialEq)]
enum Ci {
    Start,
    At(i64),
    Bad,
}

/// JS `parseInt(s, 10)` prefix: leading whitespace, sign, digit prefix.
fn parse_int_prefix(s: &[u8]) -> Option<i64> {
    let mut i = 0usize;
    while i < s.len() && matches!(s[i], b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r') {
        i += 1;
    }
    let neg = s.get(i) == Some(&b'-');
    if matches!(s.get(i), Some(b'-' | b'+')) {
        i += 1;
    }
    let start = i;
    let mut v = 0.0f64;
    while i < s.len() && s[i].is_ascii_digit() {
        v = v * 10.0 + f64::from(s[i] - b'0');
        i += 1;
    }
    (i > start).then_some((if neg { -v } else { v }) as i64)
}

fn scalar_at(s: &[u8], idx: usize, count: usize) -> Option<&[u8]> {
    (idx < count).then(|| char_slice(s, idx, idx + 1))
}

/// `Some(has_arg)` when `ch` is an option scalar in the optstring remainder.
fn find_opt(def: &[u8], ch: &[u8]) -> Option<bool> {
    let count = char_count(def);
    (0..count).find_map(|i| {
        (scalar_at(def, i, count) == Some(ch))
            .then(|| scalar_at(def, i + 1, count) == Some(b":".as_slice()))
    })
}

impl Fiber {
    fn env_copy(&self, name: &[u8]) -> Result<Option<KBytes>, Fail> {
        match self.env.get(name) {
            Some(e) => Ok(Some(bytes_in(&e.value, &self.live)?)),
            None => Ok(None),
        }
    }

    /// Direct env write preserving any existing exported flag, ignoring
    /// `readonly` (§5.3.3). Locals resolve through the env slot itself.
    fn set_preserve(&mut self, name: &[u8], value: &[u8]) -> Result<(), Fail> {
        let exported = self.env.get(name).is_some_and(|e| e.exported);
        self.env.set(name, value, exported)?;
        Ok(())
    }

    #[inline(never)]
    pub(super) fn exec_getopts_builtin(&mut self, args: &[KBytes]) -> Result<Flow, Fail> {
        if args.len() < 2 {
            super::let_builtin::diag_line(self, &[b"getopts: usage: getopts optstring name [arg ...]"], 1)?;
            return Ok(Flow::Next);
        }
        let full = args[0].as_slice();
        let silent = full.first() == Some(&b':');
        let def = if silent { &full[1..] } else { full };
        let name = args[1].as_slice();
        let bad_name = !identifier(name);
        let opterr0 = self.env_copy(b"OPTERR")?.is_some_and(|v| v.as_slice() == b"0");
        self.charge_work(1 + ((full.len() + name.len()) / BYTE_CHUNK) as u64)?;
        // The scanned list, borrowed in place: explicit args, else the
        // positional parameters. Only the taken values are copied out.
        let words: &[KBytes] = if args.len() > 2 { &args[2..] } else { self.params.as_slice() };
        let argc = words.len() as i64;
        let ind0: Option<i64> = match self.env_copy(b"OPTIND")? {
            None => Some(1),
            Some(v) if v.is_empty() => Some(1),
            Some(v) => parse_int_prefix(&v),
        };
        let mut ci = match self.env_copy(b"__GETOPTS_CHARINDEX")? {
            None => Ci::Start,
            Some(v) if v.is_empty() => Ci::Start,
            Some(v) => parse_int_prefix(&v).map_or(Ci::Bad, |n| if n == 0 { Ci::Start } else { Ci::At(n) }),
        };
        // The scan outcome as plain locals (no new owned struct type).
        let question = bytes_in(b"?", &self.live)?;
        let mut name_v: KBytes;
        let mut optarg_v = bytes_in(b"", &self.live)?;
        let mut optind_v: Option<i64> = None;
        let mut ci_v: Option<i64> = None;
        let mut code_v: i32;
        let mut diag_on = false;
        let mut diag_missing = false;
        let mut diag_ch = bytes_in(b"", &self.live)?;
        match ind0 {
            // Invalid OPTIND: end without touching OPTIND or the charindex.
            None => {
                name_v = question;
                code_v = 1;
            }
            Some(start) => {
                let mut ind = start.max(1);
                loop {
                    if ind > argc {
                        name_v = question;
                        optind_v = Some(argc + 1);
                        ci_v = Some(0);
                        code_v = 1;
                        break;
                    }
                    let w = words[(ind - 1) as usize].as_slice();
                    self.charge_work(1 + (w.len() / BYTE_CHUNK) as u64)?;
                    if ci == Ci::Start {
                        if w == b"--".as_slice() {
                            name_v = question;
                            optind_v = Some(ind + 1);
                            ci_v = Some(0);
                            code_v = 1;
                            break;
                        }
                        if !w.starts_with(b"-") || w == b"-".as_slice() {
                            // Recorded behaviour: this end path writes only
                            // the name and OPTARG; OPTIND and the charindex
                            // are left exactly as they were.
                            name_v = question;
                            code_v = 1;
                            break;
                        }
                    }
                    let count = char_count(w);
                    let cursor = match ci {
                        Ci::Start => 1usize,
                        Ci::At(n) if n >= 1 && (n as usize) < count => n as usize,
                        _ => {
                            ind += 1;
                            ci = Ci::Start;
                            continue;
                        }
                    };
                    let ch = bytes_in(char_slice(w, cursor, cursor + 1), &self.live)?;
                    let rest = bytes_in(char_slice(w, cursor + 1, count), &self.live)?;
                    let exhausted = cursor + 1 >= count;
                    let adv = |ind: i64, exhausted: bool, cursor: usize| {
                        if exhausted { (ind + 1, 0i64) } else { (ind, (cursor + 1) as i64) }
                    };
                    match find_opt(def, &ch) {
                        None => {
                            let (ni, nc) = adv(ind, exhausted, cursor);
                            if silent {
                                optarg_v = bytes_in(&ch, &self.live)?;
                            }
                            name_v = question;
                            optind_v = Some(ni);
                            ci_v = Some(nc);
                            code_v = 0;
                            if !silent && !opterr0 {
                                diag_on = true;
                                diag_ch = ch;
                            }
                        }
                        Some(false) => {
                            let (ni, nc) = adv(ind, exhausted, cursor);
                            name_v = ch;
                            optind_v = Some(ni);
                            ci_v = Some(nc);
                            code_v = 0;
                        }
                        Some(true) if !rest.is_empty() => {
                            name_v = ch;
                            optarg_v = rest;
                            optind_v = Some(ind + 1);
                            ci_v = Some(0);
                            code_v = 0;
                        }
                        Some(true) if ind < argc => {
                            name_v = ch;
                            optarg_v = bytes_in(words[ind as usize].as_slice(), &self.live)?;
                            optind_v = Some(ind + 2);
                            ci_v = Some(0);
                            code_v = 0;
                        }
                        Some(true) => {
                            name_v = if silent { bytes_in(b":", &self.live)? } else { bytes_in(b"?", &self.live)? };
                            if silent {
                                optarg_v = bytes_in(&ch, &self.live)?;
                            }
                            optind_v = Some(ind + 1);
                            ci_v = Some(0);
                            code_v = 0;
                            if !silent && !opterr0 {
                                diag_on = true;
                                diag_missing = true;
                                diag_ch = ch;
                            }
                        }
                    }
                    break;
                }
            }
        };
        // All-or-nothing: a too-long OPTARG writes no state at all (§5.3.3).
        if utf16_len(&optarg_v) as u64 > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        let code = if bad_name { 2 } else { code_v };
        if !bad_name {
            self.set_preserve(name, &name_v)?;
        }
        self.set_preserve(b"OPTARG", &optarg_v)?;
        if let Some(v) = optind_v {
            self.set_preserve(b"OPTIND", number(v).bytes())?;
        }
        if let Some(v) = ci_v {
            self.set_preserve(b"__GETOPTS_CHARINDEX", number(v).bytes())?;
        }
        self.last_exit = code;
        if !bad_name && diag_on {
            let text: &[u8] = if diag_missing { b"option requires an argument -- " } else { b"illegal option -- " };
            super::let_builtin::diag_line(self, &[text, diag_ch.as_slice()], code)?;
        }
        Ok(Flow::Next)
    }
}
