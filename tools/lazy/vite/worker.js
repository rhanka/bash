import { Bash } from "@sentropic/bash/browser";

async function run() {
  const bash = new Bash();
  const commands = {};
  for (const [name, command] of [["echo", "echo hi"], ["jq", "jq -n '1+1'"]]) {
    const { stdout, stderr, exitCode } = await bash.exec(command);
    commands[name] = { stdout, stderr, exitCode };
  }
  return { commands };
}

run().then(
  (result) => self.postMessage(result),
  (error) => self.postMessage({ error: String(error) }),
);
