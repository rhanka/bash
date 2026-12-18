use sentropic_bash_kernel::{
    fiber::{CancelReason, Fiber, Opts, Status, Step},
    fs::Vfs,
    mem::{testing, Budget, KRc, LimitId},
    shell::{Config, Shell},
};

#[test]
fn status_paths_with_single_unit_polls() -> Result<(), &'static str> {
    const LIMIT: u64 = 1 << 30;
    testing::reset(LIMIT);
    let budget = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "budget")?;
    let root = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "vfs")?;
    let fs = KRc::try_new_in(root, &budget).map_err(|_| "vfs reference")?;
    let config = Config {
        commands: Some(&["false", "true"]),
        overrides: &[("maxCommandCount", 2), ("maxOutputSize", 1)],
        ..Config::default()
    };
    let shell = Shell::create(fs, &config, LIMIT).map_err(|_| "shell")?;
    let shell = KRc::try_new_in(shell, &budget).map_err(|_| "shell reference")?;
    let spawn = |script: &[u8]| {
        Fiber::spawn(shell.clone(), None, &Opts { script, ..Opts::default() }).map_err(|_| "spawn")
    };

    let mut pending = spawn(b"/bin/false || /usr/bin/true")?;
    if !matches!(pending.run(1), Step::OutOfFuel)
        || pending.cancel(CancelReason::Aborted).status != Status::Aborted
    {
        return Err("cancel between polls");
    }
    drop(pending);

    for (script, expected) in [
        (b"/bin/false || /usr/bin/true".as_slice(), 0),
        (b"/bin/true && /usr/bin/false --help", 1),
        (b"/bin/true; /bin/false; /bin/true", 126),
    ] {
        let mut fiber = spawn(script)?;
        let mut polls = 0;
        let result = loop {
            match fiber.run(1) {
                Step::OutOfFuel if polls < 256 => polls += 1,
                Step::Done(result) => break result,
                _ => return Err("unexpected host call or lack of progress"),
            }
        };
        if result.exit != expected {
            return Err("unexpected exit code");
        }
        if expected == 126 {
            if result.status != Status::LimitExceeded
                || result.limit_name.as_ref().map(|s| s.as_str()) != Some("maxCommandCount")
            {
                return Err("one command over the cap");
            }
        } else if result.status != Status::Completed {
            return Err("expected completion at the cap");
        }
    }
    Ok(())
}
