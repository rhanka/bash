import { sha256 } from "../lib.mjs";
import { readCoreSections, readFunctionNames } from "../wasm-sections.mjs";
import { decodeWasm } from "./decode.mjs";
import { formatGroups } from "./graph.mjs";

const kinds = ["function", "table", "memory", "global"];
const spaces = ["functions", "tables", "memories", "globals"];

function requireProof(condition, witness) {
  if (!condition) throw new Error(witness);
}

function at(name, read) {
  try {
    return read();
  } catch (error) {
    throw new Error(`${name}: ${error.message}`, { cause: error });
  }
}

// Read fields that decodeWasm validates but does not retain. Its section and
// instruction checks run before this pass.
class Fields {
  constructor(bytes, { payloadOffset, end }) {
    this.bytes = bytes;
    this.pos = payloadOffset;
    this.end = end;
  }

  byte() {
    requireProof(this.pos < this.end, `truncated field at wasm offset ${this.pos}`);
    return this.bytes[this.pos++];
  }

  leb(signed = false) {
    let value = 0;
    let width = 0;
    let byte;
    do {
      byte = this.byte();
      value += (byte & 0x7f) * 2 ** width;
      width += 7;
    } while (byte & 0x80);
    return signed && (byte & 0x40) ? value - 2 ** width : value;
  }

  skip(size) {
    requireProof(size <= this.end - this.pos, `truncated field at wasm offset ${this.pos}`);
    this.pos += size;
  }
}

function open(bytes) {
  const { sections } = readCoreSections(bytes);
  return { bytes, sections, ...decodeWasm(bytes) };
}

function validateCore({ bytes }) {
  // Validate stack typing and other core constraints that the graph decoder
  // intentionally does not check. Compilation never instantiates the module.
  new WebAssembly.Module(bytes);
}

function lines(value) {
  requireProof(typeof value === "string" && !/[\r\0]/.test(value), "expected a v132 text map");
  return value === "" ? [] : value.replace(/\n$/, "").split("\n");
}

function row(line, lineNumber) {
  const match = /^(0|[1-9][0-9]*):([^\s]+)$/.exec(line);
  requireProof(match && Number(match[1]) <= 0xffffffff, `invalid map line ${lineNumber}: ${JSON.stringify(line)}`);
  return [Number(match[1]), match[2]];
}

function functionSymbols(value, module) {
  const symbols = new Map();
  const seen = new Set();
  for (const [ordinal, line] of lines(value).entries()) {
    const [index, symbol] = row(line, ordinal + 1);
    requireProof(index < module.functions.length, `symbol ${symbol} has out-of-bounds function index ${index}`);
    requireProof(!symbols.has(index), `duplicate symbol index ${index} (${symbol})`);
    requireProof(!seen.has(symbol), `duplicate function symbol ${symbol} at index ${index}`);
    symbols.set(index, symbol);
    seen.add(symbol);
  }
  requireProof(symbols.size === module.functions.length, "incomplete function symbol map");
  return symbols;
}

function slotKey(table, index) { return `table ${table} slot ${index}`; }

function reservedSlots(text, primary, owners) {
  const tables = new Set();
  const reserved = new Map();
  let table;
  let count = 0;
  for (const [ordinal, line] of lines(text).entries()) {
    if (!line && count > 0) {
      table = undefined;
      continue;
    }
    const header = /^table (0|[1-9][0-9]*)$/.exec(line);
    if (header) {
      requireProof(table === undefined || count > 0, `empty placeholder table ${table}`);
      table = Number(header[1]);
      count = 0;
      requireProof(primary.tables[table]?.type === 0x70 && !primary.tables[table].imported,
        `placeholder table ${table} must be a defined funcref table`);
      requireProof(!tables.has(table), `duplicate placeholder table ${table}`);
      tables.add(table);
      continue;
    }
    requireProof(table !== undefined, `missing placeholder table header at line ${ordinal + 1}`);
    const [index, symbol] = row(line, ordinal + 1);
    const key = slotKey(table, index);
    requireProof(index < primary.tables[table].min, `${key} out of bounds (${symbol})`);
    requireProof(!reserved.has(key), `duplicate placeholder ${key} (${symbol})`);
    requireProof(owners.has(symbol), `${key} names unexplained function ${symbol}`);
    reserved.set(key, { table, index, symbol, owner: owners.get(symbol) });
    count++;
  }
  requireProof(tables.size === 1 && count > 0, "expected one non-empty dispatch placeholder table");
  return reserved;
}

function symbolSignature(module, index) {
  return module.types[module.functions[index].typeIndex].signature;
}

function descriptor(module, { kind, index }) {
  if (kind === 0) return symbolSignature(module, index);
  const { type, min, max, mutable } = module[spaces[kind]][index];
  return JSON.stringify([type, min, max, mutable]);
}

function interfaceRecords(module) {
  const imports = module.imports.map(({ from, name, kind }) =>
    Object.freeze({ module: from, name, kind: kinds[kind] }));
  const exports = module.exports.map(({ name, kind }) => Object.freeze({ name, kind: kinds[kind] }));
  return {
    byteLength: module.bytes.byteLength,
    sha256: sha256(module.bytes),
    imports: Object.freeze(imports),
    exports: Object.freeze(exports),
  };
}

function importKey({ from, name, kind }) {
  return JSON.stringify([from, name, kinds[kind]]);
}

function primaryImports(original, primary) {
  const expected = new Map(original.imports.map((entry) => [importKey(entry), descriptor(original, entry)]));
  for (const entry of primary.imports) {
    const key = importKey(entry);
    requireProof(expected.get(key) === descriptor(primary, entry), `unexpected or changed import ${key}`);
    expected.delete(key);
  }
  requireProof(expected.size === 0, `missing primary imports ${[...expected.keys()].join(", ")}`);
}

function primaryExports(original, inputSymbols, primary, symbols, owners) {
  const exported = new Map(primary.exports.map((entry) => [entry.name, entry]));
  const matchesFunction = (before, after) => {
    const label = inputSymbols.get(before);
    if (before >= original.functionImports) {
      return symbols.get(after) === (owners.has(label) ? `trampoline_${label}` : label);
    }
    const input = original.imports.find(({ kind, index }) => kind === 0 && index === before);
    const output = primary.imports.find(({ kind, index }) => kind === 0 && index === after);
    return output && importKey(input) === importKey(output);
  };
  for (const input of original.exports) {
    const output = exported.get(input.name);
    requireProof(output?.kind === input.kind, `missing or changed export ${input.name}`);
    if (input.kind === 1) {
      const before = original.tables[input.index];
      const after = primary.tables[output.index];
      requireProof(before.type === after.type && before.min <= after.min, `changed table export ${input.name}`);
    } else {
      requireProof(descriptor(original, input) === descriptor(primary, output), `changed export type ${input.name}`);
    }
    if (input.kind === 0) {
      requireProof(matchesFunction(input.index, output.index), `changed export target ${input.name}`);
    }
  }
  if (original.start !== undefined || primary.start !== undefined) {
    requireProof(original.start !== undefined && primary.start !== undefined
      && !owners.has(inputSymbols.get(original.start)) && matchesFunction(original.start, primary.start),
    `changed primary start function from ${original.start} to ${primary.start}`);
  }
}

function secondaryImports(primary, mainSymbols, module, symbols, allowlist, dispatchTable) {
  const allowed = new Set(allowlist.map(({ name, kind }) => JSON.stringify(["primary", name, kind])));
  const exports = new Map(primary.exports.map((entry) => [entry.name, entry]));
  // v132 can import the original indirect-call table alongside the dispatch table.
  const tableMap = new Map();
  for (const entry of module.imports) {
    const key = importKey(entry);
    requireProof(entry.from === "primary" && allowed.delete(key), `unexpected or duplicate import ${key}`);
    const provider = exports.get(entry.name);
    requireProof(provider?.kind === entry.kind && descriptor(primary, provider) === descriptor(module, entry),
      `import ${key} does not match the primary export type or limits`);
    if (entry.kind === 0) {
      const expected = mainSymbols.get(provider.index);
      requireProof(symbols.get(entry.index) === expected,
        `import ${key} has symbol ${symbols.get(entry.index)}, expected ${expected}`);
    }
    if (entry.kind === 1) tableMap.set(entry.index, provider.index);
  }
  requireProof(module.memories.length <= 1 && module.memories.every(({ imported }) => imported),
    "secondary defines an extra memory");
  const localTables = module.tables.filter(({ imported }) => !imported).length;
  const providers = new Set(tableMap.values());
  if (localTables !== 0 || tableMap.size !== module.tables.length
    || providers.size !== tableMap.size || !providers.has(dispatchTable)) {
    const tableImports = module.imports.filter(({ kind }) => kind === 1).map(({ from, name, index }) =>
      ({ from, name, index, primaryTable: tableMap.get(index) }));
    throw new Error(`expected one imported dispatch table and no local or aliased tables: ${JSON.stringify({
      tables: module.tables.length, importedTables: tableMap.size, localTables, dispatchTable, tableImports,
    })}`);
  }
  const localGlobal = module.globals.findIndex(({ imported }) => !imported);
  requireProof(localGlobal === -1, `secondary defines global ${localGlobal}`);
  return tableMap;
}

function elementSlots(module, secondary, tableMap, visit) {
  const section = module.sections.find(({ id }) => id === 9);
  if (!section) return;
  const reader = new Fields(module.bytes, section);
  const count = reader.leb();
  for (let segment = 0; segment < count; segment++) {
    const offset = reader.pos;
    const flags = reader.leb();
    const active = (flags & 1) === 0;
    const expressions = (flags & 4) !== 0;
    const { tableIndex, refs } = module.elements[segment];
    const context = `element segment ${segment} at wasm offset ${offset}`;
    let start;
    if (active) {
      if (flags & 2) reader.leb();
      requireProof(reader.byte() === 0x41, `${context}: non-constant table offset`);
      start = reader.leb(true) >>> 0;
      requireProof(reader.byte() === 0x0b, `${context}: non-constant table offset`);
    }
    if (flags & 3) reader.byte(); // element kind or reference type
    const size = reader.leb();
    if (active) {
      const table = module.tables[tableIndex];
      requireProof(!table.imported || secondary, `${context}: primary initializes imported table ${tableIndex}`);
      requireProof(start + size <= table.min,
        `${context}: ${slotKey(tableMap(tableIndex), start)} range of ${size} out of bounds (minimum ${table.min})`);
      requireProof(!secondary || size > 0, `${context}: empty active patch`);
    } else {
      requireProof(!secondary || (flags & 3) === 3, `${context}: passive secondary element segment`);
    }
    let ref = 0;
    for (let i = 0; i < size; i++) {
      const entryOffset = reader.pos;
      let target;
      if (!expressions) {
        target = reader.leb();
      } else {
        const opcode = reader.byte();
        requireProof(opcode === 0xd0 || opcode === 0xd2,
          `${context}: unsupported element initializer at wasm offset ${entryOffset}`);
        if (opcode === 0xd2) target = reader.leb();
        else reader.leb(true);
        requireProof(reader.byte() === 0x0b, `${context}: non-literal element initializer at ${entryOffset}`);
      }
      if (target !== undefined) {
        requireProof(refs[ref++]?.target === target, `${context}: inconsistent decoded function at ${entryOffset}`);
      }
      if (active) visit(tableMap(tableIndex), start + i, target, entryOffset);
    }
    requireProof(ref === refs.length, `${context}: inconsistent decoded element references`);
  }
}

function checkData(module, secondary) {
  const section = module.sections.find(({ id }) => id === 11);
  if (!section) return;
  const reader = new Fields(module.bytes, section);
  const count = reader.leb();
  for (let i = 0; i < count; i++) {
    const offset = reader.pos;
    const flags = reader.leb();
    if (flags !== 1) {
      requireProof(!secondary, `active secondary data segment ${i} at wasm offset ${offset}`);
      if (flags === 2) reader.leb(); // memory index
      readConstant(reader, `data segment ${i}`);
    }
    reader.skip(reader.leb());
  }
}

function readConstant(reader, context) {
  const offset = reader.pos;
  switch (reader.byte()) {
    case 0x23: case 0x41: case 0x42: case 0xd0: case 0xd2: reader.leb(); break;
    case 0x43: reader.skip(4); break;
    case 0x44: reader.skip(8); break;
    default: throw new Error(`${context}: unsupported initializer at wasm offset ${offset}`);
  }
  requireProof(reader.byte() === 0x0b, `${context}: extended initializer at wasm offset ${offset}`);
}

function checkGlobals(module) {
  const section = module.sections.find(({ id }) => id === 6);
  if (!section) return;
  const reader = new Fields(module.bytes, section);
  const count = reader.leb();
  for (let index = 0; index < count; index++) {
    reader.skip(2); // scalar value type and mutability
    readConstant(reader, `global ${module.globals.length - count + index}`);
  }
}

function instruction(reader, opcode, context) {
  switch (opcode) {
    case 0x02: case 0x03: case 0x04: {
      const type = reader.byte();
      requireProof([0x40, 0x7f, 0x7e, 0x7d, 0x7c, 0x70, 0x6f].includes(type),
        `${context}: block type index requires multi-value`);
      break;
    }
    case 0x41: case 0x42: case 0xd0:
      return reader.leb(true);
    case 0x0c: case 0x0d: case 0x10:
    case 0x20: case 0x21: case 0x22: case 0x23: case 0x24: case 0x25:
    case 0x3f: case 0x40: case 0xd2:
      return reader.leb();
    case 0x0e: {
      const count = reader.leb();
      for (let i = 0; i <= count; i++) reader.leb();
      break;
    }
    case 0x11: return [reader.leb(), reader.leb()];
    case 0x1c: reader.skip(reader.leb()); break;
    case 0x43: reader.skip(4); break;
    case 0x44: reader.skip(8); break;
    case 0x26: throw new Error(`${context}: table.set for table ${reader.leb()}`);
    case 0xfc: {
      const subopcode = reader.leb();
      const mutations = { 12: "table.init", 14: "table.copy", 15: "table.grow", 17: "table.fill" };
      if (Object.hasOwn(mutations, subopcode)) {
        if (subopcode === 12) reader.leb(); // element index precedes the table index
        throw new Error(`${context}: ${mutations[subopcode]} for table ${reader.leb()}`);
      }
      if (subopcode === 8 || subopcode === 10) reader.leb();
      if (subopcode >= 8) reader.leb();
      requireProof(subopcode <= 11 || subopcode === 13 || subopcode === 16, `${context}: unsupported bulk opcode`);
      break;
    }
    case 0x00: case 0x01: case 0x05: case 0x0b: case 0x0f:
    case 0x1a: case 0x1b: case 0xd1: break;
    default:
      if (opcode >= 0x28 && opcode <= 0x3e) {
        reader.leb(); // alignment
        reader.leb(); // memory offset
      } else {
        requireProof(opcode >= 0x45 && opcode <= 0xc4, `${context}: unsupported pilot opcode 0x${opcode.toString(16)}`);
      }
  }
  return undefined;
}

function inspectCode(module, symbols, trampolineTargets, checkCall) {
  const multiValue = module.types.findIndex(({ results }) => results.length > 1);
  requireProof(multiValue === -1, `type ${multiValue} requires multi-value`);
  const section = module.sections.find(({ id }) => id === 10);
  if (!section) return;
  const reader = new Fields(module.bytes, section);
  const count = reader.leb();
  for (let ordinal = 0; ordinal < count; ordinal++) {
    const size = reader.leb();
    const end = reader.pos + size;
    const index = module.functionImports + ordinal;
    const symbol = symbols.get(index);
    const trampoline = trampolineTargets.get(symbol);
    const locals = reader.leb();
    for (let i = 0; i < locals; i++) {
      reader.leb(); // local count
      reader.byte(); // scalar value type
    }
    const body = trampoline ? [] : undefined;
    let previous;
    while (reader.pos < end) {
      const offset = reader.pos;
      const opcode = reader.byte();
      const context = `function ${symbol} (${index}) at wasm offset ${offset}`;
      const immediate = instruction(reader, opcode, context);
      const current = { opcode, immediate };
      body?.push(current);
      if (opcode === 0x11 && previous?.opcode === 0x41) {
        const [type, table] = immediate;
        checkCall(table, previous.immediate >>> 0, module.types[type].signature, context);
      }
      previous = current;
    }
    if (!trampoline) continue;
    const params = module.types[module.functions[index].typeIndex].params.length;
    requireProof(locals === 0 && body.length === params + 3
      && body.slice(0, params).every(({ opcode, immediate }, i) => opcode === 0x20 && immediate === i)
      && body[params].opcode === 0x41 && body[params + 1].opcode === 0x11 && body[params + 2].opcode === 0x0b,
    `invalid generated trampoline ${symbol} at wasm offset ${end - size}`);
    const [, table] = body[params + 1].immediate;
    const slot = body[params].immediate >>> 0;
    requireProof(trampoline.has(slotKey(table, slot)),
      `trampoline ${symbol} has wrong target at ${slotKey(table, slot)}`);
  }
}

function ranges(slots) {
  const result = [];
  for (const { table, index } of slots.sort((a, b) => a.table - b.table || a.index - b.index)) {
    const last = result.at(-1);
    if (last?.table === table && last.start + last.count === index) last.count++;
    else result.push({ table, start: index, count: 1 });
  }
  return Object.freeze(result.map(Object.freeze));
}

/** Prove the v132 cut against the labeled control and a trusted per-family import allowlist. */
export function auditSplit({ namedWasm, groups, primary, secondaries, placeholders, allowedImports }) {
  const requested = formatGroups(groups).trimEnd().split("\n\n").map((group) => group.split("\n"));
  const owners = new Map(requested.flatMap(([name, ...labels]) => labels.map((label) => [label, name])));
  const original = at("named control", () => open(namedWasm));
  const inputSymbols = at("named control", () => readFunctionNames(namedWasm, original.sections));
  const originals = new Map();
  for (let i = original.functionImports; i < original.functions.length; i++) {
    const symbol = inputSymbols.get(i);
    requireProof(/^f(?:0|[1-9][0-9]*)$/.test(symbol ?? "") && !originals.has(symbol),
      `named control: invalid or duplicate short label for function ${i}: ${symbol}`);
    originals.set(symbol, symbolSignature(original, i));
  }
  for (const [symbol, owner] of owners) {
    requireProof(originals.has(symbol), `${owner}: unknown requested function ${symbol}`);
  }
  validateCore(original);

  const provided = new Map();
  for (const asset of secondaries) {
    requireProof(requested.some(([name]) => name === asset.name), `unknown output group ${asset.name}`);
    requireProof(!provided.has(asset.name), `duplicate output group ${asset.name}`);
    provided.set(asset.name, asset);
  }
  const main = at("primary", () => open(primary.bytes));
  const mainSymbols = at("primary", () => functionSymbols(primary.symbols, main));
  at("primary", () => {
    primaryImports(original, main);
    primaryExports(original, inputSymbols, main, mainSymbols, owners);
  });
  const reserved = at("primary placeholders", () => reservedSlots(placeholders, main, owners));
  const dispatchTable = reserved.values().next().value.table;
  const initial = new Map();
  at("primary", () => {
    requireProof(main.memories.length === 1, "expected a single linear memory");
    checkData(main, false);
    checkGlobals(main);
    elementSlots(main, false, (table) => table, (table, index, target) => {
      const key = slotKey(table, index);
      if (reserved.has(key)) initial.set(key, target);
    });
    // A v132 profile table has the default null initializer. A table section
    // using the explicit initializer encoding is outside the scalar profile.
    rejectExplicitTableInitializers(main);
    for (const [key, { symbol }] of reserved) {
      requireProof(initial.get(key) === undefined,
        `${key} for ${symbol} is non-null (function ${mainSymbols.get(initial.get(key))})`);
    }
  });

  const seen = new Set();
  const trampolines = new Map();
  const slotsBySymbol = new Map();
  for (const [key, { symbol }] of reserved) {
    if (!slotsBySymbol.has(symbol)) slotsBySymbol.set(symbol, new Set());
    slotsBySymbol.get(symbol).add(key);
  }
  for (let index = main.functionImports; index < main.functions.length; index++) {
    const symbol = mainSymbols.get(index);
    if (originals.has(symbol)) {
      requireProof(!owners.has(symbol), `primary: skipped ${owners.get(symbol)} function ${symbol}`);
      requireProof(symbolSignature(main, index) === originals.get(symbol), `primary: type mismatch for ${symbol}`);
      seen.add(symbol);
    } else {
      const target = /^trampoline_(f(?:0|[1-9][0-9]*))$/.exec(symbol)?.[1];
      requireProof(slotsBySymbol.has(target) && symbolSignature(main, index) === originals.get(target),
        `primary: unexplained function ${symbol} at index ${index}`);
      trampolines.set(symbol, slotsBySymbol.get(target));
    }
  }
  const callCheck = (table, slot, signature, context) => {
    const key = slotKey(table, slot);
    const patch = reserved.get(key);
    requireProof(!patch || originals.get(patch.symbol) === signature,
      `${context}: indirect call type mismatch at ${key} for ${patch?.symbol}`);
  };
  at("primary", () => {
    inspectCode(main, mainSymbols, trampolines, callCheck);
    validateCore(main);
  });

  const filled = new Map();
  const audited = requested.map(([name, ...labels]) => at(name, () => {
    const asset = provided.get(name);
    requireProof(asset, "skipped output group");
    requireProof(allowedImports && Object.hasOwn(allowedImports, name) && Array.isArray(allowedImports[name]),
      "missing trusted import allowlist");
    const module = open(asset.bytes);
    requireProof(module.start === undefined, `secondary start function ${module.start}`);
    requireProof(module.exports.length === 0, `unexpected secondary export ${module.exports[0]?.name}`);
    checkData(module, true);
    const symbols = functionSymbols(asset.symbols, module);
    const importedTables = secondaryImports(main, mainSymbols, module, symbols, allowedImports[name], dispatchTable);
    const tableMap = (index) => importedTables.get(index);
    const dispatchImport = module.imports.find(({ kind, index }) => kind === 1 && tableMap(index) === dispatchTable).name;
    requireProof(module.functions.length > module.functionImports, "empty output group");
    for (let index = module.functionImports; index < module.functions.length; index++) {
      const symbol = symbols.get(index);
      requireProof(owners.get(symbol) === name && !seen.has(symbol), `unexplained function ${symbol} at index ${index}`);
      requireProof(symbolSignature(module, index) === originals.get(symbol), `type mismatch for ${symbol} at index ${index}`);
      seen.add(symbol);
    }
    for (const symbol of labels) requireProof(seen.has(symbol), `skipped requested function ${symbol}`);

    const patches = [];
    elementSlots(module, true, tableMap, (table, index, target, offset) => {
      const key = slotKey(table, index);
      const patch = reserved.get(key);
      requireProof(patch, `unreserved patch ${key} at wasm offset ${offset}`);
      requireProof(!filled.has(key), `duplicate patch ${key} at wasm offset ${offset}, first written by ${filled.get(key)}`);
      requireProof(patch.owner === name && target >= module.functionImports && symbols.get(target) === patch.symbol,
        `wrong patch at ${key} at wasm offset ${offset}: expected ${patch.owner}:${patch.symbol}, got ${symbols.get(target) ?? "null"}`);
      filled.set(key, name);
      patches.push(patch);
    });
    inspectCode(module, symbols, new Map(), (table, slot, signature, context) =>
      callCheck(tableMap(table), slot, signature, context));
    validateCore(module);
    requireProof(patches.length > 0, "group has no dispatch patches");
    return Object.freeze({ name, ...interfaceRecords(module), dispatchImport, patchRanges: ranges(patches) });
  }));
  for (const [key, { owner, symbol }] of reserved) {
    requireProof(filled.has(key), `${owner}: missing patch for ${key} (${symbol})`);
  }
  for (const symbol of originals.keys()) requireProof(seen.has(symbol), `missing output function ${symbol}`);

  return Object.freeze([
    Object.freeze({ name: "primary", ...interfaceRecords(main), patchRanges: Object.freeze([]) }),
    ...audited,
  ]);
}

function rejectExplicitTableInitializers(module) {
  const section = module.sections.find(({ id }) => id === 4);
  if (!section) return;
  const reader = new Fields(module.bytes, section);
  const count = reader.leb();
  for (let index = 0; index < count; index++) {
    const offset = reader.pos;
    requireProof(reader.byte() !== 0x40, `explicit initializer for table ${index} at wasm offset ${offset}`);
    const flags = reader.byte();
    reader.leb(); // minimum
    if (flags) reader.leb(); // maximum
  }
}
