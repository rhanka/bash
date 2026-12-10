use super::cmd_mkdir::{Phase, Task};
use super::support::date_parse::{parse_date_ms, parse_stamp_ms};
use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll, VfsReply};
use crate::fs::Code;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "touch", kind: CommandKind::Standard, flags: &["-a", "-c", "-d", "-m"], start }];

#[derive(Clone, Copy)]
enum TimeSel { Date(usize, usize), Stamp(usize, usize), Ref(usize, usize) }

fn requires_arg(ctx: &mut CmdCtx<'_>, letter: u8) -> Result<CmdPoll, Fail> {
    let text: &[u8] = match letter {
        b'd' => b"option requires an argument -- 'd'",
        b't' => b"option requires an argument -- 't'",
        _ => b"option requires an argument -- 'r'",
    };
    support::usage_error(ctx, "touch", text, 1)
}

fn invalid_date(ctx: &mut CmdCtx<'_>, text: &[u8]) -> Result<CmdPoll, Fail> {
    support::write_stderr_parts(ctx, &[b"touch: invalid date format '", text, b"'\n"])?;
    Ok(CmdPoll::Done(1))
}

fn sel_loc(args: &[KBytes], i: usize, off: usize) -> &[u8] {
    args.get(i).and_then(|a| a.get(off..)).unwrap_or(b"")
}

fn push_bits(vals: &mut KVec<bool>, v: u64, n: usize) -> Result<(), Fail> {
    for i in 0..n { vals.try_push((v >> i) & 1 == 1)?; }
    Ok(())
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    let budget = ctx.live_budget();
    let (mut a_flag, mut m_flag, mut nocreate, mut seen_dd) = (false, false, false, false);
    let mut sel: Option<TimeSel> = None;
    let mut ops = KVec::<usize>::new_in(budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if seen_dd { ops.try_push(i)?; i = i.saturating_add(1); continue; }
        if w == b"--" { seen_dd = true; i = i.saturating_add(1); continue; }
        if w.starts_with(b"--") {
            if w == b"--no-create" { nocreate = true; }
            else if w == b"--date" {
                if i.saturating_add(1) >= args.len() { return requires_arg(ctx, b'd'); }
                i = i.saturating_add(1);
                sel = Some(TimeSel::Date(i, 0));
            } else if w.starts_with(b"--date=") { sel = Some(TimeSel::Date(i, 7)); }
            else { return support::unknown_option(ctx, "touch", w); }
            i = i.saturating_add(1);
            continue;
        }
        if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'a' => a_flag = true,
                    b'm' => m_flag = true,
                    b'c' => nocreate = true,
                    b'd' | b't' | b'r' => {
                        let loc = if i.saturating_add(1) < args.len() { i = i.saturating_add(1); (i, 0) }
                            else { return requires_arg(ctx, b); };
                        sel = Some(match b {
                            b'd' => TimeSel::Date(loc.0, loc.1),
                            b't' => TimeSel::Stamp(loc.0, loc.1),
                            _ => TimeSel::Ref(loc.0, loc.1),
                        });
                        break;
                    }
                    _ => return support::invalid_bundle_opt(ctx, "touch", w.get(p..).unwrap_or(b"")),
                }
                p = p.saturating_add(1);
            }
            i = i.saturating_add(1);
            continue;
        }
        ops.try_push(i)?;
        i = i.saturating_add(1);
    }
    if ops.is_empty() { return support::usage_error(ctx, "touch", b"missing file operand", 1); }
    let now_ms = i64::try_from(ctx.fiber.shell.virt_ms.get()).unwrap_or(i64::MAX);
    let mut t = now_ms;
    let mut ref_word: Option<KBytes> = None;
    match sel {
        Some(TimeSel::Date(i, off)) => match parse_date_ms(sel_loc(&args, i, off), now_ms) {
            Some(v) => t = v,
            None => return invalid_date(ctx, sel_loc(&args, i, off)),
        },
        Some(TimeSel::Stamp(i, off)) => match parse_stamp_ms(sel_loc(&args, i, off), now_ms) {
            Some(v) => t = v,
            None => return invalid_date(ctx, sel_loc(&args, i, off)),
        },
        Some(TimeSel::Ref(i, off)) => {
            let mut w = KBytes::new_in(budget);
            w.try_extend_from_slice(sel_loc(&args, i, off))?;
            ref_word = Some(w);
        }
        None => {}
    }
    let neither = !a_flag && !m_flag;
    let ref_pending = ref_word.is_some();
    let mut operands = KVec::<KBytes>::new_in(budget);
    for oi in ops.iter() {
        if let Some(w) = args.get(*oi) { operands.try_push(crate::util::bytes_in(w.as_slice(), budget)?)?; }
    }
    let nops = operands.len();
    if let Some(w) = ref_word { operands.try_push(w)?; }
    let mut tasks = KVec::<Task>::new_in(budget);
    for _ in 0..nops { tasks.try_push(Task::Not)?; }
    let mut vals = KVec::<bool>::new_in(budget);
    push_bits(&mut vals, t as u64, 64)?;
    for b in [a_flag || neither, m_flag || neither, nocreate, ref_pending, false, false, false, false] { vals.try_push(b)?; }
    let mut frame = Touch { args: operands, tasks, vals, probe: None };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

/// Same layout as `cmd_mkdir::Mkdir` (mirrors the `test` builtin's frame, rule R10).
/// `vals` prefix: bits 0..64 stamp `t` in ms, 64 change_a, 65 change_m, 66 nocreate,
/// 67 ref-stat pending; then one outcome bool per settled operand. `args` holds the
/// operands plus the `-r` reference word after them. The `Phase::Stat` payload selects
/// the sub-operation: 0 operand stat, 1 reference stat, 2 utimes/write (same replies).
struct Touch {
    args: KVec<KBytes>,
    tasks: KVec<Task>,
    vals: KVec<bool>,
    probe: Option<(Phase, VfsAccess)>,
}
impl CmdFrame for Touch {
    fn resume(&mut self, _ctx: &mut CmdCtx<'_>, _outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> { Ok(CmdPoll::Done(0)) }
}
