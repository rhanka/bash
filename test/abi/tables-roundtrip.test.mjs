// The packed ABI tables (host/core/abi/tables.js: varint strings, frequency-sorted S, shared
// parameter records) must decode to the same ABI as the unpacked generated descriptors
// (host/core/abi/descriptors.js, the WIT AST). Both sides are expanded to one structural form.
import { test } from "node:test";
import assert from "node:assert/strict";
import { descriptors } from "../../host/core/abi/descriptors.js";
import { functions, layout } from "../../host/core/abi/layout.js";

const camel = (name) => name.replace(/-([a-z])/g, (_, c) => c.toUpperCase());
const MIB = 1 << 20;
const CAPS = { "exec-opts.script": 3 * MIB, "write-req.data": MIB, "[method]fiber.write-stdin.chunk": MIB, "[method]fiber.push-call-data.chunk": MIB };
const STRIDES = { "[method]fiber.read-call-input": 1, "[method]fiber.take-stdout": 1, "[method]fiber.take-stderr": 1, "[method]fiber.take-coverage": 2 };
const PRIMS = new Set(["bool", "u8", "u16", "u32", "s32", "u64", "s64", "f64", "string"]);
const named = new Map(descriptors.types);

/** Expands a WIT descriptor reference (named types inlined) to the structural form. */
function expand(ref, recordName) {
  if (ref === null) return "unit";
  if (typeof ref === "string") return PRIMS.has(ref) ? ref : expand(named.get(ref), ref);
  const [kind, first, second] = ref;
  switch (kind) {
    case "list": return [kind, expand(first)];
    case "record": return [kind, first.map(([n, r]) => [camel(n), expand(r), CAPS[`${recordName}.${n}`]])];
    case "enum": return [kind, first];
    case "flags": return [kind, first.map(camel)];
    case "variant": return [kind, first.map(([tag, r]) => [tag, expand(r)])];
    case "option": return [kind, expand(first)];
    case "result": return [kind, expand(first), expand(second)];
    default: return [kind, first];
  }
}

/** Reads the structural form back from a layout decoded from the packed tables. */
function shape(t) {
  switch (t.kind) {
    case "list": return [t.kind, shape(t.element)];
    case "record": return [t.kind, t.fields.map((f) => [f.key, shape(f.type), f.maxBytes])];
    case "enum": case "flags": return [t.kind, t.labels];
    case "variant": return [t.kind, t.cases.map((c) => [c.tag, shape(c.type)])];
    case "option":
      assert.deepEqual(t.cases.map((c) => c.tag), ["none", "some"]);
      return [t.kind, shape(t.cases[1].type)];
    case "result":
      assert.deepEqual(t.cases.map((c) => c.tag), ["ok", "err"]);
      return [t.kind, shape(t.cases[0].type), shape(t.cases[1].type)];
    case "own": case "borrow": return [t.kind, t.resource];
    default: return t.kind;
  }
}

test("every named type of the packed tables decodes to its WIT descriptor", () => {
  assert.ok(descriptors.types.length > 50);
  for (const [name, body] of descriptors.types) assert.deepEqual(shape(layout(name)), expand(body, name), name);
});

test("every function of the packed tables decodes to its WIT descriptor", () => {
  assert.deepEqual(functions.map((f) => f.name), descriptors.functions.map(([name]) => name));
  for (const [i, [name, params, result]] of descriptors.functions.entries()) {
    const f = functions[i];
    assert.deepEqual(
      [shape(f.params), shape(f.result), f.unwrap, f.streamStride, f.exportName],
      [expand(["record", params], name), expand(result), Array.isArray(result) && result[0] === "result", STRIDES[name], `${descriptors.namespace}#${name}`],
      name,
    );
  }
});
