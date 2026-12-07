//! Native unit tests for L5-3b host-mount `B1` read-only opens and `B3` TOCTOU-safe reads.
use super::{Fiber, HostReq, Opts, Outcome, Status, Step};
use crate::fs::{BatchList, BatchOk, BatchOp, BatchResult, Code, HostKind, HostStat, Vfs};
use crate::mem::{Budget, KRc, LimitId};
use crate::shell::{Config, Shell, G_HOST_FS};
use std::{string::String, vec::Vec};

struct List(Vec<BatchResult<'static>>);
impl<'a> BatchList<'a, BatchResult<'a>> for List {
    fn len(&self) -> usize { self.0.len() }
    fn at(&'a self, i: usize) -> Option<BatchResult<'a>> {
        self.0.get(i).map(|r| match r {
            Ok(BatchOk::None) => Ok(BatchOk::None),
            Ok(BatchOk::Info(st)) => Ok(BatchOk::Info(HostStat {
                kind: match st.kind { HostKind::File => HostKind::File, HostKind::Directory => HostKind::Directory, HostKind::Symlink => HostKind::Symlink },
                size: st.size, mode: st.mode, mtime_ms: st.mtime_ms, dev: st.dev, ino: st.ino,
            })),
            Ok(BatchOk::Data(d)) => Ok(BatchOk::Data(d)),
            Err((c, m)) => Err((*c, *m)),
            _ => unreachable!(),
        })
    }
}

fn hstat(kind: HostKind, size: u64) -> HostStat {
    HostStat { kind, size, mode: 0o644, mtime_ms: 0, dev: 1, ino: 1 }
}

fn run_host<F>(script: &str, overrides: &[(&str, u64)], mut on_batch: F) -> (i32, Status, Option<String>, String, String)
where F: FnMut(&[BatchOp]) -> Vec<BatchResult<'static>> {
    crate::mem::testing::reset(super::case_tests::CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    vfs.mount_host(b"/m", 1).unwrap();
    let cfg = Config { profile: 1, grants: G_HOST_FS, overrides, ..Config::default() };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, super::case_tests::CEIL).unwrap(), &meta).ok().unwrap();
    let mut f = Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap();
    let mut step = f.run(200_000);
    let res = loop {
        match step {
            Step::Done(r) => break r,
            Step::OutOfFuel => step = f.run(200_000),
            Step::Host { epoch, req: HostReq::FsBatch { ops, .. } } => {
                let replies = on_batch(ops.as_slice());
                step = f.resume(epoch, Outcome::Fs(&List(replies))).unwrap();
            }
            Step::Host { .. } => panic!("unexpected host"),
        }
    };
    let (mut o, mut e) = (Vec::new(), Vec::new());
    f.drain_output(false, 1 << 20, |c| o.extend_from_slice(c));
    f.drain_output(true, 1 << 20, |c| e.extend_from_slice(c));
    (res.exit, res.status, res.limit_name.map(|s| s.as_str().into()), String::from_utf8_lossy(&o).into(), String::from_utf8_lossy(&e).into())
}

#[test]
fn host_mount_stat_first_read_and_multi_chunk() {
    static PAYLOAD: [u8; 300_000] = [b'a'; 300_000];
    let mut batches: Vec<usize> = Vec::new();
    let (c, st, _, o, err) = run_host("cat </m/big", &[], |ops| {
        batches.push(ops.len());
        match ops {
            [BatchOp::Stat(_)] => std::vec![Ok(BatchOk::Info(hstat(HostKind::File, PAYLOAD.len() as u64)))],
            [BatchOp::Stat(_), BatchOp::ReadFile { offset, len, .. }] => {
                let s = (*offset as usize).min(PAYLOAD.len());
                let e = (s + *len as usize).min(PAYLOAD.len());
                std::vec![Ok(BatchOk::Info(hstat(HostKind::File, PAYLOAD.len() as u64))), Ok(BatchOk::Data(&PAYLOAD[s..e]))]
            }
            [BatchOp::ReadFile { offset, len, .. }] => {
                let s = (*offset as usize).min(PAYLOAD.len());
                let e = (s + *len as usize).min(PAYLOAD.len());
                std::vec![Ok(BatchOk::Data(&PAYLOAD[s..e]))]
            }
            _ => panic!("unexpected batch"),
        }
    });
    assert_eq!((c, st, err.as_str(), o.len()), (0, Status::Completed, "", 300_000));
    assert_eq!(batches, std::vec![1, 2, 1]);
}

#[test]
fn host_mount_toctou_oversized_stat_zero_reads() {
    for (script, ov) in [
        ("cat </m/f", &[("maxInputBytes", 32u64)][..]),
        ("exec 3<>/m/f", &[("maxInputBytes", 32u64)][..]),
        ("x=$(</m/f)", &[("maxInputBytes", 32u64)][..]),
        ("cat </m/f", &[("maxInputBytes", 32u64), ("maxLiveBytes", 16 * 1024)][..]),
    ] {
        let mut reads = 0usize;
        let (c, st, lim, _, _) = run_host(script, ov, |ops| {
            for op in ops { if matches!(op, BatchOp::ReadFile { .. }) { reads += 1; } }
            std::vec![Ok(BatchOk::Info(hstat(HostKind::File, 64 * 1024)))]
        });
        assert_eq!((c, st, lim.as_deref(), reads), (126, Status::LimitExceeded, Some("maxInputBytes"), 0), "{script}");
    }
}

#[test]
fn host_mount_toctou_growth_and_shrink() {
    static BIG: [u8; 64] = [b'z'; 64];
    for script in ["cat </m/f", "exec 3<>/m/f", "x=$(</m/f)"] {
        let (c, st, lim, _, _) = run_host(script, &[("maxInputBytes", 32)], |ops| match ops {
            [BatchOp::Stat(_)] => std::vec![Ok(BatchOk::Info(hstat(HostKind::File, 16)))],
            [BatchOp::Stat(_), BatchOp::ReadFile { len, .. }] => {
                std::vec![Ok(BatchOk::Info(hstat(HostKind::File, 16))), Ok(BatchOk::Data(&BIG[..(*len as usize).min(BIG.len())]))]
            }
            _ => panic!("unexpected"),
        });
        assert_eq!((c, st, lim.as_deref()), (126, Status::LimitExceeded, Some("maxInputBytes")), "{script}");
        let (c2, st2, _, o2, _) = run_host(&std::format!("{script}; echo ok"), &[], |ops| match ops {
            [BatchOp::Stat(_)] => std::vec![Ok(BatchOk::Info(hstat(HostKind::File, 4096)))],
            [BatchOp::Stat(_), BatchOp::ReadFile { .. }] => std::vec![Ok(BatchOk::Info(hstat(HostKind::File, 4096))), Ok(BatchOk::Data(b"hello"))],
            _ => panic!("unexpected"),
        });
        assert_eq!((c2, st2), (0, Status::Completed), "{script}");
        assert!(o2.ends_with("ok\n"), "{script}: {o2}");
    }
}

#[test]
fn host_mount_readonly_open_shapes_b1() {
    let mut shapes: Vec<(Option<u64>, bool)> = Vec::new();
    let s = "echo a >>/m/r; echo s1:$?; echo b &>>/m/r; echo s2:$?; echo c 3>/m/r; echo s3:$?; \
             echo d {v}>/m/r; echo \"s4:$?:[${v-u}]\"; : <>/m/miss; echo s5:$?";
    let (c, _, _, o, err) = run_host(s, &[], |ops| match ops {
        [BatchOp::Stat(_)] => std::vec![Err((Code::NotFound, b""))],
        [BatchOp::WriteFile { offset, truncate, .. }] => { shapes.push((*offset, *truncate)); std::vec![Err((Code::ReadOnly, b""))] }
        _ => panic!("unexpected"),
    });
    assert_eq!((c, o.as_str()), (0, "s1:1\ns2:1\ns3:1\ns4:1:[u]\ns5:1\n"));
    assert_eq!(err, "bash: /m/r: Read-only file system\nbash: /m/r: Read-only file system\nbash: /m/r: cannot open redirect target\nbash: /m/r: cannot open redirect target\nbash: /m/miss: No such file or directory\n");
    assert_eq!(shapes, std::vec![(None, false), (None, false), (Some(0), true), (Some(0), true), (None, false)]);
}

#[test]
fn host_mount_readwrite_creates_missing_and_writes_at_offset() {
    let mut writes: Vec<(Option<u64>, bool, Vec<u8>)> = Vec::new();
    let (c, st, _, o, err) = run_host("exec 3<>/m/new; printf hi >&3; exec 3>&-", &[], |ops| match ops {
        [BatchOp::Stat(_)] => std::vec![Err((Code::NotFound, b""))],
        [BatchOp::WriteFile { offset, truncate, data, .. }] => {
            writes.push((*offset, *truncate, data.as_slice().to_vec()));
            std::vec![Ok(BatchOk::None)]
        }
        _ => panic!("unexpected"),
    });
    assert_eq!((c, st, o.as_str(), err.as_str()), (0, Status::Completed, "", ""));
    assert_eq!(writes, std::vec![(None, false, Vec::new()), (Some(0), false, b"hi".to_vec())]);
}
