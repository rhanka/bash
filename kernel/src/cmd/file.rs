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
    scan: Scan,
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
        scan: Scan::default(),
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
                    self.scan.push(data);
                    if !eof { continue; }
                    let found = identify(&self.scan, path, self.mime);
                    if self.scan.has_cr && !self.mime && !matches!(found, Some((_, false))) {
                        suffix = if self.scan.crlf { b", with CRLF line terminators" } else { b", with CR line terminators" };
                    }
                    if self.scan.empty {
                        if self.mime { b"inode/x-empty" } else { b"empty" }
                    } else if let Some((kind, _)) = found {
                        kind
                    } else if self.mime {
                        if self.scan.unicode { b"text/plain; charset=utf-8" } else { b"text/plain" }
                    } else {
                        if self.scan.unicode { b"UTF-8 Unicode text" } else { b"ASCII text" }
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
            self.scan = Scan::default();
            self.index += 1;
        }
        match support::flush_chunks(ctx, &self.out, &mut self.written)? {
            CmdPoll::Done(_) => Ok(CmdPoll::Done(i32::from(self.failed))),
            poll => Ok(poll),
        }
    }
}

// Triples in priority order. A single byte string avoids pointers and lengths
// for each field. The first byte selects a special check or a literal prefix.
// @ and & select RIFF and Ogg subtypes, ? and ^ select container and offset
// checks. = escapes a literal, * requires no BOM, # ranks scripts, . marks suffixes.
const TYPES: &[u8] = b"\
BM|PC bitmap|image/bmp|\
BZh|bzip2 compressed data|application/x-bzip2|\
\x7fELF|ELF executable|application/x-elf|\
GIF|GIF image data|image/gif|\
\x1f\x8b\x08|gzip compressed data|application/gzip|\
OTTO\0|OpenType Font|font/otf|\
ttcf|collection font|font/collection|\
wOFF|Web Open Font Format|font/woff|\
wOF2|Web Open Font Format 2|font/woff2|\
\xff\xd8\xff\xf7|JLS image data|image/jls|\
\xff\x4f\xff\x51|J2C image data|image/j2c|\
II\xbc|VND.MS PHOTO image data|image/vnd.ms-photo|\
8BPS|Adobe Photoshop Document|image/vnd.adobe.photoshop|\
icns|Mac OS X icon|image/icns|\
BPG\xfb|BPG image data|image/bpg|\
FLIF|FLIF image data|image/flif|\
gimp xcf |X XCF image data|image/x-xcf|\
FUJIFILMCCD-RAW|X FUJIFILM RAF image data|image/x-fujifilm-raf|\
\x06\x06\xed\xf5\xd8\x1d\x46\xe5\xbd\x31\xef\xe7\xfe\x74\xb7\x1d|Adobe InDesign|application/x-indesign|\
\x1f|Z data|application/x-compress|\
\x28\xb5\x2f\xfd|Zstandard compressed data|application/zstd|\
\x04\x22\x4d\x18|LZ4 data|application/x-lz4|\
LZIP|lzip compressed data|application/x-lzip|\
\xed\xab\xee\xdb|RPM package|application/x-rpm|\
MSCF|Microsoft Cabinet archive|application/vnd.ms-cab-compressed|\
\x60\xea|ARJ data|application/x-arj|\
Cr24|CRX data|application/x-google-chrome-extension|\
x\x01|Apple disk image|application/x-apple-diskimage|\
\xd0\xcf\x11\xe0\xa1\xb1\x1a\xe1|CFB data|application/x-cfb|\
ARROW1\0\0|Apache Arrow|application/vnd.apache.arrow.file|\
PAR1|Apache Parquet|application/vnd.apache.parquet|\
Obj\x01|AVRO data|application/avro|\
BLENDER|Blender|application/x-blender|\
solid |Stereolithography CAD|model/stl|\
glTF\x02\0\0\0|GL Transmission Format (binary)|model/gltf-binary|\
NES\x1a|NES data|application/x-nintendo-nes-rom|\
-----BEGIN PGP MESSAGE-----|PGP data|application/pgp-encrypted|\
{\\rtf|RTF data|application/rtf|\
BEGIN:VCALENDAR|iCalendar data|text/calendar|\
BEGIN:VCARD|vCard data|text/vcard|\
WEBVTT|VTT data|text/vtt|\
\xd4\xc3\xb2\xa1|pcap capture file|application/vnd.tcpdump.pcap|\
\xc5\xd0\xd3\xc6|EPS data|application/eps|\
!deb|Debian binary package|application/x-deb|\
!ar|Unix ar archive|application/x-unix-archive|\
\xff\xd8\xff|JPEG image data|image/jpeg|\
%PDF|PDF document|application/pdf|\
\x89|PNG image data|image/png|\
acTL|APNG image data|image/apng|\
\0asm|WebAssembly (wasm) binary module|application/wasm|\
P|Zip archive data|application/zip|\
MZ|PE32 executable|application/x-msdownload|\
7z\xbc\xaf\x27\x1c|7-zip archive data|application/x-7z-compressed|\
fLaC|FLAC audio bitstream data|audio/flac|\
FORM|AIFF audio|audio/aiff|\
\x0b\x77|VND.DOLBY.DD RAW audio|audio/vnd.dolby.dd-raw|\
=#!AMR|AMR audio|audio/amr|\
IMPM|X IT audio|audio/x-it|\
Extended Module:|X XM audio|audio/x-xm|\
MPCK|X MUSEPACK audio|audio/x-musepack|\
DSD |X DSF audio|audio/x-dsf|\
MAC |Monkey's Audio|audio/ape|\
=wvpk|WAVPACK audio|audio/wavpack|\
@QLCM|QCELP audio|audio/qcelp|\
FLV\x01|Flash Video|video/x-flv|\
FWS|Adobe Flash|application/x-shockwave-flash|\
=.RMF|RM data|application/vnd.rn-realmedia|\
\x06\x0e\x2b\x34\x02\x05\x01\x01\x0d\x01\x02\x01\x01\x02|MXF data|application/mxf|\
\x30\x26\xb2\x75\x8e\x66\xcf\x11\xa6\xd9|ASF data|application/vnd.ms-asf|\
&OpusHead|Ogg Opus audio|audio/ogg; codecs=opus|\
&\x01vorbis|Ogg data|audio/ogg|\
&Speex  |OGG audio|audio/ogg|\
&\x7fFLAC|Ogg audio|audio/ogg|\
&\x80theora|Ogg video|video/ogg|\
&|OGX data|application/ogg|\
^w|WebM|video/webm|\
^m|Matroska data|video/matroska|\
^d|DCM data|application/dicom|\
^t|MPEG transport stream|video/mp2t|\
?qt|ISO Media, Apple QuickTime movie|video/quicktime|\
?av|AVIF image|image/avif|\
?ic|HEIC image|image/heic|\
?vc|HEIC image|image/heic-sequence|\
?mi|HEIC image|image/heif|\
?ms|HEIC image|image/heif-sequence|\
?cr|X CANON CR3 image data|image/x-canon-cr3|\
?M4|MPEG-4 audio|audio/x-m4a|\
?MV|MPEG-4 video|video/x-m4v|\
?mp|MP4 audio|audio/mp4|\
?mv|MP4 video|video/mp4|\
?3g|3GPP multimedia|video/3gpp|\
?32|3GPP2 multimedia|video/3gpp2|\
?is|ISO Media, MPEG-4|video/mp4|\
?j2|JP2 image data|image/jp2|\
?jx|JPX image data|image/jpx|\
?jm|JPM image data|image/jpm|\
?mj|MJ2 image data|image/mj2|\
?c2|X CANON CR2 image data|image/x-canon-cr2|\
?ti|TIFF image data|image/tiff|\
?m1|MPEG video|video/MP1S|\
?m2|MPEG video|video/MP2P|\
?mg|MPEG video|video/mpeg|\
A|AAC audio|audio/aac|\
@AVI|RIFF (little-endian) data, AVI|video/vnd.avi|\
@WAVE|RIFF (little-endian) data, WAVE audio|audio/wav|\
@WEBP|WebP image data|image/webp|\
I|Audio file with ID3|audio/mpeg|\
m|MPEG audio|audio/mpeg|\
\xff\x0a|JPEG XL image|image/jxl|\
\xfe|Mach-O binary|application/x-mach-binary|\
\xca|Java class file|application/java-vm|\
MThd|MIDI audio|audio/midi|\
%!|PostScript|application/postscript|\
Rar!\x1a\x07|RAR archive data|application/x-rar-compressed|\
SQLi|SQLite 3.x database|application/x-sqlite3|\
\xfd7zXZ|XZ compressed data|application/x-xz|\
u|POSIX tar archive|application/x-tar|\
*\0\x01\0\0\0|TrueType Font|font/ttf|\
*\0\0\x01\0|MS Windows icon resource|image/x-icon|\
*\0\0\x02\0|X ICON image data|image/x-icon|\
#6|Python script, ASCII text executable|text/x-python|\
#5|JavaScript script, ASCII text executable|text/javascript|\
#4|Bourne-Again shell script, ASCII text executable|text/x-shellscript|\
#3|POSIX shell script, ASCII text executable|text/x-shellscript|\
#2|Ruby script, ASCII text executable|text/x-ruby|\
#1|Perl script, ASCII text executable|text/x-perl|\
#0|script, ASCII text executable|text/plain|\
<html|HTML document|text/html|\
<!DOCTYPE html|HTML document|text/html|\
<?xml|XML document|application/xml|\
.html|HTML document|text/html|\
.htm|HTML document|text/html|\
.xml|XML document|application/xml|\
.svg|SVG image|image/svg+xml|\
.js|JavaScript source|text/javascript|\
.jsx|JavaScript JSX source|text/javascript|\
.mjs|JavaScript module|text/javascript|\
.cjs|CommonJS module|text/javascript|\
.ts|TypeScript source|text/typescript|\
.tsx|TypeScript JSX source|text/typescript|\
.css|CSS stylesheet|text/css|\
.rs|Rust source|text/x-rust|\
.csv|CSV text|text/csv|\
.md|Markdown document|text/markdown|\
.markdown|Markdown document|text/markdown|\
.json|JSON data|application/json|\
.yaml|YAML data|text/yaml|\
.yml|YAML data|text/yaml|\
.sh|Bourne-Again shell script|text/x-shellscript|\
.zsh|Zsh shell script|text/x-shellscript|\
.bash|Bourne-Again shell script|text/x-shellscript";

// Keep at most one read of magic bytes, even after a long ID3 payload.
// Zero padding is significant for short font, icon, XZ and RAR signatures.
struct Scan {
    head: [u8; 512], header_len: usize, skip: usize, bom: bool, empty: bool,
    rank: u8, tail: [u8; 6], first_line: bool,
    markup: [u8; 14], used: usize,
    sample: usize, unicode: bool, cr: bool, has_cr: bool, crlf: bool,
}

impl Default for Scan {
    fn default() -> Self {
        Self {
            head: [0; 512], header_len: 0, skip: 0, bom: false, empty: false,
            rank: 0, tail: [0; 6], first_line: false, markup: [0; 14], used: 0,
            sample: 0, unicode: false, cr: false, has_cr: false, crlf: false,
        }
    }
}

impl Scan {
    fn header(&mut self, mut data: &[u8]) {
        while !data.is_empty() {
            let Some(bytes) = data.get(self.skip..) else {
                self.skip -= data.len();
                return;
            };
            self.skip = 0;
            // Stop at each possible prefix boundary, including across reads.
            let end = match self.header_len { 0..=2 => 3, 3..=9 => 10, _ => self.head.len() };
            let Some(dst) = self.head.get_mut(self.header_len..end) else { break; };
            let n = dst.len().min(bytes.len());
            for (slot, byte) in dst.iter_mut().zip(bytes) { *slot = *byte; }
            self.header_len += n;
            if self.header_len == 3 && self.head.starts_with(b"\xef\xbb\xbf") {
                self.bom = true;
            } else if self.header_len == 10 && self.head.starts_with(b"ID3") {
                let h = &self.head;
                self.skip = ((h[6] as usize) << 21) | ((h[7] as usize) << 14)
                    | ((h[8] as usize) << 7) | (h[9] as usize & 127);
            } else {
                if end == self.head.len() { self.header_len += bytes.len() - n; return; }
                data = bytes.get(n..).unwrap_or_default();
                continue;
            }
            self.header_len = 0;
            self.head[..10].fill(0);
            data = bytes.get(n..).unwrap_or_default();
        }
        self.header_len += data.len();
    }

    fn push(&mut self, mut data: &[u8]) {
        self.header(data);
        if self.sample == 0 {
            self.empty = data.is_empty();
            data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
            if data.starts_with(b"#!") { self.rank = b'0'; self.first_line = true; }
        }
        // Only the high-byte probe is capped. CRLF can straddle any two reads.
        let sample = 8192usize.saturating_sub(self.sample);
        self.unicode |= !data.get(..sample).unwrap_or(data).is_ascii();
        self.sample = self.sample.saturating_add(data.len());
        for &byte in data {
            self.crlf |= self.cr && byte == b'\n';
            self.cr = byte == b'\r';
            self.has_cr |= self.cr;
        }
        // The longest interpreter name spans six bytes. Keep the highest
        // ranked family on the first line, even when a name crosses reads.
        if self.first_line {
            for &byte in data {
                if byte == b'\n' { self.first_line = false; break; }
                let [_, a, b, c, d, e] = self.tail;
                self.tail = [a, b, c, d, e, byte];
                let ends = |word: &[u8]| self.tail.ends_with(word);
                let rank = if ends(b"python") { b'6' }
                    else if ends(b"node") || ends(b"deno") || ends(b"bun") { b'5' }
                    else if ends(b"bash") { b'4' }
                    else if ends(b"sh") { b'3' }
                    else if ends(b"ruby") { b'2' }
                    else if ends(b"perl") { b'1' } else { 0 };
                self.rank = self.rank.max(rank);
            }
        }
        // Retain at most the longest markup prefix after leading JS whitespace.
        for &byte in data {
            let Some(slot) = self.markup.get_mut(self.used) else { break; };
            *slot = byte;
            self.used += 1;
            if self.used <= 3 && self.markup.first() != Some(&b'<') {
                let (cp, n) = crate::num::next_utf8_recovery(&self.markup);
                // A lone high byte is a decoding error, even if its value is U+00A0.
                let space = if n == 1 { matches!(cp, 9..=13 | 32) } else {
                    cp == 0xfeff || (cp != 0x85 && char::from_u32(cp).is_some_and(char::is_whitespace))
                };
                if n == self.used && space { self.used = 0; }
            }
        }
    }
}

// Select the matching ? row for containers that share a signature.
fn container(scan: &Scan, tar: bool) -> Option<&'static [u8; 2]> {
    let d = &scan.head;
    let atom = d.get(4..8)?;
    if atom == b"ftyp" && d[8] & 0x60 != 0 {
        return Some(match d.get(8..12)? {
            b"avif" | b"avis" => b"av",
            b"heic" | b"heix" => b"ic",
            b"hevc" | b"hevx" => b"vc",
            b"mif1" => b"mi", b"msf1" => b"ms",
            b"crx " | b"crx\0" => b"cr",
            b"qt  " | b"qt \0" => b"qt",
            b"M4A " | b"M4A\0" => b"M4",
            b"M4V " | b"M4V\0" | b"M4VH" | b"M4VP" => b"MV",
            [b'F', b'4', b'A' | b'B', 0 | 32] | [b'M', b'4', b'B', 0 | 32] => b"mp",
            [b'F', b'4', b'V' | b'P', 0 | 32] | [b'M', b'4', b'P', 0 | 32] => b"mv",
            [b'3', b'g', b'2', _] => b"32",
            [b'3', b'g', ..] => b"3g",
            _ => b"is",
        });
    }
    if matches!(atom, b"moov" | b"mdat" | b"free" | b"wide") { return Some(b"qt"); }
    if d.starts_with(b"\0\0\0\x0cjP  \r\n\x87\n") {
        return match d.get(20..24)? {
            b"jp2 " => Some(b"j2"), b"jpx " => Some(b"jx"),
            b"jpm " => Some(b"jm"), b"mjp2" => Some(b"mj"), _ => None,
        };
    }
    if !scan.bom && !tar && d.starts_with(b"\0\0\x01") {
        return match d[3] {
            0xba if d[4] & 0xf1 == 0x21 => Some(b"m1"),
            0xba if d[4] & 0xc4 == 0x44 => Some(b"m2"),
            0xba | 0xb3 => Some(b"mg"), _ => None,
        };
    }
    // A classic TIFF starts with a directory offset, then a 16-bit entry
    // count. The detector checks up to 512 entries, 12 bytes apart.
    let offset = match d.get(..4)? {
        b"II+\0" | b"MM\0+" => return Some(b"ti"),
        b"II*\0" => u32::from_le_bytes(atom.try_into().ok()?),
        b"MM\0*" => u32::from_be_bytes(atom.try_into().ok()?),
        _ => return None,
    } as usize;
    if offset >= 8 && d.get(8..10) == Some(b"CR") { return Some(b"c2"); }
    let mut required = offset.checked_add(2)?;
    if let Some(bytes) = d.get(offset..required) {
        let pair = bytes.try_into().ok()?;
        let n = if d[0] == b'I' { u16::from_le_bytes(pair) } else { u16::from_be_bytes(pair) };
        if (1..=512).contains(&n) { required += 12 * (n as usize - 1) + 2; }
    }
    (required <= scan.header_len).then_some(b"ti")
}

// Only a DocType element at an EBML element boundary identifies the format.
fn ebml(data: &[u8]) -> Option<u8> {
    let mut tail = data.strip_prefix(b"\x1a\x45\xdf\xa3")?;
    let width = tail.first()?.leading_zeros() as usize + 1;
    if width > 8 || (width == 1 && tail.first() == Some(&0x80)) { return None; }
    tail = tail.get(width..)?;
    loop {
        let id_len = tail.first()?.leading_zeros() as usize + 1;
        if id_len > 4 { return None; }
        let size = *tail.get(id_len)?;
        if size < 128 { return None; }
        let body = tail.get(id_len + 1..)?;
        let n = (size & 127) as usize;
        if tail.starts_with(b"B\x82") {
            return match body.get(..n)? { b"webm" => Some(b'w'), b"matroska" => Some(b'm'), _ => None };
        }
        tail = body.get(n..)?;
    }
}

#[inline(never)]
fn identify(scan: &Scan, path: &[u8], mime: bool) -> Option<(&'static [u8], bool)> {
    // The oracle compares fixed keys against a zero-padded header.
    let data = &scan.head;
    let offset = if data.get(128..132) == Some(b"DICM") { b'd' }
        else if (data.first() == Some(&71) && data.get(188) == Some(&71))
            || (data.get(4) == Some(&71) && data.get(196) == Some(&71)) { b't' }
        else { ebml(data).unwrap_or_default() };
    let markup = &scan.markup;
    // Distinguish AAC and MPEG layers I/II and III by the frame bits.
    let audio = match data {
        [0xff, byte @ 0xe0..=0xff, ..] if !scan.bom => match byte & 6 {
            0 if *byte >= 0xf0 => b'A',
            2 => b'I',
            4 | 6 => b'm',
            _ => 0,
        },
        _ => 0,
    };
    let tar = data.get(257..262) == Some(b"ustar") && matches!(data[262], 0 | 32);
    let subtype = container(scan, tar);
    let png = data.starts_with(b"\x89PNG\r\n\x1a\n") && data[8] < 128;
    let fat = data.starts_with(b"\xca\xfe\xba\xbe");
    let mut fields = TYPES.split(|&b| b == b'|');
    while let Some(key) = fields.next() {
        let description = fields.next()?;
        let media = fields.next()?;
        let (&tag, rest) = key.split_first()?;
        let found = match tag {
            b'.' => path.get(path.len().saturating_sub(key.len())..).is_some_and(|s| s.eq_ignore_ascii_case(key)),
            b'<' if key == b"<html" => markup.get(..5)?.eq_ignore_ascii_case(key),
            b'<' => markup.starts_with(key),
            b'*' => !scan.bom && data.starts_with(rest),
            b'w' => data.starts_with(key) && matches!(data.get(4..8), Some(b"\0\x01\0\0" | b"OTTO")),
            0x1f if rest.is_empty() => matches!(data, [0x1f, 0x9d | 0xa0, ..]),
            b'M' if key == b"MSCF" => data.starts_with(key) || data.starts_with(b"ISc("),
            0xd4 => data.starts_with(key) || data.starts_with(b"\xa1\xb2\xc3\xd4"),
            0xc5 => data.starts_with(key) || (data.starts_with(b"%!PS-Adobe-") && data.get(14..20) == Some(b" EPSF-")),
            b'!' => scan.header_len >= 21 && data.starts_with(b"!<arch>")
                && (rest == b"ar" || data.get(8..21) == Some(b"debian-binary")),
            b'W' => data.starts_with(key) && matches!(data[6], 0 | 9 | 10 | 13 | 32),
            b'=' => data.starts_with(rest),
            b'^' => rest.first() == Some(&offset),
            b'&' => data.starts_with(b"OggS") && scan.header_len >= 36 && data.get(28..36)?.starts_with(rest),
            b'M' if key == b"MPCK" => data.starts_with(key) || data.starts_with(b"MP+"),
            b'F' if key == b"FWS" => data.starts_with(key) || data.starts_with(b"CWS"),
            0x30 => data.starts_with(key) && (scan.header_len < 55 || data.get(16..24) != Some(&[0; 8])),
            b'?' => subtype.is_some_and(|id| id == rest),
            b'@' => data.starts_with(b"RIFF") && data.get(8..)?.starts_with(rest),
            b'u' => tar && !data.starts_with(b"<?xml "),
            0xff if key == b"\xff\x0a" => data.starts_with(key) || data.starts_with(b"\0\0\0\x0cJXL \r\n\x87\n"),
            0xfd => data.starts_with(key) && data[5] == 0,
            0x89 => png && (data.get(8..16) == Some(b"\0\0\0\rIHDR")
                || matches!(data.get(12..16), Some(b"IDAT" | b"CgBI"))),
            b'a' if key == b"acTL" => png && data.get(12..16) == Some(key),
            0xca => fat && (data[6] != 0 || data[7] > 30),
            0xfe => matches!(data, [0xfe, 0xed, 0xfa, 0xce | 0xcf, ..] | [0xce | 0xcf, 0xfa, 0xed, 0xfe, ..])
                || (fat && matches!(data, [_, _, _, _, 0, 0, 0, 1..=30, ..])),
            b'R' if key.starts_with(b"Rar") => data.starts_with(key) && data[6] <= 1,
            b'P' if rest.is_empty() => matches!(data, [b'P', b'K', 3 | 5 | 7, 4 | 6 | 8, ..]),
            b'A' | b'm' if rest.is_empty() => audio == tag,
            b'I' if rest.is_empty() => audio == tag || scan.skip != 0,
            b'#' => rest.first() == Some(&scan.rank),
            _ => data[0] == tag && data.starts_with(key),
        };
        if found {
            let lines = tag == b'.' && media.starts_with(b"text/");
            return Some((if mime { media } else { description }, lines));
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::{identify, Scan, TYPES};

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
            (b"\xa0<html>", b"application/json"),
            (b"\xc2\xa0<HTML>", b"text/html"),
            (b"ID3abc\x01\0\0", b"application/json"),
            (b"ID3abc\0\0\0\x80", b"application/json"),
            (b"<?xml version=\"1.0\"?>", b"application/xml"),
        ] {
            let mut scan = Scan::default();
            scan.push(bytes);
            if identify(&scan, b"a.json", true) != Some((expected, false)) {
                return Err("unexpected MIME type");
            }
        }
        Ok(())
    }
}
