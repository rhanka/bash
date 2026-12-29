import { Bash } from "@sentropic/bash/browser";

const input = { "/input.yaml": "a: 2\n" };
const scripts = {
  echo: "echo hi",
  grep: "printf 'x\\ny\\nx\\n' | grep -c x",
  jq: "jq -n '1+1'",
  yq: "yq '.a' /input.yaml",
};
const createStore = () => new Bash({ files: input });

async function runWorker(commands) {
  const worker = new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
  try {
    return await new Promise((resolve, reject) => {
      worker.onmessage = ({ data }) => resolve(data);
      worker.onmessageerror = () => reject(new Error("Could not read the worker result"));
      worker.onerror = ({ message }) => reject(new Error(message || "Worker failed"));
      worker.postMessage(commands);
    });
  } finally {
    worker.terminate();
  }
}

async function exec(bash, name) {
  const command = scripts[name];
  const { stdout, stderr, exitCode } = await bash.exec(command);
  return { stdout, stderr, exitCode };
}

async function run(names) {
  const bash = createStore();
  const commands = {};
  for (const name of names) commands[name] = await exec(bash, name);
  return { commands, worker: await runWorker(names) };
}

let installed;
async function sample(name, cohort) {
  if (cohort === "installedRepeat" && !installed) {
    installed = createStore();
    const result = await exec(installed, name);
    if (result.exitCode !== 0 || result.stdout !== "2\n" || result.stderr) throw new Error("Could not prime store");
  }
  if (cohort === "compiledFreshStore") await Bash.precompile();
  const start = cohort === "navigation" ? 0 : performance.now();
  const result = await exec(cohort === "installedRepeat" ? installed : createStore(), name);
  return { ms: performance.now() - start, result };
}

window.__pilot = { sample };
const operation = location.hash.slice(1);
const pending = operation === "eager" ? run(["echo", "grep"])
  : operation === "smoke" ? run(Object.keys(scripts))
  : Object.hasOwn(scripts, operation) ? sample(operation, "navigation") : undefined;
pending?.then(
  (result) => { window.__pilotResult = result; },
  (error) => { window.__pilotResult = { error: String(error) }; },
);
