use super::{
    dyn_frame, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes, KChunks,
    KVec, Outcome, VfsAccess, VfsPoll, VfsReply,
};
use crate::fiber::BYTE_CHUNK;
use crate::fs::Code;
use crate::limits::{self, I_ARRAY_ELEMENTS};
use crate::mem::{Budget, MemError, MemResult};
use crate::regex::{
    char_matches_icase, decode_scalar, BreDialect, CompileLimits, CompiledRegex, MatchError,
    PikeSearch, RegexError, RegexFlags, RegexMode, Span,
};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[
    CommandSpec {
        name: "grep",
        kind: CommandKind::Standard,
        flags: &[
            "-E", "-F", "-P", "-i", "-v", "-w", "-x", "-c", "-l", "-L", "-n", "-h", "-o", "-q",
            "-r", "-m", "-A", "-B", "-C", "-e", "-f",
        ],
        start: start_grep,
    },
    CommandSpec { name: "egrep", kind: CommandKind::Standard, flags: &[], start: start_egrep },
    CommandSpec { name: "fgrep", kind: CommandKind::Standard, flags: &[], start: start_fgrep },
];

const SCAN_STEP: usize = 16_384;
const LONG_LINE: usize = 1024;
const MAX_NEEDLE: usize = 4096;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Mode { Basic, Extended, Fixed, Perl }

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum OutputMode { Quiet, FilesMatch, FilesNoMatch, Count, Lines }

#[derive(Clone, Copy, Debug)]
struct GrepOpts {
    mode: Mode,
    ignore_case: bool,
    invert_match: bool,
    whole_word: bool,
    line_regexp: bool,
    line_number: bool,
    no_filename: bool,
    only_matching: bool,
    output: OutputMode,
    max_count: Option<u64>,
}

struct ParsedArgs {
    opts: GrepOpts,
    patterns: KVec<KBytes>,
    pattern_files: KVec<KBytes>,
    operands: KVec<KBytes>,
}

enum ParseOutcome { Help, Error(KBytes, i32), Ok(ParsedArgs) }

fn start_grep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Basic) }
fn start_egrep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Extended) }
fn start_fgrep(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> { start_mode(ctx, args, Mode::Fixed) }

#[inline(never)]
fn build_help(b: &Budget) -> MemResult<KChunks> {
    #[inline(never)]
    fn w(z: &mut KBytes, a: u64, b: u64, c: u64, d: u64) -> MemResult<()> {
        for v in [a, b, c, d] { z.try_extend_from_slice(&v.to_le_bytes())?; }
        Ok(())
    }
    let mut z = KBytes::with_capacity_in(832, b)?;
    w(&mut z, 0x70202d2070657267u64, 0x6e696c20746e6972u64, 0x2074616874207365u64, 0x617020686374616du64)?;
    w(&mut z, 0xa0a736e72657474u64, 0x88203a6567617355u64, 0x4e4f4954504f5b2eu64, 0x544150202e2e2e5du64)?;
    w(&mut z, 0x49465b204e524554u64, 0x65440a0a1184454cu64, 0x6f69747069726373u64, 0x61655320200a3a6eu64)?;
    w(&mut z, 0x2c98726f664a8072u64, 0x8413806165206e69u64, 0x6874695722802e33u64, 0x80202c0f886f6e20u64)?;
    w(&mut z, 0x200d886e65687728u64, 0x6572202c2d207369u64, 0x646e617473206461u64, 0x7475703e80647261u64)?;
    w(&mut z, 0x64847363884f6880u64, 0x7478652d2d37802du64, 0x65722d6465646e65u64, 0x9800802070786567u64)?;
    w(&mut z, 0x2090758061207372u64, 0x8072616c75675080u64, 0x4680737365727010u64, 0x7265704484504484u64)?;
    w(&mut z, 0x80502044b440a06cu64, 0x69663f84463fd01fu64, 0x6751817473818078u64, 0x6f207465733fc073u64)?;
    w(&mut z, 0x2d6e8577656e2066u64, 0x8074617261706573u64, 0x4884694884329093u64, 0x632d65726f6e6769u64)?;
    w(&mut z, 0x20128c8894657361u64, 0x6e69747369641288u64, 0x3388763384028963u64, 0xbd8d2d747265766eu64)?;
    w(&mut z, 0x7463656c6573008cu64, 0x8d6380168c6e5e81u64, 0x6f773484773484e8u64, 0x6f408c008432a572u64)?;
    w(&mut z, 0x656c6f8b81796c6eu64, 0x3184783188238420u64, 0x8463639831f0b988u64, 0xa86082756f6331u64)?;
    w(&mut z, 0x1f8c20613188738eu64, 0x6c558d6ca3bc1781u64, 0xc58c2882772d7365u64, 0x806d616e3fa0a782u64)?;
    w(&mut z, 0x26842026883d8010u64, 0x6f41ac4c418c488cu64, 0x823dc4428c219575u64, 0x4d554e206d40a08du64)?;
    w(&mut z, 0x3dca8c78616d4484u64, 0x20706f745b811080u64, 0x31a4208423836661u64, 0x80626d756e26996eu64)?;
    w(&mut z, 0x1890201884f4a81fu64, 0xf39cd38292806e88u64, 0x84b4886f6e3e8468u64, 0x708a7075733e949eu64)?;
    w(&mut z, 0x80bc88ae8865a483u64, 0x48900b8176826555u64, 0x9d1d8542846f4284u64, 0x3591776f68428cf6u64)?;
    w(&mut z, 0x837974706d656e6fu64, 0x807f8800897472e6u64, 0x714784cb8c74615bu64, 0x8474656975714784u64)?;
    w(&mut z, 0x8a98c88990847308u64, 0x616d724a806c6c61u64, 0x84522c80727da06cu64, 0x6973727563657230u64)?;
    w(&mut z, 0x8172616573c29076u64, 0x726f741780696478u64, 0x84796c21986e8069u64, 0x398d00bc4a894139u64)?;
    w(&mut z, 0x7274ae80a58c1b84u64, 0x6e3d82670c806961u64, 0x3efc423e84db8374u64, 0x3db06461656c3e94u64)?;
    w(&mut z, 0x6535a03d943dfc43u64, 0x94a6837500ace19bu64, 0x3384db9a726f6619u64, 0x9896454c49462066u64)?;
    w(&mut z, 0x74626f33880c843du64, 0x55827492816e6961u64, 0x906d6f726620736eu64, 0x8431827020ae812au64)?;
    w(&mut z, 0x63f1870084428082u64, 0x4f4c473d6564756cu64, 0x8ee3896389f19b42u64, 0x653a982584019ad2u64)?;
    w(&mut z, 0x33fc70696b3abc78u64, 0x49443dc0812d6564u64, 0x803998d0a5339852u64, 0xb1706c6568389820u64)?;
    w(&mut z, 0x79616c707369641eu64, 0x611f882073696f82u64, 0xa7469786520646eu64, 0)?;
    z.truncate(824);
    let mut dec = KBytes::with_capacity_in(1688, b)?;
    let mut i = 0;
    while let Some(&c) = z.get(i) {
        i += 1;
        if c < 0x80 {
            dec.try_push(c)?;
        } else if let Some(&lo) = z.get(i) {
            i += 1;
            let len = usize::from((c & 0x7f) >> 2) + 3;
            let dist = ((usize::from(c & 3) << 8) | usize::from(lo)) + 1;
            for _ in 0..len {
                let src = dec.len().saturating_sub(dist);
                if let Some(&v) = dec.get(src) { dec.try_push(v)?; }
            }
        }
    }
    let mut out = KChunks::new_in(b);
    out.try_append(&dec)?;
    Ok(out)
}

#[inline(never)]
fn start_mode(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>, forced: Mode) -> Result<CmdPoll, Fail> {
    let b = ctx.live_budget().clone();
    let mut frame = match parse_args(&args, forced, &b)? {
        ParseOutcome::Help => GrepFrame::flush_only(build_help(&b)?, KBytes::new_in(&b), 0, &b),
        ParseOutcome::Error(msg, code) => GrepFrame::flush_only(KChunks::new_in(&b), msg, code, &b),
        ParseOutcome::Ok(p) => GrepFrame::new(p, &b),
    };
    let poll = frame.resume(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

fn fmt_u64(mut n: u64, buf: &mut [u8; 20]) -> &[u8] {
    let mut i = buf.len();
    loop {
