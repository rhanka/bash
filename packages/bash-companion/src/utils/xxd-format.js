// xxd formatting and reverse-dump helpers (clean-room, zero deps).

export const USAGE = `Usage:
       xxd [options] [infile [outfile]]
    or
       xxd -r [-s [-]offset] [-c cols] [-ps] [infile [outfile]]
Options:
    -c cols        format <cols> octets per line (default 16; -p: 30; -i: 12)
    -g bytes       octets per group in normal output (default 2; 0: none)
    -h             print this summary
    -i             output in C include file style
    -l len         stop after <len> octets
    -n name        set variable name for -i output
    -o off         add <off> to displayed file position
    -p, -ps        output in plain hexdump style
    -r             reverse operation: convert hexdump into binary
    -s [+][-]seek  start at <seek> bytes (or - from end on forward dump)
    -u             use upper case hex letters
    -v             show version
`;

const MAX_REVERSE_BYTES = 64 * 1024 * 1024;
const hexByte = (b, upper) => (upper ? b.toString(16).padStart(2, "0").toUpperCase() : b.toString(16).padStart(2, "0"));
const asciiChar = (b) => (b >= 0x20 && b <= 0x7e ? String.fromCharCode(b) : ".");

export function normalDump(body, base, cols, group, upper) {
  const groups = group > 0 ? Math.ceil(cols / group) : 1;
  const hexWidth = cols * 2 + (groups - 1);
  const lines = [];
  for (let pos = 0; pos < body.length; pos += cols) {
    const slice = body.subarray(pos, Math.min(pos + cols, body.length));
    const step = group > 0 ? group : slice.length;
    const parts = [];
    for (let i = 0; i < slice.length; i += step) {
      let g = "";
      for (let k = i; k < Math.min(i + step, slice.length); k++) g += hexByte(slice[k], upper);
      parts.push(g);
    }
    const lineOff = base + pos;
    const offset = lineOff < 0
      ? BigInt.asUintN(64, BigInt(lineOff)).toString(16).padStart(16, "0")
      : lineOff.toString(16).padStart(8, "0");
    lines.push(`${offset}: ${parts.join(" ").padEnd(hexWidth)}  ${Array.from(slice, asciiChar).join("")}\n`);
  }
  return lines.join("");
}

export function plainDump(body, cols, upper) {
  if (cols === 0) return Array.from(body, (b) => hexByte(b, upper)).join("") + "\n";
  const lines = [];
  for (let pos = 0; pos < body.length; pos += cols) {
    lines.push(Array.from(body.subarray(pos, pos + cols), (b) => hexByte(b, upper)).join("") + "\n");
  }
  return lines.join("");
}

export function cInclude(body, inName, name, upper, cols) {
  const prefix = upper ? "0X" : "0x";
  const wrap = name !== undefined || inName !== "-";
  const varName = (name ?? (inName === "-" ? "" : inName)).replace(/[^A-Za-z0-9_]/g, "_");
  const lines = [];
  if (wrap) lines.push(`unsigned char ${varName}[] = {\n`);
  for (let pos = 0; pos < body.length; pos += cols) {
    const items = Array.from(body.subarray(pos, pos + cols), (b) => `${prefix}${hexByte(b, upper)}`).join(", ");
    lines.push(`  ${items}${pos + cols < body.length ? "," : ""}\n`);
  }
  if (wrap) lines.push("};\n", `unsigned int ${varName}_len = ${body.length};\n`);
  return lines.join("");
}

function parseHexPairs(digits) {
  const vals = [];
  for (let i = 0; i + 1 < digits.length; i += 2) vals.push(parseInt(digits.slice(i, i + 2), 16));
  return vals;
}

function writeAt(buf, pos, values) {
  const end = pos + values.length;
  if (end > MAX_REVERSE_BYTES) return false;
  while (buf.length < end) buf.push(0);
  for (let i = 0; i < values.length; i++) buf[pos + i] = values[i];
  return true;
}

export function decodeDump(text, plain, offset) {
  const outBuf = [];
  if (plain) {
    if (!writeAt(outBuf, Math.max(0, offset), parseHexPairs(text.replace(/[^0-9a-fA-F]/g, "")))) return null;
    return new Uint8Array(outBuf);
  }
  let cursor = Math.max(0, offset);
  for (const line of text.split("\n")) {
    const m = /^([0-9a-fA-F]+): (.*)$/.exec(line);
    if (!m) continue;
    const lineOff = parseInt(m[1], 16) + offset;
    const hex = /^([0-9a-fA-F ]+?) {2,}/.exec(m[2])?.[1] ?? m[2];
    const vals = parseHexPairs(hex.replace(/ /g, ""));
    const target = lineOff >= 0 ? lineOff : cursor;
    if (!writeAt(outBuf, target, vals)) return null;
    cursor = target + vals.length;
  }
  return new Uint8Array(outBuf);
}
