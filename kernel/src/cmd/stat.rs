// `stat` (spec L9b section 5.30) on the shared machine in `cp`.
use super::cmd_cp::{buf_to, start_generic, Loop, Mode, ScanSpec, Shape, P_DONE};
use super::support::{fs_err, mode_fmt};
use super::{support, CmdCtx, CmdPoll, CommandKind, CommandSpec, Fail, KBytes, KVec, VfsReply};
use crate::format::civil_from_timestamp;
use crate::fs::{Code, Stat};

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "stat", kind: CommandKind::Standard, flags: &["-c", "-L"], start }];

const HELP: &str = "stat - display file or file system status\n\nUsage: stat [OPTION]... FILE...\n\nOptions:\n  -c FORMAT   use the specified FORMAT instead of the default\n      --help  display this help and exit\n";

const ST_SPEC: ScanSpec = ScanSpec { shorts: &[], longs: &[], has_c: true };

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    start_generic(ctx, args, "stat", HELP, &ST_SPEC, Mode::Stat, Shape::Plain)
}

fn push_num(out: &mut KBytes, mut n: u64, base: u64, width: usize) -> Result<(), Fail> {
    if base == 10 {
        let mut buf = [0u8; 20];
        let digits = support::fmt_u64(n, &mut buf);
        for _ in digits.len()..width { out.try_push(b'0')?; }
        return out.try_extend_from_slice(digits).map_err(Into::into);
    }
    let mut buf = [0u8; 64];
    let mut i = buf.len();
    loop {
        i = i.saturating_sub(1);
        if let Some(slot) = buf.get_mut(i) { *slot = b'0' + (n % base) as u8; }
        n /= base;
        if n == 0 { break; }
    }
    let digits = buf.get(i..).unwrap_or(b"0");
    for _ in digits.len()..width { out.try_push(b'0')?; }
    out.try_extend_from_slice(digits)?;
    Ok(())
}

#[inline(never)]
fn push_iso(out: &mut KBytes, mtime_ms: i64) -> Result<(), Fail> {
    let sec = mtime_ms.div_euclid(1000);
    let ms = mtime_ms.rem_euclid(1000) as u64;
    let dt = civil_from_timestamp(sec, 0);
    if (0..=9999).contains(&dt.year) {
        push_num(out, dt.year as u64, 10, 4)?;
    } else if dt.year < 0 {
        out.try_push(b'-')?;
        push_num(out, dt.year.unsigned_abs(), 10, 6)?;
    } else {
        out.try_push(b'+')?;
        push_num(out, dt.year as u64, 10, 6)?;
    }
    let fields: [(u64, usize, u8); 6] = [
        (u64::from(dt.month), 2, b'-'), (u64::from(dt.day), 2, b'-'), (u64::from(dt.hour), 2, b'T'),
        (u64::from(dt.minute), 2, b':'), (u64::from(dt.second), 2, b':'), (ms, 3, b'.'),
    ];
    for (v, w, sep) in fields {
        out.try_push(sep)?;
        push_num(out, v, 10, w)?;
    }
    out.try_extend_from_slice(b"Z")?;
    Ok(())
}

impl Loop {
    fn expand_fmt(&self, temp: &mut KBytes, fmt: &[u8], operand: &[u8], info: &Stat, uid: u64, gid: u64) -> Result<(), Fail> {
        let mut i = 0usize;
        while let Some(&b) = fmt.get(i) {
            if b != b'%' {
                temp.try_push(b)?;
                i = i.saturating_add(1);
                continue;
            }
            match fmt.get(i.saturating_add(1)) {
                None => {
                    temp.try_push(b'%')?;
                    i = i.saturating_add(1);
                }
                Some(directive) => {
                    match directive {
                        b'n' => temp.try_extend_from_slice(operand)?,
                        b'N' => {
                            temp.try_push(b'\'')?;
                            temp.try_extend_from_slice(operand)?;
                            temp.try_push(b'\'')?;
                        }
                        b's' | b'u' | b'g' => push_num(temp, match directive { b's' => info.size, b'u' => uid, _ => gid }, 10, 0)?,
                        b'a' => push_num(temp, u64::from(info.mode), 8, 0)?,
                        b'A' => {
                            let mut mode = [0u8; 10];
                            mode_fmt::mode_string(info.kind, info.mode, &mut mode);
                            temp.try_extend_from_slice(&mode)?;
                        }
                        b'F' => temp.try_extend_from_slice(mode_fmt::kind_words(info.kind).as_bytes())?,
                        b'U' | b'G' => temp.try_extend_from_slice(if *directive == b'U' { b"user" } else { b"group" })?,
                        _ => {
                            temp.try_push(b'%')?;
                            i = i.saturating_add(1);
                            continue;
                        }
                    }
                    i = i.saturating_add(2);
                }
            }
        }
        Ok(())
    }
    fn render(&mut self, ctx: &mut CmdCtx<'_>, info: &Stat) -> Result<(), Fail> {
        let mut temp = KBytes::new_in(ctx.live_budget());
        let operand_owned: &[u8] = self.args.get(self.i).map_or(b"".as_slice(), KBytes::as_slice);
        let (uid, gid) = (u64::from(ctx.fiber.shell.process_info.uid), u64::from(ctx.fiber.shell.process_info.gid));
        match &self.format {
            Some(fmt) => {
                let fmt_owned = fmt.as_slice();
                self.expand_fmt(&mut temp, fmt_owned, operand_owned, info, uid, gid)?;
                temp.try_push(b'\n')?;
            }
            None => {
                self.expand_fmt(&mut temp, b"  File: %n\n  Size: %s\t\tBlocks: ", operand_owned, info, uid, gid)?;
                push_num(&mut temp, info.size.saturating_add(511) / 512, 10, 0)?;
                temp.try_extend_from_slice(b"\nAccess: (")?;
                push_num(&mut temp, u64::from(info.mode), 8, 4)?;
                temp.try_push(b'/')?;
                let mut mode = [0u8; 10];
                mode_fmt::mode_string(info.kind, info.mode, &mut mode);
                temp.try_extend_from_slice(&mode)?;
                temp.try_extend_from_slice(b")\nModify: ")?;
                push_iso(&mut temp, info.mtime_ms)?;
                temp.try_push(b'\n')?;
            }
        }
        buf_to(&mut self.out, ctx, &[&temp])?;
        Ok(())
    }
    #[inline(never)]
    pub(crate) fn reply_stat(&mut self, ctx: &mut CmdCtx<'_>, reply: Result<VfsReply, Code>) -> Result<(), Fail> {
        match reply {
            Ok(VfsReply::Info(info)) => self.render(ctx, &info)?,
            Err(code) => {
                self.failed = true;
                let op = self.args.get(self.i).map_or(b"".as_slice(), KBytes::as_slice);
                buf_to(&mut self.err, ctx, &[b"stat: cannot stat '", op, b"': ", fs_err::reason(code).as_bytes(), b"\n"])?;
            }
            Ok(_) => {}
        }
        self.i = self.i.saturating_add(1);
        if self.i >= self.args.len() {
            self.phase = P_DONE;
        }
        Ok(())
    }
}

