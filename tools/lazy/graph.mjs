import { demangle, genericKey } from "../wasm-sections.mjs";
import { decodeWasm } from "./decode.mjs";
import { dependencyOrder, loadGroups, validateGroups } from "./groups.mjs";

function dependencyMasks(config) {
  const masks = new Map();
  for (const { name, dependsOn } of dependencyOrder(config.groups)) {
    const mask = new Set([name]);
    for (const dep of dependsOn) {
      for (const family of masks.get(dep)) mask.add(family);
    }
    masks.set(name, mask);
  }
  return masks;
}

function buildEdges(module, guardedSlots) {
  const edges = module.functions.map(() => []);
  const compatible = new Map();
  const tableTargets = guardedSlots && new Set(module.elements.flatMap(({ refs }) => refs.map(({ target }) => target)));
  for (const [index, func] of module.functions.entries()) {
    if (tableTargets && (!tableTargets.has(index) || guardedSlots.has(index))) continue;
    const { signature } = module.types[func.typeIndex];
    if (!compatible.has(signature)) compatible.set(signature, []);
    compatible.get(signature).push({ target: index });
  }

  // A shared node represents the unknown target set of each signature. This
  // keeps the graph linear in sites plus matching functions, including in SCCs.
  const dispatch = new Map();
  for (const [source, func] of module.functions.entries()) {
    for (const edge of func.edges) {
      if (edge.target !== undefined) {
        edges[source].push(edge);
        continue;
      }
      const { signature } = module.types[edge.typeIndex];
      if (!dispatch.has(signature)) {
        dispatch.set(signature, { index: edges.length, source, offset: edge.offset });
        edges.push(compatible.get(signature) ?? []);
      }
      edges[source].push({ ...edge, target: dispatch.get(signature).index });
    }
  }
  return { edges, dispatch };
}

function rootsOf(module, dispatch, edges, guardedSlots) {
  const roots = new Map();
  const add = (index, kind, details) => {
    if (!roots.has(index)) roots.set(index, { kind, ...details });
  };
  for (const entry of module.exports) {
    if (entry.kind === 0) add(entry.index, "export", { name: entry.name });
  }
  if (module.start !== undefined) add(module.start, "start");
  for (let index = 0; index < module.functionImports; index++) add(index, "import");
  for (const { refs } of module.elements) {
    for (const ref of refs) {
      if (!guardedSlots?.has(ref.target)) add(ref.target, "element", { offset: ref.offset });
    }
  }
  for (const table of module.tables) {
    for (const ref of table.refs ?? []) add(ref.target, "table initializer", { offset: ref.offset });
  }
  for (const global of module.globals) {
    for (const ref of global.refs ?? []) add(ref.target, "global initializer", { offset: ref.offset });
  }
  for (const [source, func] of module.functions.entries()) {
    for (const edge of func.edges) {
      if (edge.opcode === 0xd2) add(edge.target, "ref.func", { source, offset: edge.offset });
    }
  }
  for (const { index, source, offset } of dispatch.values()) {
    add(index, "unknown indirect target", { source, offset });
    for (const { target } of edges[index]) add(target, "unknown indirect target", { source, offset });
  }
  return roots;
}

function componentsOf(edges) {
  const incoming = edges.map(() => []);
  for (const [source, outgoing] of edges.entries()) {
    for (const { target } of outgoing) incoming[target].push(source);
  }

  // Iterative Kosaraju traversal avoids the JS recursion limit on long call chains.
  const seen = new Uint8Array(edges.length);
  const finished = [];
  for (let index = 0; index < edges.length; index++) {
    if (seen[index]) continue;
    seen[index] = 1;
    const stack = [{ index, next: 0 }];
    while (stack.length) {
      const frame = stack.at(-1);
      if (frame.next === edges[frame.index].length) {
        finished.push(stack.pop().index);
        continue;
      }
      const { target } = edges[frame.index][frame.next++];
      if (seen[target]) continue;
      seen[target] = 1;
      stack.push({ index: target, next: 0 });
    }
  }

  const components = [];
  seen.fill(0);
  for (let i = finished.length - 1; i >= 0; i--) {
    const index = finished[i];
    if (seen[index]) continue;
    seen[index] = 1;
    const component = [index];
    for (let next = 0; next < component.length; next++) {
      for (const source of incoming[component[next]]) {
        if (seen[source]) continue;
        seen[source] = 1;
        component.push(source);
      }
    }
    components.push(component);
  }
  return components;
}

function guardedEntries(config, verified, module, explicit) {
  if (!Array.isArray(verified)) throw new TypeError("verifiedLaunches must be an array");
  const byCommand = new Map();
  const byFamily = new Map();
  for (const { name, commands } of config.groups) {
    byFamily.set(name, []);
    for (const command of commands) byCommand.set(command, name);
  }
  const seen = new Set();
  for (const { command, index } of verified) {
    const family = byCommand.get(command);
    if (!family || !Number.isInteger(index) || index < module.functionImports || index >= module.functions.length) {
      throw new Error(`invalid verified launch ${command} at function ${index}`);
    }
    if (seen.has(index) || (explicit[index] !== undefined && explicit[index] !== family)) {
      throw new Error(`ambiguous verified launch ${command} at function ${index}`);
    }
    seen.add(index);
    explicit[index] = family;
    byFamily.get(family).push(index);
  }
  for (const entries of byFamily.values()) entries.sort((a, b) => a - b);
  return byFamily;
}

function trace(edges, entries, stopAt) {
  const parent = new Int32Array(edges.length).fill(-2);
  const offsets = [];
  const queue = [...entries];
  for (const index of queue) parent[index] = -1;
  for (let next = 0; next < queue.length; next++) {
    const index = queue[next];
    if (stopAt?.has(index)) continue;
    for (const { target, offset } of edges[index]) {
      if (parent[target] !== -2) continue;
      parent[target] = index;
      offsets[target] = offset;
      queue.push(target);
    }
  }
  return { parent, offsets, reached: queue };
}

function witness(source, edge, traces, family, eagerTrace, labels) {
  let route = traces.get(family);
  if (route.parent[source] === -2) {
    route = [...traces.values()].find(({ parent }) => parent[source] !== -2) ?? eagerTrace();
  }
  const indices = [edge.target];
  const offsets = [edge.offset];
  for (let current = source; current >= 0; current = route.parent[current]) {
    if (labels[current] !== undefined) indices.push(current);
    if (route.offsets[current] !== undefined) offsets.push(route.offsets[current]);
  }
  indices.reverse();
  offsets.reverse();
  return { indices, labels: indices.map((index) => labels[index]), offsets };
}

/**
 * Analyze optimized Wasm using Lot 3a's names keyed by final function index.
 * Each verifiedLaunches entry is an external attestation of { command, index }
 * at the guarded registry launch. Symbol rules alone never attest a launch.
 * The analysis retains every observed incoming edge to that entry, including
 * exports, table membership and calls through primary code.
 */
export function computeClosures(bytes, { config = loadGroups(), names = {}, verifiedLaunches = [],
  guardedRegistry = false } = {}) {
  config = validateGroups(config);
  const module = decodeWasm(bytes);
  // The split-loader kernel guards dispatch to the attested registry entries and
  // the frame methods they create. Keep direct calls, ref.func, exports and start
  // as independent eager witnesses.
  let guardedSlots;
  if (guardedRegistry) {
    if (module.tables.length !== 1 || module.tables[0].imported || module.tables[0].refs?.length ||
        module.tableWrites || module.exports.some(({ kind }) => kind === 1)) {
      throw new Error("Guarded registry requires one private, statically initialized table");
    }
    const active = new Set(module.elements.filter(({ tableIndex }) => tableIndex === 0)
      .flatMap(({ refs }) => refs.map(({ target }) => target)));
    guardedSlots = new Set(verifiedLaunches.map(({ index }) => index));
    if ([...guardedSlots].some((index) => !active.has(index))) {
      throw new Error("Attested registry entry is absent from the static table");
    }
  }
  const { edges, dispatch } = buildEdges(module, guardedSlots);
  const masks = dependencyMasks(config);
  const roots = rootsOf(module, dispatch, edges, guardedSlots);
  const labels = module.functions.map(({ imported }, index) =>
    imported ? `import[${index}]` : `f${index - module.functionImports}`);
  const explicit = module.functions.map(({ imported }, index) => {
    if (imported) return null;
    const rawName = names instanceof Map ? names.get(index) : names[index];
    const name = genericKey(demangle(rawName));
    if (config.eagerPrefixes.some((prefix) => name.startsWith(prefix))) return null;
    return config.groups.find(({ symbolPrefixes }) => symbolPrefixes.some((prefix) => name.startsWith(prefix)))?.name;
  });
  const entries = guardedEntries(config, verifiedLaunches, module, explicit);
  const traces = new Map();
  const firstFamily = [];
  const shared = new Set();
  for (const [family, seeds] of entries) {
    const route = trace(edges, seeds, guardedSlots && roots);
    traces.set(family, route);
    for (const index of route.reached) {
      if (firstFamily[index] !== undefined) shared.add(index);
      else firstFamily[index] = family;
    }
  }

  const proposed = edges.map((_, index) => {
    if (explicit[index] !== undefined) return explicit[index];
    if (index >= labels.length || shared.has(index)) return null;
    return firstFamily[index] ?? null;
  });
  const reasons = new Map(roots);
  for (const [index, family] of proposed.entries()) {
    if (family === null || firstFamily[index] === undefined) {
      if (!reasons.has(index)) {
        const kind = family !== null ? "no guarded reachability" : shared.has(index) ? "shared ownership" : "primary";
        reasons.set(index, { kind });
      }
    }
  }

  const recursive = [];
  for (const component of componentsOf(edges)) {
    const [first] = component;
    if (component.length === 1 && !edges[first].some(({ target }) => target === first)) continue;
    const members = component.filter((index) => index < labels.length).sort((a, b) => a - b);
    if (members.length) recursive.push(members);
    if (component.some((index) => reasons.has(index) || proposed[index] !== proposed[first])) {
      for (const index of component) {
        if (!reasons.has(index)) reasons.set(index, { kind: "recursive component", members });
      }
    }
  }
  recursive.sort((a, b) => a[0] - b[0]);

  const rejectedEdges = [];
  let primaryTrace;
  const eagerTrace = () => primaryTrace ??= trace(edges, roots.keys());
  for (const [source, outgoing] of edges.entries()) {
    const fromFamily = proposed[source];
    if (fromFamily === null) continue;
    for (const edge of outgoing) {
      const toFamily = proposed[edge.target];
      if (toFamily === null || masks.get(fromFamily).has(toFamily)) continue;
      const path = witness(source, edge, traces, fromFamily, eagerTrace, labels);
      rejectedEdges.push({ source, target: edge.target, fromFamily, toFamily, offset: edge.offset, path });
      if (!reasons.has(edge.target)) {
        reasons.set(edge.target, { kind: "undeclared family dependency", source, offset: edge.offset });
      }
    }
  }

  // Primary code can run with all slots empty. Propagate eager placement
  // through every dependency, including calls back into a formerly lazy SCC.
  const queue = [...reasons.keys()];
  for (let next = 0; next < queue.length; next++) {
    const source = queue[next];
    for (const { target, offset } of edges[source]) {
      if (reasons.has(target)) continue;
      reasons.set(target, { kind: "eager dependency", source, offset });
      queue.push(target);
    }
  }

  const groups = config.groups.map(({ name }) => ({ name, labels: [], beforeBytes: 0, afterBytes: 0 }));
  const byName = new Map(groups.map((group) => [group.name, group]));
  const eager = [];
  const hoists = [];
  for (const [index, { bodySize }] of module.functions.entries()) {
    const group = byName.get(proposed[index]);
    if (group) group.beforeBytes += bodySize;
    const reason = reasons.get(index);
    if (reason) {
      eager.push(index);
      if (group) hoists.push({ index, label: labels[index], from: group.name, bodySize, reason });
    } else {
      group.labels.push(labels[index]);
      group.afterBytes += bodySize;
    }
  }
  return {
    groups, eager, recursive, rejectedEdges, hoists,
    guarded: [...entries].flatMap(([family, indices]) =>
      indices.filter((index) => !reasons.has(index)).map((index) => ({ family, index }))),
  };
}

/** Format the complete configured family list using Lot 3a's raw short labels. */
export function formatGroups(groups, config = loadGroups()) {
  const expected = validateGroups(config).groups;
  const names = new Set(expected.map(({ name }) => name));
  const byName = new Map();
  const labelsSeen = new Set();
  for (const { name, labels } of groups) {
    if (!names.has(name)) throw new Error(`unexpected group ${name}`);
    if (byName.has(name)) throw new Error(`duplicate group ${name}`);
    if (!Array.isArray(labels) || labels.length === 0) throw new Error(`empty group ${name}`);
    const sorted = Array.from(labels);
    for (const label of sorted) {
      if (typeof label !== "string" || !/^f(?:0|[1-9][0-9]*)$/.test(label)) {
        throw new Error(`invalid short label in ${name}`);
      }
      if (labelsSeen.has(label)) throw new Error(`duplicate label ${label}`);
      labelsSeen.add(label);
    }
    sorted.sort((a, b) => a.length - b.length || (a < b ? -1 : a > b ? 1 : 0));
    byName.set(name, sorted);
  }
  return expected.map(({ name }) => {
    if (!byName.has(name)) throw new Error(`missing group ${name}`);
    return [name, ...byName.get(name)].join("\n");
  }).join("\n\n") + "\n";
}
