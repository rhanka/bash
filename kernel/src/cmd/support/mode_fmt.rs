//! Mode rendering shared by `stat` and `ls` (spec L9b section 4.2).
use crate::fs::Kind;

/// The 10-byte mode string of `stat %A`: kind char, then `rwx`/`-` for the low 9 permission bits.
/// Setuid, setgid and sticky bits are not lettered (§5.30, `ref`).
pub(crate) fn mode_string(kind: Kind, mode: u32, out: &mut [u8; 10]) {
    if let Some(slot) = out.get_mut(0) {
        *slot = match kind {
            Kind::Dir => b'd',
            Kind::File => b'-',
            Kind::Symlink => b'l',
        };
    }
    let rows: [(u32, u8); 9] = [
        (0o400, b'r'), (0o200, b'w'), (0o100, b'x'),
        (0o040, b'r'), (0o020, b'w'), (0o010, b'x'),
        (0o004, b'r'), (0o002, b'w'), (0o001, b'x'),
    ];
    for (i, (bit, letter)) in rows.iter().enumerate() {
        if let Some(slot) = out.get_mut(i.saturating_add(1)) {
            *slot = if mode & bit != 0 { *letter } else { b'-' };
        }
    }
}

/// File-type words of `stat %F` and the long format: directory / regular file / symbolic link.
// Consumer lands with S5 (stat); kept warning-free until then.
#[allow(dead_code)]
pub(crate) fn kind_words(kind: Kind) -> &'static str {
    match kind {
        Kind::Dir => "directory",
        Kind::File => "regular file",
        Kind::Symlink => "symbolic link",
    }
}
