import { Bash } from "@sentropic/bash/browser";

const scripts = {
  echo: "echo hi",
  grep: "printf 'x\\ny\\nx\\n' | grep -c x",
  jq: "jq -n '1+1'",
  yq: "yq '.a' /input.yaml",
};

async function run(names) {
  const bash = new Bash({ files: { "/input.yaml": "a: 2\n" } });
  const commands = {};
  for (const name of names) {
    const command = scripts[name];
    const { stdout, stderr, exitCode } = await bash.exec(command);
    commands[name] = { stdout, stderr, exitCode };
  }
  return { commands };
}

self.onmessage = ({ data }) => run(data).then(
  (result) => self.postMessage(result),
  (error) => self.postMessage({ error: String(error) }),
);
