use super::{
    dyn_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec, Fail, KBox, KBytes,
    KChunks, KVec, Outcome,
};
use crate::fiber::BYTE_CHUNK;
use crate::limits::{self, I_ARRAY_ELEMENTS, I_INPUT_BYTES, I_OUTPUT_SIZE, I_STRING_LENGTH};
use crate::mem::{Budget, MemResult};
use crate::regex::{decode_scalar, RAW_BYTE_BASE};
use crate::util::bytes_in;

pub const SPEC: &[CommandSpec] = &[CommandSpec {
    name: "tr",
    kind: CommandKind::Standard,
    flags: &["-c", "-C", "-d", "-s"],
    start,
}];

const HELP: &str = "tr - translate or delete characters\n\nUsage: tr [OPTION]... SET1 [SET2]\n\nDescription:\n  SET syntax:\n    a-z         character range\n    [:alnum:]   all letters and digits\n    [:alpha:]   all letters\n    [:digit:]   all digits\n    [:lower:]   all lowercase letters\n    [:upper:]   all uppercase letters\n    [:space:]   all whitespace\n    [:blank:]   horizontal whitespace\n    [:punct:]   all punctuation\n    [:print:]   all printable characters\n    [:graph:]   all printable characters except space\n    [:cntrl:]   all control characters\n    [:xdigit:]  all hexadecimal digits\n    \\n, \\t, \\r  escape sequences\n\nOptions:\n  -c, -C, --complement   use the complement of SET1\n  -d, --delete           delete characters in SET1\n  -s, --squeeze-repeats  squeeze repeated characters\n      --help             display this help and exit\n";

const SCAN_STEP: usize = 16_384;

fn lim(ctx: &CmdCtx<'_>, index: usize) -> u64 {
    ctx.limits().vals.get(index).copied().unwrap_or(u64::MAX)
}

fn loop_limit(ctx: &CmdCtx<'_>) -> u64 {
    match limits::index_of("maxLoopIterations") {
        Some(i) => lim(ctx, i),
        None => u64::MAX,
    }
}

fn push_dec(out: &mut KBytes, mut n: u64) -> MemResult<()> {
    let mut buf = [0u8; 20];
    let mut i = 20;
    loop {
        i -= 1;
        if let Some(slot) = buf.get_mut(i) {
            *slot = b'0' + (n % 10) as u8;
        }
        n /= 10;
        if n == 0 {
            break;
        }
    }
    if let Some(text) = buf.get(i..) {
        out.try_extend_from_slice(text)?;
    }
    Ok(())
}

fn string_len_fail(budget: &Budget, c: u64, limit: &'static str) -> Fail {
    let mut text = KBytes::new_in(budget);
    let res = (|| -> MemResult<()> {
        text.try_extend_from_slice(b"tr: expanded SET exceeds string length limit (")?;
        push_dec(&mut text, c)?;
        text.try_push(b')')
    })();
    match res {
        Ok(()) => Fail::CmdLimit { text, limit },
        Err(e) => Fail::Mem(e),
    }
}

struct Atom {
    buf: [u8; 4],
    len: u8,
    next: usize,
    scalar: u32,
    raw: bool,
    plain_hyphen: bool,
}

fn byte_atom(value: u8, next: usize) -> Atom {
    Atom { buf: [value, 0, 0, 0], len: 1, next, scalar: u32::from(value), raw: false, plain_hyphen: false }
}

fn atom_at(s: &[u8], pos: usize) -> Option<Atom> {
    let first = s.get(pos).copied()?;
    if first == b'\\' {
        let Some(&escaped) = s.get(pos + 1) else {
            return Some(byte_atom(b'\\', pos + 1));
        };
        let simple = match escaped {
            b'n' => Some(b'\n'),
            b't' => Some(b'\t'),
            b'r' => Some(b'\r'),
            b'a' => Some(7),
            b'b' => Some(8),
            b'f' => Some(12),
            b'v' => Some(11),
            _ => None,
        };
        if let Some(value) = simple {
            return Some(byte_atom(value, pos + 2));
        }
        if (b'0'..=b'7').contains(&escaped) {
            let mut run = 0usize;
            let mut value: u32 = 0;
            while run < 3 {
                match s.get(pos + 1 + run) {
                    Some(&d) if (b'0'..=b'7').contains(&d) => {
                        value = value * 8 + u32::from(d - b'0');
                        run += 1;
                    }
                    _ => break,
                }
            }
            let (value, taken) = if run == 3 && value > 0o377 {
                (value / 8, 2)
            } else {
                (value, run)
            };
            let next = pos + 1 + taken;
            if value <= 0o177 {
                return Some(byte_atom(value as u8, next));
            }
            return Some(Atom {
                buf: [value as u8, 0, 0, 0],
                len: 1,
                next,
                scalar: RAW_BYTE_BASE | value,
                raw: true,
                plain_hyphen: false,
            });
        }
        let (scalar, len) = decode_scalar(s, pos + 1);
        let mut buf = [0u8; 4];
        if let (Some(dst), Some(src)) = (buf.get_mut(..len), s.get(pos + 1..pos + 1 + len)) {
            dst.copy_from_slice(src);
        }
        return Some(Atom { buf, len: len as u8, next: pos + 1 + len, scalar, raw: scalar >= RAW_BYTE_BASE, plain_hyphen: false });
    }
    if pos + 1 >= s.len() {
        return Some(Atom { buf: [first, 0, 0, 0], len: 1, next: pos + 1, scalar: u32::from(first), raw: false, plain_hyphen: first == b'-' });
    }
    let (scalar, len) = decode_scalar(s, pos);
    let mut buf = [0u8; 4];
    if let (Some(dst), Some(src)) = (buf.get_mut(..len), s.get(pos..pos + len)) {
        dst.copy_from_slice(src);
    }
    Some(Atom { buf, len: len as u8, next: pos + len, scalar, raw: scalar >= RAW_BYTE_BASE, plain_hyphen: len == 1 && first == b'-' })
}

impl Atom {
    fn bytes(&self) -> &[u8] {
        self.buf.get(..usize::from(self.len)).unwrap_or(b"")
    }
}

struct Expander<'x> {
    ctx: &'x CmdCtx<'x>,
    counter: &'x mut u64,
    loop_max: u64,
    str_max: u64,
    str_limit_name: &'static str,
    out: KVec<KBytes>,
}

impl Expander<'_> {
    fn bump(&mut self) -> Result<(), Fail> {
        *self.counter = self.counter.saturating_add(1);
        if *self.counter > self.loop_max {
            return Err(support::limit(self.ctx, "tr", "SET expansion iteration", self.loop_max, false, "maxLoopIterations"));
        }
        Ok(())
    }

    fn push_raw(&mut self, bytes: &[u8]) -> Result<(), Fail> {
        self.out.try_push(bytes_in(bytes, self.ctx.live_budget())?)?;
        if self.out.len() as u64 > self.str_max {
            return Err(string_len_fail(self.ctx.live_budget(), self.str_max, self.str_limit_name));
        }
        Ok(())
    }

    fn push_counted(&mut self, bytes: &[u8]) -> Result<(), Fail> {
        self.bump()?;
        self.push_raw(bytes)
    }

    fn push_range_plain(&mut self, lo: u8, hi: u8) -> Result<(), Fail> {
        let mut v = lo;
        loop {
            self.push_raw(&[v])?;
            if v == hi {
                return Ok(());
            }
            v = v.saturating_add(1);
        }
    }
}

fn class_known(name: &[u8]) -> bool {
    matches!(name, b"alnum" | b"alpha" | b"blank" | b"cntrl" | b"digit" | b"graph" | b"lower" | b"print" | b"punct" | b"space" | b"upper" | b"xdigit")
}

fn push_class(exp: &mut Expander<'_>, name: &[u8]) -> Result<(), Fail> {
    exp.bump()?;
    match name {
        b"alnum" => {
            exp.push_range_plain(b'A', b'Z')?;
            exp.push_range_plain(b'a', b'z')?;
            exp.push_range_plain(b'0', b'9')
        }
        b"alpha" => {
            exp.push_range_plain(b'A', b'Z')?;
            exp.push_range_plain(b'a', b'z')
        }
        b"blank" => {
            exp.push_raw(b" ")?;
            exp.push_raw(b"\t")
        }
        b"cntrl" => {
            exp.push_range_plain(0, 31)?;
            exp.push_raw(&[127])
        }
        b"digit" => exp.push_range_plain(b'0', b'9'),
        b"graph" => exp.push_range_plain(b'!', b'~'),
        b"lower" => exp.push_range_plain(b'a', b'z'),
        b"print" => exp.push_range_plain(b' ', b'~'),
        b"punct" => {
            exp.push_range_plain(b'!', b'/')?;
            exp.push_range_plain(b':', b'@')?;
            exp.push_range_plain(b'[', b'`')?;
            exp.push_range_plain(b'{', b'~')
        }
        b"space" => {
            for b in [b' ', b'\t', b'\n', b'\r', 12, 11] {
                exp.push_raw(&[b])?;
            }
            Ok(())
        }
        b"upper" => exp.push_range_plain(b'A', b'Z'),
        b"xdigit" => {
            exp.push_range_plain(b'0', b'9')?;
            exp.push_range_plain(b'A', b'F')?;
            exp.push_range_plain(b'a', b'f')
        }
        _ => Ok(()),
    }
}

fn class_at(s: &[u8], pos: usize) -> Option<(usize, usize)> {
    if s.get(pos + 1).copied() != Some(b':') {
        return None;
    }
    let mut j = pos + 2;
    while let Some(&b) = s.get(j) {
        if b == b':' && s.get(j + 1).copied() == Some(b']') {
            return if class_known(s.get(pos + 2..j).unwrap_or(b"")) { Some((pos + 2, j + 2)) } else { None };
        }
        if !b.is_ascii_lowercase() {
            return None;
        }
        j += 1;
    }
    None
}

fn repeat_copies(digits: &[u8], is_second: bool, first_len: usize, current: usize) -> u64 {
    if digits.is_empty() {
        return if is_second { first_len.saturating_sub(current) as u64 } else { 0 };
    }
    let octal = digits.len() > 1 && digits.first().copied() == Some(b'0');
    let mut value: u64 = 0;
    for &d in digits {
        if octal && !(b'0'..=b'7').contains(&d) {
            return 0;
        }
        value = value.saturating_mul(if octal { 8 } else { 10 }).saturating_add(u64::from(d - b'0'));
        if value > (1 << 40) {
            return value;
        }
    }
    if value == 0 && is_second {
        return first_len.saturating_sub(current) as u64;
    }
    value
}
