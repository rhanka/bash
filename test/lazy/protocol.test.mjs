import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { test } from "node:test";
import { linkEngine as linkDefault } from "../../host/core/abi/binding.js";
import { instantiateEngine, linkEngine } from "../../host/core/abi/split-binding.js";
import { Codec } from "../../host/core/abi/codec.js";
import { functions, layout, namespace, resourceKinds } from "../../host/core/abi/layout.js";
import { checkLoaderCore } from "../../tools/abi-check.mjs";
import { groupMasksOf, readGroupMasks } from "../../tools/lazy/stage.mjs";

const privateExports = [
  ["__take_module_mask", [], ["i32"]],
  ["__take_module_epoch", [], ["i64"]],
  ["__modules_installed", ["i32"], []],
];

test("the default build adapter excludes the split-loader carrier", () => {
  const binding = readFileSync(new URL("../../host/core/abi/binding.js", import.meta.url), "utf8");
  const build = readFileSync(new URL("../../tools/build.mjs", import.meta.url), "utf8");
  for (const name of [...privateExports.map(([name]) => name), "checkedModuleMask",
    "takeModuleStep", "modulesInstalled", "moduleBits", "split-binding.js"]) {
    assert.equal(binding.includes(name), false, name);
  }
  assert.match(build, /const binding = relative\(jsDir, join\(repoRoot, "host\/core\/abi\/binding\.js"\)\)/);
});

function skeleton(extra = []) {
  const exports = [
    ["cabi_realloc", Array(4).fill("i32"), ["i32"]],
    ["memcmp", Array(3).fill("i32"), ["i32"]],
    ["__restore_default", [], ["i64"]],
    ["__snapshot_probe", [], ["i64"]],
    ["__vfs_read_dir_work", ["i64", "i64"], ["i64"]],
    ["__fiber_fs_work", ["i64"], ["i64"]],
    ["__vfs_content_cap", ["i64"], []],
    ["__analysis_reserve", ["i32"], ["i32"]],
    ["__analyze_sites", Array(7).fill("i32"), ["i32"]],
    ["__analysis_release", [], []],
  ];
  const lines = ["(module"];
  let index = 0;
  for (const kind of resourceKinds) {
    lines.push(`  (import "[export]${namespace}" "[resource-new]${kind}" (func (;${index++};) (param i32) (result i32)))`);
    lines.push(`  (import "[export]${namespace}" "[resource-drop]${kind}" (func (;${index++};) (param i32)))`);
    exports.push([`${namespace}#[dtor]${kind}`, ["i32"], []]);
  }
  for (const fn of functions) {
    exports.push([fn.exportName, fn.coreParams, fn.coreResults]);
    if (fn.postName) exports.push([fn.postName, fn.coreResults, []]);
  }
  const declarations = ['  (export "memory" (memory 0))'];
  for (const [name, params, results] of [...exports, ...extra]) {
    const param = params.length ? ` (param ${params.join(" ")})` : "";
    const result = results.length ? ` (result ${results.join(" ")})` : "";
    lines.push(`  (func (;${index};)${param}${result})`);
    declarations.push(`  (export "${name}" (func ${index++}))`);
  }
  return [...lines, "  (memory (;0;) 1)", ...declarations, ")"].join("\n");
}

test("the public core lock rejects private exports and the split lock requires exact signatures", () => {
  const options = { splitLoader: true };
  checkLoaderCore(skeleton());
  checkLoaderCore(skeleton(), { splitLoader: false });
  assert.throws(() => checkLoaderCore(skeleton(privateExports)), /ABI core export.*__take_module_mask/);
  assert.throws(() => checkLoaderCore(skeleton(privateExports), { splitLoader: false }), /ABI core export/);
  checkLoaderCore(skeleton(privateExports), options);
  for (const [name] of privateExports) {
    const missing = privateExports.filter(([key]) => key !== name);
    const wrong = privateExports.map((entry) => entry[0] === name ? [name, ["i64"], ["i32"]] : entry);
    assert.throws(() => checkLoaderCore(skeleton(missing), options), /ABI core export/);
    assert.throws(() => checkLoaderCore(skeleton(wrong), options), /ABI core export/);
  }
  assert.throws(() => checkLoaderCore(skeleton([...privateExports, ["extra", [], []]]), options), /ABI core export/);
  assert.throws(() => checkLoaderCore(skeleton([...privateExports, privateExports[0]]), options), /duplicate export/);
});

const groupsPath = new URL("../../tools/lazy/groups.json", import.meta.url);
const group = (index, dependsOn = []) => ({
  name: `m-g${index}`, commands: [`cmd${index}`], symbolPrefixes: [`path::g${index}::`], dependsOn,
});

test("group masks follow declaration positions and include transitive dependencies", () => {
  const { commandMasks, groupMasks, allBits } = readGroupMasks(groupsPath);
  assert.deepEqual([...commandMasks], [["jq", 1], ["yq", 3]]);
  assert.deepEqual([...groupMasks], [["m-jq", 1], ["m-yq", 3]]);
  assert.equal(allBits, 3);
  const chain = Array.from({ length: 32 }, (_, i) => group(i, i === 0 ? [] : [`m-g${i - 1}`])).reverse();
  const masks = groupMasksOf({ eagerPrefixes: [], groups: chain });
  assert.equal(masks.commandMasks.get("cmd0"), 0x80000000);
  assert.equal(masks.commandMasks.get("cmd1"), 0xc0000000);
  assert.equal(masks.commandMasks.get("cmd31"), 0xffffffff);
  assert.equal(masks.allBits, 0xffffffff);
});

test("group masks reject malformed, oversized, cyclic and duplicate definitions", () => {
  const fixtures = [
    [[{ ...group(0), dependsOn: "m-g1" }], /invalid.*dependsOn/],
    [[group(0, ["m-missing"])], /unknown dependsOn/],
    [[group(0, ["m-g1"]), group(1, ["m-g0"])], /cycle/],
    [[group(0), group(0)], /duplicate family/],
    [[group(0), { ...group(1), commands: ["cmd0"] }], /overlapping command/],
    [[{ ...group(0), commands: ["cmd0", "cmd0"] }], /duplicate.*command/],
    [[group(0), group(1, ["m-g0", "m-g0"])], /duplicate.*dependsOn/],
    [Array.from({ length: 33 }, (_, i) => group(i)), /at most 32/],
  ];
  for (const [groups, error] of fixtures) assert.throws(() => groupMasksOf({ eagerPrefixes: [], groups }), error);
  assert.throws(() => readGroupMasks(new URL(import.meta.url)), SyntaxError);
});

test("the Rust generator derives declaration bits and dependency closure from the same pilot groups", () => {
  const rust = readFileSync(new URL("../../kernel/build.rs", import.meta.url), "utf8");
  const splitPath = rust.slice(rust.indexOf('if env::var_os("CARGO_FEATURE_SPLIT_LOADER")'),
    rust.indexOf("    for adapter in YQ_ADAPTERS"));
  assert.match(splitPath, /\.\.\/tools\/lazy\/groups\.json/);
  assert.match(splitPath, /write_module_masks\(&source, &mut out\)/);
  for (const rule of [
    /json\.fields\(\["eagerPrefixes", "groups"\]/,
    /json\.fields\(\["name", "commands", "symbolPrefixes", "dependsOn"\]/,
    /groups\.len\(\) < 32/,
    /duplicate group name/,
    /duplicate command name/,
    /unknown dependsOn group/,
    /active & bit == 0/,
    /let bit = 1u32 << index/,
    /mask \|= dependency_mask\(groups, indices, masks, target, active \| bit\)/,
    /groups\.iter\(\)\.zip\(masks\)/,
    /bits\.join\(" \| "\)/,
  ]) assert.match(rust, rule);

  const { groups } = JSON.parse(readFileSync(groupsPath, "utf8"));
  const positions = new Map(groups.map(({ name }, i) => [name, 2 ** i]));
  const masks = new Map(groups.flatMap(({ name, commands, dependsOn }) => {
    const mask = dependsOn.reduce((mask, dep) => {
      // All dependencies in the checked-in pilot are leaves.
      assert.deepEqual(groups.find((entry) => entry.name === dep).dependsOn, []);
      return mask | positions.get(dep);
    }, positions.get(name));
    return commands.map((command) => [command, mask]);
  }));
  const allBits = [...positions.values()].reduce((bits, bit) => bits | bit, 0);
  assert.deepEqual([masks.get("jq"), masks.get("yq"), allBits], [1, 3, 3]);
  assert.deepEqual(readGroupMasks().commandMasks, masks);
  assert.equal(readGroupMasks().allBits, allBits);
});

const run = functions.find(({ name }) => name === "[method]fiber.run");
const resume = functions.find(({ name }) => name === "[method]fiber.resume");
const create = {
  ...functions.find(({ name }) => name === "configure"),
  result: layout(["own", "fiber"]),
  indirectResult: false,
  unwrap: false,
  postName: undefined,
};
const fuel = { tag: "out-of-fuel" };
const requested = (mask, epoch) => ({ tag: "load-module", val: { mask, epoch } });
const completed = { tag: "completed" };

test("module-install resume outcomes match the host outcome layout", () => {
  const codec = new Codec({ core: {} });
  const outcome = layout("host-outcome");
  const stage = (value) => codec.stage(outcome, value, resume.name + ".outcome");

  assert.deepEqual(stage(completed), [5]);
  assert.deepEqual(stage({ tag: "failed", val: new Uint8Array(0) }), [9, new Uint8Array(0)]);
  assert.throws(() => stage({ tag: "completed", val: [] }), { name: "TypeError", message: /no val/ });
});

function fixture(options = {}) {
  const { omitted = [], moduleBits, overrides, onPost, link = linkEngine, resumeUnwrap = true } =
    { moduleBits: 3, ...options };
  const memory = new WebAssembly.Memory({ initial: 1 });
  const actions = [];
  const traps = [];
  let cursor = 4096;
  let nextRep = 0;
  let nextStep;
  let mask = 0;
  let epoch = 0n;
  let binding;
  let probe = false;
  const core = {
    memory,
    cabi_realloc(_ptr, _old, align, size) {
      const address = Math.ceil(cursor / align) * align;
      cursor = address + size;
      return address;
    },
    __take_module_mask() {
      actions.push("mask");
      if (probe) {
        assert.throws(() => binding._util.stop(), { name: "TypeError", message: "busy" });
        assert.throws(() => binding._util.modulesInstalled(1), { name: "TypeError", message: "busy" });
      }
      const value = mask;
      mask = 0;
      return value;
    },
    __take_module_epoch() {
      actions.push("epoch");
      if (probe) assert.throws(() => binding._util.stop(), { name: "TypeError", message: "busy" });
      const value = epoch;
      epoch = 0n;
      return value;
    },
    __modules_installed(value) {
      actions.push(["installed", value]);
      assert.throws(() => binding._util.stop(), { name: "TypeError", message: "busy" });
    },
  };
  const codec = new Codec({ core });
  for (const fn of [run, resume]) {
    core[fn.exportName] = (rep) => {
      actions.push([fn === run ? "run" : "resume", rep]);
      assert.equal(mask, 0);
      assert.equal(epoch, 0n);
      const { pair = [0, 0n], step = fuel, error } = nextStep ?? {};
      nextStep = undefined;
      [mask, epoch] = pair;
      const value = fn === run ? step : error ? { tag: "err", val: error } : { tag: "ok", val: step };
      codec.write(fn.result, codec.stage(fn.result, value, fn.name), 64);
      return 64;
    };
    core[fn.postName] = (ptr) => {
      assert.equal(ptr, 64);
      actions.push("post");
      new Uint8Array(memory.buffer, ptr, fn.result.size).fill(0xff);
      if (onPost) queueMicrotask(onPost);
    };
  }
  for (const name of omitted) delete core[name];
  Object.assign(core, overrides);
  binding = link((imports) => {
    core[create.exportName] = () => {
      actions.push("create");
      return imports["[export]" + namespace]["[resource-new]fiber"](++nextRep);
    };
    return core;
  }, { moduleBits, onTrap: (error) => traps.push(error) }, [create, run, { ...resume, unwrap: resumeUnwrap }]);
  return {
    ...binding, actions, traps,
    createFiber: () => binding.engine.configure(1n),
    reply(value) { nextStep = value; },
    probeBusy() { probe = true; },
  };
}

test("public bindings keep ordinary fuel yields and omit the installer", () => {
  for (const options of [{ link: linkDefault }, { omitted: privateExports.map(([name]) => name) }]) {
    const store = fixture(options);
    const fiber = store.createFiber();
    assert.equal(Object.hasOwn(store._util, "modulesInstalled"), false);
    assert.deepEqual(fiber.run(1n), fuel);
    assert.deepEqual(fiber.resume(1n, completed), fuel);
    assert.deepEqual(store.actions, ["create", ["run", 1], "post", ["resume", 1], "post"]);
  }
});

test("run and resume drain interleaved fiber requests and consecutive yields before releasing the store", async () => {
  const store = fixture({ onPost: () => store.actions.push("callback") });
  const first = store.createFiber(), second = store.createFiber();
  store.probeBusy();
  assert.deepEqual(first.run(1n), fuel);
  assert.deepEqual(first.run(1n), fuel);
  store.reply({ pair: [1, 17n] });
  assert.deepEqual(first.run(1n), requested(1, 17n));
  store.reply({ pair: [3, 23n] });
  assert.deepEqual(second.run(1n), requested(3, 23n));
  store._util.modulesInstalled(3);
  store.reply({ pair: [3, 18n] });
  assert.deepEqual(first.resume(17n, completed), requested(3, 18n));
  assert.deepEqual(second.resume(23n, completed), fuel);
  assert.deepEqual(store.actions, [
    "create", "create", ["run", 1], "post", "mask", "epoch", ["run", 1], "post", "mask", "epoch",
    ["run", 1], "post", "mask", "epoch", ["run", 2], "post", "mask", "epoch", ["installed", 3],
    ["resume", 1], "post", "mask", "epoch", ["resume", 2], "post", "mask", "epoch",
  ]);
  await Promise.resolve();
  assert.deepEqual(store.actions.slice(-6), Array(6).fill("callback"));
});

test("other guest calls, ordinary host steps and a resume error do not take the carrier", () => {
  const store = fixture();
  const fiber = store.createFiber();
  const step = { tag: "host-call", val: { epoch: 4n, req: { tag: "sleep", val: 2n } } };
  store.reply({ step });
  assert.deepEqual(fiber.run(1n), step);
  store.reply({ error: { code: "stale-epoch", detail: "" } });
  assert.throws(() => fiber.resume(1n, completed), { code: "stale-epoch", detail: "" });
  assert.deepEqual(store.actions, ["create", ["run", 1], "post", ["resume", 1], "post"]);
  assert.deepEqual(fiber.run(1n), fuel);
});

test("the split adapter preserves an explicitly wrapped resume result", () => {
  const store = fixture({ resumeUnwrap: false });
  const fiber = store.createFiber();
  const error = { code: "stale-epoch", detail: "" };
  store.reply({ error });
  assert.deepEqual(fiber.resume(1n, completed), { tag: "err", val: error });
  store.reply({ pair: [1, 2n] });
  assert.deepEqual(fiber.resume(1n, completed), { tag: "ok", val: requested(1, 2n) });
});

test("incomplete pairs and invalid module masks poison the store", () => {
  for (const [pair, message] of [
    [[1, 0n], /incomplete module request/],
    [[0, 1n], /incomplete module request/],
    [[4, 1n], /invalid module mask/],
    [[-1, 1n], /invalid module mask/],
    [[0x100000001, 1n], /invalid i32 value/],
    [[1.5, 1n], /invalid i32 value/],
    [[1, 1], /invalid module epoch/],
  ]) {
    const store = fixture();
    const fiber = store.createFiber();
    store.reply({ pair });
    assert.throws(() => fiber.run(1n), { name: "RuntimeError", message });
    assert.deepEqual(store.actions.slice(-3), ["post", "mask", "epoch"]);
    assert.throws(() => fiber.run(1n), { name: "KernelPoisonedError" });
    assert.equal(store.traps.length, 1);
  }
});

test("a post-return trap stops the store before either carrier take", () => {
  const store = fixture({
    overrides: { [resume.postName]() { throw new WebAssembly.RuntimeError("post-return trap"); } },
  });
  const fiber = store.createFiber();
  store.reply({ pair: [3, 1n] });
  assert.throws(() => fiber.resume(1n, completed), /post-return trap/);
  assert.deepEqual(store.actions, ["create", ["resume", 1]]);
  assert.throws(() => fiber.run(1n), { name: "KernelPoisonedError" });
});

test("the export set must be complete and callable", () => {
  for (const omitted of [
    privateExports.slice(0, 2).map(([name]) => name), ["__take_module_mask"],
  ]) assert.throws(() => fixture({ omitted }), { name: "RuntimeError", message: /incomplete split-loader export set/ });
  assert.throws(() => fixture({ overrides: { __modules_installed: null } }),
    { name: "RuntimeError", message: /incomplete split-loader export set/ });
  assert.throws(() => fixture({ moduleBits: 2 ** 32 }), { name: "RuntimeError", message: /invalid module bitmask/ });
});

test("modulesInstalled checks mask inputs and preserves Wasm bit patterns", () => {
  for (const mask of [0, -1, 4, 1.5, 2 ** 32, "1"]) {
    const store = fixture();
    assert.throws(() => store._util.modulesInstalled(mask), { name: "RuntimeError", message: /invalid module mask/ });
    assert.deepEqual(store.actions, []);
    assert.throws(() => store.createFiber(), { name: "KernelPoisonedError" });
  }
  const store = fixture({ moduleBits: 0x80000001 });
  const fiber = store.createFiber();
  store._util.modulesInstalled(0x80000000);
  assert.deepEqual(store.actions.at(-1), ["installed", -0x80000000]);
  store.reply({ pair: [-0x80000000, -1n] });
  assert.deepEqual(fiber.run(1n), requested(0x80000000, 0xffffffffffffffffn));
  store._util.stop();
  assert.throws(() => store._util.modulesInstalled(0x80000000), { name: "KernelPoisonedError" });
  assert.deepEqual(store.actions.at(-1), "epoch");
});

test("the opt-in instantiator forwards core selection, inspection and trap notification", () => {
  const calls = [];
  const core = {
    __take_module_mask: () => 0,
    __take_module_epoch: () => 0n,
    __modules_installed: (mask) => calls.push(mask),
  };
  const { _util } = instantiateEngine((name) => name, (module, imports) => {
    assert.equal(module, "primary.wasm");
    assert.equal(typeof imports["[export]" + namespace]["[resource-new]fiber"], "function");
    return { exports: core };
  }, {
    moduleBits: 1,
    inspect: ({ exports }) => assert.equal(exports, core),
    onTrap: (error) => calls.push(error),
  }, "primary.wasm");
  assert.equal(_util.modulesInstalled(1), undefined);
  assert.throws(() => _util.modulesInstalled(2), (error) => calls[1] === error && /invalid module mask/.test(error.message));
  assert.equal(calls[0], 1);
  assert.throws(() => _util.modulesInstalled(1), { name: "KernelPoisonedError" });
});

test("without a whitelist the carrier accepts positive i32 masks", () => {
  const store = fixture({ moduleBits: undefined });
  const fiber = store.createFiber();
  store.reply({ pair: [0x7fffffff, 1n] });
  assert.deepEqual(fiber.run(1n), requested(0x7fffffff, 1n));
  store.reply({ pair: [-0x80000000, 2n] });
  assert.throws(() => fiber.run(1n), /invalid module mask/);
});
