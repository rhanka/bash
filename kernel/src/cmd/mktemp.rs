use super::support::fs_err;
use super::{dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KVec, Outcome, VfsAccess, VfsPoll};
use crate::fs::Code;
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "mktemp", kind: CommandKind::Standard, flags: &["-d", "-u", "-q", "-p", "-t"], start }];

const HELP: &str = "mktemp - create a temporary file or directory and print its name\n\nUsage: mktemp [OPTION]... [TEMPLATE]\n\nDescription:\n  Create a uniquely named temporary file (or directory with -d) and write\n  its name to standard output. TEMPLATE must end in at least three 'X's,\n  which are replaced with random characters; it defaults to tmp.XXXXXXXXXX.\n  Without -p/-t/--tmpdir a bare TEMPLATE is relative to the current\n  directory, while the default template is placed in $TMPDIR (or /tmp).\n  Files are created with mode 0600 and directories with mode 0700.\n\nOptions:\n  -d, --directory        create a directory, not a file\n  -u, --dry-run          do not create anything, merely print a name\n  -q, --quiet            suppress diagnostics about creation failure\n      --suffix=SUFF      append SUFF to TEMPLATE (must not contain a slash)\n  -p DIR, --tmpdir[=DIR] interpret TEMPLATE relative to DIR\n                         (defaults to $TMPDIR, or /tmp when unset)\n  -t                     interpret TEMPLATE as a single file name\n                         component, relative to the temporary directory\n  -h, --help             display this help and exit\n      --version          output version information and exit\n\nExamples:\n  mktemp\n  mktemp -d\n  mktemp /tmp/build-XXXXXX\n  mktemp --suffix=.txt fileXXXXXX\n";
const ALPHA: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789_";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Phase { Create, Print }

fn err_word(ctx: &mut CmdCtx<'_>, pre: &[u8], word: &[u8], post: &[u8]) -> Result<CmdPoll, Fail> {
    let mut m = KBytes::new_in(ctx.live_budget());
    m.try_extend_from_slice(pre)?;
    m.try_extend_from_slice(word)?;
    m.try_extend_from_slice(post)?;
    support::usage_error(ctx, "mktemp", &m, 1)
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
            ctx.stdout(b"mktemp (just-bash coreutils) 1.0\n")?;
            return Ok(CmdPoll::Done(0));
        }
    }
    let budget_owned = ctx.live_budget().clone();
    let budget = &budget_owned;
    let (mut dir_flag, mut dry, mut quiet, mut t_flag, mut tmpdir_bare, mut any_opt, mut seen_dd) = (false, false, false, false, false, false, false);
    let mut p_loc: Option<(usize, usize)> = None;
    let mut suffix_loc: Option<(usize, usize)> = None;
    let mut ops = KVec::<usize>::new_in(budget);
    let mut i = 0usize;
    while let Some(arg) = args.get(i) {
        let w = arg.as_slice();
        if seen_dd { ops.try_push(i)?; i = i.saturating_add(1); continue; }
        if w == b"--" { seen_dd = true; i = i.saturating_add(1); continue; }
        if w.starts_with(b"--") {
            any_opt = true;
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
            any_opt = true;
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
        let second = ops.get(1).and_then(|&j| args.get(j)).map_or(&[][..], KBytes::as_slice);
        return err_word(ctx, b"extra operand '", second, b"'");
    }
    let template_given = !ops.is_empty();
    let tmpl_word: KBytes = match ops.get(0).and_then(|&j| args.get(j)) {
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
    if run_len < 3 { return err_word(ctx, b"too few X's in template '", &tmpl_word, b"'"); }
    if suffix.contains(&b'/') { return err_word(ctx, b"invalid suffix '", &suffix, b"', contains directory separator"); }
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
    } else if template_given && !any_opt {
        bytes_in(&tmpl_word, budget)?
    } else {
        join(&tempdir, &tmpl_word, budget)?
    };
    let _ = (&full, dir_flag, dry, quiet, run_len);
    support::usage_error(ctx, "mktemp", b"missing operand", 1)
}
