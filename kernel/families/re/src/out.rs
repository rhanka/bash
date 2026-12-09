//! The bytes a `grep` run prints: the lines, a count, or the file names.

use crate::mem::{Budget, KBytes};

use crate::argv::Output;
use crate::region;

/// The maximum number of bytes one `k.out` call writes; the core copies them into the command's output.
const OUT_CHUNK: usize = 8192;

/// The buffer of one input: what `grep` prints for a file is assembled here, then written once.
pub struct Out {
    buf: KBytes,
    budget: Budget,
}

impl Out {
    pub fn new(b: &Budget) -> Self {
        Self { buf: KBytes::new_in(b), budget: b.clone() }
    }

    pub fn len(&self) -> u64 {
        self.buf.len() as u64
    }

    pub fn is_empty(&self) -> bool {
        self.buf.is_empty()
    }

    pub fn clear(&mut self) {
        self.buf.clear();
    }

    /// Appends `data`.
    pub fn push(&mut self, data: &[u8]) -> Result<(), ()> {
        self.buf.try_extend_from_slice(data).map_err(|_| ())
    }

    /// Appends the decimal text of `n`, without a copy of the whole number in a string.
    pub fn push_num(&mut self, mut n: u64) -> Result<(), ()> {
        let mut digits = [0u8; 20];
        let mut at = digits.len();
        loop {
            at -= 1;
            digits[at] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        self.push(&digits[at..])
    }

    /// One output line: the file name when `file` is set, the line number when `numbered`, the content,
    /// then a newline.
    pub fn line(&mut self, file: Option<&[u8]>, numbered: bool, num: u64, content: &[u8]) -> Result<(), ()> {
        if let Some(name) = file {
            self.push(name)?;
            self.push(b":")?;
        }
        if numbered {
            self.push_num(num)?;
            self.push(b":")?;
        }
        self.push(content)?;
        self.push(b"\n")
    }

    /// Writes the buffer to the command's standard output and empties it. The count of bytes written is
    /// what the core reports, so a partial write stops the command.
    pub fn flush(&mut self) -> Result<(), ()> {
        let mut written = 0usize;
        while written < self.buf.len() {
            let end = (written + OUT_CHUNK).min(self.buf.len());
            let Some(slice) = self.buf.get(written..end) else { return Err(()) };
            let asked = slice.len() as u32;
            let got = region::k_out(1, slice.as_ptr() as u32, asked);
            if got < asked {
                return Err(());
            }
            written = end;
        }
        self.buf.clear();
        Ok(())
    }

    /// The count line of one input.
    pub fn count_line(&mut self, file: Option<&[u8]>, count: u64) -> Result<(), ()> {
        if let Some(name) = file {
            self.push(name)?;
            self.push(b":")?;
        }
        self.push_num(count)?;
        self.push(b"\n")
    }
}

/// The output mode of the run, so the caller decides what to print without re-reading the options.
pub fn prints_lines(output: Output) -> bool {
    matches!(output, Output::Lines)
}

/// True when the run prints the line number in front of every selected line.
pub fn numbers(opts: &crate::argv::Options) -> bool {
    opts.line_number && prints_lines(opts.output)
}

