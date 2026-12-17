// L9c §5.6. Keep the typed operand for display and let VfsAccess resolve it.
use super::{finish_frame, support, CmdCtx, CmdFrame, CmdPoll, CommandKind, CommandSpec,
    Fail, KBytes, KChunks, KVec, Outcome, VfsAccess, VfsPoll, VfsReply, BYTE_CHUNK};
use crate::fs::{Code, Kind};
use crate::limits::I_INPUT_BYTES;
use core::mem::ManuallyDrop;

pub const SPEC: &[CommandSpec] = &[CommandSpec { name: "file", kind: CommandKind::Standard, flags: &["-b", "-i", "-L"], start }];
const HELP: &str = "file - determine file type\n\nUsage: file [OPTION]... FILE...\n\nOptions:\n  -b, --brief          do not prepend filenames to output\n  -i, --mime           output MIME type strings\n  -L, --dereference    follow symlinks\n      --help           display this help and exit\n";

struct Frame {
    paths: KVec<KBytes>, index: usize, access: Option<VfsAccess>, remaining: u64,
    out: KChunks, written: u64, failed: bool, brief: bool, mime: bool, follow: bool,
    first: bool, kind: Option<(&'static [u8], bool)>, sample: usize,
    unicode: bool, cr: bool, has_cr: bool, crlf: bool,
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work(args.len() as u64)?;
    // The shared scanner stops at --. Preserve errors before it, then reject it.
    let separator = args.iter().any(|arg| arg.as_slice() == b"--");
    let longs: &[(&[u8], u8)] = &[
        (b"--brief", b'b'), (b"--mime", b'i'), (b"--mime-type", b'i'), (b"--dereference", b'L'),
    ];
    let (flags, paths) = match super::cmd_cat::scan_mixed(ctx, "file", args, longs, |ch| {
        match ch { b'b' => 1, b'i' => 2, b'L' => 4, _ => 255 }
    })? {
        Ok(pair) => pair,
        Err(poll) => return Ok(poll),
    };
    if separator { return support::unknown_option(ctx, "file", b"--"); }
    if paths.is_empty() {
        support::write_stderr_parts(ctx, &[b"Usage: file [-bLi] FILE...\n"])?;
        return Ok(CmdPoll::Done(1));
    }
    finish_frame(ctx, ManuallyDrop::new(Frame {
        paths, index: 0, access: None, remaining: ctx.limits().vals[I_INPUT_BYTES],
        out: KChunks::new_in(ctx.live_budget()), written: 0, failed: false,
        brief: flags & 1 != 0, mime: flags & 2 != 0, follow: flags & 4 != 0,
        first: true, kind: None, sample: 0, unicode: false, cr: false, has_cr: false, crlf: false,
    }))
}

// Release all live budget handles on completion, failure and cancellation.
impl CmdFrame for ManuallyDrop<Frame> {
    fn release(&mut self) {
        self.paths.release();
        self.out.release();
        self.access = None;
    }
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        let result = self.step(ctx, outcome);
        if matches!(result, Err(_) | Ok(CmdPoll::Done(_))) { self.release(); }
        result
    }
}

impl Frame {
    fn step(&mut self, ctx: &mut CmdCtx<'_>, mut outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        while let Some(path) = self.paths.get(self.index) {
            let reply = if let Some(access) = &mut self.access {
                // Meter lazy publication as well as the individual chunk requests.
                access.mode = super::AccessMode::Metered;
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(reply) => reply,
                }
            } else {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                ctx.charge_work(1)?;
                if !path.contains(&0) {
                    self.access = Some(VfsAccess::stat(ctx, path, self.follow)?);
                    continue;
                }
                Err(Code::NotFound)
            };
            let mut prefix: &[u8] = b"";
            let mut suffix: &[u8] = b"";
            let text: &[u8] = match &reply {
                Ok(VfsReply::Info(s)) if s.kind == Kind::Dir => if self.mime { b"inode/directory" } else { b"directory" },
                Ok(VfsReply::Info(s)) => {
                    self.access = Some(if s.kind == Kind::Symlink {
                        VfsAccess::read_link(ctx, path)?
                    } else {
                        VfsAccess::read_chunk(ctx, path, self.remaining, 512)?
                    });
                    continue;
                }
                Ok(VfsReply::Path(target)) => if self.mime { b"inode/symlink" } else {
                    prefix = b"symbolic link to ";
                    target
                },
                Ok(VfsReply::Chunk(data, eof)) => {
                    let len = data.len() as u64;
                    ctx.charge_work(2 * len.div_ceil(BYTE_CHUNK as u64))?;
                    self.remaining = self.remaining.saturating_sub(len);
                    let mut data = data.as_slice();
                    if self.first {
                        self.first = false;
                        self.sample = 8192;
                        self.kind = if data.is_empty() {
                            Some((if self.mime { b"inode/x-empty" } else { b"empty" }, false))
                        } else {
                            data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
                            identify(data, path, self.mime)
                        };
                        self.unicode = false;
                        self.cr = false;
                        self.has_cr = false;
                        self.crlf = false;
                    }
                    if !matches!(self.kind, Some((_, false))) {
                        // Only the high-byte probe is capped. CRLF can straddle any two reads.
                        if self.sample > 0 {
                            self.unicode |= !data.get(..self.sample).unwrap_or(data).is_ascii();
                            self.sample = self.sample.saturating_sub(data.len());
                        }
                        for &byte in data {
                            self.crlf |= self.cr && byte == b'\n';
                            self.cr = byte == b'\r';
                            self.has_cr |= self.cr;
                        }
                    }
                    if !eof { continue; }
                    if self.has_cr && !self.mime {
                        suffix = if self.crlf { b", with CRLF line terminators" } else { b", with CR line terminators" };
                    }
                    if let Some((kind, _)) = self.kind {
                        kind
                    } else if self.mime {
                        if self.unicode { b"text/plain; charset=utf-8" } else { b"text/plain" }
                    } else {
                        if self.unicode { b"UTF-8 Unicode text" } else { b"ASCII text" }
                    }
                }
                Err(Code::TooLarge) => return Err(support::limit(ctx, "file", "aggregate input size",
                    ctx.limits().vals[I_INPUT_BYTES], true, "maxInputBytes")),
                Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                Err(_) => {
                    self.failed = true;
                    if self.brief { b"cannot open" } else {
                        b"cannot open (No such file or directory)"
                    }
                }
                _ => return Err(Fail::Output),
            };
            let (label, sep): (&[u8], &[u8]) = if self.brief { (b"", b"") } else { (path, b": ") };
            let parts = [label, sep, prefix, text, suffix, b"\n"];
            let bytes = parts.iter().map(|p| p.len() as u64).sum::<u64>();
            support::check_out_len(ctx, "file", self.out.len().saturating_add(bytes))?;
            ctx.charge_work(bytes.div_ceil(BYTE_CHUNK as u64))?;
            for part in parts { self.out.try_append(part)?; }
            self.access = None;
            self.first = true;
            self.index += 1;
        }
        match support::flush_chunks(ctx, &self.out, &mut self.written)? {
            CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(self.failed))),
            poll => Ok(poll),
        }
    }
}

// Triples in priority order. A single byte string avoids pointers and lengths
// for each field. @ marks RIFF subtypes, # interpreters and . filename suffixes.
const TYPES: &[u8] = b"\
BM|PC bitmap|image/bmp|\
BZh|bzip2 compressed data|application/x-bzip2|\
\x7fELF|ELF executable|application/x-elf|\
GIF|GIF image data|image/gif|\
\x1f\x8b\x08|gzip compressed data|application/gzip|\
\xff\xd8\xff|JPEG image data|image/jpeg|\
%PDF|PDF document|application/pdf|\
\x89PNG\r\n\x1a\n\0\0\0\r|PNG image data|image/png|\
\0asm|WebAssembly (wasm) binary module|application/wasm|\
PK|Zip archive data|application/zip|\
MZ|PE32 executable|application/x-msdownload|\
7z\xbc\xaf\x27\x1c|7-zip archive data|application/x-7z-compressed|\
AAC|AAC audio|audio/aac|\
@AVI|RIFF (little-endian) data, AVI|video/vnd.avi|\
@WAVE|RIFF (little-endian) data, WAVE audio|audio/wav|\
@WEBP|WebP image data|image/webp|\
ID3|Audio file with ID3|audio/mpeg|\
MPEG|MPEG audio|audio/mpeg|\
\xff\x0a|JPEG XL image|image/jxl|\
\xfe|Mach-O binary|application/x-mach-binary|\
MThd|MIDI audio|audio/midi|\
%!|PostScript|application/postscript|\
Rar!\x1a\x07|RAR archive data|application/x-rar-compressed|\
SQLite|SQLite 3.x database|application/x-sqlite3|\
\xfd7zXZ|XZ compressed data|application/x-xz|\
ustar|POSIX tar archive|application/x-tar|\
#python|Python script, ASCII text executable|text/x-python|\
#node|JavaScript script, ASCII text executable|text/javascript|\
#bash|Bourne-Again shell script, ASCII text executable|text/x-shellscript|\
#sh|POSIX shell script, ASCII text executable|text/x-shellscript|\
#ruby|Ruby script, ASCII text executable|text/x-ruby|\
#perl|Perl script, ASCII text executable|text/x-perl|\
#!|script, ASCII text executable|text/plain|\
<html|HTML document|text/html|\
<!DOCTYPE html|HTML document|text/html|\
<?xml|XML document|application/xml|\
.html|HTML document|text/html|\
.htm|HTML document|text/html|\
.xml|XML document|application/xml|\
.svg|SVG image|image/svg+xml|\
.js|JavaScript source|text/javascript|\
.ts|TypeScript source|text/typescript|\
.css|CSS stylesheet|text/css|\
.rs|Rust source|text/x-rust|\
.csv|CSV text|text/csv|\
.md|Markdown document|text/markdown|\
.json|JSON data|application/json|\
.yaml|YAML data|text/yaml|\
.yml|YAML data|text/yaml|\
.sh|Bourne-Again shell script|text/x-shellscript|\
.bash|Bourne-Again shell script|text/x-shellscript";

#[inline(never)]
fn identify(data: &[u8], path: &[u8], mime: bool) -> Option<(&'static [u8], bool)> {
    let shell = data.strip_prefix(b"#!").and_then(|s| s.split(|&b| b == b'\n').next());
    let mut markup = data;
    while !markup.is_empty() {
        let (cp, len) = crate::num::next_utf8_recovery(markup);
        if cp != 0xfeff && !char::from_u32(cp).is_some_and(char::is_whitespace) { break; }
        markup = markup.get(len..)?;
    }
    // MPEG layer bits distinguish layer III from I/II. AAC also requires bit 4.
    let layer = match data {
        [0xff, byte @ 0xe0..=0xff, ..] => byte & 6,
        _ => 0,
    };
    let mut fields = TYPES.split(|&b| b == b'|');
    while let Some(key) = fields.next() {
        let description = fields.next()?;
        let media = fields.next()?;
        let found = match key {
            [b'.', ..] => path.get(path.len().saturating_sub(key.len())..).is_some_and(|s| s.eq_ignore_ascii_case(key)),
            b"<html" => markup.get(..key.len()).is_some_and(|s| s.eq_ignore_ascii_case(key)),
            [b'<', ..] => markup.starts_with(key),
            [b'@', kind @ ..] => data.starts_with(b"RIFF") && data.get(8..).is_some_and(|s| s.starts_with(kind)),
            b"ustar" => data.get(257..262) == Some(key) && matches!(data.get(262), None | Some(0 | b' ')),
            [0xfd, ..] => data.starts_with(key) && matches!(data.get(5), None | Some(0)),
            [0x89, ..] => data.starts_with(key) && matches!(data.get(12..16), Some(b"IHDR" | b"IDAT")),
            [0xfe] => matches!(data, [0xfe, 0xed, 0xfa, 0xce | 0xcf, ..] | [0xce | 0xcf, 0xfa, 0xed, 0xfe, ..]),
            b"PK" => matches!(data, [b'P', b'K', 3 | 5 | 7, 4 | 6 | 8, ..]),
            b"AAC" => matches!(data, [0xff, 0xf0 | 0xf1 | 0xf8 | 0xf9, ..]),
            b"MPEG" => layer >= 4,
            b"ID3" => layer == 2 || (data.starts_with(key) && matches!(data.get(6..10),
                Some([a, b, c, d]) if a | b | c | (d & 0x7f) != 0)),
            b"#!" => shell.is_some(),
            // Search the whole first line in family order, including env arguments.
            [b'#', name @ ..] => shell.is_some_and(|line| {
                let has = |s| support::fields::find_subslice(line, s).is_some();
                has(name) || (name == b"node" && (has(b"bun") || has(b"deno")))
            }),
            _ => data.starts_with(key),
        };
        if found {
            let lines = !mime && key.starts_with(b".") && media.starts_with(b"text/");
            return Some((if mime { media } else { description }, lines));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{identify, TYPES};

    #[test]
    fn paired_fields() -> Result<(), &'static str> {
        let mut fields = TYPES.split(|&b| b == b'|');
        while let Some(key) = fields.next() {
            let label = fields.next().ok_or("missing description")?;
            let media = fields.next().ok_or("missing MIME type")?;
            if key.is_empty() || label.is_empty() || !media.contains(&b'/') {
                return Err("incomplete file record");
            }
        }
        Ok(())
    }

    #[test]
    fn signatures_precede_extensions() -> Result<(), &'static str> {
        for (bytes, expected) in [
            (b"\x1f\x8b".as_slice(), b"application/json".as_slice()),
            (b"\x1f\x8b\x08", b"application/gzip"),
            (b"#!/usr/bin/env node\n", b"text/javascript"),
            (b"#!/bin/env\nnode", b"text/plain"),
            (b"<html>", b"text/html"),
            (b"<?xml version=\"1.0\"?>", b"application/xml"),
        ] {
            if identify(bytes, b"a.json", true) != Some((expected, false)) {
                return Err("unexpected MIME type");
            }
        }
        Ok(())
    }
}
