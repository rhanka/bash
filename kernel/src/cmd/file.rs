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
}

fn start(ctx: &mut CmdCtx<'_>, args: KVec<KBytes>) -> Result<CmdPoll, Fail> {
    if support::wants_help(&args) { return support::help(ctx, HELP); }
    ctx.charge_work(args.len() as u64)?;
    let mut paths = KVec::new_in(ctx.live_budget());
    let (mut brief, mut mime, mut follow, mut literal) = (false, false, false, false);
    for arg in &args {
        let w = arg.as_slice();
        if literal || w == b"-" || !w.starts_with(b"-") {
            paths.try_push(crate::util::bytes_in(w, ctx.live_budget())?)?;
            continue;
        }
        match w {
            b"--" => literal = true,
            b"--brief" => brief = true,
            b"--mime" | b"--mime-type" => mime = true,
            b"--dereference" => follow = true,
            [b'-', b'-', ..] => return support::unknown_option(ctx, "file", w),
            [b'-', bundle @ ..] => { let mut rest = bundle; while let Some((&ch, tail)) = rest.split_first() {
                match ch {
                    b'b' => brief = true,
                    b'i' => mime = true,
                    b'L' => follow = true,
                    _ => return support::invalid_bundle_opt(ctx, "file", rest),
                }
                rest = tail; }
            },
            _ => {}
        }
    }
    if paths.is_empty() {
        support::write_stderr_parts(ctx, &[b"Usage: file [-bLi] FILE...\n"])?;
        return Ok(CmdPoll::Done(1));
    }
    finish_frame(ctx, ManuallyDrop::new(Frame {
        paths, index: 0, access: None, remaining: ctx.limits().vals[I_INPUT_BYTES],
        out: KChunks::new_in(ctx.live_budget()), written: 0, failed: false, brief, mime, follow,
    }))
}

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
                match access.poll(ctx, outcome.take())? {
                    VfsPoll::Pending(poll) => return Ok(poll),
                    VfsPoll::Ready(reply) => reply,
                }
            } else {
                if ctx.should_yield() { return Ok(CmdPoll::Yield); }
                ctx.charge_work(1)?;
                if !self.brief {
                    self.out.try_append(path)?;
                    self.out.try_append(b": ")?;
                }
                if !path.is_empty() && !path.contains(&0) {
                    self.access = Some(VfsAccess::stat(ctx, path, self.follow)?);
                    continue;
                }
                Err(Code::NotFound)
            };
            let text: &[u8] = match &reply {
                Ok(VfsReply::Info(s)) if s.kind == Kind::Dir => if self.mime { b"inode/directory" } else { b"directory" },
                Ok(VfsReply::Info(s)) => {
                    self.access = Some(if s.kind == Kind::Symlink {
                        VfsAccess::read_link(ctx, path)?
                    } else {
                        VfsAccess::read_all_metered(ctx, path, self.remaining)?
                    });
                    continue;
                }
                Ok(VfsReply::Path(target)) => if self.mime { b"inode/symlink" } else {
                    self.out.try_append(b"symbolic link to ")?;
                    target
                },
                Ok(VfsReply::Bytes(data)) => {
                    self.remaining = self.remaining.saturating_sub(data.len());
                    if data.is_empty() {
                        if self.mime { b"inode/x-empty" } else { b"empty" }
                    } else {
                        let mut prefix = [0; 512];
                        let n = data.read_at(0, &mut prefix);
                        ctx.charge_work((n as u64).div_ceil(BYTE_CHUNK as u64))?;
                        let head = prefix.get(..n).unwrap_or_default();
                        if let Some(kind) = identify(head, path, self.mime) {
                            kind
                        } else {
                            let unicode = !head.is_ascii();
                            if self.mime {
                                if unicode { b"text/plain; charset=utf-8" } else { b"text/plain" }
                            } else {
                                self.out.try_append(if unicode { b"UTF-8 Unicode text" } else { b"ASCII text" })?;
                                if head.windows(2).any(|w| w == b"\r\n") { b", with CRLF line terminators" } else { b"" }
                            }
                        }
                    }
                }
                Err(Code::TooLarge) => return Err(support::limit(ctx, "file", "aggregate input size",
                    ctx.limits().vals[I_INPUT_BYTES], true, "maxInputBytes")),
                Err(Code::NoSpace) => return Err(support::fs_err::fail_of(Code::NoSpace)),
                Err(code) => {
                    self.failed = true;
                    if self.brief { b"cannot open" } else {
                        self.out.try_append(b"cannot open (")?;
                        self.out.try_append(support::fs_err::reason(*code).as_bytes())?;
                        b")"
                    }
                }
                _ => return Err(Fail::Output),
            };
            ctx.charge_work(((path.len() + text.len() + 1) as u64).div_ceil(BYTE_CHUNK as u64))?;
            self.out.try_append(text)?;
            self.out.try_append(b"\n")?;
            support::check_out_len(ctx, "file", self.out.len())?;
            self.access = None;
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
GIF8|GIF image data|image/gif|\
\x1f\x8b\x08|gzip compressed data|application/gzip|\
\xff\xd8\xff|JPEG image data|image/jpeg|\
%PDF|PDF document|application/pdf|\
\x89PNG\r\n\x1a\n|PNG image data|image/png|\
\0asm|WebAssembly (wasm) binary module|application/wasm|\
PK\x03\x04|Zip archive data|application/zip|\
PK\x05\x06|Zip archive data|application/zip|\
MZ|PE32 executable|application/x-msdownload|\
7z\xbc\xaf\x27\x1c|7-zip archive data|application/x-7z-compressed|\
\xff\xf1|AAC audio|audio/aac|\
@AVI |RIFF (little-endian) data, AVI|video/vnd.avi|\
@WAVE|RIFF (little-endian) data, WAVE audio|audio/wav|\
@WEBP|WebP image data|image/webp|\
ID3|Audio file with ID3|audio/mpeg|\
\xff\xfb|Audio file with ID3|audio/mpeg|\
\xff\x0a|JPEG XL image|image/jxl|\
\xfe\xed\xfa\xcf|Mach-O binary|application/x-mach-binary|\
MThd|MIDI audio|audio/midi|\
%!PS|PostScript|application/postscript|\
Rar!\x1a\x07|RAR archive data|application/x-rar-compressed|\
SQLite format 3\0|SQLite 3.x database|application/x-sqlite3|\
ustar|POSIX tar archive|application/x-tar|\
\xfd7zXZ\0|XZ compressed data|application/x-xz|\
#bash|Bourne-Again shell script, ASCII text executable|text/x-shellscript|\
#sh|POSIX shell script, ASCII text executable|text/x-shellscript|\
#node|JavaScript script, ASCII text executable|text/javascript|\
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

fn interpreter(line: &[u8]) -> &[u8] {
    let mut words = line.split(u8::is_ascii_whitespace).filter(|w| !w.is_empty());
    for word in &mut words {
        let name = super::cmd_basename::compute_basename(word, b"");
        if name != b"env" { return name; }
    }
    b""
}

#[inline(never)]
fn identify(data: &[u8], path: &[u8], mime: bool) -> Option<&'static [u8]> {
    let shell = data.strip_prefix(b"#!").map(interpreter);
    let mut fields = TYPES.split(|&b| b == b'|');
    while let Some(key) = fields.next() {
        let description = fields.next()?;
        let media = fields.next()?;
        let found = match key {
            [b'.', ..] => path.ends_with(key),
            [b'@', kind @ ..] => data.starts_with(b"RIFF") && data.get(8..12) == Some(kind),
            b"ustar" => data.get(257..262) == Some(key),
            [0x89, ..] => data.starts_with(key) && data.get(12..16) == Some(b"IHDR"),
            b"#!" => shell.is_some(),
            [b'#', name @ ..] => shell == Some(name),
            _ => data.starts_with(key),
        };
        if found { return Some(if mime { media } else { description }); }
    }
    None
}
