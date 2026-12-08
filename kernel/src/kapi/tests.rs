use super::*;

#[test]
fn closed_ids() {
    assert!(id_ok(0));
    assert!(id_ok(1));
    assert!(id_ok(2));
    assert!(id_ok(3));
    assert!(!id_ok(4));
    assert!(!id_ok(255));
}

#[test]
fn directory_maps() {
    assert_eq!(command_family(b"cat"), Some(FAMILY_FS));
    assert_eq!(command_family(b"grep"), Some(FAMILY_RE));
    assert_eq!(command_family(b"analyzeSites"), Some(FAMILY_DEV));
    assert_eq!(command_family(b"tp-ping"), Some(FAMILY_TP));
    assert_eq!(command_family(b"unknown"), None);
}

#[test]
fn arena_shape() {
    assert!(ARENA_TOTAL <= 512 * 1024);
    for id in 0..FAMILY_COUNT {
        assert!(family_slot(id).is_some());
        assert!(stack_slot(id).is_some());
    }
    assert!(family_slot(255).is_none());
}

#[test]
fn guard_and_build() {
    assert!(build_ok(BUILD_ID));
    assert!(!build_ok(0));
    assert!(guard_ok(FAMILY_FS, GUARD_PATTERN));
    assert!(!guard_ok(FAMILY_FS, 0));
    assert!(!guard_ok(99, GUARD_PATTERN));
}

#[test]
fn allow_list() {
    assert_eq!(ALLOW_LIST.len(), 13);
    let mut seen = [false; 13];
    for (i, n) in ALLOW_LIST.iter().enumerate() {
        assert!(!n.is_empty());
        assert!(!seen[i]);
        seen[i] = true;
    }
}

// The three tests below read the arena through `arena_write`/`arena_read`, the same
// bump offset a family would use, and skip when a 64-bit host places the holder above
// 4 GiB, where `k_alloc` refuses on purpose.
#[test]
fn arena_alloc_is_aligned_and_bounded() {
    let Some(base) = arena_lin() else { return };
    let a = k_alloc(8, 8, 1);
    assert_ne!(a, 0);
    assert_eq!(a as usize % 8, 0);
    assert!(arena_write(a, b"playback"));
    assert_eq!(arena_read(a, 8), Some(&b"playback"[..]));
    // Refusals never move the bump offset: a zero len, a non power of two align, an
    // align above the arena's own, and no budget each return 0.
    assert_eq!(k_alloc(0, 8, 1), 0);
    assert_eq!(k_alloc(8, 3, 1), 0);
    assert_eq!(k_alloc(8, 64, 1), 0);
    assert_eq!(k_alloc(8, 8, 0), 0);
    let b = k_alloc(8, 8, 1);
    assert_eq!(b, a + 8);
    // The last byte of the arena is reachable, one more is refused.
    let used = (b as usize) - base;
    let last = k_alloc((arena_len() - used) as u32, 1, 1);
    assert_ne!(last, 0);
    assert_eq!(k_alloc(1, 1, 1), 0);
}

#[test]
fn arena_reads_and_writes_refuse_outside_the_arena() {
    let Some(lin) = arena_lin() else { return };
    let base = lin as u32;
    assert!(arena_write(base, b"x"));
    assert_eq!(arena_read(base, 1), Some(&b"x"[..]));
    // One byte before the arena, and one byte past its end, are both refused.
    assert!(!arena_write(base - 1, b"x"));
    assert!(arena_read(base - 1, 1).is_none());
    assert!(!arena_write(base + arena_len() as u32 - 1, b"xy"));
    assert!(arena_read(base + arena_len() as u32, 1).is_none());
}

#[test]
fn a_family_pointer_is_the_linear_address_of_the_arena() {
    // Families receive an `i32`, so the offset they hold is the low 32 bits of the
    // holder: on a wider host the arena may sit above 4 GiB, and then `k_alloc`
    // refuses instead of handing out a pointer no family could name.
    let lin = arena_lin();
    assert_eq!(lin.is_some(), arena_base() <= u32::MAX as usize);
    let Some(base) = lin else {
        assert_eq!(k_alloc(1, 1, 1), 0);
        return;
    };
    let a = k_alloc(4, 4, 1);
    assert_ne!(a, 0);
    assert!(a as usize >= base);
    assert!(arena_write(a, b"abcd"));
    assert_eq!(arena_read(a, 4), Some(&b"abcd"[..]));
}
