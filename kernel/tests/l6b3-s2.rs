// A single test owns the process-wide allocation counter throughout.
use sentropic_bash_kernel::{
    fiber::{CancelReason, Fiber, Opts, Status, Step},
    fs::Vfs,
    mem::{testing, usage, Budget, KRc, LimitId},
    shell::{Config, Shell},
};

#[test]
fn restricted_help_preflights_and_releases_suspended_output() -> Result<(), &'static str> {
    const LIMIT: u64 = 1 << 30;
    testing::reset(LIMIT);
    let budget = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "budget")?;
    let root = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "vfs")?;
    let fs = KRc::try_new_in(root, &budget).map_err(|_| "vfs reference")?;
    // The recorded full response for all 59 topics is exactly 20,526 bytes.
    for cap in [20_525, 20_526] {
        let config = Config {
            commands: Some(&[]),
            overrides: &[("maxOutputSize", cap)],
            ..Config::default()
        };
        let shell = Shell::create(fs.clone(), &config, LIMIT).map_err(|_| "shell")?;
        let shell = KRc::try_new_in(shell, &budget).map_err(|_| "shell reference")?;
        let spawn = || Fiber::spawn(shell.clone(), None, &Opts {
            script: b"help '*'", ..Opts::default()
        }).map_err(|_| "spawn");
        let mut f = spawn()?;
        let mut yields = 0;
        loop {
            match f.run(1) {
                Step::OutOfFuel if yields < 1000 => yields += 1,
                Step::Done(r) if cap == 20_526 && r.exit == 0 => break,
                Step::Done(r) if cap == 20_525 && r.exit == 126
                    && r.limit_name.as_ref().map(|n| n.as_str()) == Some("maxOutputSize") => break,
                _ => return Err("help output boundary or progress"),
            }
        }
        drop(f);
        if cap == 20_526 {
            if yields < 3 { return Err("expected a resumable flush"); }
            let before = usage().used;
            let mut f = spawn()?;
            for _ in 0..yields - 1 {
                if !matches!(f.run(1), Step::OutOfFuel) { return Err("early completion"); }
            }
            if f.cancel(CancelReason::Aborted).status != Status::Aborted { return Err("cancel"); }
            drop(f);
            if usage().used > before + 4096 { return Err("help retained the buffered response"); }
        }
    }
    Ok(())
}
