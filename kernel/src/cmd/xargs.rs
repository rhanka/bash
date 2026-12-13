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

impl CmdFrame for XargsFrame {
    fn resume(&mut self, _: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        Ok(CmdPoll::Done(0))
    }
}
