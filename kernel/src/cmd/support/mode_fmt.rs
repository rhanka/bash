//! Mode rendering shared by `stat` and `ls` (spec L9b section 4.2, owner S6).
use crate::fs::Kind;

/// The 10-byte mode string of `stat %A`: kind char, then `rwx`/`-` for the low 9 permission bits.
/// Setuid, setgid and sticky bits are not lettered (section 5.30, `ref`).
pub(crate) fn mode_string(kind: Kind, mode: u32, out: &mut [u8; 10]) {
    if let Some(slot) = out.get_mut(0) {
        *slot = match kind {
            Kind::Dir => b'd',
            Kind::File => b'-',
            Kind::Symlink => b'l',
        };
    }
    // Bits are `0o400 >> i` and letters cycle `rwx`, so no table is kept.
    let letters = [b'r', b'w', b'x'];
    for i in 0..9usize {
        if let Some(slot) = out.get_mut(i.saturating_add(1)) {
            let letter = letters.get(i % 3).copied().unwrap_or(b'-');
            *slot = if mode & (0o400u32 >> i) != 0 { letter } else { b'-' };
        }
    }
}

/// File-type words of `stat %F` and the long format: directory / regular file / symbolic link.
pub(crate) fn kind_words(kind: Kind) -> &'static str {
    match kind {
        Kind::Dir => "directory",
        Kind::File => "regular file",
        Kind::Symlink => "symbolic link",
    }
}
