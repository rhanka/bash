use super::cmd_mkdir::{Phase, Task};
use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fs::Code;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "mktemp", kind: CommandKind::Standard, flags: &["-d", "-u", "-q", "-p", "-t"], start }];

const HELP: &str = "mktemp - create a temporary file or directory and print its name\n\nUsage: mktemp [OPTION]... [TEMPLATE]\n\nDescription:\n  Create a uniquely named temporary file (or directory with -d) and write\n  its name to standard output. TEMPLATE must end in at least three 'X's,\n  which are replaced with random characters; it defaults to tmp.XXXXXXXXXX.\n  Without -p/-t/--tmpdir a bare TEMPLATE is relative to the current\n  directory, while the default template is placed in $TMPDIR (or /tmp).\n  Files are created with mode 0600 and directories with mode 0700.\n\nOptions:\n  -d, --directory        create a directory, not a file\n  -u, --dry-run          do not create anything, merely print a name\n  -q, --quiet            suppress diagnostics about creation failure\n      --suffix=SUFF      append SUFF to TEMPLATE (must not contain a slash)\n  -p DIR, --tmpdir[=DIR] interpret TEMPLATE relative to DIR\n                         (defaults to $TMPDIR, or /tmp when unset)\n  -t                     interpret TEMPLATE as a single file name\n                         component, relative to the temporary directory\n  -h, --help             display this help and exit\n      --version          output version information and exit\n\nExamples:\n  mktemp\n  mktemp -d\n  mktemp /tmp/build-XXXXXX\n  mktemp --suffix=.txt fileXXXXXX\n";
const ALPHA: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_";

fn push_bits(vals: &mut KVec<bool>, v: u64, n: usize) -> Result<(), Fail> {
    for i in 0..n { vals.try_push((v >> i) & 1 == 1)?; }
    Ok(())
}

fn join(dir: &[u8], name: &[u8], budget: &crate::mem::Budget) -> Result<KBytes, crate::mem::MemError> {
    let mut out = KBytes::new_in(budget);
    out.try_extend_from_slice(dir)?;
    if !dir.ends_with(b"/") { out.try_push(b'/')?; }
    out.try_extend_from_slice(name)?;
    Ok(out)
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    ctx.charge_work((args.len() as u64).saturating_add(1))?;
    for arg in args.iter() {
        let w = arg.as_slice();
        if w == b"--help" || w == b"-h" { return support::help(ctx, HELP); }
        if w == b"--version" {
            ctx.charge_work(1)?;
            ctx.stdout(b"mktemp (just-bash) 9.4\n")?;
            return Ok(CmdPoll::Done(0));
        }
    }
    let budget_owned = ctx.live_budget().clone();
    let budget = &budget_owned;
    let (mut dir_flag, mut dry, mut quiet, mut t_flag, mut tmpdir_bare, mut seen_dd) = (false, false, false, false, false, false);
    let mut p_loc: Option<(usize, usize)> = None;
    let mut suffix_loc: Option<(usize, usize)> = None;
    let mut ops = KVec::<usize>::new_in(budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if seen_dd { ops.try_push(i)?; i = i.saturating_add(1); continue; }
        if w == b"--" { seen_dd = true; i = i.saturating_add(1); continue; }
        if w.starts_with(b"--") {
            if w == b"--directory" { dir_flag = true; }
            else if w == b"--dry-run" { dry = true; }
            else if w == b"--quiet" { quiet = true; }
            else if w == b"--tmpdir" { tmpdir_bare = true; }
            else if w.starts_with(b"--tmpdir=") { p_loc = Some((i, 9)); }
            else if w == b"--suffix" {
                if i.saturating_add(1) >= args.len() { return support::usage_error(ctx, "mktemp", b"option '--suffix' requires an argument", 1); }
                i = i.saturating_add(1);
                suffix_loc = Some((i, 0));
            } else if w.starts_with(b"--suffix=") { suffix_loc = Some((i, 9)); }
            else { return support::unknown_option(ctx, "mktemp", w); }
            i = i.saturating_add(1);
            continue;
        }
        if w.starts_with(b"-") && w.len() > 1 {
            let mut p = 1usize;
            while let Some(&b) = w.get(p) {
                match b {
                    b'd' => dir_flag = true,
                    b'u' => dry = true,
                    b'q' => quiet = true,
                    b't' => t_flag = true,
                    b'p' => {
                        let loc = if p.saturating_add(1) < w.len() { (i, p.saturating_add(1)) }
                            else if i.saturating_add(1) < args.len() { i = i.saturating_add(1); (i, 0) }
                            else { return support::usage_error(ctx, "mktemp", b"option requires an argument -- 'p'", 1); };
                        p_loc = Some(loc);
                        break;
                    }
                    _ => return support::invalid_bundle_opt(ctx, "mktemp", w.get(p..).unwrap_or(b"")),
                }
                p = p.saturating_add(1);
            }
            i = i.saturating_add(1);
            continue;
        }
        ops.try_push(i)?;
        i = i.saturating_add(1);
    }
    if ops.len() > 1 {
        return support::usage_error(ctx, "mktemp", b"too many templates", 1);
    }
    let template_given = !ops.is_empty();
    let tmpl_word: KBytes = match ops.first().and_then(|&j| args.get(j)) {
        Some(a) => bytes_in(a.as_slice(), budget)?,
        None => bytes_in(b"tmp.XXXXXXXXXX", budget)?,
    };
    let mut suffix = KBytes::new_in(budget);
    if let Some((si, so)) = suffix_loc {
        if let Some(a) = args.get(si).and_then(|a| a.get(so..)) { suffix.try_extend_from_slice(a)?; }
    }
    let name_part: &[u8] = if t_flag {
        match tmpl_word.iter().rposition(|&b| b == b'/') {
            Some(pos) => tmpl_word.get(pos.saturating_add(1)..).unwrap_or(b""),
            None => &tmpl_word,
        }
    } else { &tmpl_word };
    let run_len = name_part.iter().rev().take_while(|&&b| b == b'X').count();
    if run_len < 3 { support::write_stderr_parts(ctx, &[b"mktemp: too few X's in template '", &tmpl_word, b"'\n"])?; return Ok(CmdPoll::Done(1)); }
    if suffix.contains(&b'/') { support::write_stderr_parts(ctx, &[b"mktemp: invalid suffix '", &suffix, b"', contains directory separator\n"])?; return Ok(CmdPoll::Done(1)); }
    let mut p_val: Option<KBytes> = None;
    if let Some((pi, po)) = p_loc {
        let mut v = KBytes::new_in(budget);
        if let Some(a) = args.get(pi).and_then(|a| a.get(po..)) { v.try_extend_from_slice(a)?; }
        p_val = Some(v);
    }
    let mut tempdir = KBytes::new_in(budget);
    if let Some(pv) = &p_val { tempdir.try_extend_from_slice(pv)?; }
    else if t_flag || tmpdir_bare {
        let from_env = ctx.env().get(b"TMPDIR").filter(|e| !e.value.is_empty());
        match from_env {
            Some(e) => tempdir.try_extend_from_slice(&e.value)?,
            None => tempdir.try_extend_from_slice(b"/tmp")?,
        }
    } else { tempdir.try_extend_from_slice(b"/tmp")?; }
    let has_slash = tmpl_word.contains(&b'/');
    let mut full = if t_flag {
        join(&tempdir, name_part, budget)?
    } else if has_slash {
        match &p_val {
            Some(pv) => join(pv, &tmpl_word, budget)?,
            None => bytes_in(&tmpl_word, budget)?,
        }
    } else if template_given && p_val.is_none() && !tmpdir_bare {
        bytes_in(&tmpl_word, budget)?
    } else {
        join(&tempdir, &tmpl_word, budget)?
    };
    let run_start = full.len().saturating_sub(run_len);
    full.try_extend_from_slice(&suffix)?;
    let max_attempts = crate::limits::index_of("maxLoopIterations")
        .and_then(|ix| ctx.limits().vals.get(ix).copied())
        .unwrap_or(u64::MAX);
    let mut fargs = KVec::<KBytes>::new_in(budget);
    fargs.try_push(full)?;
    fargs.try_push(tmpl_word)?;
    fargs.try_push(KBytes::new_in(budget))?;
    let mut tasks = KVec::<Task>::new_in(budget);
    tasks.try_push(Task::Not)?;
    let mut vals = KVec::<bool>::new_in(budget);
    push_bits(&mut vals, run_start as u64, 32)?;
    push_bits(&mut vals, run_len as u64, 32)?;
    push_bits(&mut vals, 0, 32)?;
    push_bits(&mut vals, u64::from(u32::try_from(max_attempts).unwrap_or(u32::MAX)), 32)?;
    for b in [dir_flag, dry, quiet] { vals.try_push(b)?; }
    let mut frame = Mktemp { args: fargs, tasks, vals, probe: None };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}
/// Same layout as `cmd_mkdir::Mkdir` (mirrors the `test` builtin's frame, rule R10).
/// `args` holds [template, display template, candidate]; `vals` prefix bits:
/// 0..32 run start, 32..64 run length, 64..96 attempt, 96..128 attempt ceiling,
/// 128 directory, 129 dry-run, 130 quiet. The probe phase carries no information
/// (one create operation); its payload is 0.
struct Mktemp {
    args: KVec<KBytes>,
    #[allow(dead_code)]
    tasks: KVec<Task>,
    vals: KVec<bool>,
    probe: Option<(Phase, VfsAccess)>,
}
impl Mktemp {
    fn flag(&self, bit: usize) -> bool { self.vals.get(128usize.saturating_add(bit)).copied().unwrap_or(false) }
    fn get_u32(&self, off: usize) -> u32 {
        let mut v = 0u32;
        for i in 0..32 {
            if self.vals.get(off.saturating_add(i)).copied().unwrap_or(false) { v |= 1u32 << i; }
        }
        v
    }
    fn set_u32(&mut self, off: usize, v: u32) {
        let s = self.vals.as_mut_slice();
        for i in 0..32 {
            if let Some(slot) = s.get_mut(off.saturating_add(i)) { *slot = (v >> i) & 1 == 1; }
        }
    }
    fn mint(&mut self, ctx: &CmdCtx<'_>) -> Result<(), Fail> {
        let run_start = self.get_u32(0) as usize;
        let run_len = self.get_u32(32) as usize;
        if self.args.get(2).is_none_or(KBytes::is_empty) {
            let t = crate::util::bytes_in(self.args.first().map_or(b"".as_slice(), KBytes::as_slice), ctx.live_budget())?;
            if let Some(c) = self.args.as_mut_slice().get_mut(2) { c.try_extend_from_slice(&t)?; }
        }
        if let Some(c) = self.args.as_mut_slice().get_mut(2) {
            for j in 0..run_len {
                let ix = (ctx.next_random() % 63) as usize;
                let pos = run_start.saturating_add(j);
                if let Some(slot) = c.as_mut_slice().get_mut(pos) { *slot = ALPHA.get(ix).copied().unwrap_or(b'A'); }
            }
        }
        Ok(())
    }
    fn fail_create(&self, ctx: &mut CmdCtx<'_>, code: Code) -> Result<CmdPoll, Fail> {
        if !self.flag(2) {
            let disp = self.args.get(1).map_or(b"".as_slice(), KBytes::as_slice);
            support::write_stderr_parts(ctx, &[b"mktemp: failed to create ", if self.flag(0) { b"directory" } else { b"file" }, b" via template '", disp, b"': ", fs_err::reason(code).as_bytes(), b"\n"])?;
        }
        Ok(CmdPoll::Done(1))
    }
    fn print_cand(&self, ctx: &mut CmdCtx<'_>) -> Result<CmdPoll, Fail> {
        ctx.charge_work(1)?;
        let cand = self.args.get(2).map_or(b"".as_slice(), KBytes::as_slice);
        ctx.stdout(cand)?;
        ctx.stdout(b"\n")?;
        Ok(CmdPoll::Done(0))
    }
}
impl CmdFrame for Mktemp {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        loop {
            if let Some((phase, mut vfs)) = self.probe.take() {
                match vfs.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(p) => { self.probe = Some((phase, vfs)); return Ok(p); }
                    VfsPoll::Ready(reply) => {
                        match reply {
                            Ok(_) => return self.print_cand(ctx),
                            Err(Code::Exists) => { let a = self.get_u32(64); self.set_u32(64, a.saturating_add(1)); }
                            Err(Code::NoSpace) => return Err(fs_err::fail_of(Code::NoSpace)),
                            Err(code) => return self.fail_create(ctx, code),
                        }
                    }
                }
                continue;
            }
            if self.flag(1) {
                self.mint(ctx)?;
                return self.print_cand(ctx);
            }
            if self.get_u32(64) >= self.get_u32(96) { return self.fail_create(ctx, Code::Exists); }
            if ctx.should_yield() { return Ok(CmdPoll::Yield); }
            ctx.charge_work(1)?;
            self.mint(ctx)?;
            let cand = self.args.get(2).map_or(b"".as_slice(), KBytes::as_slice);
            self.probe = Some((Phase::Stat(0), if self.flag(0) {
                VfsAccess::mkdir(ctx, cand, false, Some(0o700))?
            } else {
                VfsAccess::create_exclusive(ctx, cand, 0o600, false)?
            }));
        }
    }
}
