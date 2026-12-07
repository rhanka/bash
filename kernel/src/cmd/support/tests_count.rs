use super::{parse_count, Count};

#[test]
fn parse_count_whitespace_signs_and_overflow() {
    let c = |value, from_start| Some(Count { value, from_start });
    assert_eq!(parse_count(b" \t\n\x0b\x0c\r42", false), c(42, false));
    assert_eq!(parse_count(b"00012", false), c(12, false));
    assert_eq!(parse_count(b"+5", false), c(5, false));
    assert_eq!(parse_count(b"-0", false), c(0, false));
    assert_eq!(parse_count(b" -000", false), c(0, false));
    assert_eq!(parse_count(b"-0K", false), c(0, false));
    assert_eq!(parse_count(b"2x", false), c(2, false));
    assert_eq!(parse_count(b"1.9", false), c(1, false));
    assert_eq!(parse_count(b"1kb", false), c(1, false));
    assert_eq!(parse_count(b"1K ", false), c(1, false));
    assert_eq!(parse_count(b"99999999999999999999", false), c(u64::MAX, false));

    for bad in [b"".as_slice(), b"  \t", b"+", b"-", b"abc", b"-1", b"-2", b"-99999999999999999999"] {
        assert_eq!(parse_count(bad, false), None, "bad={bad:?}");
    }

    assert_eq!(parse_count(b"+3", true), c(3, true));
    assert_eq!(parse_count(b"+0", true), c(0, true));
    assert_eq!(parse_count(b"+ 7", true), c(7, true));
    assert_eq!(parse_count(b"++4", true), c(4, true));
    assert_eq!(parse_count(b"+-0", true), c(0, true));
    assert_eq!(parse_count(b" +2", true), c(2, false));
    assert_eq!(parse_count(b"12", true), c(12, false));
    for bad in [b"+".as_slice(), b"+x", b"+-1", b"-1"] {
        assert_eq!(parse_count(bad, true), None, "tail bad={bad:?}");
    }
}

#[test]
fn parse_count_all_multipliers_and_saturation() {
    let cases: &[(&[u8], u64)] = &[
        (b"1b", 512),
        (b"2kB", 2_000),
        (b"2KB", 2_000),
        (b"1k", 1_024),
        (b"1K", 1_024),
        (b"1KiB", 1_024),
        (b"3MB", 3_000_000),
        (b"1m", 1u64 << 20),
        (b"1M", 1u64 << 20),
        (b"1MiB", 1u64 << 20),
        (b"2GB", 2_000_000_000),
        (b"1G", 1u64 << 30),
        (b"1GiB", 1u64 << 30),
        (b"2TB", 2_000_000_000_000),
        (b"1T", 1u64 << 40),
        (b"1TiB", 1u64 << 40),
        (b"2PB", 2_000_000_000_000_000),
        (b"1P", 1u64 << 50),
        (b"1PiB", 1u64 << 50),
        (b"2EB", 2_000_000_000_000_000_000),
        (b"1E", 1u64 << 60),
        (b"1EiB", 1u64 << 60),
    ];
    for &(raw, want) in cases {
        assert_eq!(parse_count(raw, false), Some(Count { value: want, from_start: false }), "{raw:?}");
    }
    assert_eq!(parse_count(b"+1K", true), Some(Count { value: 1_024, from_start: true }));
    assert_eq!(parse_count(b"20E", false), Some(Count { value: u64::MAX, from_start: false }));
    assert_eq!(parse_count(b"100EB", false), Some(Count { value: u64::MAX, from_start: false }));
    assert_eq!(parse_count(b"18446744073709551615K", false), Some(Count { value: u64::MAX, from_start: false }));
}
