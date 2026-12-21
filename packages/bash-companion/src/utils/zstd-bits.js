// RFC 8878 reverse bitstream reader (section 4.2.2). Pure JS, browser-safe.

export const highestBit = (x) => 31 - Math.clz32(x);

/**
 * Reads bits backward from MSB just below the trailing sentinel bit down to `start`.
 */
export class ReverseBitReader {
  constructor(src, start, end) {
    if (end <= start) throw new Error("empty bitstream");
    const last = src[end - 1];
    if (last === 0) throw new Error("missing bitstream sentinel bit");
    const sentinel = highestBit(last);
    this.src = src;
    this.start = start;
    this.pos = end - 2;
    this.bits = sentinel > 0 ? last & ((1 << sentinel) - 1) : 0;
    this.avail = sentinel;
    this.overread = 0;
  }

  refill() {
    while (this.avail <= 24 && this.pos >= this.start) {
      this.bits = ((this.bits << 8) | this.src[this.pos--]) >>> 0;
      this.avail += 8;
    }
  }

  /** Reads `n` bits (0 <= n <= 24). Zero-pads past stream start and records overread. */
  readBits(n) {
    if (n === 0) return 0;
    this.refill();
    if (this.avail >= n) {
      this.avail -= n;
      return (this.bits >>> this.avail) & ((1 << n) - 1);
    }
    const have = this.avail;
    const miss = n - have;
    const val = have > 0 ? ((this.bits & ((1 << have) - 1)) << miss) >>> 0 : 0;
    this.avail = 0;
    this.overread += miss;
    return val;
  }

  /** Peeks top `n` bits (0 <= n <= 24) without consuming. */
  peekBits(n) {
    if (n === 0) return 0;
    this.refill();
    if (this.avail >= n) return (this.bits >>> (this.avail - n)) & ((1 << n) - 1);
    return this.avail > 0 ? ((this.bits & ((1 << this.avail) - 1)) << (n - this.avail)) >>> 0 : 0;
  }

  /** Consumes `n` bits (0 <= n <= 24). */
  consume(n) {
    if (n === 0) return;
    if (this.avail >= n) { this.avail -= n; return; }
    this.overread += n - this.avail;
    this.avail = 0;
  }

  atEnd() {
    return this.pos < this.start && this.avail === 0;
  }

  bitsLeft() {
    return Math.max(0, this.pos - this.start + 1) * 8 + this.avail - this.overread;
  }
}
