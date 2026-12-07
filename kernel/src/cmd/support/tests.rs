use super::{help, invalid_bundle_opt, limit, unknown_option, usage_error, wants_help, Dash, Inputs};
use crate::cmd::{dyn_frame, CmdCtx, CmdFrame, CmdPoll};
use crate::fiber::{Fail, Fiber, Opts, Outcome, Status, Step};
use crate::fs::{Op, Vfs};
use crate::mem::{Budget, KBox, KBytes, KRc, KVec, LimitId};
use crate::shell::{Config, Shell, G_HOST_FS};
use crate::util::bytes_in;
use std::vec::Vec;

pub(super) const CEIL: u64 = 1 << 30;

pub(super) fn setup_fiber(cwd: Option<&[u8]>, grants: u8, overrides: &[(&str, u64)], vfs_fn: impl FnOnce(&Vfs)) -> Fiber {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    vfs_fn(&vfs);
    let cfg = Config { profile: 1, overrides, grants, cwd, coverage: true, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    Fiber::spawn(sh, None, &Opts { script: b"exit $?", ..Opts::default() }).unwrap()
}

pub(super) fn drain_bytes(f: &mut Fiber, stderr: bool) -> Vec<u8> {
    let mut out = Vec::new();
    f.drain_output(stderr, 1 << 20, |c| out.extend_from_slice(c));
    out
}

pub(super) fn make_args(f: &Fiber, items: &[&[u8]]) -> KVec<KBytes> {
    let mut v = KVec::new_in(f.live_budget());
    for item in items { v.try_push(bytes_in(item, f.live_budget()).unwrap()).unwrap(); }
    v
}

#[test]
fn support_diagnostics_help_and_cmd_limit() {
    let mut f = setup_fiber(None, 0, &[], |_| {});
    assert!(wants_help(&make_args(&f, &[b"a", b"--help"])));
    assert!(!wants_help(&make_args(&f, &[b"-a", b"--"])));
    {
        let mut ctx = CmdCtx { fiber: &mut f, xpg_echo: false };
        assert!(matches!(unknown_option(&mut ctx, "env", b"--bogus"), Ok(CmdPoll::Done(1))));
        assert!(matches!(unknown_option(&mut ctx, "env", b"-x"), Ok(CmdPoll::Done(1))));
        assert!(matches!(invalid_bundle_opt(&mut ctx, "env", "é".as_bytes()), Ok(CmdPoll::Done(1))));
        assert!(matches!(invalid_bundle_opt(&mut ctx, "wc", &[0xf0, 0x9f, 0x98, 0x80, 0xff]), Ok(CmdPoll::Done(1))));
        assert!(matches!(invalid_bundle_opt(&mut ctx, "basename", &[0xff, b'a']), Ok(CmdPoll::Done(1))));
        assert!(matches!(invalid_bundle_opt(&mut ctx, "basename", b"-"), Ok(CmdPoll::Done(1))));
        assert!(matches!(usage_error(&mut ctx, "basename", b"missing operand", 1), Ok(CmdPoll::Done(1))));
    }
    let mut want = b"env: unrecognized option '--bogus'\nenv: invalid option -- 'x'\n".to_vec();
    want.extend_from_slice("env: invalid option -- 'é'\nwc: invalid option -- '😀'\nbasename: invalid option -- '".as_bytes());
    want.extend_from_slice(&[0xff]);
    want.extend_from_slice(b"'\nbasename: invalid option -- '-'\nbasename: missing operand\n");
    assert_eq!(drain_bytes(&mut f, true), want);

    struct LimitProbe;
    impl CmdFrame for LimitProbe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
            Err(limit(ctx, "wc", "aggregate input size", 40, true, "maxInputBytes"))
        }
    }
    assert!(limit(&CmdCtx { fiber: &mut f, xpg_echo: false }, "wc", "aggregate input size", 40, true, "maxInputBytes").is_limit());
    f.active = Some(dyn_frame(KBox::try_new_in(LimitProbe, f.live_budget()).map_err(|(_, e)| e).unwrap()));
    let Step::Done(res) = f.run(10) else { panic!("expected Done") };
    assert_eq!((res.exit, res.status, res.limit_name.as_ref().unwrap().as_str()), (126, Status::LimitExceeded, "maxInputBytes"));
    assert_eq!(drain_bytes(&mut f, true), b"bash: wc: aggregate input size limit exceeded (40 bytes)\n");
}

#[test]
fn support_help_yields_and_resumes() {
    let mut f = setup_fiber(None, 0, &[], |_| {});
    let txt = concat!("cmd - summary\n\nUsage: cmd\n\nOptions:\n",
        "  -a  01234567890123456789012345678901234567890123456789012345678901234567890123456789\n",
        "  -b  01234567890123456789012345678901234567890123456789012345678901234567890123456789\n",
        "  -c  01234567890123456789012345678901234567890123456789012345678901234567890123456789\n");
    struct HelpProbe(&'static str);
    impl CmdFrame for HelpProbe {
        fn resume(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> { help(ctx, self.0) }
    }
    f.active = Some(dyn_frame(KBox::try_new_in(HelpProbe(txt), f.live_budget()).map_err(|(_, e)| e).unwrap()));
    assert!(matches!(f.run(0), Step::OutOfFuel));
    assert!(matches!(f.run(100), Step::Done(_)));
    assert_eq!(drain_bytes(&mut f, false), txt.as_bytes());
}

pub(super) struct InputsProbe(pub Option<Inputs>, pub fn(&Inputs, &mut CmdCtx<'_>));
impl CmdFrame for InputsProbe {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let inp = self.0.as_mut().unwrap();
        if let Some(poll) = inp.poll(ctx, outcome)? { return Ok(poll); }
        (self.1)(inp, ctx);
        inp.write_failures(ctx)?;
        Ok(CmdPoll::Done(i32::from(inp.any_failed())))
    }
}

fn run_inputs(f: &mut Fiber, cmd: &'static str, ops: KVec<KBytes>, dash: Dash, check: fn(&Inputs, &mut CmdCtx<'_>)) -> i32 {
    let inp = Inputs::new(&CmdCtx { fiber: f, xpg_echo: false }, cmd, ops, dash).unwrap();
    f.active = Some(dyn_frame(KBox::try_new_in(InputsProbe(Some(inp), check), f.live_budget()).map_err(|(_, e)| e).unwrap()));
    loop {
        match f.run(10_000) { Step::Done(r) => return r.exit, Step::OutOfFuel => {}, Step::Host { .. } => panic!("host") }
    }
}

#[test]
fn inputs_stdin_dash_empty_and_nul() {
    let wf = |v: &Vfs, p: &[u8], d: &[u8]| v.op(Op::WriteFile { path: p, data: d, offset: None, truncate: true, mode: None, mtime_ms: None }).unwrap();
    let mut f = setup_fiber(Some(b"/"), 0, &[], |v| { wf(v, b"/-", b"file-dash"); });
    f.write_stdin(b"stdin-data", true).unwrap();
    let ops = make_args(&f, &[b"-", b"-"]);
    assert_eq!(run_inputs(&mut f, "wc", ops, Dash::Stdin, |inp, _| {
        assert_eq!((inp.operands().len(), inp.inputs().len(), inp.inputs()[0].data.len(), inp.inputs()[1].data.len()), (2, 2, 10, 0));
    }), 0);
    let mut f2 = setup_fiber(Some(b"/"), 0, &[], |v| { wf(v, b"/-", b"file-dash"); });
    let ops2 = make_args(&f2, &[b"-"]);
    assert_eq!(run_inputs(&mut f2, "head", ops2, Dash::Path, |inp, _| assert_eq!((inp.inputs().len(), inp.inputs()[0].data.len()), (1, 9))), 0);

    let mut f3 = setup_fiber(Some(b"/reg"), G_HOST_FS, &[], |v| { wf(v, b"/reg", b"cwd"); wf(v, b"/ok", b"good"); v.mount_host(b"/host", 1).unwrap(); });
    let ops3 = make_args(&f3, &[b"", b"a\0b", b"/ok", b"/host/x\0y"]);
    assert_eq!(run_inputs(&mut f3, "head", ops3, Dash::Path, |inp, _| assert_eq!((inp.any_failed(), inp.inputs().len(), inp.inputs()[0].operand), (true, 1, Some(2)))), 1);
    assert_eq!(drain_bytes(&mut f3, true), b"head: : No such file or directory\nhead: a\0b: No such file or directory\nhead: /host/x\0y: No such file or directory\n");

    let mut f4 = setup_fiber(Some(b"/host"), G_HOST_FS, &[], |v| { v.mount_host(b"/host", 1).unwrap(); });
    let ops4 = make_args(&f4, &[b""]);
    assert_eq!(run_inputs(&mut f4, "cut", ops4, Dash::Stdin, |inp, _| assert!(inp.any_failed())), 1);
    assert_eq!(drain_bytes(&mut f4, true), b"cut: : No such file or directory\n");
}
