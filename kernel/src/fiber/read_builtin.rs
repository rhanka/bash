//! Transactional reads from buffered shell descriptors.
use super::super::array::{ShellArray, VarAttrs, MAX_SAFE_INT};
use super::super::fdtab::{FdEntry, OpenFile};
use crate::fs::{Ok_, Op};
use super::*;
use crate::mem::KBox;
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

fn ifs_space(c: u8, ifs: &Delimiters) -> bool {
    matches!(c, b' ' | b'\t' | b'\n') && ifs.contains(char::from(c))
}

fn ifs_delimiter(bytes: &[u8], ifs: &Delimiters) -> bool {
    core::str::from_utf8(bytes).ok().and_then(|s| s.chars().next())
        .is_some_and(|c| c.len_utf8() == bytes.len() && ifs.contains(c))
}

fn token_end(line: &[u8], at: usize, raw: bool) -> usize {
    let escaped = !raw && line[at] == b'\\' && at + 1 < line.len();
    let start = at + usize::from(escaped);
    start + char_width(&line[start..])
}

fn fields(
    line: &[u8], ifs: &Delimiters, raw: bool, last: usize, cap: u64, budget: &Budget,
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
            if ifs_delimiter(&line[at..next], ifs) {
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
        if at < line.len() {
            let next = token_end(line, at, raw);
            if ifs_delimiter(&line[at..next], ifs) {
                at = next;
                while at < line.len() && ifs_space(line[at], ifs) { at += 1; }
            }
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

impl Fiber {
    #[inline(never)]
    pub(super) fn exec_stream_input(&mut self, name: &[u8], args: &[KBytes]) -> Result<Flow, Fail> {
        let map = name != b"read";
        let mut opt = ReadOptions::new();
        let vars;
        if map {
            opt.array = Some(b"MAPFILE");
            let mut words = args.iter();
            while let Some(word) = words.next() {
                match word.as_slice() {
                    b"-t" => opt.raw = true,
                    b"-u" => {
                        let Some(value) = words.next() else {
                            return self.input_diag(&[b"bash: mapfile: -u: option requires an argument"], 2);
                        };
                        let Some(fd) = crate::util::parse_u64(value).filter(|&fd| fd < u32::MAX as u64) else {
                            return self.input_diag(&[b"bash: mapfile: ", value, b": invalid file descriptor specification"], 1);
                        };
                        opt.fd = Some((fd, value));
                    }
                    b"-C" | b"-c" => { words.next(); }
                    b"-s" | b"-n" | b"-O" | b"-d" => {
                        let Some(arg) = words.next() else { break; };
                        let (negative, n) = decimal(arg).unwrap_or((false, 0));
                        match word.as_slice() {
                            b"-s" => opt.skip = if negative { 0 } else { n },
                            b"-n" => opt.count = if negative || n == 0 { u64::MAX } else { n },
                            b"-O" if negative || n > MAX_SAFE_INT => {
                                return self.input_diag(&[b"mapfile: invalid array origin"], 1);
                            }
                            b"-O" => opt.origin = n,
                            _ => opt.delim = if arg.is_empty() { b"\0" } else { arg },
                        }
                    }
                    word if !word.starts_with(b"-") => opt.array = Some(word),
                    _ => {}
                }
            }
            vars = &[][..];
        } else if let Some(rest) = opt.read_args(args) {
            vars = rest;
        } else {
            self.last_exit = 1;
            return Ok(Flow::Next);
        }

        self.last_exit = 1;
        let array = match opt.array {
            Some(name) => match self.input_target(name, map, true)? {
                Ok(target) => Some(target),
                Err(flow) => return Ok(flow),
            },
            None => None,
        };
        let mut targets = KVec::new_in(&self.live);
        for var in vars {
            match self.input_target(var, false, false)? {
                Ok(target) => targets.try_push(target)?,
                Err(flow) => return Ok(flow),
            }
        }
        if vars.is_empty() && (array.is_none() || opt.exact.is_some()) {
            match self.input_target(b"REPLY", false, false)? {
                Ok(target) => targets.try_push(target)?,
                Err(flow) => return Ok(flow),
            }
        }
        let (fd, arg) = opt.fd.unwrap_or((0, b"0"));
        let entry = u32::try_from(fd).ok().filter(|&n| n != u32::MAX).and_then(|n| self.fds.get(n)).cloned();
        let implicit = vars.is_empty() && array.is_none();
        match entry {
            Some(FdEntry::Stdin) => {
                let mut data = core::mem::replace(&mut self.stdin, KChunks::new_in(&self.live));
                let result = self.finish_stream(&mut Cursor::new(&data, 0), &opt, array.as_deref(), &targets, map, implicit);
                if let Ok(at) = result { data.drain_front(at as usize, |_| {}); }
                self.stdin = data;
                result.map(|_| Flow::Next)
            }
            Some(FdEntry::ReadWrite(file)) if !file.device && opt.timeout != 0.0 && opt.exact.unwrap_or(opt.count) != 0 => {
                // The stream job rides boxed from the start: `Frame` keeps its pre-stream size, so a
                // pending read does not widen every slot of the budgeted frame stack (§3.1, §SZ r10).
                let mut job = KBox::try_new_in(FdStream {
                    start: file.pos.get(), file, fd: fd as u32, map, implicit, array, targets,
                    delim: bytes_in(opt.delim, &self.live)?,
                    opt: ReadOptions { delim: b"", array: None, fd: None, ..opt },
                    scan: Scan::new(&opt), line: KBytes::new_in(&self.live), rows: KVec::new_in(&self.live),
                    data: KChunks::new_in(&self.live),
                    fetched: 0, consumed: 0,
                }, &self.live).map_err(|(_, e)| e)?;
                if job.file.host_mount {
                    self.poll_fd_input(job)
                } else {
                    loop {
                        let op = Op::ReadFile { path: &job.file.path, offset: job.start + job.fetched, len: FD_READ_BYTES };
                        let Ok(Ok_::Data(data)) = self.shell.root.op(op) else {
                            return self.fd_read_error(map, fd);
                        };
                        if self.feed_fd_input(&mut job, &data)? { break; }
                    }
                    Ok(Flow::Next)
                }
            }
            Some(FdEntry::Input(file) | FdEntry::ReadWrite(file)) => {
                let empty = KChunks::new_in(&self.live);
                let buf = file.buf.borrow();
                let shared = fd == 0 && self.fds.grouped();
                let pos = if shared { file.group_pos.get() } else { file.pos.get() };
                let at = self.finish_stream(&mut Cursor::new(if file.device { &empty } else { &buf }, pos),
                    &opt, array.as_deref(), &targets, map, implicit)?;
                if shared {
                    // Mapfile takes the entire group input even when -n limits its rows.
                    file.group_pos.set(if map { buf.len() } else { at });
                    if !map && self.fds.input == StdinMode::Group {
                        file.pos.set(file.pos.get().saturating_add(at.saturating_sub(pos)));
                    }
                } else {
                    file.pos.set(at);
                }
                Ok(Flow::Next)
            }
            Some(FdEntry::Null) => {
                let data = KChunks::new_in(&self.live);
                self.finish_stream(&mut Cursor::new(&data, 0), &opt, array.as_deref(), &targets, map, implicit)?;
                Ok(Flow::Next)
            }
            _ => {
                let builtin = if map { &b"mapfile"[..] } else { b"read" };
                if opt.fd.is_some() && matches!(entry, None | Some(FdEntry::Closed)) {
                    self.input_diag(&[b"bash: ", builtin, b": ", arg, b": invalid file descriptor: Bad file descriptor"], 1)
                } else {
                    self.fd_read_error(map, fd)
                }
            }
        }
    }

    fn fd_read_error(&mut self, map: bool, fd: u64) -> Result<Flow, Fail> {
        let name = if map { &b"mapfile"[..] } else { b"read" };
        self.input_diag(&[b"bash: ", name, b": read error: ", crate::fiber::expand::number(fd as i64).bytes(),
            b": Bad file descriptor"], 1)
    }

    fn finish_stream(
        &mut self, cursor: &mut Cursor<'_>, opt: &ReadOptions<'_>, array: Option<&[u8]>,
        targets: &[KBytes], map: bool, implicit: bool,
    ) -> Result<u64, Fail> {
        self.last_exit = 0;
        let start = cursor.at;
        let mut scan = Scan::new(opt);
        let mut line = KBytes::new_in(&self.live);
        let mut rows = KVec::new_in(&self.live);
        let success = self.scan_stream(&mut scan, &mut line, &mut rows, cursor, opt, map, true)?.unwrap_or(false);
        let commit = self.commit_stream(line, rows, opt, array, targets, map, implicit, success)?;
        Ok(if commit { cursor.at } else { start })
    }

    #[inline(never)]
    fn commit_stream(&mut self, line: KBytes, rows: KVec<KBytes>, opt: &ReadOptions<'_>, array: Option<&[u8]>,
        targets: &[KBytes], map: bool, implicit: bool, success: bool) -> Result<bool, Fail> {
        self.last_exit = 0;
        if map {
            if let Some(name) = array {
                if opt.origin + (rows.len().saturating_sub(1) as u64) > MAX_SAFE_INT {
                    self.input_diag(&[b"mapfile: invalid array origin"], 1)?;
                    return Ok(false);
                }
                self.replace_stream_array(name, rows, opt.origin, true)?;
            }
        } else {
            self.last_exit = i32::from(!success);
            let raw = opt.raw || opt.exact.is_some();
            let array = array.filter(|_| opt.exact.is_none());
            if opt.exact.is_some() || implicit {
                self.write_read_fields(targets, &line, &[(0, line.len())], raw)?;
                return Ok(true);
            }
            let mut ifs = Delimiters::new();
            #[cfg(feature = "bc2")]
            if self.vm.cur.is_none() {
                let empty = Ast::new_in(&self.live);
                ifs.fill(&Expander { fiber: self, ast: &empty })?;
            } else {
                let program = self.vm.cur.as_ref().ok_or(Fail::Unsupported("read: missing shell program"))?;
                ifs.fill(&Expander { fiber: self, ast: &program.ast })?;
            }
            #[cfg(not(feature = "bc2"))]
            {
                let program = self.vm.cur.as_ref().ok_or(Fail::Unsupported("read: missing shell program"))?;
                ifs.fill(&Expander { fiber: self, ast: &program.ast })?;
            }
            let pieces = fields(&line, &ifs, raw, if array.is_some() { usize::MAX } else { targets.len().saturating_sub(1) },
                self.shell.lim.vals[I_ARRAY_ELEMENTS], &self.live)?;
            if let Some(name) = array {
                let mut rows = KVec::with_capacity_in(pieces.len(), &self.live)?;
                for &(a, b) in &pieces { rows.try_push(unescape(&line[a..b], raw, &self.live)?)?; }
                self.replace_stream_array(name, rows, 0, false)?;
            } else {
                self.write_read_fields(targets, &line, &pieces, raw)?;
            }
        }
        Ok(true)
    }

    fn write_read_value(&mut self, name: &[u8], value: KBytes) -> Result<(), Fail> {
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let (base, sub) = split_sub(name).map_or((name, None), |(base, sub)| (base, Some(sub)));
        // A subscript destination stores like `name[sub]=value`: the assignment path promotes a scalar
        // destination to element zero and drops that scalar, so `$name` keeps reading `${name[0]}`.
        if let Some(sub) = sub {
            return self.assign_subscript(base, sub, &value, false);
        }
        let assoc = self.arrays.is_assoc(base);
        if let Some(array) = self.arrays.arrays.get_mut(base) {
            return if assoc {
                array.set_assoc(b"0", &value, false, cap, &self.live)
            } else {
                array.set_indexed(0, &value, false, cap, &self.live)
            };
        }
        let exported = self.opts.allexport || self.arrays.has_attr(base, VarAttrs::EXPORTED)
            || self.env.get(base).is_some_and(|e| e.exported);
        let value = self.env.own_value(value, exported)?;
        Ok(self.env.replace_shared(base, value)?)
    }

    fn write_read_fields(&mut self, targets: &[KBytes], line: &[u8], fields: &[(usize, usize)], raw: bool) -> Result<(), Fail> {
        let mut undo = OrderedNames::new_in(&self.live);
        let mut prior_arrays = KMap::new_in(&self.live);
        if targets.len() > 1 {
            for key in targets {
                let key = split_sub(key).map_or(key.as_slice(), |(base, _)| base);
                if let Some(array) = self.arrays.arrays.get(key) {
                    if !prior_arrays.contains_key(key) {
                        prior_arrays.try_insert(bytes_in(key, &self.live)?, array.try_clone_in(&self.live)?)?;
                    }
                } else if undo.get(key).is_none() {
                    undo.insert(key, self.env.get(key).cloned())?;
                }
            }
        }
        let result = (|| {
            for (i, name) in targets.iter().enumerate() {
                let (a, b) = fields.get(i).copied().unwrap_or((0, 0));
                let value = unescape(&line[a..b], raw, &self.live)?;
                self.charge_work(Self::name_work(name.len(), self.env.len(), 1) as u64)?;
                self.write_read_value(name, value)?;
            }
            Ok(())
        })();
        if result.is_err() {
            for (name, _) in undo.iter() { self.arrays.arrays.remove(name.bytes()); }
            reserve_scope(|| self.restore_undo(undo));
            for (name, old) in prior_arrays.iter_mut() {
                if let Some(slot) = self.arrays.arrays.get_mut(name.as_slice()) { core::mem::swap(slot, old); }
            }
        }
        result
    }
}

impl Fiber {
    #[inline(never)]
    fn replace_stream_array(&mut self, name: &[u8], mut rows: KVec<KBytes>, at: u64, map: bool) -> Result<(), Fail> {
        let prior = self.arrays.arrays.get(name);
        let end = at + rows.len() as u64;
        let cap = self.shell.lim.vals[I_ARRAY_ELEMENTS];
        let array = if let Some(ShellArray::Assoc(old)) = prior {
            let mut entries = KVec::with_capacity_in(rows.len(), &self.live)?;
            while let Some(row) = rows.pop() {
                let key = crate::fiber::expand::number((at + rows.len() as u64) as i64);
                entries.try_push((bytes_in(key.bytes(), &self.live)?, row))?;
            }
            self.charge_work(1 + (entries.len() * (1 + entries.len().max(1).ilog2() as usize) / 16) as u64)?;
            entries.as_mut_slice().sort_unstable_by(|a, b| a.0.cmp(&b.0));
            if at > 0 {
                self.charge_work(1 + ((old.len() + entries.len()) / 64) as u64)?;
                let mut pending = entries.iter().peekable();
                let count = old.iter().filter(|(key, _)| {
                    while pending.peek().is_some_and(|(k, _)| k < key) { pending.next(); }
                    pending.peek().is_none_or(|(k, _)| k != key)
                }).count();
                if (count + entries.len()) as u64 > cap { return Err(if map { Fail::StreamCap { map, elements: true } } else { Fail::Elements }); }
                let mut merged = KVec::with_capacity_in(count + entries.len(), &self.live)?;
                let mut pos = 0;
                entries.as_mut_slice().reverse();
                while let Some(next) = entries.pop() {
                    while let Some((k, v)) = old.get(pos).filter(|(k, _)| k <= &next.0) {
                        if k != &next.0 { merged.try_push((bytes_in(k, &self.live)?, bytes_in(v, &self.live)?))?; }
                        pos += 1;
                    }
                    merged.try_push(next)?;
                }
                for (k, v) in &old[pos..] { merged.try_push((bytes_in(k, &self.live)?, bytes_in(v, &self.live)?))?; }
                entries = merged;
            }
            ShellArray::Assoc(entries)
        } else {
            let old = match prior {
                Some(ShellArray::Indexed(old)) if at > 0 => old.as_slice(),
                _ => &[],
            };
            let left = old.partition_point(|(i, _)| *i < at);
            let right = old.partition_point(|(i, _)| *i < end);
            let total = left + (old.len() - right) + rows.len();
            if total as u64 > cap { return Err(if map { Fail::StreamCap { map, elements: true } } else { Fail::Elements }); }
            self.charge_work(1 + ((old.len() + rows.len()) / 64) as u64)?;
            let mut entries = KVec::with_capacity_in(total, &self.live)?;
            for (i, v) in &old[..left] { entries.try_push((*i, self.copy_charged(v)?))?; }
            rows.as_mut_slice().reverse();
            let mut i = at;
            while let Some(row) = rows.pop() {
                entries.try_push((i, row))?;
                i += 1;
            }
            for (i, v) in &old[right..] { entries.try_push((*i, self.copy_charged(v)?))?; }
            ShellArray::Indexed(entries)
        };
        self.charge_work(Self::name_work(name.len(), self.arrays.arrays.len(), 1) as u64)?;
        if let Some(slot) = self.arrays.arrays.get_mut(name) { *slot = array; }
        else { self.arrays.arrays.try_insert(bytes_in(name, &self.live)?, array)?; }
        Ok(())
    }
}

const FD_READ_BYTES: u32 = 65_536;

pub(super) struct FdStream {
    file: KRc<OpenFile>,
    fd: u32,
    array: Option<KBytes>,
    targets: KVec<KBytes>,
    delim: KBytes,
    opt: ReadOptions<'static>,
    scan: Scan,
    line: KBytes,
    rows: KVec<KBytes>,
    data: KChunks,
    start: u64,
    fetched: u64,
    consumed: u64,
    map: bool,
    implicit: bool,
}

impl Fiber {
    /// Asking the host for the next block of an fd stream, then parking the job on the frame
    /// stack under `Pending::FdRead`.
    fn poll_fd_input(&mut self, job: KBox<FdStream>) -> Result<Flow, Fail> {
        let Some((mount, path)) = self.shell.root.resolve_host_mount(&job.file.path) else {
            return self.fd_read_error(job.map, u64::from(job.fd));
        };
        let mut ops = KVec::new_in(&self.live);
        ops.try_push(BatchOp::ReadFile { path: bytes_in(path, &self.live)?,
            offset: job.start + job.fetched, len: FD_READ_BYTES })?;
        let Ok(req) = self.host_fs_batch(mount, ops) else {
            return self.fd_read_error(job.map, u64::from(job.fd));
        };
        self.vm.frames.try_push(Frame::FdStream(job))?;
        Ok(Flow::Host(Pending::FdRead, req))
    }

    fn feed_fd_input(&mut self, job: &mut FdStream, data: &[u8]) -> Result<bool, Fail> {
        if data.len() > FD_READ_BYTES as usize {
            self.fd_read_error(job.map, u64::from(job.fd))?;
            return Ok(true);
        }
        self.charge_work(1 + (data.len() / BYTE_CHUNK) as u64)?;
        job.data.try_append(data)?;
        job.fetched += data.len() as u64;
        let mut cursor = Cursor::new(&job.data, 0);
        let opt = ReadOptions { delim: &job.delim, ..job.opt };
        let done = self.scan_stream(&mut job.scan, &mut job.line, &mut job.rows, &mut cursor, &opt, job.map, data.len() < FD_READ_BYTES as usize)?;
        let consumed = cursor.at;
        job.consumed += consumed;
        if let Some(success) = done {
            let line = core::mem::replace(&mut job.line, KBytes::new_in(&self.live));
            let rows = core::mem::replace(&mut job.rows, KVec::new_in(&self.live));
            if self.commit_stream(line, rows, &opt, job.array.as_deref(), &job.targets, job.map, job.implicit, success)? {
                job.file.pos.set(job.start + job.consumed);
            }
            Ok(true)
        } else {
            job.data.drain_front(consumed as usize, |_| {});
            Ok(false)
        }
    }

    pub(crate) fn complete_fd_input(&mut self, outcome: Outcome<'_>) -> Result<Option<(Pending, HostReq)>, Fail> {
        let Some(index) = self.vm.frames.iter().rposition(|frame| matches!(frame, Frame::FdStream(_))) else { return Ok(None); };
        let Frame::FdStream(mut job) = self.vm.frames.remove(index) else { return Ok(None); };
        let data = match outcome {
            Outcome::Fs(list) if list.len() == 1 => match list.at(0) {
                Some(Ok(crate::fs::BatchOk::Data(data))) => Some(data),
                _ => None,
            },
            _ => None,
        };
        let Some(data) = data else {
            self.fd_read_error(job.map, u64::from(job.fd))?;
            return Ok(None);
        };
        if self.feed_fd_input(&mut job, data)? { return Ok(None); }
        Ok(match self.poll_fd_input(job)? {
            Flow::Host(pending, req) => Some((pending, req)),
            _ => None,
        })
    }
}
