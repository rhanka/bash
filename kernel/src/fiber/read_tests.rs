use super::decl_tests::check;
use super::super::*;
use crate::fs::Vfs;
use crate::shell::Config;
use std::string::String;

macro_rules! stream_case {
    ($name:ident, $script:literal, $status:literal, $stdout:literal, $stderr:literal) => {
        #[test]
        fn $name() -> Result<(), String> { check($script, $status, $stdout, $stderr) }
    };
}

stream_case!(implicit_reply, "read <<< ' trim  '; echo \"[$REPLY]\"", 0, "[ trim  ]\n", "");
stream_case!(explicit_reply_splits, "read REPLY <<< ' trim  '; echo \"[$REPLY]\"", 0, "[trim]\n", "");
stream_case!(field_remainder, "read a b <<< ' x y  z '; echo \"<$a><$b>\"", 0, "<x><y  z>\n", "");
stream_case!(colon_empty_field, "IFS=: read a b c <<< 'a::b'; echo \"<$a><$b><$c>\"", 0, "<a><><b>\n", "");
stream_case!(escaped_field, "IFS=: read a b <<< 'a\\:b:c'; echo \"<$a><$b>\"", 0, "<a:b><c>\n", "");
stream_case!(raw_field, "read -r <<< 'a\\b'; echo \"$REPLY\"", 0, "a\\b\n", "");
stream_case!(line_continuation, "printf 'a\\\\\\nb\\n' | { read; echo \"$REPLY\"; }", 0, "ab\n", "");
stream_case!(unicode_ifs, "IFS=é read a b <<< 'aéb'; echo \"$a|$b\"", 0, "a|b\n", "");
stream_case!(unicode_count, "read -n1 <<< éz; echo \"$REPLY\"", 0, "é\n", "");
stream_case!(exact_ignores_delimiter, "read -N3 -d: v <<< 'a:b'; echo \"$v\"", 0, "a:b\n", "");
stream_case!(zero_count, "{ read -n0; echo \"[$REPLY]\"; read; echo \"$REPLY\"; } <<< hi", 0, "[]\nhi\n", "");
stream_case!(invalid_count, "read -N -1", 1, "", "");
stream_case!(timeout_keeps_offset, "{ read -t 0 v; echo \"[$v]\"; read v; echo \"$v\"; } <<< hi", 0, "[]\nhi\n", "");
stream_case!(partial_eof, "printf hi | { read; echo \"$?:$REPLY\"; }", 0, "1:hi\n", "");
stream_case!(empty_eof, "v=old; read v </dev/null; echo \"$?:[$v]\"", 0, "1:[]\n", "");
stream_case!(fd_alias_consumption, "printf 'a\\nb\\n' >/f; exec 3</f; exec 4<&3; read -u3 a; read -u4 b; echo \"$a|$b\"", 0, "a|b\n", "");
stream_case!(readable_nonstandard, "{ read -u 1; echo \"$REPLY\" >&2; } 1<<< hi", 0, "", "hi\n");
stream_case!(explicit_closed, "read -u0 0<&-", 1, "", "bash: read: 0: invalid file descriptor: Bad file descriptor\n");
stream_case!(implicit_closed, "read 0<&-", 1, "", "bash: read: read error: 0: Bad file descriptor\n");
stream_case!(array_scalar, "a=(old keep); read a <<< new; echo \"${a[*]}\"", 0, "new keep\n", "");
stream_case!(subscript_nameref_seeds_scalar, "a=old; declare -n r='a[2]'; read r <<< z; echo \"$a|${a[0]}|${a[2]}|${#a[@]}\"", 0, "old|old|z|2\n", "");
stream_case!(subscript_nameref_drops_converted_scalar, "a=old; declare -n r='a[2]'; read r <<< z; a[0]=new; echo \"$a|${a[0]}|${a[2]}|${#a[@]}\"", 0, "new|new|z|2\n", "");
stream_case!(clear_read_array, "a=(old old); read -a a <<< new; echo \"${a[*]}\"", 0, "new\n", "");
stream_case!(readarray_alias, "readarray -t a <<< hi; echo \"${a[*]}\"", 0, "hi\n", "");
stream_case!(mapfile_keeps_delimiter, "mapfile <<< hi; printf '[%s]' \"${MAPFILE[0]}\"", 0, "[hi\n]", "");
stream_case!(mapfile_skip, "mapfile -t -s 1 <<< $'a\\nb'; echo \"${MAPFILE[*]}\"", 0, "b\n", "");
stream_case!(mapfile_origin, "a=([1]=left [9]=right); mapfile -t -O 3 a <<< middle; echo \"${!a[*]}:${a[*]}\"", 0, "1 3 9:left middle right\n", "");
stream_case!(mapfile_selected_fd, "printf 'a\\nb\\n' >/f; exec 3</f; mapfile -t -n1 a </f; mapfile -t -n 1 -u 3 a; read -u3; echo \"${a[0]}|$REPLY\"", 0, "a|b\n", "");

#[test]
fn string_cap_preserves_aliased_fd_and_prior_value() -> Result<(), String> {
    use fdtab::{FdEntry, FdUndo, OpenFile};
    crate::mem::testing::reset(1 << 30);
    let failed = || String::from("failed to set up stream rollback test");
    let meta = Budget::root(LimitId::HEADROOM, u64::MAX).map_err(|_| failed())?;
    let vfs = Vfs::create(1 << 20, LimitId(30)).map_err(|_| failed())?;
    let vfs = KRc::try_new_in(vfs, &meta).map_err(|_| failed())?;
    let config = Config { profile: 1, overrides: &[("maxStringLength", 12)], ..Config::default() };
    let shell = Shell::create(vfs, &config, 1 << 30).map_err(|_| failed())?;
    let shell = KRc::try_new_in(shell, &meta).map_err(|_| failed())?;
    let script = b"read -u 3 v; read -u 4 v";
    let mut f = Fiber::spawn(shell, None, &Opts { script, ..Opts::default() }).map_err(|_| failed())?;
    let mut data = KChunks::new_in(&f.live);
    data.try_append(b"ok\n0123456789abcdef\n").map_err(|_| failed())?;
    let file = OpenFile::input_in(data, false, &f.live).map_err(|_| failed())?;
    let mut undo = FdUndo::new_in(&f.live, None);
    for fd in [3, 4] {
        f.fds.set(fd, FdEntry::Input(file.clone()), true, &mut undo).map_err(|_| failed())?;
    }
    f.fds.commit_persistent(undo);
    let result = loop {
        match f.run(100_000) {
            Step::Done(result) => break result,
            Step::OutOfFuel => {}
            Step::Host { .. } => return Err(String::from("unexpected host request")),
        }
    };
    let offset = file.pos.get();
    if result.exit == 126 && offset == 3 && result.env.get(b"v").is_some_and(|v| v.value.as_slice() == b"ok") {
        Ok(())
    } else {
        Err(format!("rollback left exit {} and shared offset {offset}", result.exit))
    }
}
