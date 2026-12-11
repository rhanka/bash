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

/// JS `parseInt(s, 10)` prefix: leading JS whitespace scalars (the
/// ECMAScript WhiteSpace and LineTerminator sets, recorded in
/// `getopts-optind-unicode-ws`), sign, digit prefix.
fn parse_int_prefix(s: &[u8]) -> Option<i64> {
    let mut i = 0usize;
    'ws: for chunk in s.utf8_chunks() {
        for c in chunk.valid().chars() {
            if !matches!(c, '\u{9}'..='\u{d}' | ' ' | '\u{a0}' | '\u{1680}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}' | '\u{feff}') {
                break 'ws;
            }
            i += c.len_utf8();
        }
        if !chunk.invalid().is_empty() {
            break;
        }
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

/// `Some(has_arg)` when `ch` is an option scalar in the optstring remainder:
/// the first occurrence wins and `has_arg` when the next scalar is `:`.
/// One pass over the scalars of `def` (same counting as `char_slice`).
fn find_opt(def: &[u8], ch: &[u8]) -> Option<bool> {
    let (mut pos, mut pending) = (0usize, false);
    for chunk in def.utf8_chunks() {
        let widths = chunk.valid().chars().map(char::len_utf8).chain(chunk.invalid().iter().map(|_| 1));
        for w in widths {
            let s = &def[pos..pos + w];
            if pending {
                return Some(s == b":".as_slice());
            }
            pending = s == ch;
            pos += w;
        }
    }
    pending.then_some(false)
}

/// Direct env write preserving any existing exported flag, ignoring
/// `readonly` (§5.3.3). Locals resolve through the env slot itself.
fn set_preserve(env: &mut Env, name: &[u8], value: &[u8]) -> Result<(), Fail> {
    let exported = env.get(name).is_some_and(|e| e.exported);
    env.set(name, value, exported)?;
    Ok(())
}

impl Fiber {
    #[inline(never)]
    pub(super) fn exec_getopts_builtin(&mut self, args: &[KBytes]) -> Result<Flow, Fail> {
        if args.len() < 2 {
            self.diag(&[b"getopts: usage: getopts optstring name [arg ...]"], 1)?;
            return Ok(Flow::Next);
        }
        let full = args[0].as_slice();
        let silent = full.first() == Some(&b':');
        let def = if silent { &full[1..] } else { full };
        let name = args[1].as_slice();
        let bad_name = !identifier(name);
        let opterr0 = self.env.get(b"OPTERR").is_some_and(|e| e.value.as_slice() == b"0");
        self.charge_work(1 + ((full.len() + name.len()) / BYTE_CHUNK) as u64)?;
        // The scanned list, borrowed in place: explicit args, else the
        // positional parameters. Only the taken values are copied out.
        let words: &[KBytes] = if args.len() > 2 { &args[2..] } else { self.params.as_slice() };
        let argc = words.len() as i64;
        let scanned = self.env.get(b"OPTIND").map_or(0, |e| e.value.len()) + self.env.get(b"__GETOPTS_CHARINDEX").map_or(0, |e| e.value.len());
        self.charge_work(1 + (scanned / BYTE_CHUNK) as u64)?;
        let ind0: Option<i64> = match self.env.get(b"OPTIND") {
            None => Some(1),
            Some(e) if e.value.is_empty() => Some(1),
            Some(e) => parse_int_prefix(e.value.as_slice()),
        };
        let mut ci = match self.env.get(b"__GETOPTS_CHARINDEX") {
            None => Ci::Start,
            Some(e) if e.value.is_empty() => Ci::Start,
            Some(e) => parse_int_prefix(e.value.as_slice()).map_or(Ci::Bad, |n| if n == 0 { Ci::Start } else { Ci::At(n) }),
        };
        // The scan outcome as borrowed slices of `args`/`words`, copied by the
        // env writes themselves (no outcome struct type).
        let mut name_v: &[u8] = b"?";
        let mut optarg_v: &[u8] = b"";
        let mut optind_v: Option<i64> = None;
        let mut ci_v: Option<i64> = None;
        let code_v: i32;
        let mut diag_on = false;
        let mut diag_missing = false;
        let mut diag_ch: &[u8] = b"";
        match ind0 {
            // Invalid OPTIND: end without touching OPTIND or the charindex.
            None => {
                code_v = 1;
            }
            Some(start) => {
                let mut ind = start.max(1);
                loop {
                    if ind > argc {
                        optind_v = Some(argc + 1);
                        ci_v = Some(0);
                        code_v = 1;
                        break;
                    }
                    let w = words[(ind - 1) as usize].as_slice();
                    self.charge_work(1 + (w.len() / BYTE_CHUNK) as u64)?;
                    if ci == Ci::Start {
                        if w == b"--".as_slice() {
                            optind_v = Some(ind + 1);
                            ci_v = Some(0);
                            code_v = 1;
                            break;
                        }
                        if !w.starts_with(b"-") || w == b"-".as_slice() {
                            // Recorded behaviour: this end path writes only
                            // the name and OPTARG; OPTIND and the charindex
                            // are left exactly as they were.
                            code_v = 1;
                            break;
                        }
                    }
                    let count = char_count(w);
                    let cursor = match ci {
                        Ci::Start => 1usize,
                        Ci::At(n) if n >= 1 && n < count as i64 => n as usize,
                        _ => {
                            ind += 1;
                            ci = Ci::Start;
                            continue;
                        }
                    };
                    let ch = char_slice(w, cursor, cursor + 1);
                    let rest = char_slice(w, cursor + 1, count);
                    let exhausted = cursor + 1 >= count;
                    let adv = |ind: i64, exhausted: bool, cursor: usize| {
                        if exhausted { (ind + 1, 0i64) } else { (ind, (cursor + 1) as i64) }
                    };
                    self.charge_work(1 + (def.len() / BYTE_CHUNK) as u64)?;
                    match find_opt(def, ch) {
                        None => {
                            let (ni, nc) = adv(ind, exhausted, cursor);
                            if silent {
                                optarg_v = ch;
                            }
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
                            optarg_v = words[ind as usize].as_slice();
                            optind_v = Some(ind + 2);
                            ci_v = Some(0);
                            code_v = 0;
                        }
                        Some(true) => {
                            name_v = if silent { b":" } else { b"?" };
                            if silent {
                                optarg_v = ch;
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
        if utf16_len(optarg_v) as u64 > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StringLength);
        }
        let code = if bad_name { 2 } else { code_v };
        if !bad_name {
            set_preserve(&mut self.env, name, name_v)?;
        }
        set_preserve(&mut self.env, b"OPTARG", optarg_v)?;
        if let Some(v) = optind_v {
            set_preserve(&mut self.env, b"OPTIND", number(v).bytes())?;
        }
        if let Some(v) = ci_v {
            set_preserve(&mut self.env, b"__GETOPTS_CHARINDEX", number(v).bytes())?;
        }
        self.last_exit = code;
        if !bad_name && diag_on {
            let text: &[u8] = if diag_missing { b"option requires an argument -- " } else { b"illegal option -- " };
            let diag_ch = bytes_in(diag_ch, &self.live)?;
            self.diag(&[text, &diag_ch], code)?;
        }
        Ok(Flow::Next)
    }
}
