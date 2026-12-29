import { Bash } from "@sentropic/bash/browser";

async function runWorker() {
  const worker = new Worker(new URL("./worker.js", import.meta.url), { type: "module" });
  try {
    return await new Promise((resolve, reject) => {
      worker.onmessage = ({ data }) => resolve(data);
      worker.onmessageerror = () => reject(new Error("Could not read the worker result"));
      worker.onerror = ({ message }) => reject(new Error(message || "Worker failed"));
    });
  } finally {
    worker.terminate();
  }
}

async function run() {
  const bash = new Bash({ files: { "/input.yaml": "a: 2\n" } });
  const commands = {};
  for (const [name, command] of [
    ["echo", "echo hi"],
    ["grep", "printf 'x\\ny\\nx\\n' | grep -c x"],
    ["jq", "jq -n '1+1'"],
    ["yq", "yq '.a' /input.yaml"],
  ]) {
    const { stdout, stderr, exitCode } = await bash.exec(command);
    commands[name] = { stdout, stderr, exitCode };
  }
  return { commands, worker: await runWorker() };
}

run().then(
  (result) => { window.__pilotResult = result; },
  (error) => { window.__pilotResult = { error: String(error) }; },
);
