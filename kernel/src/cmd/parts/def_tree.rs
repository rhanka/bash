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
}
