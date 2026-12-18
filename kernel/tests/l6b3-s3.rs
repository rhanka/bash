use sentropic_bash_kernel::{
    fiber::{CancelReason, ExecResult, Fiber, Opts, Status, Step},
    fs::Vfs,
    mem::{testing, Budget, KRc, LimitId},
    shell::{Config, Shell},
};

const CEILING: u64 = 1 << 30;

fn shell(commands: &[&str], cap: u64) -> Result<KRc<Shell>, &'static str> {
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| "budget")?;
    let fs = Vfs::create(1 << 20, LimitId(30)).map_err(|_| "vfs")?;
    let fs = KRc::try_new_in(fs, &meta).map_err(|_| "vfs reference")?;
    let config = Config {
        commands: Some(commands),
        overrides: &[("maxOutputSize", cap)],
        env: &[(b"BASH_HISTORY", br#"["a","b"]"#, true)],
        ..Config::default()
    };
    let shell = Shell::create(fs, &config, CEILING).map_err(|_| "shell")?;
    KRc::try_new_in(shell, &meta).map_err(|_| "shell reference")
}

fn spawn(shell: &KRc<Shell>, script: &[u8]) -> Result<Fiber, &'static str> {
    Fiber::spawn(shell.clone(), None, &Opts { script, ..Opts::default() }).map_err(|_| "spawn")
}

fn run(shell: &KRc<Shell>, script: &[u8]) -> Result<ExecResult, &'static str> {
    let mut fiber = spawn(shell, script)?;
    for _ in 0..1024 {
        match fiber.run(1) {
            Step::OutOfFuel => continue,
            Step::Done(result) => return Ok(result),
            Step::Host { .. } => return Err("unexpected host call"),
        }
    }
    Err("no progress with one fuel unit")
}

#[test]
fn stateful_dispatch_with_one_fuel_unit() -> Result<(), &'static str> {
    testing::reset(CEILING);
    let names = ["alias", "history", "unalias"];
    let enabled = shell(&names, 18)?;
    let script = b"/bin/alias x=first; command alias y=second; /usr/bin/unalias x; /bin/history -c";
    let result = run(&enabled, script)?;
    if result.exit != 0 || result.env.get(b"BASH_ALIAS_x").is_some()
        || result.env.get(b"BASH_ALIAS_y").map(|v| v.value.as_slice()) != Some(b"second")
        || result.env.get(b"BASH_HISTORY").map(|v| v.value.as_slice()) != Some(b"[]")
    {
        return Err("path and POST actions did not share state");
    }

    // Two nine-byte lines fit exactly. A fresh fiber sees the original history.
    let tight = shell(&names, 17)?;
    for script in [b"history".as_slice(), b"command history", b"/usr/bin/history"] {
        let result = run(&enabled, script)?;
        if result.status != Status::Completed || result.exit != 0 {
            return Err("exact output cap");
        }
        let result = run(&tight, script)?;
        if result.status != Status::LimitExceeded || result.exit != 126
            || result.limit_name.as_ref().map(|s| s.as_str()) != Some("maxOutputSize")
        {
            return Err("one byte over output cap");
        }
    }

    let mut fiber = spawn(&enabled, b"/bin/alias x=foo; while true; do /bin/unalias -a; done")?;
    if !matches!(fiber.run(1), Step::OutOfFuel)
        || fiber.cancel(CancelReason::Aborted).status != Status::Aborted
    {
        return Err("cancel between slices");
    }
    if run(&enabled, b"/bin/history 1")?.exit != 0 {
        return Err("reuse after cancellation");
    }
    Ok(())
}
