use super::{
    finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBytes,
    KVec, NestedStdin, Outcome,
};
use crate::fiber::BYTE_CHUNK;
use crate::limits::{I_ARRAY_ELEMENTS, I_INPUT_BYTES, I_STRING_LENGTH};
use crate::mem::{Budget, KChunks};
use crate::num::next_utf8_recovery;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "xargs",
    kind: CommandKind::Standard,
    flags: &["-I", "-d", "-n", "-0", "-t", "-r"],
    start,
}];

const HELP: &str = concat!(
    "xargs - build and execute command lines from standard input\n\n",
    "Usage: xargs [OPTION]... [COMMAND [INITIAL-ARGS]]\n\n",
    "Options:\n",
    "  -I REPLACE   replace occurrences of REPLACE with input\n",
    "  -d DELIM     use DELIM as input delimiter (e.g., -d '\\n' for newline)\n",
    "  -n NUM       use at most NUM arguments per command line\n",
    "  -P NUM       run at most NUM processes at a time\n",
    "  -0, --null   items are separated by null, not whitespace\n",
    "  -t, --verbose  print commands before executing\n",
    "  -r, --no-run-if-empty  do not run command if input is empty\n",
    "      --help   display this help and exit\n",
);

fn parse_u_digits(s: &[u8], min_one: bool) -> Option<usize> {
    if s.is_empty() || !s.iter().all(u8::is_ascii_digit) { return None; }
    let mut val = 0usize;
    for &b in s { val = val.saturating_mul(10).saturating_add(usize::from(b - b'0')); }
    (!min_one || val != 0).then_some(val)
}

fn char_step(s: &[u8]) -> (bool, usize) {
    let Some(&b0) = s.first() else { return (false, 0); };
    if b0 < 0x80 { return (matches!(b0, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c), 1); }
    let (cp, len) = next_utf8_recovery(s);
    let ws = len >= 2 && matches!(cp, 0x00a0 | 0x1680 | 0x2000..=0x200a | 0x2028 | 0x2029 | 0x202f | 0x205f | 0x3000 | 0xfeff);
    (ws, len)
}

fn push_bounded(ctx: &CmdCtx<'_>, out: &mut KBytes, src: &[u8], max_str: u64) -> Result<(), Fail> {
    if (out.len() as u64).saturating_add(src.len() as u64) > max_str {
        return Err(support::limit(ctx, "xargs", "string length", max_str, true, "maxStringLength"));
    }
    out.try_extend_from_slice(src)?;
    Ok(())
}

fn limit_arr(ctx: &CmdCtx<'_>, cap: u64) -> Fail {
    support::limit(ctx, "xargs", "array elements", cap, false, "maxArrayElements")
}

fn decode_delim(s: &[u8]) -> &[u8] {
    match s { b"\\n" => b"\n", b"\\t" => b"\t", b"\\r" => b"\r", b"\\0" => b"\0", _ => s }
}

fn start(ctx: &mut CmdCtx<'_>, mut args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget().clone();
    let (mut null_sep, mut verbose) = (false, false);
    let (mut delim_idx, mut replace_idx) = (None, None);
    let (mut max_args, mut cmd_at, mut i) = (0usize, args.len(), 0usize);
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if w == b"--null" { null_sep = true; }
        else if w == b"--verbose" { verbose = true; }
        else if w == b"--no-run-if-empty" {}
        else if matches!(w, b"-I" | b"-d" | b"-n" | b"-P") {
            let opt = w.get(1).copied().unwrap_or(0);
            let next = i.saturating_add(1);
            let Some(val_arg) = args.get(next) else {
                return support::unknown_option(ctx, "xargs", &[b'-', opt]);
            };
            let val = val_arg.as_slice();
            match opt {
                b'I' => replace_idx = Some(next),
                b'd' => {
                    if val.is_empty() { return support::usage_error(ctx, "xargs", b"delimiter must not be empty", 1); }
                    delim_idx = Some(next);
                }
                b'n' | b'P' => {
                    let is_n = opt == b'n';
                    let Some(n) = parse_u_digits(val, is_n) else {
                        let tag = if is_n { b"-n".as_slice() } else { b"-P".as_slice() };
                        support::write_stderr_parts(ctx, &[b"xargs: invalid number for ", tag, b": '", val, b"'\n"])?;
                        return Ok(CmdPoll::Done(1));
                    };
                    if is_n { max_args = n; }
                }
                _ => {}
            }
            i = next;
        } else if w.starts_with(b"--") {
            return support::unknown_option(ctx, "xargs", w);
        } else if w.starts_with(b"-") && w.len() > 1 {
            for (p, &b) in w.iter().enumerate().skip(1) {
                match b {
                    b'0' => null_sep = true,
                    b'r' => {}
                    b't' => verbose = true,
                    _ => return support::invalid_bundle_opt(ctx, "xargs", w.get(p..).unwrap_or(b"")),
                }
            }
        } else { cmd_at = i; break; }
        i = i.saturating_add(1);
    }
    let input = core::mem::replace(ctx.stdin(), KChunks::new_in(&budget));
    let max_in = ctx.limits().vals[I_INPUT_BYTES];
    if input.len() > max_in {
        return Err(support::limit(ctx, "xargs", "input size", max_in, true, "maxInputBytes"));
    }
    let (has_delim, delim) = if null_sep {
        (true, bytes_in(b"\0", &budget)?)
    } else if let Some(val) = delim_idx.and_then(|idx| args.get(idx)) {
        (true, bytes_in(decode_delim(val.as_slice()), &budget)?)
    } else {
        (false, KBytes::new_in(&budget))
    };
    let (has_replace, replace) = match replace_idx.and_then(|idx| args.get_mut(idx)) {
        Some(slot) => (true, core::mem::replace(slot, KBytes::new_in(&budget))),
        None => (false, KBytes::new_in(&budget)),
    };
    if cmd_at >= args.len() {
        args.clear();
        args.try_push(bytes_in(b"echo", &budget)?)?;
    } else {
        for _ in 0..cmd_at { args.remove(0); }
    }
    let frame = XargsFrame {
        input, pos: 0, eof: false, item_buf: KBytes::new_in(&budget),
        batch: KVec::new_in(&budget), cmd: args, delim, replace,
        has_delim, has_replace, verbose, in_child: false, any_run: false,
        max_args: if has_replace { 1 } else { max_args }, items_seen: 0, last_nonzero: 0,
    };
    finish_frame(ctx, frame)
}

struct XargsFrame {
    input: KChunks, pos: u64, eof: bool, item_buf: KBytes,
    batch: KVec<KBytes>, cmd: KVec<KBytes>, delim: KBytes, replace: KBytes,
    has_delim: bool, has_replace: bool, verbose: bool, in_child: bool, any_run: bool,
    max_args: usize, items_seen: u64, last_nonzero: i32,
}

fn match_delim_at(input: &KChunks, pos: u64, delim: &[u8]) -> bool {
    if pos.checked_add(delim.len() as u64).is_none_or(|e| e > input.len()) { return false; }
    let (mut off, mut buf) = (0usize, [0u8; 64]);
    while off < delim.len() {
        let take = (delim.len() - off).min(buf.len());
        let Some(dst) = buf.get_mut(..take) else { return false; };
        let Some(exp) = delim.get(off..off + take) else { return false; };
        if input.read_at(pos + off as u64, dst) != take || dst != exp { return false; }
        off += take;
    }
    true
}

fn scan_ws_chunk(slice: &[u8], mut i: usize, more: bool, want_ws: bool) -> (usize, usize, bool) {
    while let Some(rest) = slice.get(i..).filter(|r| !r.is_empty()) {
        if rest[0] >= 0x80 && rest.len() < 4 && more { return (i, 0, true); }
        let (ws, len) = char_step(rest);
        if ws != want_ws { return (i, if want_ws { 0 } else { len }, false); }
        i += len;
    }
    (i, 0, false)
}

fn needs_quote(word: &[u8]) -> bool {
    let mut i = 0usize;
    while let Some(rest) = word.get(i..) {
        let Some(&b0) = rest.first() else { break; };
        if b0 < 0x80 {
            if matches!(b0, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c | b'"' | b'\'' | b'\\' | b'$' | b'`' | b'*' | b'?' | b'[' | b']' | b'(' | b')' | b'{' | b'}' | b'<' | b'>' | b'|' | b'&' | b';' | b'!' | b'#') {
                return true;
            }
            i += 1;
        } else {
            let (ws, len) = char_step(rest);
            if ws { return true; }
            i += len;
        }
    }
    false
}

fn write_verbose(ctx: &mut CmdCtx<'_>, argv: &[KBytes]) -> Result<(), Fail> {
    let mut line = KBytes::new_in(ctx.live_budget());
    for (idx, w) in argv.iter().enumerate() {
        if idx > 0 { line.try_push(b' ')?; }
        let s = w.as_slice();
        if needs_quote(s) {
            line.try_push(b'"')?;
            for &b in s {
                if matches!(b, b'\\' | b'"' | b'$' | b'`') { line.try_push(b'\\')?; }
                line.try_push(b)?;
            }
            line.try_push(b'"')?;
        } else {
            line.try_extend_from_slice(s)?;
        }
        if !ctx.fiber.out_len_ok(line.len() as u64 + 1) { return Err(Fail::Output); }
    }
    line.try_push(b'\n')?;
    ctx.charge_work((line.len() as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
    if !ctx.fiber.out_len_ok(line.len() as u64) { return Err(Fail::Output); }
    ctx.stderr(&line)
}

fn replace_word(
    word: &[u8], needle: &[u8], item: &[u8], max_str: u64, budget: &Budget, ctx: &CmdCtx<'_>,
) -> Result<KBytes, Fail> {
    if support::fields::find_subslice(word, needle).is_none() { return Ok(bytes_in(word, budget)?); }
    let (mut out, mut pos) = (KBytes::new_in(budget), 0usize);
    while let Some(rel) = word.get(pos..).and_then(|rest| support::fields::find_subslice(rest, needle)) {
        push_bounded(ctx, &mut out, word.get(pos..pos + rel).unwrap_or(b""), max_str)?;
        push_bounded(ctx, &mut out, item, max_str)?;
        pos += rel + needle.len();
    }
    push_bounded(ctx, &mut out, word.get(pos..).unwrap_or(b""), max_str)?;
    Ok(out)
}

impl XargsFrame {
    fn next_item(&mut self, ctx: &mut CmdCtx<'_>) -> Result<u8, Fail> {
        let (max_str, total_len, mut buf) = (ctx.limits().vals[I_STRING_LENGTH], self.input.len(), [0u8; 512]);
        loop {
            if self.pos >= total_len { return Ok(if self.item_buf.is_empty() { 2 } else { 0 }); }
            if ctx.should_yield() { return Ok(1); }
            let n = self.input.read_at(self.pos, &mut buf);
            let Some(slice) = buf.get(..n).filter(|s| !s.is_empty()) else {
                return Ok(if self.item_buf.is_empty() { 2 } else { 0 });
            };
            if self.has_delim {
                let d0 = self.delim.first().copied().unwrap_or(0);
                if let Some(p) = slice.iter().position(|&b| b == d0) {
                    if p > 0 { push_bounded(ctx, &mut self.item_buf, slice.get(..p).unwrap_or(b""), max_str)?; self.pos += p as u64; }
                    let dlen = self.delim.len();
                    if dlen == 1 || match_delim_at(&self.input, self.pos, self.delim.as_slice()) {
                        self.pos += dlen as u64;
                        ctx.charge_work(((p + dlen) as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                        if !self.item_buf.is_empty() { return Ok(0); }
                    } else {
                        push_bounded(ctx, &mut self.item_buf, &[d0], max_str)?;
                        self.pos += 1;
                        ctx.charge_work(((p + 1) as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                    }
                } else {
                    push_bounded(ctx, &mut self.item_buf, slice, max_str)?;
                    self.pos += n as u64;
                    ctx.charge_work((n as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                }
            } else {
                let (more, mut start) = (self.pos + (n as u64) < total_len, 0usize);
                if self.item_buf.is_empty() {
                    let (i, _, split) = scan_ws_chunk(slice, 0, more, true);
                    if i > 0 { self.pos += i as u64; ctx.charge_work((i as u64).div_ceil(BYTE_CHUNK as u64).max(1))?; }
                    if split || i >= slice.len() { continue; }
                    start = i;
                }
                let (end, hit_ws, _) = scan_ws_chunk(slice, start, more, false);
                if end > start { push_bounded(ctx, &mut self.item_buf, slice.get(start..end).unwrap_or(b""), max_str)?; }
                let adv = (end - start) + hit_ws;
                self.pos += adv as u64;
                ctx.charge_work((adv as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                if hit_ws > 0 { return Ok(0); }
            }
        }
    }

    fn dispatch(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        let argv = core::mem::replace(&mut self.batch, KVec::new_in(ctx.live_budget()));
        if self.verbose { write_verbose(ctx, &argv)?; }
        self.in_child = true;
        Ok(CmdPoll::Request { argv, stdin: NestedStdin::Empty })
    }
}

impl CmdFrame for XargsFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if self.in_child {
            self.in_child = false;
            if let Some(Outcome::CommandExit(code)) = outcome { if code != 0 { self.last_nonzero = code; } }
        }
        if self.eof { return Ok(CmdPoll::Done(self.last_nonzero)); }
        let (budget, max_arr) = (ctx.live_budget().clone(), ctx.limits().vals[I_ARRAY_ELEMENTS]);
        let max_str = ctx.limits().vals[I_STRING_LENGTH];
        loop {
            match self.next_item(ctx)? {
                0 => {
                    if !self.any_run {
                        self.any_run = true;
                        if self.has_replace && self.replace.is_empty() {
                            return support::usage_error(ctx, "xargs", b"replacement string must not be empty", 1);
                        }
                    }
                    if self.items_seen >= max_arr { return Err(limit_arr(ctx, max_arr)); }
                    self.items_seen = self.items_seen.saturating_add(1);
                    let item = core::mem::replace(&mut self.item_buf, KBytes::new_in(&budget));
                    if self.has_replace {
                        if (self.cmd.len() as u64) > max_arr { return Err(limit_arr(ctx, max_arr)); }
                        self.batch.try_reserve(self.cmd.len())?;
                        for w in self.cmd.iter() {
                            ctx.charge_work(1)?;
                            let r = replace_word(w.as_slice(), self.replace.as_slice(), item.as_slice(), max_str, &budget, ctx)?;
                            self.batch.try_push(r)?;
                        }
                        return self.dispatch(ctx);
                    }
                    if self.batch.is_empty() {
                        if (self.cmd.len() as u64) > max_arr { return Err(limit_arr(ctx, max_arr)); }
                        for w in self.cmd.iter() { self.batch.try_push(bytes_in(w.as_slice(), &budget)?)?; }
                    }
                    if (self.batch.len() as u64) >= max_arr { return Err(limit_arr(ctx, max_arr)); }
                    self.batch.try_push(item)?;
                    if self.max_args != 0 && self.batch.len().saturating_sub(self.cmd.len()) >= self.max_args {
                        return self.dispatch(ctx);
                    }
                }
                1 => return Ok(CmdPoll::Yield),
                _ => {
                    self.eof = true;
                    if !self.batch.is_empty() { return self.dispatch(ctx); }
                    return Ok(CmdPoll::Done(self.last_nonzero));
                }
            }
        }
    }
}
