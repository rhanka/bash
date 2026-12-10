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

fn produce_range(exp: &mut Expander<'_>, lo_atom: &Atom, hi_atom: &Atom) -> Result<(), Fail> {
    let lo = if lo_atom.raw { lo_atom.scalar & 0xff } else { lo_atom.scalar };
    let hi = if hi_atom.raw { hi_atom.scalar & 0xff } else { hi_atom.scalar };
    if lo > hi {
        return Ok(());
    }
    let mut v = lo;
    loop {
        let mut buf = [0u8; 4];
        let blen = if lo_atom.raw || hi_atom.raw {
            buf[0] = v as u8;
            1
        } else {
            match char::from_u32(v) {
                Some(c) => {
                    let text = c.encode_utf8(&mut buf);
                    text.len()
                }
                None => {
                    if v == hi {
                        return Ok(());
                    }
                    v += 1;
                    continue;
                }
            }
        };
        if let Some(bytes) = buf.get(..blen) {
            exp.push_counted(bytes)?;
        }
        if v == hi {
            return Ok(());
        }
        v += 1;
    }
}

fn expand_set(
    ctx: &CmdCtx<'_>,
    set: &[u8],
    is_second: bool,
    first_len: usize,
    counter: &mut u64,
) -> Result<KVec<KBytes>, Fail> {
    let max_string = lim(ctx, I_STRING_LENGTH);
    let max_input = lim(ctx, I_INPUT_BYTES);
    let mut exp = Expander {
        ctx,
        counter,
        loop_max: loop_limit(ctx),
        str_max: max_string.min(max_input),
        str_limit_name: if max_string <= max_input { "maxStringLength" } else { "maxInputBytes" },
        out: KVec::new_in(ctx.live_budget()),
    };
    let mut pos = 0usize;
    let mut first = true;
    let mut prev_range = false;
    while pos < set.len() {
        if set.get(pos).copied() == Some(b'[') {
            if let Some((name_start, end)) = class_at(set, pos) {
                let nm = set.get(name_start..end - 2).unwrap_or(b"");
                push_class(&mut exp, nm)?;
                pos = end;
                first = false;
                prev_range = false;
                continue;
            }
            if set.get(pos + 1).copied() == Some(b'=') {
                if let Some(at) = atom_at(set, pos + 2) {
                    let n = at.next;
                    if set.get(n).copied() == Some(b'=') && set.get(n + 1).copied() == Some(b']') {
                        exp.bump()?;
                        exp.push_raw(at.bytes())?;
                        pos = n + 2;
                        first = false;
                        prev_range = false;
                        continue;
                    }
                }
            }
            if let Some(at) = atom_at(set, pos + 1) {
                let n = at.next;
                if set.get(n).copied() == Some(b'*') {
                    let mut j = n + 1;
                    while set.get(j).is_some_and(|d| d.is_ascii_digit()) {
                        j += 1;
                    }
                    if set.get(j).copied() == Some(b']') {
                        let copies = repeat_copies(set.get(n + 1..j).unwrap_or(b""), is_second, first_len, exp.out.len());
                        exp.bump()?;
                        let mut made = 0u64;
                        while made < copies {
                            exp.push_counted(at.bytes())?;
                            made += 1;
                        }
                        pos = j + 1;
                        first = false;
                        prev_range = false;
                        continue;
                    }
                }
            }
        }
        let Some(at) = atom_at(set, pos) else { break };
        let suppress = at.plain_hyphen && (first || prev_range);
        let mut ranged = false;
        if !suppress && set.get(at.next).copied() == Some(b'-') && at.next + 1 < set.len() {
            if let Some(ep) = atom_at(set, at.next + 1) {
                exp.bump()?;
                produce_range(&mut exp, &at, &ep)?;
                pos = ep.next;
                ranged = true;
            }
        }
        if !ranged {
            exp.bump()?;
            exp.push_raw(at.bytes())?;
            pos = at.next;
        }
        first = false;
        prev_range = ranged;
    }
    Ok(exp.out)
}

fn flat_append(out: &mut KBytes, items: &[KBytes]) -> Result<(), Fail> {
    for it in items {
        let n = u8::try_from(it.len()).map_err(|_| Fail::Output)?;
        out.try_push(n)?;
        out.try_extend_from_slice(it.as_slice())?;
    }
    Ok(())
}

fn flat_len(flat: &[u8]) -> usize {
    let mut n = 0usize;
    let mut pos = 0usize;
    while let Some(&len) = flat.get(pos) {
        pos = pos.saturating_add(1).saturating_add(usize::from(len));
        n = n.saturating_add(1);
    }
    n
}

fn flat_get(flat: &[u8], idx: usize) -> Option<&[u8]> {
    let mut pos = 0usize;
    let mut i = 0usize;
    while let Some(&len) = flat.get(pos) {
        let start = pos.saturating_add(1);
        let end = start.saturating_add(usize::from(len));
        if i == idx {
            return flat.get(start..end);
        }
        pos = end;
        i = i.saturating_add(1);
    }
    None
}

fn flat_contains(flat: &[u8], ch: &[u8]) -> bool {
    let mut pos = 0usize;
    while let Some(&len) = flat.get(pos) {
        let start = pos.saturating_add(1);
        let end = start.saturating_add(usize::from(len));
        if flat.get(start..end) == Some(ch) {
            return true;
        }
        pos = end;
    }
    false
}

fn flat_last_index(flat: &[u8], ch: &[u8]) -> Option<usize> {
    let mut pos = 0usize;
    let mut i = 0usize;
    let mut found: Option<usize> = None;
    while let Some(&len) = flat.get(pos) {
        let start = pos.saturating_add(1);
        let end = start.saturating_add(usize::from(len));
        if flat.get(start..end) == Some(ch) {
            found = Some(i);
        }
        pos = end;
        i = i.saturating_add(1);
    }
    found
}

fn clone_char(budget: &Budget, ch: &[u8]) -> Result<KBytes, Fail> {
    Ok(bytes_in(ch, budget)?)
}

struct TrFrame {
    args: KVec<KBytes>,
    started: bool,
    finalized: bool,
    complement: bool,
    delete: bool,
    has_second: bool,
    squeeze_kind: u8,
    s1: KBytes,
    s2: KBytes,
    input: KBytes,
    in_pos: usize,
    scanned: usize,
    prev: KBytes,
    out: KBytes,
    written: usize,
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) {
        return support::help(ctx, HELP);
    }
    let budget = ctx.live_budget().clone();
    let mut frame = TrFrame {
        args,
        started: false,
        finalized: false,
        complement: false,
        delete: false,
        has_second: false,
        squeeze_kind: 0,
        s1: KBytes::new_in(&budget),
        s2: KBytes::new_in(&budget),
        input: KBytes::new_in(&budget),
        in_pos: 0,
        scanned: 0,
        prev: KBytes::new_in(&budget),
        out: KBytes::new_in(&budget),
        written: 0,
    };
    let poll = frame.resume_inner(ctx, None)?;
    if !matches!(poll, CmdPoll::Done(_)) {
        let boxed = KBox::try_new_in(frame, ctx.live_budget()).map_err(|(_, e)| e)?;
        ctx.suspend(dyn_frame(boxed));
    }
    Ok(poll)
}

impl TrFrame {
    fn in_set1(&self, ch: &[u8]) -> bool {
        flat_contains(self.s1.as_slice(), ch) != self.complement
    }

    fn init(&mut self, ctx: &mut CmdCtx<'_>) -> Result<Option<CmdPoll>, Fail> {
        let budget = ctx.live_budget().clone();
        let (mut complement, mut delete, mut squeeze) = (false, false, false);
        let mut operands: KVec<KBytes> = KVec::new_in(&budget);
        let mut ended = false;
        let mut i = 0usize;
        while let Some(arg) = self.args.get(i) {
            let a = arg.as_slice();
            if ended || a == b"-" || !a.starts_with(b"-") {
                operands.try_push(bytes_in(a, &budget)?)?;
                i += 1;
                continue;
            }
            if a == b"--" {
                ended = true;
                i += 1;
                continue;
            }
            if a.starts_with(b"--") {
                match a {
                    b"--complement" => complement = true,
                    b"--delete" => delete = true,
                    b"--squeeze-repeats" => squeeze = true,
                    _ => return Ok(Some(support::unknown_option(ctx, "tr", a)?)),
                }
                i += 1;
                continue;
            }
            let rest = a.get(1..).unwrap_or(b"");
            let mut j = 0usize;
            while let Some(&c) = rest.get(j) {
                match c {
                    b'c' | b'C' => complement = true,
                    b'd' => delete = true,
                    b's' => squeeze = true,
                    _ => return Ok(Some(support::invalid_bundle_opt(ctx, "tr", rest.get(j..).unwrap_or(b""))?)),
                }
                j += 1;
            }
            i += 1;
        }
        if operands.is_empty() {
            return Ok(Some(support::usage_error(ctx, "tr", b"missing operand", 1)?));
        }
        if operands.len() == 1 && !delete && !squeeze {
            return Ok(Some(support::usage_error(ctx, "tr", b"missing operand after SET1", 1)?));
        }
        let has_second = operands.len() >= 2;
        let mut counter: u64 = 0;
        let set1 = match operands.first() {
            Some(first_set) => expand_set(ctx, first_set.as_slice(), false, 0, &mut counter)?,
            None => KVec::new_in(&budget),
        };
        let count1 = set1.len();
        let mut s1: KBytes = KBytes::new_in(&budget);
        flat_append(&mut s1, set1.as_slice())?;
        let mut s2: KBytes = KBytes::new_in(&budget);
        let mut count2 = 0usize;
        if has_second {
            if let Some(second) = operands.get(1) {
                let set2 = expand_set(ctx, second.as_slice(), true, count1, &mut counter)?;
                count2 = set2.len();
                flat_append(&mut s2, set2.as_slice())?;
            }
        }
        let input_len = ctx.stdin().len();
        let max_input = lim(ctx, I_INPUT_BYTES);
        let max_string = lim(ctx, I_STRING_LENGTH);
        let c_in = max_input.min(max_string);
        if input_len > c_in {
            let name = if max_input <= max_string { "maxInputBytes" } else { "maxStringLength" };
            return Err(support::limit(ctx, "tr", "input size", c_in, true, name));
        }
        let max_array = lim(ctx, I_ARRAY_ELEMENTS);
        if count1 as u64 > max_array || count2 as u64 > max_array {
            return Err(support::limit(ctx, "tr", "array element", max_array, false, "maxArrayElements"));
        }
        let chunks = core::mem::replace(ctx.stdin(), KChunks::new_in(&budget));
        ctx.charge_work(input_len.div_ceil(BYTE_CHUNK as u64))?;
        let mut input: KBytes = KBytes::new_in(&budget);
        let mut buf = [0u8; BYTE_CHUNK];
        let mut off: u64 = 0;
        while off < input_len {
            let n = chunks.read_at(off, &mut buf);
            if n == 0 {
                break;
            }
            if let Some(part) = buf.get(..n) {
                input.try_extend_from_slice(part)?;
            }
            off += n as u64;
        }
        drop(chunks);
        self.complement = complement;
        self.delete = delete;
        self.has_second = has_second;
        self.squeeze_kind = if !squeeze {
            0
        } else if delete {
            if has_second { 1 } else { 0 }
        } else if has_second {
            1
        } else {
            2
        };
        self.s1 = s1;
        self.s2 = s2;
        self.input = input;
        Ok(None)
    }

    fn translate(&self, budget: &Budget, ch: &[u8]) -> Result<KBytes, Fail> {
        if self.s2.is_empty() {
            return clone_char(budget, ch);
        }
        if self.complement {
            if flat_contains(self.s1.as_slice(), ch) {
                return clone_char(budget, ch);
            }
            let last = flat_len(self.s2.as_slice()).saturating_sub(1);
            return match flat_get(self.s2.as_slice(), last) {
                Some(c) => clone_char(budget, c),
                None => clone_char(budget, ch),
            };
        }
        match flat_last_index(self.s1.as_slice(), ch) {
            Some(idx) => {
                let pick = idx.min(flat_len(self.s2.as_slice()).saturating_sub(1));
                match flat_get(self.s2.as_slice(), pick) {
                    Some(c) => clone_char(budget, c),
                    None => clone_char(budget, ch),
                }
            }
            None => clone_char(budget, ch),
        }
    }

    fn process_char(&mut self, budget: &Budget, ch: &[u8]) -> Result<(), Fail> {
        if self.delete && self.in_set1(ch) {
            return Ok(());
        }
        let candidate = if self.delete || !self.has_second {
            clone_char(budget, ch)?
        } else {
            self.translate(budget, ch)?
        };
        let squeezed = match self.squeeze_kind {
            1 => flat_contains(self.s2.as_slice(), candidate.as_slice()),
            2 => self.in_set1(candidate.as_slice()),
            _ => false,
        };
        if squeezed && !self.prev.is_empty() && self.prev.as_slice() == candidate.as_slice() {
            return Ok(());
        }
        self.out.try_extend_from_slice(candidate.as_slice())?;
        self.prev = candidate;
        Ok(())
    }

    fn resume_inner(&mut self, ctx: &mut CmdCtx<'_>, _: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        if !self.started {
            self.started = true;
            if let Some(poll) = self.init(ctx)? {
                return Ok(poll);
            }
        }
        let budget = ctx.live_budget().clone();
        while self.in_pos < self.input.len() {
            if self.scanned >= SCAN_STEP {
                if ctx.should_yield() {
                    return Ok(CmdPoll::Yield);
                }
                self.scanned = 0;
            }
            let Some(ch) = self.input.get(self.in_pos..) else { break };
            let (_, len) = decode_scalar(ch, 0);
            let piece = self.input.get(self.in_pos..self.in_pos.saturating_add(len)).unwrap_or(b"");
            let owned: KBytes = bytes_in(piece, &budget)?;
            self.process_char(&budget, owned.as_slice())?;
            self.in_pos = self.in_pos.saturating_add(len);
            self.scanned = self.scanned.saturating_add(len);
        }
        if !self.finalized {
            self.finalized = true;
            let max_output = lim(ctx, I_OUTPUT_SIZE);
            let max_string = lim(ctx, I_STRING_LENGTH);
            let c_out = max_output.min(max_string);
            if self.out.len() as u64 > c_out {
                let name = if max_output <= max_string { "maxOutputSize" } else { "maxStringLength" };
                return Err(support::limit(ctx, "tr", "output size", c_out, true, name));
            }
            if !ctx.fiber.out_len_ok(self.out.len() as u64) {
                return Err(Fail::Output);
            }
            ctx.charge_work((self.out.len() as u64).div_ceil(BYTE_CHUNK as u64))?;
        }
        while self.written < self.out.len() {
            if ctx.should_yield() {
                return Ok(CmdPoll::Yield);
            }
            let end = self.written.saturating_add(BYTE_CHUNK).min(self.out.len());
            if let Some(part) = self.out.get(self.written..end) {
                ctx.stdout(part)?;
            }
            self.written = end;
        }
        Ok(CmdPoll::Done(0))
    }
}

impl CmdFrame for TrFrame {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        self.resume_inner(ctx, outcome)
    }
}

// The suspended frame is a plain `KVec<KBytes>` (slots: args, s1, s2, input,
// prev, out, state) so boxing it reuses the existing `KVec<KBytes>` drop
// glue instead of adding a `drop_in_place<TrFrame>` instance (size rule r10).
fn slot_take(frame: &mut KVec<KBytes>, idx: usize) -> KBytes {
    let budget = frame.budget().clone();
    match frame.get_mut(idx) {
        Some(slot) => core::mem::replace(slot, KBytes::new_in(&budget)),
        None => KBytes::new_in(&budget),
    }
}

fn slot_put(frame: &mut KVec<KBytes>, idx: usize, value: KBytes) {
    if let Some(slot) = frame.get_mut(idx) {
        *slot = value;
    }
}

fn args_append(out: &mut KBytes, items: &[KBytes]) -> Result<(), Fail> {
    for it in items {
        let n = u32::try_from(it.len()).map_err(|_| Fail::Output)?;
        out.try_extend_from_slice(&n.to_le_bytes())?;
        out.try_extend_from_slice(it.as_slice())?;
    }
    Ok(())
}

fn args_restore(flat: &[u8], budget: &Budget) -> Result<KVec<KBytes>, Fail> {
    let mut out: KVec<KBytes> = KVec::new_in(budget);
    let mut pos = 0usize;
    while pos < flat.len() {
        let Some(h) = flat.get(pos..pos.saturating_add(4)) else { break };
        let mut a = [0u8; 4];
        if let Some(d) = a.get_mut(..h.len()) {
            d.copy_from_slice(h);
        }
        let n = usize::try_from(u32::from_le_bytes(a)).map_err(|_| Fail::Output)?;
        let start = pos.saturating_add(4);
        let end = start.saturating_add(n);
        let Some(item) = flat.get(start..end) else { break };
        out.try_push(bytes_in(item, budget)?)?;
        pos = end;
    }
    Ok(out)
}

fn state_read(frame: &KVec<KBytes>) -> (u64, u64, u64, u8) {
    let s: &[u8] = match frame.get(6) {
        Some(v) => v.as_slice(),
        None => b"",
    };
    let num = |off: usize| -> u64 {
        match s.get(off..off.saturating_add(8)) {
            Some(h) => {
                let mut a = [0u8; 8];
                if let Some(d) = a.get_mut(..h.len()) {
                    d.copy_from_slice(h);
                }
                u64::from_le_bytes(a)
            }
            None => 0,
        }
    };
    (num(0), num(8), num(16), s.get(24).copied().unwrap_or(0))
}

fn state_write(frame: &mut KVec<KBytes>, in_pos: u64, scanned: u64, written: u64, flags: u8) {
    if let Some(slot) = frame.get_mut(6) {
        let bytes = slot.as_mut_slice();
        for (off, v) in [(0usize, in_pos), (8, scanned), (16, written)] {
            if let Some(d) = bytes.get_mut(off..off.saturating_add(8)) {
                d.copy_from_slice(&v.to_le_bytes());
            }
        }
        if let Some(f) = bytes.get_mut(24) {
            *f = flags;
        }
    }
}

fn frame_decode(frame: &mut KVec<KBytes>) -> Result<TrFrame, Fail> {
    let budget = frame.budget().clone();
    let args = args_restore(slot_take(frame, 0).as_slice(), &budget)?;
    let (in_pos, scanned, written, flags) = state_read(frame);
    Ok(TrFrame {
        args,
        started: flags & 1 != 0,
        finalized: flags & 2 != 0,
        complement: flags & 4 != 0,
        delete: flags & 8 != 0,
        has_second: flags & 16 != 0,
        squeeze_kind: (flags >> 5) & 3,
        s1: slot_take(frame, 1),
        s2: slot_take(frame, 2),
        input: slot_take(frame, 3),
        in_pos: usize::try_from(in_pos).map_err(|_| Fail::Output)?,
        scanned: usize::try_from(scanned).map_err(|_| Fail::Output)?,
        prev: slot_take(frame, 4),
        out: slot_take(frame, 5),
        written: usize::try_from(written).map_err(|_| Fail::Output)?,
    })
}

fn frame_encode(frame: &mut KVec<KBytes>, f: TrFrame) {
    let TrFrame {
        args, started, finalized, complement, delete, has_second, squeeze_kind, s1, s2, input, in_pos, scanned, prev, out, written,
    } = f;
    let budget = frame.budget().clone();
    let mut flat: KBytes = KBytes::new_in(&budget);
    let _ = args_append(&mut flat, args.as_slice());
    slot_put(frame, 0, flat);
    slot_put(frame, 1, s1);
    slot_put(frame, 2, s2);
    slot_put(frame, 3, input);
    slot_put(frame, 4, prev);
    slot_put(frame, 5, out);
    let flags = u8::from(started)
        | (u8::from(finalized) << 1)
        | (u8::from(complement) << 2)
        | (u8::from(delete) << 3)
        | (u8::from(has_second) << 4)
        | (squeeze_kind << 5);
    state_write(frame, in_pos as u64, scanned as u64, written as u64, flags);
}

impl CmdFrame for KVec<KBytes> {
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let mut f = frame_decode(self)?;
        let r = f.resume_inner(ctx, outcome);
        frame_encode(self, f);
        r
    }
}
