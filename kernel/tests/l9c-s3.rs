use sentropic_bash_kernel::fiber::{CancelReason, Fiber, HostReq, Opts, Status, Step};
use sentropic_bash_kernel::fs::{Ok_, Op, Vfs};
use sentropic_bash_kernel::mem::{testing, usage, Budget, KRc, LimitId};
use sentropic_bash_kernel::shell::{Config, Shell, G_HOST_FS};

type Check = Result<(), &'static str>;

fn spawn(shell: &KRc<Shell>, script: &[u8], data: &[u8]) -> Result<Fiber, &'static str> {
    let mut f = Fiber::spawn(shell.clone(), None, &Opts { script, ..Opts::default() })
        .map_err(|_| "spawn split")?;
    f.write_stdin(data, true).map_err(|_| "supply input")?;
    Ok(f)
}

fn file(fs: &Vfs, path: &[u8], want: &[u8]) -> Check {
    match fs.op(Op::ReadFile { path, offset: 0, len: 65536 }) {
        Ok(Ok_::Data(d)) if d.as_slice() == want => Ok(()),
        _ => Err("piece missing or incorrect"),
    }
}

// One test owns the process-wide allocator ceiling throughout.
#[test]
fn split_under_single_unit_fuel_and_cancel_during_write() -> Check {
    const LIMIT: u64 = 1 << 30;
    testing::reset(LIMIT);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "budget")?;
    let root = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "vfs")?;
    root.mount_host(b"/host", 1).map_err(|_| "mount")?;
    let vfs = KRc::try_new_in(root, &meta).map_err(|_| "root")?;
    let config = Config { profile: 1, grants: G_HOST_FS, cwd: Some(b"/"), ..Config::default() };
    let sh = Shell::create(vfs.clone(), &config, LIMIT).map_err(|_| "shell")?;
    let shell = KRc::try_new_in(sh, &meta).map_err(|_| "share shell")?;

    let first = b"x\r\n".repeat(1000);
    let mut input = first.clone();
    input.extend_from_slice(b"tail\0\xff");
    let mut f = spawn(&shell, b"split", &input)?;
    for _ in 0..10_000 {
        match f.run(1) {
            Step::OutOfFuel => continue,
            Step::Done(r) if r.exit == 0 => break,
            _ => return Err("default split failed"),
        }
    }
    file(&vfs, b"/xaa", &first)?;
    file(&vfs, b"/xab", b"tail\0\xff")?;
    drop(f);

    let data = vec![0xff; 48_000];
    let before = usage().used;
    let mut pending = spawn(&shell, b"split -b48K - /host/p", &data)?;
    match pending.run(100_000) {
        Step::Host { req: HostReq::FsBatch { .. }, .. } => {}
        _ => return Err("expected a suspended write"),
    }
    if pending.cancel(CancelReason::Aborted).status != Status::Aborted {
        return Err("cancel did not abort split");
    }
    drop(pending);
    if usage().used > before + 4096 { return Err("cancel retained piece storage"); }
    Ok(())
}
