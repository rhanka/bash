//! RFC 1951 dynamic trees. The largest alphabet is the literal/length alphabet.

const MAX: usize = 286;

#[derive(Clone, Copy, Default)]
struct Node {
    weight: u32,
    depth: u16,
    id: u16,
}

impl Node {
    fn precedes(self, other: Self) -> bool {
        (self.weight, self.depth) <= (other.weight, other.depth)
    }
}

/// Fixed scratch, reusable by the caller for all three alphabets. No allocation.
/// Leaves occupy IDs below size. Internal node size + i owns children[i].
pub struct Builder {
    heap: [Node; MAX],
    active: usize,
    children: [[u16; 2]; MAX - 1],
    merges: usize,
    size: usize,
    limit: u8,
}

impl Builder {
    /// Pass a complete frequency slice, including unused symbols. Use limit 7 for
    /// the length alphabet and 15 for literals and distances.
    pub fn new(freq: &[u32], limit: u8) -> Option<Self> {
        if !(2..=MAX).contains(&freq.len()) || !(1..=15).contains(&limit) {
            return None;
        }
        let mut tree = Self {
            heap: [Node::default(); MAX],
            active: 0,
            children: [[0; 2]; MAX - 1],
            merges: 0,
            size: freq.len(),
            limit,
        };
        // Seed in symbol order. For fewer than two leaves add unused symbols
        // to produce a complete one-bit tree even in a match-free block.
        let mut next = 0;
        for (id, &weight) in freq.iter().enumerate() {
            if weight != 0 {
                tree.leaf(id, weight)?;
                next = id + 1;
            }
        }
        while tree.active < 2 {
            if next > 2 || next == freq.len() {
                next = 0;
            }
            tree.leaf(next, 1)?;
            next += 1;
        }
        if tree.active > 1 << limit {
            return None;
        }
        for root in (0..tree.active / 2).rev() {
            tree.sift(root)?;
        }
        Some(tree)
    }

    fn leaf(&mut self, id: usize, weight: u32) -> Option<()> {
        *self.heap.get_mut(self.active)? = Node {
            weight,
            depth: 0,
            id: id as u16,
        };
        self.active += 1;
        Some(())
    }

    // Keep the incumbent on a tie. Equal children prefer the right slot
    // in the symbol-seeded heap, including after the last leaf moves up.
    fn sift(&mut self, mut root: usize) -> Option<()> {
        let heap = self.heap.get_mut(..self.active)?;
        let node = *heap.get(root)?;
        while root * 2 + 1 < heap.len() {
            let mut child = root * 2 + 1;
            let mut best = *heap.get(child)?;
            if let Some(&right) = heap.get(child + 1) {
                if right.precedes(best) {
                    child += 1;
                    best = right;
                }
            }
            if node.precedes(best) {
                break;
            }
            *heap.get_mut(root)? = best;
            root = child;
        }
        *heap.get_mut(root)? = node;
        Some(())
    }

    // Extract the cheapest node, then replace the second cheapest with
    // their parent. Each sift descends at most eight levels.
    fn merge(&mut self) -> Option<()> {
        let left = *self.heap.first()?;
        self.active = self.active.checked_sub(1)?;
        *self.heap.first_mut()? = *self.heap.get(self.active)?;
        self.sift(0)?;
        let right = *self.heap.first()?;
        *self.children.get_mut(self.merges)? = [left.id, right.id];
        *self.heap.first_mut()? = Node {
            weight: left.weight.checked_add(right.weight)?,
            depth: 1 + left.depth.max(right.depth),
            id: (self.size + self.merges) as u16,
        };
        self.merges += 1;
        self.sift(0)
    }

    /// Spend one fuel unit per merge, then one for the bounded table pass.
    /// False yields with untouched output. None indicates an invalid request
    /// or frequency overflow and is terminal. Codes are *not* bit reversed.
    pub fn poll(&mut self, fuel: &mut u64, lengths: &mut [u8], codes: &mut [u16]) -> Option<bool> {
        if lengths.len() != self.size || codes.len() != self.size {
            return None;
        }
        while *fuel != 0 {
            *fuel -= 1;
            if self.active == 1 {
                self.assign(lengths, codes)?;
                return Some(true);
            }
            self.merge()?;
        }
        Some(false)
    }

    fn assign(&self, lengths: &mut [u8], codes: &mut [u16]) -> Option<()> {
        let pairs = self.children.get(..self.merges)?;
        let mut widths = [0u8; 2 * MAX - 1];
        let mut counts = [0u16; 16];
        let mut excess = 0;
        // Parents follow children in merge order. Every internal node at
        // or below the cutoff needs one additional slot at the limit.
        for (index, pair) in pairs.iter().enumerate().rev() {
            let parent = *widths.get(self.size + index)?;
            excess += usize::from(parent == self.limit);
            let bits = (parent + 1).min(self.limit);
            for &child in pair {
                let id = usize::from(child);
                *widths.get_mut(id)? = bits;
                if id < self.size {
                    *counts.get_mut(usize::from(bits))? += 1;
                }
            }
        }
        if excess != 0 {
            let limit = usize::from(self.limit);
            // Split a shorter leaf and retire a capped leaf. This preserves
            // the number of symbols and frees exactly one limit-width slot.
            for _ in 0..excess {
                let at = counts.get(..limit)?.iter().rposition(|&n| n != 0)?;
                *counts.get_mut(at)? -= 1;
                *counts.get_mut(at + 1)? += 2;
                let capped = counts.get_mut(limit)?;
                *capped = capped.checked_sub(1)?;
            }
            // Extraction order is nondecreasing in weight. Give the least
            // frequent leaves the longest widths in the corrected histogram.
            let mut remaining = counts;
            let mut bits = limit;
            for &child in pairs.iter().flatten() {
                if usize::from(child) < self.size {
                    while *remaining.get(bits)? == 0 {
                        bits = bits.checked_sub(1)?;
                    }
                    *remaining.get_mut(bits)? -= 1;
                    *widths.get_mut(usize::from(child))? = bits as u8;
                }
            }
        }
        // Replace counts with the first canonical code for each width.
        let mut first = 0;
        for count in counts.iter_mut().skip(1) {
            let next = (first + *count) << 1;
            *count = first;
            first = next;
        }
        lengths.copy_from_slice(widths.get(..self.size)?);
        for (&bits, code) in lengths.iter().zip(codes) {
            let next = counts.get_mut(usize::from(bits))?;
            *code = *next;
            *next += u16::from(bits != 0);
        }
        Some(())
    }
}

/// One code-length alphabet symbol followed by its low-bit-first extra field.
#[derive(Clone, Copy, PartialEq)]
pub struct Run {
    pub symbol: u8,
    pub extra: u8,
    pub bits: u8,
}

/// Iterate the trimmed literal and distance alphabets separately. Restart the
/// iterator after building the histogram to emit the same symbols without a buffer.
#[derive(Clone)]
pub struct Runs<'a> {
    rest: &'a [u8],
    previous: Option<u8>,
}

impl<'a> Runs<'a> {
    pub fn new(lengths: &'a [u8]) -> Option<Self> {
        if lengths.len() > MAX || lengths.iter().any(|&bits| bits > 15) {
            return None;
        }
        Some(Self {
            rest: lengths,
            previous: None,
        })
    }
}

impl Iterator for Runs<'_> {
    type Item = Run;

    fn next(&mut self) -> Option<Run> {
        let &value = self.rest.first()?;
        let cap = if value == 0 {
            138
        } else if self.previous == Some(value) {
            6
        } else {
            1
        };
        let count = self
            .rest
            .iter()
            .take(cap)
            .take_while(|&&v| v == value)
            .count();
        let (symbol, extra, bits, used) = match (value, count) {
            (0, 11..) => (18, count - 11, 7, count),
            (0, 3..) => (17, count - 3, 3, count),
            (_, 3..) => (16, count - 3, 2, count),
            _ => (value, 0, 0, 1),
        };
        self.previous = Some(value);
        self.rest = self.rest.get(used..)?;
        Some(Run {
            symbol,
            extra: extra as u8,
            bits,
        })
    }
}

/// RFC 1951 §3.2.7. Emit HCLEN = returned length - 4, then each width on three bits.
pub fn permutation(lengths: &[u8; 19], wire: &mut [u8; 19]) -> Option<usize> {
    let order = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut used = 4;
    for (index, symbol) in order.into_iter().enumerate() {
        let bits = *lengths.get(symbol)?;
        if bits > 7 {
            return None;
        }
        if bits != 0 {
            used = index + 1;
        }
        *wire.get_mut(index)? = bits;
    }
    Some(used.max(4))
}
