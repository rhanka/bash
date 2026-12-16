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
        d_off: 0, stage: ST_SCAN, rep_ix: 0, rep_pos: 0, rep_scan: 0, rep_cmp: 0, rep_ins: 0,
        fa_pos: 0, scratch: KBytes::new_in(&budget), ln_ix: 0, ln_pos: 0, ln_scan: 0, ln_q: false,
    };
    finish_frame(ctx, frame)
}

// Resumable stages of one batch: scan the next item, copy the initial arguments, build the `-I`
// words, then write the verbose line and request the child.
const ST_SCAN: u8 = 0;
const ST_ARGS: u8 = 1;
const ST_REPLACE: u8 = 2;
const ST_DISPATCH: u8 = 3;

/// Bytes of a candidate compared per work unit when searching a word for the `-I` replacement.
const FIND_WINDOW: usize = 16 * 1024;

struct XargsFrame {
    input: KChunks, pos: u64, eof: bool, item_buf: KBytes,
    batch: KVec<KBytes>, cmd: KVec<KBytes>, delim: KBytes, replace: KBytes,
    has_delim: bool, has_replace: bool, verbose: bool, in_child: bool, any_run: bool,
    max_args: usize, items_seen: u64, last_nonzero: i32,
    /// Delimiter bytes already compared at `pos`, so a resumed comparison charges each window once.
    d_off: usize,
    stage: u8,
    /// Template word index and the emit, search and insertion cursors of the `-I` batch: `rep_pos`
    /// bytes of the word are copied, `rep_cmp` bytes of the candidate at `rep_scan` are compared and
    /// `rep_ins` bytes of the item are inserted.
    rep_ix: usize, rep_pos: usize, rep_scan: usize, rep_cmp: usize, rep_ins: usize,
    /// Bytes of the current initial argument already copied into `scratch`.
    fa_pos: usize,
    /// Bytes of the word or verbose line being built.
    scratch: KBytes,
    /// Verbose line progress: argument index, byte offset, quote-scan offset and quoting decision.
    ln_ix: usize, ln_pos: usize, ln_scan: usize, ln_q: bool,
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

/// End of the quote-scan window starting at `from`: `BYTE_CHUNK` bytes, extended by the single valid
/// character the boundary would split (at most three bytes), so a character is never cut in two and a
/// run of stray continuation bytes never widens one window over the whole argument.
fn quote_window(word: &[u8], from: usize) -> usize {
    let stop = from.saturating_add(BYTE_CHUNK).min(word.len());
    for back in 1..=3usize {
        let Some(start) = stop.checked_sub(back).filter(|&s| s >= from) else { break };
        let Some(tail) = word.get(start..) else { break };
        if tail.first().is_some_and(|b| b & 0xc0 == 0x80) { continue; }
        let (_, len) = next_utf8_recovery(tail);
        return start.saturating_add(len).max(stop);
    }
    stop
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

impl XargsFrame {
    /// Compares `delim` at `pos` one 64-byte window at a time: `0` no match, `1` match, `2` out of
    /// fuel at a checkpoint. `d_off` keeps the compared prefix so a resumed comparison charges each
    /// window once instead of restarting the whole comparison.
    fn match_delim(&mut self, ctx: &mut CmdCtx<'_>) -> Result<u8, Fail> {
        let dlen = self.delim.len();
        let (mut buf, mut hit) = ([0u8; 64], 1u8);
        if self.pos.checked_add(dlen as u64).is_none_or(|e| e > self.input.len()) { hit = 0; }
        while hit == 1 && self.d_off < dlen {
            if ctx.should_yield() { return Ok(2); }
            ctx.charge_work(1)?;
            let off = self.d_off;
            let take = dlen.saturating_sub(off).min(buf.len());
            let (Some(dst), Some(exp)) = (buf.get_mut(..take), self.delim.as_slice().get(off..).and_then(|r| r.get(..take))) else {
                hit = 0;
                break;
            };
            if self.input.read_at(self.pos.saturating_add(off as u64), dst) != take || dst != exp { hit = 0; break; }
            self.d_off = off.saturating_add(take);
        }
        self.d_off = 0;
        Ok(hit)
    }

    #[inline(never)]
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
                    if p > 0 {
                        push_bounded(ctx, &mut self.item_buf, slice.get(..p).unwrap_or(b""), max_str)?;
                        self.pos += p as u64;
                        ctx.charge_work((p as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                    }
                    let dlen = self.delim.len();
                    let hit = if dlen == 1 { 1u8 } else { self.match_delim(ctx)? };
                    if hit == 2 { return Ok(1); }
                    if hit == 1 {
                        self.pos += dlen as u64;
                        ctx.charge_work((dlen as u64).div_ceil(BYTE_CHUNK as u64).max(1))?;
                        if !self.item_buf.is_empty() { return Ok(0); }
                    } else {
                        push_bounded(ctx, &mut self.item_buf, &[d0], max_str)?;
                        self.pos += 1;
                        ctx.charge_work(1)?;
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

    /// Searches `replace` in the current word from `rep_scan`, comparing at most `FIND_WINDOW` bytes
    /// per work unit: `0` no candidate left, `1` match at `rep_scan` (the compared prefix reached the
    /// replacement length), `2` out of fuel at a window boundary. `rep_cmp` holds the window of the
    /// candidate already compared, so a resumed search neither restarts nor pays a byte twice.
    fn find_replace(&mut self, ctx: &mut CmdCtx<'_>, end: usize) -> Result<u8, Fail> {
        let nlen = self.replace.len();
        let limit = end.saturating_sub(nlen);
        let mut spent = 0usize;
        let found = loop {
            if self.rep_scan > limit { break 0; }
            let take = nlen.saturating_sub(self.rep_cmp).min(FIND_WINDOW);
            let (Some(w), Some(want)) = (
                self.cmd.get(self.rep_ix),
                self.replace.as_slice().get(self.rep_cmp..).and_then(|r| r.get(..take)),
            ) else { break 0; };
            let Some(cand) = w.as_slice().get(self.rep_scan.saturating_add(self.rep_cmp)..).and_then(|r| r.get(..take)) else { break 0; };
            spent = spent.saturating_add(take);
            if cand == want {
                self.rep_cmp = self.rep_cmp.saturating_add(take);
                if self.rep_cmp >= nlen { break 1; }
            } else {
                self.rep_scan = self.rep_scan.saturating_add(1);
                self.rep_cmp = 0;
            }
            if spent >= FIND_WINDOW {
                ctx.charge_work(1)?;
                spent = 0;
                if ctx.should_yield() { break 2; }
            }
        };
        if spent > 0 { ctx.charge_work(1)?; }
        Ok(found)
    }

    /// Builds the `-I` batch of the pending item one bounded window at a time: every search window,
    /// every inserted item slice and every copied `BYTE_CHUNK` slice is charged and passes a
    /// checkpoint, so the build resumes at `rep_ix`/`rep_pos`/`rep_scan`/`rep_ins` after a yield.
    #[inline(never)]
    fn replace_batch(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        let (max_str, max_arr) = (ctx.limits().vals[I_STRING_LENGTH], ctx.limits().vals[I_ARRAY_ELEMENTS]);
        let nlen = self.replace.len();
        loop {
            let Some(end) = self.cmd.get(self.rep_ix).map(KBytes::len) else { break };
            if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            if nlen != 0 && self.rep_cmp < nlen && self.find_replace(ctx, end)? == 2 { return Ok(Some(CmdPoll::Yield)); }
            let insert = nlen != 0 && self.rep_cmp == nlen;
            let copy_end = if insert { self.rep_scan } else { end };
            while self.rep_pos < copy_end {
                let stop = self.rep_pos.saturating_add(BYTE_CHUNK).min(copy_end);
                let Some(slice) = self.cmd.get(self.rep_ix).and_then(|w| w.as_slice().get(self.rep_pos..stop)) else { break };
                push_bounded(ctx, &mut self.scratch, slice, max_str)?;
                self.rep_pos = stop;
                ctx.charge_work(1)?;
                if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            }
            if !insert {
                if (self.batch.len() as u64) >= max_arr { return Err(limit_arr(ctx, max_arr)); }
                // An empty word has no candidate to search and no byte to copy, so it is charged the
                // minimum unit here instead of by the copy loop.
                if end == 0 { ctx.charge_work(1)?; }
                let arg = core::mem::replace(&mut self.scratch, KBytes::new_in(ctx.live_budget()));
                self.batch.try_push(arg)?;
                self.rep_ix = self.rep_ix.saturating_add(1);
                self.rep_pos = 0;
                self.rep_scan = 0;
                self.rep_cmp = 0;
                continue;
            }
            while self.rep_ins < self.item_buf.len() {
                let stop = self.rep_ins.saturating_add(BYTE_CHUNK).min(self.item_buf.len());
                let Some(slice) = self.item_buf.as_slice().get(self.rep_ins..stop) else { break };
                push_bounded(ctx, &mut self.scratch, slice, max_str)?;
                self.rep_ins = stop;
                ctx.charge_work(1)?;
                if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
            }
            self.rep_ins = 0;
            self.rep_scan = self.rep_scan.saturating_add(nlen);
            self.rep_pos = self.rep_scan;
            self.rep_cmp = 0;
        }
        self.item_buf = KBytes::new_in(ctx.live_budget());
        Ok(None)
    }

    /// Appends the pending item to the batch after the initial arguments, copying one `BYTE_CHUNK`
    /// slice per checkpoint (`fa_pos` keeps the progress inside the current word) so a long command
    /// line stays resumable and charged.
    #[inline(never)]
    fn fill_args(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        let (budget, max_arr): (Budget, u64) = (ctx.live_budget().clone(), ctx.limits().vals[I_ARRAY_ELEMENTS]);
        if self.batch.len() < self.cmd.len() {
            if (self.cmd.len() as u64) > max_arr { return Err(limit_arr(ctx, max_arr)); }
            while self.batch.len() < self.cmd.len() {
                if ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
                let Some(end) = self.cmd.get(self.batch.len()).map(KBytes::len) else { break; };
                // An empty argument copies no slice: charge the same minimum unit as a copied one.
                if end == 0 { ctx.charge_work(1)?; }
                while self.fa_pos < end {
                    let stop = self.fa_pos.saturating_add(BYTE_CHUNK).min(end);
                    let Some(slice) = self.cmd.get(self.batch.len()).and_then(|w| w.as_slice().get(self.fa_pos..stop)) else { break; };
                    self.scratch.try_extend_from_slice(slice)?;
                    self.fa_pos = stop;
                    ctx.charge_work(1)?;
                    if self.fa_pos < end && ctx.should_yield() { return Ok(Some(CmdPoll::Yield)); }
                }
                self.fa_pos = 0;
                let copy = core::mem::replace(&mut self.scratch, KBytes::new_in(&budget));
                self.batch.try_push(copy)?;
            }
            if (self.batch.len() as u64) >= max_arr { return Err(limit_arr(ctx, max_arr)); }
        }
        if !self.item_buf.is_empty() {
            if (self.batch.len() as u64) >= max_arr { return Err(limit_arr(ctx, max_arr)); }
            let item = core::mem::replace(&mut self.item_buf, KBytes::new_in(&budget));
            self.batch.try_push(item)?;
        }
        Ok(None)
    }

    /// Writes the verbose line a slice at a time (`ln_ix`/`ln_pos`/`ln_scan`/`ln_q` keep the
    /// progress), then takes the batch as the child `argv`.
    #[inline(never)]
    fn dispatch(&mut self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        while self.verbose && self.ln_ix < self.batch.len() {
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            let Some(w) = self.batch.get(self.ln_ix) else { break; };
            let (word, end) = (w.as_slice(), w.len());
            if self.ln_pos == 0 {
                while self.ln_scan < end && !self.ln_q {
                    let stop = quote_window(word, self.ln_scan);
                    let Some(slice) = word.get(self.ln_scan..stop) else { break; };
                    self.ln_q = needs_quote(slice);
                    self.ln_scan = stop;
                    ctx.charge_work(1)?;
                    if self.ln_scan < end && ctx.should_yield() { return Ok(CmdPoll::Yield); }
                }
                if self.ln_ix > 0 { self.scratch.try_push(b' ')?; }
                if self.ln_q { self.scratch.try_push(b'"')?; }
            }
            let stop = self.ln_pos.saturating_add(BYTE_CHUNK).min(end);
            for &b in word.get(self.ln_pos..stop).unwrap_or(b"") {
                if self.ln_q && matches!(b, b'\\' | b'"' | b'$' | b'`') { self.scratch.try_push(b'\\')?; }
                self.scratch.try_push(b)?;
            }
            self.ln_pos = stop;
            ctx.charge_work(1)?;
            if self.ln_pos >= end {
                if self.ln_q { self.scratch.try_push(b'"')?; }
                self.ln_ix = self.ln_ix.saturating_add(1);
                self.ln_pos = 0;
                self.ln_scan = 0;
                self.ln_q = false;
            }
            if !ctx.fiber.out_len_ok(self.scratch.len() as u64 + 1) { return Err(Fail::Output); }
        }
        if self.verbose {
            self.scratch.try_push(b'\n')?;
            ctx.charge_work(1)?;
            if !ctx.fiber.out_len_ok(self.scratch.len() as u64) { return Err(Fail::Output); }
            ctx.stderr(self.scratch.as_slice())?;
            self.scratch = KBytes::new_in(ctx.live_budget());
            self.ln_ix = 0;
            self.ln_q = false;
        }
        let argv = core::mem::replace(&mut self.batch, KVec::new_in(ctx.live_budget()));
        self.stage = ST_SCAN;
        self.rep_ix = 0;
        self.rep_pos = 0;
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
        if self.eof && self.stage == ST_SCAN { return Ok(CmdPoll::Done(self.last_nonzero)); }
        let max_arr = ctx.limits().vals[I_ARRAY_ELEMENTS];
        loop {
            match self.stage {
                ST_DISPATCH => return self.dispatch(ctx),
                ST_REPLACE => {
                    if let Some(poll) = self.replace_batch(ctx)? { return Ok(poll); }
                    self.stage = ST_DISPATCH;
                }
                ST_ARGS => {
                    if let Some(poll) = self.fill_args(ctx)? { return Ok(poll); }
                    let full = self.max_args != 0
                        && self.batch.len().saturating_sub(self.cmd.len()) >= self.max_args;
                    self.stage = if full { ST_DISPATCH } else { ST_SCAN };
                }
                _ => match self.next_item(ctx)? {
                    0 => {
                        if !self.any_run {
                            self.any_run = true;
                            if self.has_replace && self.replace.is_empty() {
                                return support::usage_error(ctx, "xargs", b"replacement string must not be empty", 1);
                            }
                        }
                        if self.items_seen >= max_arr { return Err(limit_arr(ctx, max_arr)); }
                        self.items_seen = self.items_seen.saturating_add(1);
                        if self.has_replace {
                            if (self.cmd.len() as u64) > max_arr { return Err(limit_arr(ctx, max_arr)); }
                            self.batch.try_reserve(self.cmd.len())?;
                            self.stage = ST_REPLACE;
                        } else {
                            self.stage = ST_ARGS;
                        }
                    }
                    1 => return Ok(CmdPoll::Yield),
                    _ => {
                        self.eof = true;
                        if self.batch.is_empty() { return Ok(CmdPoll::Done(self.last_nonzero)); }
                        self.stage = ST_DISPATCH;
                    }
                },
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::fiber::{Fiber, HostReq, Opts, Outcome, Status, Step};
    use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Code, HostKind, HostStat, Op, Vfs};
    use crate::mem::{Budget, KRc, LimitId};
    use crate::shell::{Config, Shell, G_HOST_FS};
    use std::{string::String, vec::Vec};

    const CEIL: u64 = 1 << 30;
    type Res = Result<(), String>;

    fn eq<T: PartialEq + core::fmt::Debug>(got: T, want: T, tag: &str) -> Res {
        if got == want { Ok(()) } else { Err(std::format!("{tag}: got {got:?}, want {want:?}")) }
    }

    struct Run { exit: i32, status: Status, limit: Option<String>, out: Vec<u8>, err: Vec<u8>, steps: u64 }

    fn run_raw(cmd: &str, stdin: &[u8], overrides: &[(&str, u64)], fuel: u64) -> Result<(i32, Status, Option<String>, Vec<u8>, Vec<u8>), String> {
        let r = run_all(cmd, stdin, overrides, fuel)?;
        Ok((r.exit, r.status, r.limit, r.out, r.err))
    }

    fn run_all(cmd: &str, stdin: &[u8], overrides: &[(&str, u64)], fuel: u64) -> Result<Run, String> {
        crate::mem::testing::reset(CEIL);
        let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
        let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?, &meta).map_err(|_| String::from("vfs"))?;
        vfs.op(Op::WriteFile { path: b"/in", data: stdin, offset: None, truncate: true, mode: None, mtime_ms: None }).map_err(|e| std::format!("{e:?}"))?;
        let cfg = Config { profile: 1, overrides, env: &[(b"PATH", b"/usr/bin:/bin", true)], ..Config::default() };
        let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?, &meta).map_err(|_| String::from("shell"))?;
        let script = if stdin.is_empty() { String::from(cmd) } else { std::format!("{cmd} </in") };
        let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).map_err(|e| std::format!("{e:?}"))?;
        let mut steps = 0u64;
        let res = loop {
            steps = steps.saturating_add(1);
            match f.run(fuel) {
                Step::Done(r) => break r,
                Step::OutOfFuel => {}
                Step::Host { .. } => return Err(String::from("unexpected host call")),
            }
        };
        let (mut out, mut err) = (Vec::new(), Vec::new());
        f.drain_output(false, 1 << 20, |c| out.extend_from_slice(c));
        f.drain_output(true, 1 << 20, |c| err.extend_from_slice(c));
        Ok(Run { exit: res.exit, status: res.status, limit: res.limit_name.map(|s| String::from(s.as_str())), out, err, steps })
    }

    struct HostBatch(Vec<(u8, &'static [u8])>);
    impl<'a> BatchList<'a, BatchResult<'a>> for HostBatch {
        fn len(&self) -> usize { self.0.len() }
        fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
            self.0.get(i).map(|&(kind, d)| match kind {
                0 => Ok(BatchOk::Info(HostStat { kind: HostKind::File, size: 2, mode: 0o644, mtime_ms: 0, dev: 1, ino: 1 })),
                1 => Ok(BatchOk::Data(d)),
                _ => Err((Code::Unsupported, b"".as_slice())),
            })
        }
    }

    #[test]
    fn xargs_binary_non_utf8_and_buffer_boundaries() -> Res {
        let mut input = Vec::from(&b"raw\xa0byte\xff\xc2A"[..]);
        input.extend_from_slice(b"\xc2\xa0split");
        let (c, st, _, out, err) = run_raw("xargs -n 1 echo", &input, &[], 100_000)?;
        eq((c, st, err.as_slice()), (0, Status::Completed, b"".as_slice()), "non-utf8 status")?;
        eq(out, Vec::from(&b"raw\xa0byte\xff\xc2A\nsplit\n"[..]), "non-utf8 split")?;

        let mut split_ws = vec![b'x'; 511];
        split_ws.extend_from_slice(b"\xc2\xa0tail");
        let (_, _, _, o1, _) = run_raw("xargs -n 1 echo", &split_ws, &[], 1)?;
        let mut want = vec![b'x'; 511];
        want.extend_from_slice(b"\ntail\n");
        eq(o1, want, "utf8 ws straddling 512")?;

        let mut split_d = vec![b'a'; 510];
        split_d.extend_from_slice(b":::b:c");
        let (_, _, _, o2, _) = run_raw("xargs -d ::: -n 1 echo", &split_d, &[], 1)?;
        let mut wd = vec![b'a'; 510];
        wd.extend_from_slice(b"\nb:c\n");
        eq(o2, wd, "multi-byte delim straddling 512")
    }

    #[test]
    fn xargs_limits_input_string_array_cmd_depth_work_output() -> Res {
        let (_, st, lim, _, err) = run_raw("printf 01234567890 | xargs echo", b"", &[("maxInputBytes", 8)], 100_000)?;
        eq((st, lim.as_deref()), (Status::LimitExceeded, Some("maxInputBytes")), "maxInputBytes")?;
        if !err.starts_with(b"bash: xargs: input size limit exceeded") { return Err(String::from("bad maxInputBytes msg")); }
        for (cmd, stdin, ov, want) in [
            ("xargs echo", b"01234567890".as_slice(), ("maxStringLength", 8u64), "maxStringLength"),
            ("xargs -I {} echo pre-{}-post", b"12345".as_slice(), ("maxStringLength", 8), "maxStringLength"),
            ("xargs -n 1 echo", b"a b c".as_slice(), ("maxArrayElements", 2), "maxArrayElements"),
            ("xargs echo", b"a".as_slice(), ("maxExecDepth", 0), "maxExecDepth"),
            ("xargs -t echo", b"0123456789".as_slice(), ("maxOutputSize", 8), "maxOutputSize"),
            ("xargs echo", b"a b c d e".as_slice(), ("maxWorkUnits", 3), "maxWorkUnits"),
        ] {
            let (_, st, lim, _, _) = run_raw(cmd, stdin, &[ov], 100_000)?;
            eq((st, lim.as_deref()), (Status::LimitExceeded, Some(want)), want)?;
        }
        let (_, st, lim, out, _) = run_raw("xargs -n 1 echo", b"1 2 3", &[("maxCommandCount", 3)], 100_000)?;
        eq((st, lim.as_deref(), out.as_slice()), (Status::LimitExceeded, Some("maxCommandCount"), b"1\n2\n".as_slice()), "maxCommandCount")
    }

    #[test]
    fn xargs_parallel_sequential_host_and_discovery() -> Res {
        let (c, st, _, out, err) = run_raw("which xargs; xargs -n 1 -r echo", b"hi\n", &[], 100_000)?;
        eq((c, st, out.as_slice(), err.as_slice()), (0, Status::Completed, b"/usr/bin/xargs\nhi\n".as_slice(), b"".as_slice()), "which")?;
        for fuel in [100_000u64, 1] {
            crate::mem::testing::reset(CEIL);
            let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|e| std::format!("{e:?}"))?;
            let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).map_err(|e| std::format!("{e:?}"))?, &meta).map_err(|_| String::from("vfs"))?;
            vfs.mount_host(b"/m", 1).map_err(|e| std::format!("{e:?}"))?;
            let cfg = Config { profile: 1, grants: G_HOST_FS, env: &[(b"PATH", b"/usr/bin:/bin", true)], ..Config::default() };
            let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).map_err(|e| std::format!("{e:?}"))?, &meta).map_err(|_| String::from("shell"))?;
            let mut f = Fiber::spawn(sh, None, &Opts { script: b"printf 'a\\nb\\n' | xargs -P 2 -n 1 cat", cwd: Some(b"/m"), ..Opts::default() }).map_err(|e| std::format!("{e:?}"))?;
            let (mut epochs, mut step) = (Vec::new(), f.run(fuel));
            let res = loop {
                match step {
                    Step::Done(r) => break r,
                    Step::OutOfFuel => step = f.run(fuel),
                    Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                        epochs.push(epoch);
                        let mut replies = Vec::new();
                        for op in ops.as_slice() {
                            match op {
                                BatchOp::Stat(_) => replies.push((0u8, b"".as_slice())),
                                BatchOp::ReadFile { offset: 0, .. } => replies.push((1u8, b"ok".as_slice())),
                                BatchOp::ReadFile { .. } => replies.push((1u8, b"".as_slice())),
                                _ => return Err(String::from("unexpected batch op")),
                            }
                        }
                        step = f.resume(epoch, Outcome::Fs(&HostBatch(replies))).map_err(|e| std::format!("{e:?}"))?;
                    }
                    Step::Host { .. } => return Err(String::from("unexpected host call")),
                }
            };
            let mut o = Vec::new();
            f.drain_output(false, 1 << 20, |c| o.extend_from_slice(c));
            eq((res.exit, res.status, o.as_slice()), (0, Status::Completed, b"okok".as_slice()), "host -P 2")?;
            let mut sorted = epochs.clone();
            sorted.sort_unstable();
            eq(epochs, sorted, "monotonic epochs")?;
        }
        Ok(())
    }

    fn count_sub(data: &[u8], needle: &[u8]) -> usize {
        data.windows(needle.len()).filter(|w| *w == needle).count()
    }

    /// Work units `script` consumes on `stdin` at step `fuel`, read off the `maxWorkUnits` ceiling: a
    /// run trips exactly when its total work exceeds the ceiling, so the largest ceiling that does not
    /// trip is the count itself.
    fn work_at(tag: &str, script: &str, stdin: &[u8], fuel: u64) -> Result<u64, String> {
        let trips = |cap: u64| -> Result<bool, String> {
            let (_, st, lim, _, _) = run_raw(script, stdin, &[("maxWorkUnits", cap)], fuel)?;
            Ok(st == Status::LimitExceeded && lim.as_deref() == Some("maxWorkUnits"))
        };
        let (mut lo, mut hi) = (0u64, 1u64);
        while trips(hi)? {
            lo = hi;
            hi = hi.checked_mul(2).filter(|&h| h <= 1_000_000).ok_or_else(|| std::format!("{tag}: work over 1e6"))?;
        }
        while lo.saturating_add(1) < hi {
            let mid = lo.saturating_add((hi - lo) / 2);
            if trips(mid)? { lo = mid } else { hi = mid }
        }
        Ok(hi)
    }

    /// Work units `script` consumes on `stdin` in one slice (`work_at` at a fuel the run never hits).
    fn work_units(tag: &str, script: &str, stdin: &[u8]) -> Result<u64, String> {
        work_at(tag, script, stdin, 1_000_000)
    }

    #[test]
    fn xargs_delim_windows_are_charged_and_resumable() -> Res {
        let delim = std::format!("{}ZZ", "ab".repeat(39));
        let mut input = Vec::new();
        for _ in 0..6 { input.extend_from_slice(b"abababababababababab"); }
        input.extend_from_slice(b"ac");
        let multi = std::format!("xargs -d {delim} -n 1 printf '[%s]'");
        let (_, st, _, base, _) = run_raw(&multi, &input, &[], 1_000_000)?;
        eq(st, Status::Completed, "multi-byte delimiter")?;
        if base.is_empty() { return Err(String::from("multi-byte delimiter produced no item")); }
        for fuel in [1u64, 3, 64] {
            let (c, fst, _, out, err) = run_raw(&multi, &input, &[], fuel)?;
            eq((c, fst, err.as_slice(), out.as_slice()), (0, Status::Completed, b"".as_slice(), base.as_slice()), "resumed delimiter scan")?;
        }
        let scan = |reps: usize| -> Result<u64, String> {
            let delim = std::format!("{}ZZ", "ab".repeat(reps));
            let mut input = Vec::new();
            for _ in 0..1000 { input.extend_from_slice(b"ab"); }
            work_units("delimiter scan", &std::format!("xargs -d {delim} -n 1 printf '[%s]'"), &input)
        };
        let (short, long) = (scan(31)?, scan(320)?);
        if long < short.saturating_mul(2) {
            return Err(std::format!("delimiter comparison not charged per byte: {long} vs {short}"));
        }
        Ok(())
    }

    /// Work of an `-I` run over `stdin`, with a constant-length template word holding `holes` `X`
    /// placeholders. Only the number of searches and substitutions varies, so any cost attached to
    /// them shows up in the difference between two runs.
    fn placeholder_work(tag: &str, verbose: bool, holes: usize, stdin: &[u8]) -> Result<u64, String> {
        let mut word = vec![b'p'; 8000];
        for i in 0..holes { word[40 + i * 39] = b'X'; }
        let word = String::from_utf8(word).map_err(|_| String::from("template"))?;
        let flag = if verbose { " -t" } else { "" };
        work_units(tag, &std::format!("xargs -d '\\n' -I X{flag} true {word}"), stdin)
    }

    #[test]
    fn xargs_replace_and_verbose_charge_searches_and_resume() -> Res {
        let word = std::format!("{}X{}X{}", "p".repeat(3000), "q".repeat(3000), "r".repeat(1000));
        let spaced = std::format!("{} X {}", "s".repeat(3000), "t".repeat(1000));
        let input = Vec::from(&b"aa\nbb\n"[..]);
        for (script, tag) in [
            (std::format!("xargs -d '\\n' -I X echo {word}"), "replace"),
            (std::format!("xargs -d '\\n' -I X -t printf '[%s]\\n' '{spaced}'"), "verbose"),
        ] {
            let (_, st, _, out, err) = run_raw(&script, &input, &[], 1_000_000)?;
            eq(st, Status::Completed, tag)?;
            if count_sub(&out, b"aa") == 0 || count_sub(&out, b"bb") == 0 { return Err(std::format!("{tag}: substitution missing")); }
            for fuel in [1u64, 3, 64] {
                let (c, fst, _, fout, ferr) = run_raw(&script, &input, &[], fuel)?;
                eq((c, fst, fout.as_slice(), ferr.as_slice()), (0, st, out.as_slice(), err.as_slice()), tag)?;
            }
        }
        for (tag, verbose) in [("replace", false), ("verbose", true)] {
            let (few, many) = (placeholder_work(tag, verbose, 1, &input)?, placeholder_work(tag, verbose, 200, &input)?);
            if many < few.saturating_add(100) {
                return Err(std::format!("{tag}: searches not charged: {many} vs {few}"));
            }
        }
        Ok(())
    }

    /// `run` steps a script takes at step fuel 1: one sandbox slice per step, so the count follows
    /// the number of checkpoints the command passes.
    fn step_count(tag: &str, script: &str, stdin: &[u8]) -> Result<u64, String> {
        let r = run_all(script, stdin, &[], 1)?;
        eq(r.status, Status::Completed, tag)?;
        Ok(r.steps)
    }

    #[test]
    fn xargs_replace_search_is_windowed_and_resumes() -> Res {
        // Round-2 review P1-02: with `TOKEN` = 4096 `a` then `b` and `WORD` = 8192 `a`, the `-I`
        // search walks 4096 near-matching candidates. Every comparison window must be charged and
        // pass a checkpoint, and a search resumed after a yield must not start over.
        let token = std::format!("{}b", "a".repeat(4096));
        let word = "a".repeat(8192);
        let script = std::format!("xargs -I {token} echo {word}");
        let (c, st, _, out, err) = run_raw(&script, b"x", &[], 1_000_000)?;
        let want = std::format!("{word}\n");
        eq((c, st, err.as_slice(), out.as_slice()), (0, Status::Completed, b"".as_slice(), want.as_bytes()), "near-miss word")?;
        for fuel in [1u64, 3, 64] {
            let (fc, fst, _, fout, ferr) = run_raw(&script, b"x", &[], fuel)?;
            eq((fc, fst, fout.as_slice(), ferr.as_slice()), (0, st, out.as_slice(), err.as_slice()), "near-miss resume")?;
        }
        let short = std::format!("xargs -I X echo {word}");
        let (near, once) = (step_count("near-miss", &script, b"x")?, step_count("one-byte token", &short, b"x")?);
        if near < once.saturating_add(40) {
            return Err(std::format!("-I search not windowed: {near} vs {once} steps at fuel 1"));
        }
        let (few, many) = (work_units("one-byte token", &short, b"x")?, work_units("near-miss", &script, b"x")?);
        if many < few.saturating_add(500) {
            return Err(std::format!("-I search not charged per window: {many} vs {few} units"));
        }
        Ok(())
    }

    #[test]
    fn xargs_copies_and_verbose_quote_scan_are_windowed() -> Res {
        // Round-2 review P1-02: `xargs -I X echo X` with a 32 KiB item, `xargs -t echo WORD` with a
        // 32 KiB fixed word and the quote scan of that word must each copy or scan one bounded window
        // per checkpoint instead of one whole argument, and replay identically at step fuel 1.
        let item = "a".repeat(1 << 15);
        let want = std::format!("{item}\n");
        for fuel in [1u64, 3, 64, 1_000_000] {
            let (c, st, _, out, err) = run_raw("xargs -I X echo X", item.as_bytes(), &[], fuel)?;
            eq((c, st, out.as_slice(), err.as_slice()), (0, Status::Completed, want.as_bytes(), b"".as_slice()), "32 KiB item")?;
        }
        let word = "a".repeat(1 << 15);
        let verbose = std::format!("xargs -t echo {word}");
        for fuel in [1u64, 3, 64, 1_000_000] {
            let (c, st, _, out, err) = run_raw(&verbose, b"item\n", &[], fuel)?;
            eq((c, st, out.as_slice(), err.as_slice()), (0, Status::Completed, std::format!("{word} item\n").as_bytes(), std::format!("echo {word} item\n").as_bytes()), "32 KiB verbose word")?;
        }
        let big = "a".repeat(1 << 18);
        let small_item = step_count("item 1 KiB", "xargs -I X true X", "a".repeat(1 << 10).as_bytes())?;
        let big_item = step_count("item 256 KiB", "xargs -I X true X", big.as_bytes())?;
        if big_item < small_item.saturating_add(60) {
            return Err(std::format!("-I insertion not windowed: {big_item} vs {small_item} steps"));
        }
        // One batch per item: the initial argument is copied again for each of the 32 batches, so the
        // copy dominates the one-off cost of parsing a script that holds the word.
        let many = "a ".repeat(32);
        let small_arg = step_count("argument 1 KiB", &format!("xargs -n 1 true {}", "a".repeat(1 << 10)), many.as_bytes())?;
        let big_arg = step_count("argument 256 KiB", &format!("xargs -n 1 true {big}"), many.as_bytes())?;
        if big_arg < small_arg.saturating_add(1000) {
            return Err(std::format!("fixed argument not windowed: {big_arg} vs {small_arg} steps"));
        }
        // The quote scan covers the whole word when no quoted byte appears in it and stops at the first
        // window otherwise, so two words of the same length separate the scanned length from the copy.
        let plain = work_units("plain word", &format!("xargs -t true {big}"), b"item\n")?;
        let quoted = work_units("quoted word", &format!("xargs -t true ' {}'", "a".repeat((1 << 18) - 1)), b"item\n")?;
        if plain < quoted.saturating_add(500) {
            return Err(std::format!("-t quote scan not charged per window: {plain} vs {quoted} units"));
        }
        // A multi-byte character straddling a scan window must still decide the quoting: the window end
        // is aligned to a character boundary, so the scan never splits one.
        let spaced = std::format!("{}\u{a0}{}", "a".repeat(255), "b".repeat(100));
        for fuel in [1u64, 1_000_000] {
            let (c, st, _, out, err) = run_raw(&std::format!("xargs -t echo {spaced}"), b"item\n", &[], fuel)?;
            eq((c, st, out.as_slice(), err.as_slice()), (0, Status::Completed, std::format!("{spaced} item\n").as_bytes(), std::format!("echo \"{spaced}\" item\n").as_bytes()), "multi-byte quote window")?;
        }
        Ok(())
    }

    #[test]
    fn xargs_empty_arguments_are_metered_at_every_fuel() -> Res {
        // Round-3 review P1-02: the 4096 empty fixed arguments of `xargs -n 1 true '' '' ...` copy no
        // byte and search no candidate, so `fill_args` and `replace_batch` used to charge nothing for
        // them. Both spellings keep the same argument count and only differ in the batch path, so the
        // totals separate the missing charge from everything else the run pays.
        const N: usize = 4096;
        for (tag, flag, searches) in [("plain", "-n 1", false), ("replace", "-I X", true)] {
            let script = |word: &str| std::format!("xargs {flag} true{}", word.repeat(N));
            let (empty, filled) = (script(" ''"), script(" a"));
            for fuel in [1u64, 1_000_000] {
                let (c, st, _, out, err) = run_raw(&empty, b"item\n", &[], fuel)?;
                eq((c, st, out.as_slice(), err.as_slice()), (0, Status::Completed, b"".as_slice(), b"".as_slice()), tag)?;
                let (fc, fst, _, fout, ferr) = run_raw(&filled, b"item\n", &[], fuel)?;
                eq((fc, fst, fout.as_slice(), ferr.as_slice()), (0, Status::Completed, b"".as_slice(), b"".as_slice()), tag)?;
            }
            let (empty_hi, filled_hi) = (work_units(tag, &empty, b"item\n")?, work_units(tag, &filled, b"item\n")?);
            let (empty_lo, filled_lo) = (work_at(tag, &empty, b"item\n", 1)?, work_at(tag, &filled, b"item\n", 1)?);
            eq((empty_lo, filled_lo), (empty_hi, filled_hi), "empty arguments: work follows the fuel slice")?;
            // An empty argument costs the one minimum unit; a one-byte one costs that same unit as a
            // copy, plus `-I`'s search of the word for the replacement token.
            let want = if searches { filled_hi.saturating_sub(N as u64) } else { filled_hi };
            if empty_hi != want {
                return Err(std::format!("{tag}: empty arguments cost {empty_hi} units, not {want} (one-byte run: {filled_hi})"));
            }
        }
        Ok(())
    }

    #[test]
    fn xargs_verbose_quote_window_stays_bounded() -> Res {
        // Round-3 review P1-02: a delimiter-mode item made of UTF-8 continuation bytes used to be
        // swallowed by a single quote window that only charged one unit. The window end now only
        // extends over one valid character, so the trace of a 32 KiB malformed item costs one unit
        // per window at every fuel slice, and the quoting decision itself does not change.
        let malformed = vec![0x80u8; 1 << 15];
        let mut quoted = vec![b' '];
        quoted.extend_from_slice(&malformed);
        let script = "xargs -d , -t true";
        for (tag, item, quotes) in [("malformed", &malformed, false), ("quoted", &quoted, true)] {
            let mut input = Vec::from(item.as_slice());
            input.push(b',');
            let mut want = Vec::from(&b"true "[..]);
            if quotes { want.push(b'"'); }
            want.extend_from_slice(item);
            if quotes { want.push(b'"'); }
            want.push(b'\n');
            for fuel in [1u64, 3, 1_000_000] {
                let (c, st, _, out, err) = run_raw(script, &input, &[], fuel)?;
                eq((c, st, out.as_slice(), err.as_slice()), (0, Status::Completed, b"".as_slice(), want.as_slice()), tag)?;
            }
        }
        let scan = |item: &[u8], fuel: u64| -> Result<u64, String> {
            let mut input = Vec::from(item);
            input.push(b',');
            work_at("quote window", script, &input, fuel)
        };
        let (deep_hi, quick_hi) = (scan(&malformed, 1_000_000)?, scan(&quoted, 1_000_000)?);
        eq((scan(&malformed, 1)?, scan(&quoted, 1)?), (deep_hi, quick_hi), "quote window: work follows the fuel slice")?;
        if deep_hi < quick_hi.saturating_add(100) {
            return Err(std::format!("quote window not bounded: {deep_hi} units for the malformed item vs {quick_hi} for the quoted one"));
        }
        Ok(())
    }
}
