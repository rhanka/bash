import { readCoreSections } from "../wasm-sections.mjs";

const utf8 = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });
const referenceTypes = [0x70, 0x6f];
const valueTypes = [0x7f, 0x7e, 0x7d, 0x7c, ...referenceTypes];
const blockTypes = [0x40, ...valueTypes];
// data_count precedes code and data in the binary.
const sectionOrder = [1, 2, 3, 4, 5, 6, 7, 8, 9, 12, 10, 11];
const memoryAlignments = [
  2, 3, 2, 3, 0, 0, 1, 1, 0, 0, 1, 1, 2, 2, 2, 3, 2, 3, 0, 1, 0, 1, 2,
];

class Reader {
  constructor(bytes, pos, end) {
    this.bytes = bytes;
    this.pos = pos;
    this.end = end;
  }

  fail(message, offset = this.pos) {
    throw new Error(`${message} at wasm offset ${offset}`);
  }

  take(size) {
    const start = this.pos;
    if (size > this.end - start) this.fail("truncated wasm field");
    this.pos += size;
    return this.bytes.subarray(start, this.pos);
  }

  byte() {
    if (this.pos === this.end) this.fail("truncated wasm field");
    return this.bytes[this.pos++];
  }

  leb(bits = 32, signed = false) {
    const start = this.pos;
    let value = 0;
    for (let shift = 0; shift < bits; shift += 7) {
      const byte = this.byte();
      const payload = byte & 0x7f;
      const width = Math.min(7, bits - shift);
      const mask = (1 << width) - 1;
      const negative = signed && (payload & (1 << (width - 1))) !== 0;
      if (width < 7 && (payload & ~mask) !== (negative ? 0x7f & ~mask : 0)) {
        this.fail(`invalid wasm ${signed ? "s" : "u"}${bits}`, start);
      }
      // The i64 immediate only needs width and sign-extension checks.
      if (bits === 64 && byte < 0x80) return 0;
      if (bits !== 64) value += (payload & mask) * 2 ** shift;
      if (byte < 0x80) return negative ? value - 2 ** (shift + width) : value;
    }
    this.fail(`overlong wasm ${signed ? "s" : "u"}${bits}`, start);
  }

  vector(read) {
    const count = this.leb();
    const entries = [];
    for (let index = 0; index < count; index++) entries.push(read());
    return entries;
  }

  name() {
    const bytes = this.take(this.leb());
    try {
      return utf8.decode(bytes);
    } catch {
      this.fail("invalid UTF-8 wasm name");
    }
  }

  index(size, kind) {
    const offset = this.pos;
    const index = this.leb();
    if (index >= size) this.fail(`invalid ${kind} index ${index}`, offset);
    return index;
  }

  oneOf(values, kind) {
    const offset = this.pos;
    const value = this.byte();
    if (!values.includes(value)) this.fail(`unsupported ${kind} 0x${value.toString(16)}`, offset);
    return value;
  }

  finish() {
    if (this.pos !== this.end) this.fail("trailing wasm bytes");
  }
}

function limits(reader, memory) {
  const flags = reader.oneOf([0, 1], "limits flags");
  const min = reader.leb();
  const max = flags ? reader.leb() : undefined;
  if (max < min || (memory && (min > 65536 || max > 65536))) reader.fail("invalid wasm limits");
  return { min, max };
}

function tableType(reader) {
  return { type: reader.oneOf(referenceTypes, "table type"), ...limits(reader, false) };
}

function globalType(reader) {
  return {
    type: reader.oneOf(valueTypes, "global type"),
    mutable: reader.oneOf([0, 1], "global mutability") === 1,
  };
}

function memoryIndex(reader, module) {
  reader.oneOf([0], "memory index encoding");
  if (module.memories.length !== 1) reader.fail("instruction requires a single memory");
}

function heapType(reader) {
  const offset = reader.pos;
  const type = reader.leb(33, true);
  if (type !== -16 && type !== -17) reader.fail(`unsupported heap type ${type}`, offset);
  return type === -16 ? 0x70 : 0x6f;
}

function numericConstant(reader, opcode) {
  if (opcode <= 0x42) reader.leb(opcode === 0x41 ? 32 : 64, true);
  else reader.take(opcode === 0x43 ? 4 : 8);
}

function constExpression(reader, module, resultType) {
  const refs = [];
  const stack = [];
  for (;;) {
    const offset = reader.pos;
    const opcode = reader.byte();
    switch (opcode) {
      case 0x0b:
        if (stack.length !== 1 || stack[0] !== resultType) reader.fail("invalid constant expression result", offset);
        return refs;
      case 0x23: {
        const index = reader.index(module.globals.length, "global");
        const global = module.globals[index];
        if (!global.imported || global.mutable) reader.fail("invalid global.get in constant expression", offset);
        stack.push(global.type);
        break;
      }
      case 0x41: case 0x42: case 0x43: case 0x44:
        numericConstant(reader, opcode);
        stack.push(valueTypes[opcode - 0x41]);
        break;
      // Extended constant integer arithmetic.
      case 0x6a: case 0x6b: case 0x6c: case 0x7c: case 0x7d: case 0x7e: {
        const type = opcode < 0x7c ? 0x7f : 0x7e;
        if (stack.pop() !== type || stack.pop() !== type) reader.fail("invalid constant expression operands", offset);
        stack.push(type);
        break;
      }
      case 0xd0: stack.push(heapType(reader)); break;
      case 0xd2:
        refs.push({ target: reader.index(module.functions.length, "function"), offset });
        stack.push(0x70);
        break;
      default: reader.fail(`unsupported constant opcode 0x${opcode.toString(16)}`, offset);
    }
  }
}

function bulkInstruction(reader, module, offset) {
  const subopcode = reader.leb();
  switch (subopcode) {
    // Saturating conversions have no immediate.
    case 0: case 1: case 2: case 3: case 4: case 5: case 6: case 7: break;
    case 8:
      reader.index(module.dataCount ?? 0, "data segment");
      memoryIndex(reader, module);
      break;
    case 9: reader.index(module.dataCount ?? 0, "data segment"); break;
    case 10: memoryIndex(reader, module); memoryIndex(reader, module); break;
    case 11: memoryIndex(reader, module); break;
    case 12:
      module.tableWrites = true;
      reader.index(module.elements.length, "element segment");
      reader.index(module.tables.length, "table");
      break;
    case 13: reader.index(module.elements.length, "element segment"); break;
    case 14:
      module.tableWrites = true;
      reader.index(module.tables.length, "table");
      reader.index(module.tables.length, "table");
      break;
    case 15: case 17:
      module.tableWrites = true;
      reader.index(module.tables.length, "table");
      break;
    case 16: reader.index(module.tables.length, "table"); break;
    default: reader.fail(`unsupported opcode 0xfc:${subopcode}`, offset);
  }
}

function blockType(reader, module) {
  const offset = reader.pos;
  if (offset < reader.end && blockTypes.includes(reader.bytes[offset])) {
    reader.byte();
    return;
  }
  const type = reader.leb(33, true);
  if (type < 0 || type >= module.types.length) reader.fail(`invalid block type ${type}`, offset);
}

function codeBody(reader, module, func) {
  let localCount = module.types[func.typeIndex].params.length;
  const declarations = reader.leb();
  for (let i = 0; i < declarations; i++) {
    localCount += reader.leb();
    reader.oneOf(valueTypes, "local type");
    if (localCount > 0xffffffff) reader.fail("too many locals");
  }
  const frames = [0];
  const edges = [];
  while (frames.length) {
    const offset = reader.pos;
    const opcode = reader.byte();
    if (opcode >= 0x45 && opcode <= 0xc4) continue; // Scalar numeric instructions.
    if (opcode >= 0x28 && opcode <= 0x3e) {
      if (module.memories.length !== 1 || reader.leb() > memoryAlignments[opcode - 0x28]) {
        reader.fail("invalid memory instruction alignment or memory", offset);
      }
      reader.leb(); // 32-bit memory offset
      continue;
    }
    switch (opcode) {
      case 0x00: case 0x01: case 0x0f: case 0x1a: case 0x1b: case 0xd1: break;
      case 0x02: case 0x03: case 0x04:
        blockType(reader, module);
        frames.push(opcode);
        break;
      case 0x05:
        if (frames.at(-1) !== 0x04) reader.fail("unexpected else", offset);
        frames[frames.length - 1] = opcode;
        break;
      case 0x0b: frames.pop(); break;
      case 0x0c: case 0x0d: reader.index(frames.length, "label"); break;
      case 0x0e: {
        const labels = reader.leb();
        for (let i = 0; i < labels; i++) reader.index(frames.length, "label");
        reader.index(frames.length, "label"); // default
        break;
      }
      case 0x10: case 0x12: case 0xd2: {
        const target = reader.index(module.functions.length, "function");
        edges.push({ opcode, offset, target });
        break;
      }
      case 0x11: case 0x13: {
        const typeIndex = reader.index(module.types.length, "type");
        const tableIndex = reader.index(module.tables.length, "table");
        if (module.tables[tableIndex].type !== 0x70) reader.fail("indirect call requires funcref table", offset);
        edges.push({ opcode, offset, typeIndex, tableIndex });
        break;
      }
      case 0x1c:
        if (reader.leb() !== 1) reader.fail("typed select requires one result type", offset);
        reader.oneOf(valueTypes, "select type");
        break;
      case 0x20: case 0x21: case 0x22: reader.index(localCount, "local"); break;
      case 0x23: reader.index(module.globals.length, "global"); break;
      case 0x24: {
        const index = reader.index(module.globals.length, "global");
        if (!module.globals[index].mutable) reader.fail("global.set requires mutable global", offset);
        break;
      }
      case 0x26:
        module.tableWrites = true;
        reader.index(module.tables.length, "table");
        break;
      case 0x25: reader.index(module.tables.length, "table"); break;
      case 0x3f: case 0x40: memoryIndex(reader, module); break;
      case 0x41: case 0x42: case 0x43: case 0x44: numericConstant(reader, opcode); break;
      case 0xd0: heapType(reader); break;
      case 0xfc: bulkInstruction(reader, module, offset); break;
      default: reader.fail(`unsupported opcode 0x${opcode.toString(16)}`, offset);
    }
  }
  reader.finish();
  return edges;
}

function readImports(reader, module) {
  return reader.vector(() => {
    const from = reader.name();
    const name = reader.name();
    const kind = reader.oneOf([0, 1, 2, 3], "import kind");
    const entries = [module.functions, module.tables, module.memories, module.globals][kind];
    const index = entries.length;
    let descriptor;
    switch (kind) {
      case 0: descriptor = { typeIndex: reader.index(module.types.length, "type"), edges: [], bodySize: 0 }; break;
      case 1: descriptor = tableType(reader); break;
      case 2: descriptor = limits(reader, true); break;
      case 3: descriptor = globalType(reader); break;
    }
    entries.push({ ...descriptor, imported: true });
    return { from, name, kind, index };
  });
}

function readElement(reader, module) {
  const offset = reader.pos;
  const flags = reader.leb();
  if (flags > 7) reader.fail(`unsupported element flags ${flags}`, offset);
  const active = (flags & 1) === 0;
  const expressions = (flags & 4) !== 0;
  let tableIndex;
  if (active) {
    tableIndex = (flags & 2) ? reader.index(module.tables.length, "table") : 0;
    if (tableIndex >= module.tables.length) reader.fail("active element requires a table", offset);
  }
  if (active) constExpression(reader, module, 0x7f);
  let type = 0x70;
  if (flags & 3) {
    if (expressions) type = reader.oneOf(referenceTypes, "element type");
    else reader.oneOf([0], "element kind");
  }
  if (active && type !== module.tables[tableIndex].type) reader.fail("element type does not match table", offset);
  const refs = expressions
    ? reader.vector(() => constExpression(reader, module, type)).flat()
    : reader.vector(() => {
      const offset = reader.pos;
      return { target: reader.index(module.functions.length, "function"), offset };
    });
  return { tableIndex, refs };
}

function readCode(reader, module) {
  const count = reader.leb();
  if (count !== module.functions.length - module.functionImports) reader.fail("function/code count mismatch");
  for (let i = module.functionImports; i < module.functions.length; i++) {
    const bodySize = reader.leb();
    const start = reader.pos;
    reader.take(bodySize);
    const func = module.functions[i];
    func.bodySize = bodySize;
    func.edges = codeBody(new Reader(reader.bytes, start, reader.pos), module, func);
  }
}

function readData(reader, module) {
  const count = reader.leb();
  for (let i = 0; i < count; i++) {
    const flags = reader.leb();
    if (flags > 2) reader.fail(`unsupported data flags ${flags}`);
    if (flags !== 1) {
      if (flags === 2) memoryIndex(reader, module);
      if (module.memories.length !== 1) reader.fail("active data requires a memory");
      constExpression(reader, module, 0x7f);
    }
    reader.take(reader.leb());
  }
  return count;
}

/**
 * Decode the scalar core, reference types, bulk memory and direct/indirect tail
 * calls. Reject unsupported proposal encodings. This reads instruction syntax,
 * structure and relevant index spaces without running or compiling the module.
 */
export function decodeWasm(bytes) {
  const { sections } = readCoreSections(bytes);
  const module = {
    types: [], imports: [], functions: [], tables: [], memories: [], globals: [],
    exports: [], elements: [], functionImports: 0,
  };
  let previous = -1;
  let dataSegments = 0;
  for (const section of sections) {
    if (section.id === 0) continue;
    const reader = new Reader(bytes, section.payloadOffset, section.end);
    const order = sectionOrder.indexOf(section.id);
    if (order === -1) reader.fail(`unsupported section ${section.id}`, section.offset);
    if (order <= previous) reader.fail(`duplicate or out-of-order section ${section.id}`, section.offset);
    previous = order;
    switch (section.id) {
      case 1:
        module.types = reader.vector(() => {
          reader.oneOf([0x60], "function type form");
          const params = reader.vector(() => reader.oneOf(valueTypes, "parameter type"));
          const results = reader.vector(() => reader.oneOf(valueTypes, "result type"));
          return { params, results, signature: `${params.join(",")}:${results.join(",")}` };
        });
        break;
      case 2:
        module.imports = readImports(reader, module);
        module.functionImports = module.functions.length;
        break;
      case 3: {
        const count = reader.leb();
        for (let i = 0; i < count; i++) {
          module.functions.push({ typeIndex: reader.index(module.types.length, "type"), imported: false });
        }
        break;
      }
      case 4: {
        const count = reader.leb();
        for (let i = 0; i < count; i++) {
          const initialized = reader.pos < reader.end && reader.bytes[reader.pos] === 0x40;
          if (initialized) {
            reader.byte();
            reader.oneOf([0], "table initializer marker");
          }
          const type = tableType(reader);
          module.tables.push({ ...type, refs: initialized ? constExpression(reader, module, type.type) : [] });
        }
        break;
      }
      case 5: {
        const count = reader.leb();
        for (let i = 0; i < count; i++) module.memories.push(limits(reader, true));
        break;
      }
      case 6: {
        const count = reader.leb();
        for (let i = 0; i < count; i++) {
          const type = globalType(reader);
          module.globals.push({ ...type, refs: constExpression(reader, module, type.type) });
        }
        break;
      }
      case 7: {
        const names = new Set();
        module.exports = reader.vector(() => {
          const name = reader.name();
          if (names.has(name)) reader.fail(`duplicate export ${JSON.stringify(name)}`);
          names.add(name);
          const kind = reader.oneOf([0, 1, 2, 3], "export kind");
          const entries = [module.functions, module.tables, module.memories, module.globals][kind];
          return { name, kind, index: reader.index(entries.length, "export") };
        });
        break;
      }
      case 8: {
        module.start = reader.index(module.functions.length, "start function");
        if (module.types[module.functions[module.start].typeIndex].signature !== ":") {
          reader.fail("invalid start function signature");
        }
        break;
      }
      case 9: module.elements = reader.vector(() => readElement(reader, module)); break;
      case 12: module.dataCount = reader.leb(); break;
      case 10: readCode(reader, module); break;
      case 11: dataSegments = readData(reader, module); break;
    }
    reader.finish();
  }
  if (module.memories.length > 1) throw new Error("multiple memories are unsupported");
  if (module.dataCount !== undefined && module.dataCount !== dataSegments) throw new Error("data count mismatch");
  if (module.functions.some((func) => !func.edges)) throw new Error("missing wasm code section");
  return module;
}
