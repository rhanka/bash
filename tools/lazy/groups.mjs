import { readFileSync } from "node:fs";

const groupName = /^m-[a-z0-9]+(?:-[a-z0-9]+)*$/;
const commandName = /^[a-z0-9][a-z0-9_-]*$/;

function record(value, keys, context) {
  if (!value || typeof value !== "object" || Array.isArray(value)
    || Object.keys(value).length !== keys.length || keys.some((key) => !Object.hasOwn(value, key))) {
    throw new Error(`invalid ${context} fields (expected ${keys.join(", ")})`);
  }
}

function strings(values, valid, context, required = false) {
  if (!Array.isArray(values) || (required && values.length === 0)) throw new Error(`invalid ${context} list`);
  const copy = Array.from(values);
  if (copy.some((value) => typeof value !== "string" || !valid(value))) throw new Error(`invalid ${context} entry`);
  if (new Set(copy).size !== copy.length) throw new Error(`duplicate ${context} entry`);
  return Object.freeze(copy);
}

function prefix(value) {
  return value.length > 0 && !/\s|\p{Cc}/u.test(value);
}

/** Dependency-first order, preserving declaration order in the configuration itself. */
export function dependencyOrder(groups) {
  const byName = new Map(groups.map((group) => [group.name, group]));
  const complete = new Set();
  const order = [];
  for (const group of groups) {
    if (complete.has(group.name)) continue;
    const chain = [{ group, next: 0 }];
    const active = new Set([group.name]);
    while (chain.length) {
      const frame = chain.at(-1);
      if (frame.next === frame.group.dependsOn.length) {
        chain.pop();
        active.delete(frame.group.name);
        complete.add(frame.group.name);
        order.push(frame.group);
        continue;
      }
      const dependency = frame.group.dependsOn[frame.next++];
      if (complete.has(dependency)) continue;
      if (active.has(dependency)) {
        const cycle = chain.slice(chain.findIndex(({ group }) => group.name === dependency));
        throw new Error(`dependsOn cycle: ${[...cycle.map(({ group }) => group.name), dependency].join(" -> ")}`);
      }
      const target = byName.get(dependency);
      if (!target) throw new Error(`unknown dependsOn family ${dependency} in ${frame.group.name}`);
      active.add(dependency);
      chain.push({ group: target, next: 0 });
    }
  }
  return order;
}

/** Validate the schema and return a detached, deeply frozen snapshot. */
export function validateGroups(config) {
  record(config, ["eagerPrefixes", "groups"], "group configuration");
  const eagerPrefixes = strings(config.eagerPrefixes, prefix, "eager prefix");
  if (!Array.isArray(config.groups) || !config.groups.length) throw new Error("expected at least one group");
  const names = new Set();
  const commands = new Set();
  const prefixes = eagerPrefixes.map((prefix) => ({ prefix, owner: "eager" }));
  const groups = Array.from(config.groups, (group) => {
    record(group, ["name", "commands", "symbolPrefixes", "dependsOn"], "group");
    const { name } = group;
    if (typeof name !== "string" || !groupName.test(name)) throw new Error("invalid family name");
    if (names.has(name)) throw new Error(`duplicate family name ${name}`);
    names.add(name);
    const commandRules = strings(group.commands, (value) => commandName.test(value), `${name} command`, true);
    const symbolPrefixes = strings(group.symbolPrefixes, prefix, `${name} symbol prefix`, true);
    const dependsOn = strings(group.dependsOn, (value) => groupName.test(value), `${name} dependsOn`);
    for (const command of commandRules) {
      if (commands.has(command)) throw new Error(`overlapping command ${command}`);
      commands.add(command);
    }
    for (const prefix of symbolPrefixes) prefixes.push({ prefix, owner: name });
    return Object.freeze({ name, commands: commandRules, symbolPrefixes, dependsOn });
  });
  prefixes.sort((a, b) => (a.prefix < b.prefix ? -1 : a.prefix > b.prefix ? 1 : 0));
  for (let i = 1; i < prefixes.length; i++) {
    const left = prefixes[i - 1];
    const right = prefixes[i];
    if (right.prefix.startsWith(left.prefix)) {
      throw new Error(`overlapping symbol prefixes ${left.owner}:${left.prefix} and ${right.owner}:${right.prefix}`);
    }
  }
  dependencyOrder(groups);
  return Object.freeze({ eagerPrefixes, groups: Object.freeze(groups) });
}

export function loadGroups(path = new URL("./groups.json", import.meta.url)) {
  return validateGroups(JSON.parse(readFileSync(path, "utf8")));
}
