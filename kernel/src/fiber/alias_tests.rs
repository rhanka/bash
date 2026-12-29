//! Native unit tests for L6b-1 S3 (`alias`/`unalias` forms, quoting, active-set cycle).
use super::super::xform::quote_shell_word;
use super::super::*;
use super::{AliasCovRec, Credit, Delimiters, Frame, PathSearch, Simple};
use crate::shell::Config;
use crate::util::OrderedNames;
use crate::util::bytes_in;

const CEIL: u64 = 1 << 30;

fn spawn_fiber(script: &str, overrides: &[(&str, u64)]) -> Fiber {
    spawn_fiber_cov(script, overrides, false)
}

fn spawn_fiber_cov(script: &str, overrides: &[(&str, u64)], coverage: bool) -> Fiber {
    crate::mem::testing::reset(CEIL);
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let vfs = KRc::try_new_in(crate::fs::Vfs::create(1 << 20, LimitId(30)).unwrap(), &meta).ok().unwrap();
    let cfg = Config {
        profile: 1,
        coverage,
        overrides,
        env: &[(b"SHELLOPTS", b"braceexpand:hashall:interactive-comments", true), (b"BASHOPTS", b"globskipdots", true), (b"PATH", b"/usr/bin:/bin", true)],
        ..Config::default()
    };
    let sh = KRc::try_new_in(Shell::create(vfs, &cfg, CEIL).unwrap(), &meta).ok().unwrap();
    Fiber::spawn(sh, None, &Opts { script: script.as_bytes(), ..Opts::default() }).unwrap()
}

fn run_with(script: &str, overrides: &[(&str, u64)]) -> (ExecResult, String, String) {
    let mut f = spawn_fiber(script, overrides);
    let res = loop {
        match f.run(100_000) {
            Step::Done(r) => break r,
            Step::OutOfFuel => {}
            Step::Host { .. } => panic!("host"),
        }
    };
    let (mut out, mut err) = (String::new(), String::new());
    f.drain_output(false, 65536, |c| out.push_str(&String::from_utf8_lossy(c)));
    f.drain_output(true, 65536, |c| err.push_str(&String::from_utf8_lossy(c)));
    (res, out, err)
}

#[test]
fn alias_define_list_order_and_redefine_position() {
    let (res, out, err) = run_with("alias z='echo Z' a='echo A'; alias; alias z='echo Z2'; alias; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias z='echo Z'\nalias a='echo A'\nalias z='echo Z2'\nalias a='echo A'\nrc:0\n", ""));
}

#[test]
fn alias_empty_value_lists_but_lookup_misses() {
    let (res, out, err) = run_with("alias ev=; alias; alias ev; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias ev=''\nrc:1\n", "alias: ev: not found\n"));
}

#[test]
fn alias_dashdash_and_dash_names() {
    let (res, out, err) = run_with("alias --; echo dd:$?; alias -- -x='echo X'; alias -- -x; echo rc:$?; alias -p; echo rp:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "dd:0\nalias -x='echo X'\nrc:0\nrp:1\n", "alias: -p: not found\n"));
}

#[test]
fn alias_mixed_define_lookup_first_equals_empty_name() {
    let (res, out, err) = run_with("alias x='y' x; echo rc:$?; alias =x; alias ''; alias a=b=c; alias a", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias x='y'\nrc:0\nalias ='x'\nalias a='b=c'\n", ""));
}

#[test]
fn alias_multi_lookup_prints_all_sticky_failure() {
    let (res, out, err) = run_with("alias e1='echo 1' e2='echo 2'; alias e1 nosuch e2; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias e1='echo 1'\nalias e2='echo 2'\nrc:1\n", "alias: nosuch: not found\n"));
}

#[test]
fn alias_listing_escapes_embedded_single_quote() {
    let (res, out, err) = run_with("alias q=\"echo 'a b'\"; alias q", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias q='echo '\\''a b'\\'''\n", ""));
}

#[test]
fn unalias_remove_missing_is_sticky() {
    let (res, out, err) = run_with("alias a='echo A' b='echo B'; unalias a nosuch b; echo rc:$?; alias; echo done", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:1\ndone\n", "unalias: nosuch: not found\n"));
}

#[test]
fn unalias_a_first_clears_all_and_ignores_rest() {
    let (res, out, err) = run_with("alias a='echo A'; unalias -a nosuch; echo rc:$?; alias; echo done", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:0\ndone\n", ""));
}

#[test]
fn unalias_a_after_operand_is_a_name() {
    let (res, out, err) = run_with("unalias nosuch1 -a nosuch2; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:1\n", "unalias: nosuch1: not found\nunalias: -a: not found\nunalias: nosuch2: not found\n"));
}

#[test]
fn unalias_usage_dashdash_name_and_dash_name() {
    let (res, out, err) = run_with("unalias; echo rc:$?; unalias -- -m; echo rc2:$?; unalias -z; echo rc3:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:1\nrc2:1\nrc3:1\n", "unalias: usage: unalias [-a] name [name ...]\nunalias: -m: not found\nunalias: -z: not found\n"));
}

#[test]
fn alias_env_assignment_defines_and_readonly_is_overwritten() {
    let (res, out, err) = run_with("BASH_ALIAS_x='echo ENVX'; alias x; BASH_ALIAS_r='echo OLD'; readonly BASH_ALIAS_r; alias r='echo NEW'; echo st:$?; alias r", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "alias x='echo ENVX'\nst:0\nalias r='echo NEW'\n", ""));
}

#[test]
fn expand_off_by_default_and_quoted_name_never_expands() {
    let (res, out, err) = run_with("alias pf='printf'; pf '[%s]' hi; echo off:$?; shopt -s expand_aliases; 'pf' '[%s]' hi; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "off:127\nrc:127\n", "bash: pf: command not found\nbash: pf: command not found\n"));
}

#[test]
fn expand_on_preserves_arguments_as_words() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias pf='printf'; pf '[%s]' 'x  y' z; echo rc:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "[x  y][z]rc:0\n", ""));
}

#[test]
fn expand_chain_self_loop_and_two_name_cycle() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias a1='a2'; alias a2='echo CHAINED'; a1; alias lp='lp x'; lp; echo rc:$?; alias ca='cb'; alias cb='ca'; ca; echo rc2:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "CHAINED\nrc:127\nrc2:127\n", "bash: lp: command not found\nbash: ca: command not found\n"));
}

#[test]
fn expand_unwind_return_through_alias_twice() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias r='return 3'; f() { r; echo in-f; }; f; echo a:$?; f; echo b:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "a:3\nb:3\n", ""));
}

#[test]
fn expand_unwind_break_through_alias_each_iteration() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias bb='break'; for i in 1 2 3; do for j in 1 2; do echo i$i-j$j; bb; echo inner-done; done; echo outer$i; done; echo end", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "i1-j1\nouter1\ni2-j1\nouter2\ni3-j1\nouter3\nend\n", ""));
}

#[test]
fn expand_unwind_continue_through_alias_each_iteration() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias cc='continue'; for i in 1 2 3; do cc; echo never$i; done; echo end2", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "end2\n", ""));
}

#[test]
fn expand_unwind_chained_return_pops_both_names() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias a='return 3' b='a'; f() { b; echo in-f; }; f; echo x:$?; f; echo y:$?; alias a='echo BACK'; a", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "x:3\ny:3\nBACK\n", ""));
}

#[test]
fn expand_unwind_exit_in_subshell_restores_active_set() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias e='exit 3'; (e); echo rc:$?; alias e='echo ok'; e", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "rc:3\nok\n", ""));
}

#[test]
fn expand_trailing_blank_bare_name_uses_first_argument_alias() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias a='echo '; alias b='echo BEE'; a b; echo rc:$?; alias a2='echo'; a2 b; echo rc2:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "BEE\nrc:0\nb\nrc2:0\n", ""));
}

#[test]
fn expand_array_literal_grouping_for_declare() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias d='declare'; d arr=(x y); echo n:${#arr[@]}:${arr[0]}:${arr[1]}; v='a b'; d arr2=($v x); echo n2:${#arr2[@]}; printf '[%s]' \"${arr2[@]}\"; echo; d -A m=([k]=v [j]=w); echo ${m[k]}:${m[j]}", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "n:2:x:y\nn2:3\n[a][b][x]\nv:w\n", ""));
}

#[test]
fn expand_multi_statement_and_if_values() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias m='echo one; echo two'; m tail; alias c='if true; then echo YES; fi'; c", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "one\ntwo tail\nYES\n", ""));
}

#[test]
fn alias_expansion_string_length_cap() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias big='echo AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA'; big xxxxxxxxxxxxxxxxxxxxxxxx", &[("maxStringLength", 48)]);
    assert_eq!((res.exit, res.limit_name.as_deref(), err.as_str()), (126, Some("maxStringLength"), "bash: big: string length limit exceeded (48 bytes)\n"));
}

#[test]
fn alias_expansion_depth_cap_before_parse() {
    let defs = (0..10).map(|i| format!("alias a{i}='eval a{}'", i + 1)).collect::<Vec<_>>().join("; ");
    let (res, _out, err) = run_with(&format!("shopt -s expand_aliases; {defs}; a0"), &[("maxSourceDepth", 4)]);
    assert_eq!((res.exit, res.limit_name.as_deref(), err.as_str()), (126, Some("maxSourceDepth"), "bash: a2: maximum nesting depth (4) exceeded, increase executionLimits.maxSourceDepth\n"));
}

#[test]
fn expand_reparse_failure_at_depth_cap_reports_limit_first() {
    // Case fix-r7/ordinary-alias-depth0-parse-error (V76): the depth cap is
    // enforced before a reparse failure is reported, parser or lexer alike;
    // an entered expansion still defers it until after its redirections
    // (fix-r6/ordinary-alias-depth0-badfd, covered below).
    let (r1, o1, e1) = run_with("shopt -s expand_aliases; alias a='if'; a", &[("maxSourceDepth", 0)]);
    let (r2, o2, e2) = run_with("shopt -s expand_aliases; alias a='echo \"x'; a", &[("maxSourceDepth", 0)]);
    let want = (126, Some("maxSourceDepth"), "", "bash: a: maximum nesting depth (0) exceeded, increase executionLimits.maxSourceDepth\n");
    assert_eq!([(r1.exit, r1.limit_name.as_deref(), o1.as_str(), e1.as_str()), (r2.exit, r2.limit_name.as_deref(), o2.as_str(), e2.as_str())], [want, want]);
}

#[test]
fn expand_syntax_error_value_is_fatal_at_top_level() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias bad='if'; bad; echo survived", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (2, "", "bash: syntax error: Parse error at 1:3: Expected THEN, got EOF\n"));
}

#[test]
fn expand_syntax_error_contained_in_subshell_function_and_if_body() {
    let bare = "Parse error at 1:3: Expected THEN, got EOF\n";
    let (r1, o1, e1) = run_with("shopt -s expand_aliases; alias bad='if'; (bad; echo in-sub); echo survived:$?", &[]);
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (0, "survived:1\n", bare));
    let (r2, o2, e2) = run_with("shopt -s expand_aliases; alias bad='if'; f() { bad; echo in-f; }; f; echo survived:$?", &[]);
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (0, "survived:1\n", bare));
    let (r3, o3, e3) = run_with("shopt -s expand_aliases; alias bad='if'; if true; then bad; echo in-if; fi; echo survived:$?", &[]);
    assert_eq!((r3.exit, o3.as_str(), e3.as_str()), (0, "survived:1\n", bare));
}

#[test]
fn expand_syntax_error_contained_in_eval_context() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias bad='if'; eval bad; echo survived:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "survived:1\n", "bash: eval: Parse error at 1:3: Expected THEN, got EOF\n"));
}

#[test]
fn expand_lexer_error_value_falls_back_to_unexpanded_word() {
    let (res, out, err) = run_with("shopt -s expand_aliases; alias bad='echo \"x'; bad; echo survived:$?", &[]);
    assert_eq!((res.exit, out.as_str(), err.as_str()), (0, "survived:127\n", "bash: bad: command not found\n"));
}

#[test]
fn expand_lexer_error_exec_alias_keeps_the_builtin_redirections() {
    // Case fix-r5/exec-alias-lex-fallback: a rejected alias leaves `exec` to the builtin, whose
    // redirections persist; an entering alias still scopes its redirection to the aliased command.
    let (r1, o1, e1) = run_with("shopt -s expand_aliases; alias exec='echo \"x'; (exec >/out; echo outside); cat /out; echo st:$?; (exec 3>/out3; echo three >&3); echo plain; cat /out3", &[]);
    assert_eq!((r1.exit, o1.as_str(), e1.as_str()), (0, "outside\nst:0\nplain\nthree\n", ""));
    let (r2, o2, e2) = run_with("shopt -s expand_aliases; alias exec='echo aliased'; (exec >/out2; echo after); cat /out2; echo st:$?", &[]);
    assert_eq!((r2.exit, o2.as_str(), e2.as_str()), (0, "after\naliased\nst:0\n", ""));
}

#[test]
fn expand_once_rejected_exec_alias_recovers_from_bad_redirection() {
    // Cases fix-r6/posix-rejected-exec-badfd and fix-r6/rejected-alias-redir-exec-fastpath:
    // a POSIX redirection failure is recoverable, and a rejected alias leaves the
    // redirection-only fast path ahead of an `exec` function.
    let (r1, o1, e1) = run_with("set -o posix; shopt -s expand_aliases; alias exec='echo \"x'; exec 3>&99; echo \"st=$?\"", &[]);
    let (r2, o2, e2) = run_with("set -o posix; exec 3>&99; echo \"st=$?\"", &[]);
    let (r3, o3, e3) = run_with("exec(){ echo func; }; shopt -s expand_aliases; alias exec='echo \"x'; (exec >/out; echo after); cat /out", &[]);
    let (r4, o4, e4) = run_with("shopt -s expand_aliases; alias a='echo ok'; a 3>&99; echo \"st=$?\"", &[("maxSourceDepth", 0)]);
    let got = [(r1.exit, o1.as_str(), e1.as_str()), (r2.exit, o2.as_str(), e2.as_str()), (r3.exit, o3.as_str(), e3.as_str()), (r4.exit, o4.as_str(), e4.as_str())];
    assert_eq!(got, [(0, "st=1\n", "bash: 99: Bad file descriptor\n"), (0, "st=1\n", "bash: 99: Bad file descriptor\n"), (0, "after\n", ""), (0, "st=1\n", "bash: 99: Bad file descriptor\n")]);
}

#[test]
fn expand_once_fdvar_rebind_does_not_retarget_alias() {
    // Cases fix-r6/*-fdvar*: the expansion prepared before redirections is the
    // one entered, even when a {var} redirection rebinds BASH_ALIAS_<name>.
    let (r1, o1, e1) = run_with("shopt -s expand_aliases; alias exec='echo \"x'; exec {BASH_ALIAS_exec}>/fd; echo \"st=$?\"; echo \"v=$BASH_ALIAS_exec\"", &[]);
    let (r2, o2, e2) = run_with("shopt -s expand_aliases; alias exec='echo aliased'; exec {BASH_ALIAS_exec}>/fd; echo \"st=$?\"; echo \"v=$BASH_ALIAS_exec\"", &[]);
    let (r3, o3, e3) = run_with("shopt -s expand_aliases; alias a='echo aliased'; a {BASH_ALIAS_a}>/fd; echo \"st=$?\"; echo \"v=$BASH_ALIAS_a\"", &[]);
    let (r4, o4, e4) = run_with("shopt -s expand_aliases; alias bad='if'; (bad >/out; echo in-sub); echo survived:$?; cat /out; echo catst:$?", &[]);
    let got = [(r1.exit, o1.as_str(), e1.as_str()), (r2.exit, o2.as_str(), e2.as_str()), (r3.exit, o3.as_str(), e3.as_str()), (r4.exit, o4.as_str(), e4.as_str())];
    assert_eq!(got, [(0, "st=0\nv=10\n", ""), (0, "aliased\nst=0\nv=10\n", ""), (0, "aliased\nst=0\nv=10\n", ""), (0, "survived:1\ncatst:1\n", "Parse error at 1:3: Expected THEN, got EOF\ncat: /out: No such file or directory\n")]);
}

#[test]
fn quote_shell_word_table() {
    let budget = Budget::root(LimitId::HEADROOM, u64::MAX).unwrap();
    let cases: &[(&[u8], &[u8])] = &[
        (b"", b"''"),
        (b"abcXYZ019_/.:-@%+,=", b"abcXYZ019_/.:-@%+,="),
        (b"a b", b"'a b'"),
        (b"a'b", b"'a'\\''b'"),
        (b"a\tb", b"$'a\\tb'"),
        (b"a\nb\x07c\x1bd\x01e", b"$'a\\nb\\ac\\ed\\001e'"),
        (&[0x80, 0xff], &[b'\'', 0x80, 0xff, b'\'']),
        (b"~user", b"'~user'"),
    ];
    for &(input, want) in cases {
        let mut out = bytes_in(b"", &budget).unwrap();
        quote_shell_word(input, &mut out).unwrap();
        assert_eq!(out.as_slice(), want);
    }
}

#[test]
fn coverage_drain_shifts_suspended_alias_indices() {
    let mut f = spawn_fiber("", &[]);
    for id in 0..10u16 {
        let _ = f.coverage.try_push(id);
    }
    let _ = f.vm.alias_cov_stack.try_push(AliasCovRec { args_at: 2, entered_at: 5, dispatch_at: 8, prog: 0, target_key: 1, wg_from: 0, single: false, consumed: true, chained: false, finalized: false });
    let mk = |mark: usize, bounds: &[usize], live: &Budget| {
        let mut cov_bounds = KVec::new_in(live);
        for b in bounds {
            let _ = cov_bounds.try_push(*b);
        }
        Simple {
            entered: true,
            assign_idx: 0,
            name_done: false,
            arg_idx: 0,
            assignment: None,
            scalar: None,
            arg: None,
            name: None,
            args: KVec::new_in(live),
            undo: OrderedNames::new_in(live),
            undo_credit: Credit::new(live),
            delims: Delimiters::new(),
            last_arg: KBytes::new_in(live),
            dispatch_ready: false,
            decl_exit: 0,
            print_base: usize::MAX,
            op_offsets: KVec::new_in(live),
            arr_vals: KVec::new_in(live),
            path: PathSearch::default(),
            ev: None,
            brace: None,
            trace: super::opts::TraceBuf::new(live),
            alias_pending: true,
            alias_prep: super::alias::AliasPrep::Idle,
            alias_bounds: KVec::new_in(live),
            cov_mark: mark,
            alias_cov_bounds: cov_bounds,
            cov_wg_from: usize::MAX,
            cov_prog: 0,
            cov_key: u32::MAX,
        }
    };
    if let Ok(frame) = KBox::try_new_in(mk(6, &[6, 9], &f.live), &f.live) {
        let _ = f.vm.frames.try_push(Frame::SimpleResume(super::super::syntax::CmdId(0), frame));
    }
    f.vm.simple = Some(mk(4, &[4], &f.live));
    f.shift_coverage_indices(3);
    assert_eq!(f.coverage.as_slice(), &[0, 1, 5, 6, 7, 2, 3, 4, 8, 9]);
    let rec = f.vm.alias_cov_stack.as_slice()[0];
    assert_eq!((rec.finalized, rec.args_at, rec.entered_at, rec.dispatch_at), (true, 0, 2, 5));
    assert_eq!(f.vm.simple.as_ref().map_or(usize::MAX, |s| s.cov_mark), 1);
    assert_eq!(f.vm.simple.as_ref().map_or(usize::MAX, |s| s.alias_cov_bounds.first().copied().unwrap_or(usize::MAX)), 1);
    let mut seen = (usize::MAX, usize::MAX);
    for frame in f.vm.frames.as_mut_slice() {
        if let Frame::SimpleResume(_, s) = frame {
            seen = (s.cov_mark, s.alias_cov_bounds.first().copied().unwrap_or(usize::MAX));
        }
    }
    assert_eq!(seen, (3, 3));
}

fn run_cov_plain(script: &str) -> (Vec<u16>, String) {
    let mut f = spawn_fiber_cov(script, &[], true);
    let mut slices = 0;
    loop {
        slices += 1;
        let step = f.run(100_000);
        match step {
            Step::Done(_) => break,
            Step::OutOfFuel if slices < 10_000 => {}
            step @ (Step::OutOfFuel | Step::Host { .. }) => {
                let reason = if matches!(step, Step::OutOfFuel) { "slice cap reached" } else { "unexpected host request" };
                panic!("{reason}: mode=0 (plain) coverage.len()={} slices={slices}", f.coverage.len());
            }
        }
    }
    let hits = f.coverage.as_slice().to_vec();
    let mut out = String::new();
    f.drain_output(false, 65536, |c| out.push_str(&String::from_utf8_lossy(c)));
    (hits, out)
}

/// Runs coverage-enabled execution, draining only publishable prefixes at each
/// slice boundary exactly like the host glue (`coverage_barrier` + consume).
fn run_cov_drained(script: &str) -> (Vec<u16>, String) {
    let mut f = spawn_fiber_cov(script, &[], true);
    let mut seen: Vec<u16> = Vec::new();
    loop {
        let step = f.run(100_000);
        loop {
            let take = f.coverage_barrier().min(4096);
            if take == 0 {
                break;
            }
            seen.extend_from_slice(&f.coverage[..take]);
            f.consume_coverage(take);
        }
        if matches!(step, Step::Done(_)) {
            break;
        }
    }
    let mut out = String::new();
    f.drain_output(false, 65536, |c| out.push_str(&String::from_utf8_lossy(c)));
    (seen, out)
}

/// Runs coverage-enabled execution in tiny slices under one drain schedule:
/// mode 0 never consumes, mode 1 consumes the publishable prefix (possibly
/// zero) at every slice boundary like the host glue, mode 2 only ever calls
/// `consume_coverage(0)`. Returns the coverage sequence, stdout, exit code,
/// limit name, the number of drains that published hits before completion,
/// and whether a consume after a target dispatch finalized a reorder.
fn run_cov_scheduled(script: &str, overrides: &[(&str, u64)], mode: u8) -> (Vec<u16>, String, i32, Option<KString>, usize, bool) {
    let mut f = spawn_fiber_cov(script, overrides, true);
    let mut seen: Vec<u16> = Vec::new();
    let mut drains = 0usize;
    let mut finalized_by_consume = false;
    let mut slices = 0;
    let res = loop {
        slices += 1;
        let step = f.run(37);
        let done = matches!(step, Step::Done(_));
        if mode == 1 {
            let take = f.coverage_barrier().min(4096);
            if take > 0 {
                if !done {
                    drains += 1;
                }
                seen.extend_from_slice(&f.coverage[..take]);
            }
            f.consume_coverage(take);
            if !done && f.vm.alias_cov_stack.as_slice().iter().any(|r| r.finalized && r.dispatch_at > 0) {
                finalized_by_consume = true;
            }
        } else if mode == 2 {
            f.consume_coverage(0);
            if !done && f.vm.alias_cov_stack.as_slice().iter().any(|r| r.finalized && r.dispatch_at > 0) {
                finalized_by_consume = true;
            }
        }
        match step {
            Step::Done(r) => break r,
            Step::OutOfFuel if slices < 50_000 => {}
            step @ (Step::OutOfFuel | Step::Host { .. }) => {
                let reason = if matches!(step, Step::OutOfFuel) { "slice cap reached" } else { "unexpected host request" };
                panic!("{reason}: mode={mode} coverage.len()={} slices={slices}", f.coverage.len());
            }
        }
    };
    if mode == 1 {
        loop {
            let take = f.coverage_barrier().min(4096);
            if take == 0 {
                break;
            }
            seen.extend_from_slice(&f.coverage[..take]);
            f.consume_coverage(take);
        }
    } else {
        seen = f.coverage.as_slice().to_vec();
    }
    let mut out = String::new();
    f.drain_output(false, 65536, |c| out.push_str(&String::from_utf8_lossy(c)));
    (seen, out, res.exit, res.limit_name, drains, finalized_by_consume)
}

#[test]
fn coverage_drains_during_alias_execution_match_undrained() {
    // The 4096-hit cap trips inside the unfinished multi-statement expansion
    // (while loop before the target dispatch): publication must hold the
    // reorder segment until its order is final (B7).
    let script = "shopt -s expand_aliases; alias m='i=0; while [ $i -lt 900 ]; do i=$((i+1)); done; echo two'; m $(echo sub); echo rc:$?";
    let (plain, plain_out) = run_cov_plain(script);
    let (drained, drained_out) = run_cov_drained(script);
    assert_eq!(plain_out, "two sub\nrc:0\n");
    assert_eq!(drained_out, plain_out);
    assert_eq!(drained, plain);
    // Nested alias expansion inside the long-running outer expansion.
    let nested = "shopt -s expand_aliases; alias n='echo nested'; alias m='i=0; while [ $i -lt 900 ]; do i=$((i+1)); done; n; echo two'; m $(echo sub); echo rc:$?";
    let (plain_n, _) = run_cov_plain(nested);
    let (drained_n, _) = run_cov_drained(nested);
    assert_eq!(drained_n, plain_n);
    // The drain schedule must actually publish hits and finalize a reorder
    // before execution completes, not merely agree after the fact.
    let (sched, _, _, _, drains, finalized) = run_cov_scheduled(script, &[], 1);
    assert!(drains > 0 && finalized);
    assert_eq!(sched, plain);
    let (zeroed, ..) = run_cov_scheduled(script, &[], 2);
    assert_eq!(zeroed, plain);
}

#[test]
fn coverage_fatal_unwind_matches_drained_schedules() {
    // The output limit fails inside the alias target function after its
    // dispatch: drained, zero-drained and undrained schedules must publish
    // the identical coverage sequence (fatal unwind finalizes the completed
    // rotation instead of discarding it) with status 126 (B7).
    let script = "shopt -s expand_aliases; f() { i=0; while [ $i -lt 900 ]; do i=$((i+1)); done; echo toolongtoolongtoolong; }; alias a='f inner'; a $(echo outer); echo rc:$?";
    let (plain, plain_out, plain_exit, plain_limit, _, _) = run_cov_scheduled(script, &[("maxOutputSize", 20)], 0);
    let (drained, drained_out, drained_exit, drained_limit, drains, finalized) = run_cov_scheduled(script, &[("maxOutputSize", 20)], 1);
    let (zeroed, _, zeroed_exit, zeroed_limit, _, zero_finalized) = run_cov_scheduled(script, &[("maxOutputSize", 20)], 2);
    assert_eq!((plain_exit, plain_limit.as_deref(), plain_out.as_str()), (126, Some("maxOutputSize"), ""));
    assert_eq!((drained_exit, drained_limit.as_deref(), drained_out.as_str()), (plain_exit, plain_limit.as_deref(), plain_out.as_str()));
    assert_eq!((zeroed_exit, zeroed_limit.as_deref()), (plain_exit, plain_limit.as_deref()));
    assert_eq!(drained, plain);
    assert_eq!(zeroed, plain);
    assert_eq!((drains > 0, finalized, zero_finalized), (true, true, true));
}
