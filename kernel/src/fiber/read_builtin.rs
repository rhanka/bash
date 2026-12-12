//! Transactional reads from buffered shell descriptors.
use super::super::array::{ShellArray, VarAttrs, MAX_SAFE_INT};
use super::super::fdtab::{FdEntry, OpenFile};
use crate::fs::{Ok_, Op};
use super::*;
use crate::num::parse_f64_prefix;

fn decimal(mut s: &[u8]) -> Option<(bool, u64)> {
    s = s.trim_ascii_start();
    let negative = s.first() == Some(&b'-');
    if matches!(s.first(), Some(b'+' | b'-')) { s = &s[1..]; }
    let n = s.iter().take_while(|c| c.is_ascii_digit()).fold(0u64, |n, c| {
        n.saturating_mul(10).saturating_add(u64::from(c - b'0'))
    });
    s.first().filter(|c| c.is_ascii_digit()).map(|_| (negative && n != 0, n))
}

#[derive(Clone, Copy)]
struct ReadOptions<'a> {
    delim: &'a [u8],
    array: Option<&'a [u8]>,
    count: u64,
    exact: Option<u64>,
    fd: Option<(u64, &'a [u8])>,
    timeout: f64,
    raw: bool,
    skip: u64,
    origin: u64,
}

impl<'a> ReadOptions<'a> {
    fn new() -> Self {
        Self { delim: b"\n", array: None, count: u64::MAX, exact: None,
            fd: None, timeout: -1.0, raw: false, skip: 0, origin: 0 }
    }

    fn read_args(&mut self, args: &'a [KBytes]) -> Option<&'a [KBytes]> {
        let mut i = 0;
        let mut invalid_count = false;
        while let Some(arg) = args.get(i) {
            if arg.as_slice() == b"--" { i += 1; break; }
            let Some(flags) = arg.strip_prefix(b"-").filter(|s| !s.is_empty()) else { break; };
            i += 1;
            for (j, flag) in flags.iter().copied().enumerate() {
                let rest = &flags[j + 1..];
                if flag == b'r' { self.raw = true; }
                if flag == b'i' && rest.is_empty() && i < args.len() { i += 1; }
                if !b"dnNaupt".contains(&flag) { continue; }
                let value = if !rest.is_empty() { rest } else if let Some(value) = args.get(i) {
                    i += 1;
                    value.as_slice()
                } else { break; };
                match flag {
                    b'a' => self.array = Some(value),
                    b'd' => self.delim = if value.is_empty() { b"\0" } else { value },
                    b't' => self.timeout = parse_f64_prefix(value).unwrap_or(0.0),
                    b'u' => self.fd = Some((decimal(value).filter(|(neg, _)| !neg)?.1, value)),
                    b'n' | b'N' => {
                        let n = decimal(value).filter(|(neg, _)| !neg).map(|(_, n)| n);
                        invalid_count |= n.is_none();
                        if flag == b'N' { self.exact = n; } else if let Some(n) = n { self.count = n; }
                    }
                    _ => {}
                }
                break;
            }
        }
        (!invalid_count && (self.timeout >= 0.0 || self.timeout == -1.0)).then_some(&args[i..])
    }
}

struct Cursor<'a> {
    data: &'a KChunks,
    at: u64,
    buf: [u8; BYTE_CHUNK + 4],
    index: usize,
    len: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a KChunks, at: u64) -> Self {
        Self { data, at, buf: [0; BYTE_CHUNK + 4], index: 0, len: 0 }
    }

    fn peek(&mut self, fiber: &Fiber) -> Result<&[u8], Fail> {
        if self.len.saturating_sub(self.index) < 5 && self.at < self.data.len() {
            fiber.charge_work(1)?;
            self.len = self.data.read_at(self.at, &mut self.buf);
            self.index = 0;
        }
        Ok(&self.buf[self.index..self.len])
    }

    fn advance(&mut self, n: usize) {
        self.at += n as u64;
        self.index = (self.index + n).min(self.len);
    }
}

impl Fiber {
    fn input_diag(&mut self, parts: &[&[u8]], status: i32) -> Result<Flow, Fail> {
        for part in parts { self.write_out(Chan::Stderr, part)?; }
        self.write_out(Chan::Stderr, b"\n")?;
        self.last_exit = status;
        Ok(Flow::Next)
    }

    fn input_target(&mut self, name: &[u8], map: bool, array: bool) -> Result<Result<KBytes, Flow>, Fail> {
        let mut invalid = name;
        if identifier(name) {
            let Some(target) = self.ref_chain(name)? else {
                self.diag(&[name, b": circular name reference"], 1)?;
                return Ok(Err(Flow::Next));
            };
            let base = split_sub(&target).map_or(target.as_slice(), |(base, _)| base);
            if self.arrays.has_attr(base, VarAttrs::NAMEREF) && !self.arrays.has_attr(base, VarAttrs::INERT_NAMEREF) {
                invalid = b"";
            } else if identifier(base) && (!array || base.len() == target.len()) {
                if self.is_readonly(base) {
                    if map {
                        self.input_diag(&[b"mapfile: ", base, b": readonly variable"], 1)?;
                        return Ok(Err(self.unwind_scope_exit()?));
                    }
                    return Err(Fail::Readonly(bytes_in(base, &self.live)?));
                }
                return Ok(Ok(target));
            }
        }
        if map {
            self.input_diag(&[b"mapfile: ", invalid, b": not a valid identifier"], 1)?;
        } else {
            self.input_diag(&[b"bash: read: `", invalid, b"': not a valid identifier"], 1)?;
        }
        Ok(Err(Flow::Next))
    }

}

fn char_width(bytes: &[u8]) -> usize {
    let Some(&first) = bytes.first() else { return 0; };
    let width = match first {
        0xc2..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf4 => 4,
        _ => 1,
    };
    if bytes.get(..width).is_some_and(|s| core::str::from_utf8(s).is_ok()) { width } else { 1 }
}

fn ifs_space(c: u8, ifs: &[u8]) -> bool {
    matches!(c, b' ' | b'\t' | b'\n') && ifs.contains(&c)
}

fn token_end(line: &[u8], at: usize, raw: bool) -> usize {
    let escaped = !raw && line[at] == b'\\' && at + 1 < line.len();
    let start = at + usize::from(escaped);
    start + char_width(&line[start..])
}

fn fields(
    line: &[u8], ifs: &[u8], raw: bool, last: usize, cap: u64, budget: &Budget,
) -> Result<KVec<(usize, usize)>, Fail> {
    let mut out = KVec::new_in(budget);
    let mut at = 0;
    while at < line.len() && ifs_space(line[at], ifs) { at += 1; }
    while at < line.len() {
        if out.len() as u64 >= cap { return Err(Fail::Elements); }
        let start = at;
        let mut end = at;
        let mut separators = 0;
        while at < line.len() {
            let next = token_end(line, at, raw);
            if next == at + 1 && ifs.contains(&line[at]) {
                if out.len() != last { break; }
                if !ifs_space(line[at], ifs) {
                    separators += 1;
                    if separators > 1 { end = next; }
                }
            } else {
                if separators != 0 { separators = 2; }
                end = next;
            }
            at = next;
        }
        out.try_push((start, end))?;
        if at == line.len() { break; }
        while at < line.len() && ifs_space(line[at], ifs) { at += 1; }
        if at < line.len() && ifs.contains(&line[at]) {
            at += 1;
            while at < line.len() && ifs_space(line[at], ifs) { at += 1; }
        }
    }
    Ok(out)
}

fn unescape(line: &[u8], raw: bool, live: &Budget) -> Result<KBytes, Fail> {
    if raw { return Ok(bytes_in(line, live)?); }
    let mut out = KBytes::new_in(live);
    let mut at = 0;
    while at < line.len() {
        let next = token_end(line, at, false);
        let escape = usize::from(line[at] == b'\\');
        out.try_extend_from_slice(&line[(at + escape)..next])?;
        at = next;
    }
    Ok(out)
}

struct Scan {
    remaining: u64,
    skip: u64,
    nul: bool,
    partial: bool,
}

impl Scan {
    fn new(opt: &ReadOptions<'_>) -> Self {
        Self { remaining: opt.exact.unwrap_or(opt.count), skip: opt.skip, nul: false, partial: false }
    }
}

impl Fiber {
    // None requests another chunk. No complete character or delimiter is read twice.
    fn scan_read(&self, scan: &mut Scan, line: &mut KBytes, cursor: &mut Cursor<'_>, opt: &ReadOptions<'_>, eof: bool) -> Result<Option<bool>, Fail> {
        if opt.timeout == 0.0 { return Ok(Some(true)); }
        while scan.remaining != 0 {
            if !eof && cursor.data.len() - cursor.at < 5 { return Ok(None); }
            let next = cursor.peek(self)?;
            let width = char_width(next);
            if width == 0 { return Ok(Some(false)); }
            let ch = &next[..width];
            if opt.exact.is_none() && ch == opt.delim {
                cursor.advance(width);
                break;
            }
            if opt.exact.is_none() && !opt.raw && ch == b"\\" {
                cursor.advance(1);
                let next = cursor.peek(self)?;
                let width = char_width(next);
                if width == 0 { return Ok(Some(false)); }
                let ch = &next[..width];
                if ch != b"\n" || (opt.count != u64::MAX && opt.delim != b"\n") {
                    self.append_record(line, b"\\", false)?;
                    self.append_record(line, ch, false)?;
                    scan.remaining -= 1;
                }
                cursor.advance(width);
            } else {
                self.append_record(line, ch, false)?;
                cursor.advance(width);
                scan.remaining -= 1;
            }
        }
        Ok(Some(true))
    }

    fn append_record(&self, line: &mut KBytes, bytes: &[u8], map: bool) -> Result<(), Fail> {
        if line.len().saturating_add(bytes.len()) as u64 > self.shell.lim.vals[I_STRING_LENGTH] {
            return Err(Fail::StreamCap { map, elements: false });
        }
        line.try_extend_from_slice(bytes)?;
        Ok(())
    }

    fn retain_row(&self, scan: &mut Scan, line: &mut KBytes, rows: &mut KVec<KBytes>) -> Result<(), Fail> {
        if scan.skip != 0 {
            scan.skip -= 1;
        } else {
            if rows.len() as u64 >= self.shell.lim.vals[I_ARRAY_ELEMENTS] {
                return Err(Fail::StreamCap { map: true, elements: true });
            }
            rows.try_push(core::mem::replace(line, KBytes::new_in(&self.live)))?;
        }
        scan.nul = false;
        scan.partial = false;
        Ok(())
    }

    fn scan_map(&self, scan: &mut Scan, line: &mut KBytes, rows: &mut KVec<KBytes>, cursor: &mut Cursor<'_>, opt: &ReadOptions<'_>, eof: bool) -> Result<Option<bool>, Fail> {
        while (rows.len() as u64) < opt.count {
            let at = cursor.at;
            let Some(&byte) = cursor.peek(self)?.first() else {
                if eof && scan.partial { self.retain_row(scan, line, rows)?; }
                return Ok(eof.then_some(true));
            };
            if !scan.partial { self.charge_work(1)?; }
            let mut matched = byte == opt.delim[0];
            if matched && opt.delim.len() > 1 {
                for (i, &wanted) in opt.delim.iter().enumerate().skip(1) {
                    if i % BYTE_CHUNK == 0 { self.charge_work(1)?; }
                    let mut got = [0];
                    if cursor.data.read_at(at + i as u64, &mut got) == 0 {
                        if !eof { return Ok(None); }
                        matched = false;
                        break;
                    }
                    if wanted != got[0] { matched = false; break; }
                }
            }
            scan.partial = true;
            if matched {
                cursor.advance(opt.delim.len());
                if !opt.raw && !scan.nul && opt.delim != b"\0" && scan.skip == 0 {
                    self.append_record(line, opt.delim, true)?;
                }
                self.retain_row(scan, line, rows)?;
            } else {
                cursor.advance(1);
                scan.nul |= byte == 0;
                if !scan.nul && scan.skip == 0 {
                    self.append_record(line, &[byte], true)?;
                }
            }
        }
        Ok(Some(true))
    }

    #[inline(never)]
    fn scan_stream(&self, scan: &mut Scan, line: &mut KBytes, rows: &mut KVec<KBytes>,
        cursor: &mut Cursor<'_>, opt: &ReadOptions<'_>, map: bool, eof: bool,
    ) -> Result<Option<bool>, Fail> {
        if map { self.scan_map(scan, line, rows, cursor, opt, eof) } else { self.scan_read(scan, line, cursor, opt, eof) }
    }
}

