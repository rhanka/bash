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
