// unlink - remove exactly one named file (GNU coreutils unlink(1) semantics, clean-room).
import { err, out, parsePrefixArgs } from "../shared/opts.js";
import { errnoText, normalizePath } from "./paths.js";

const VERSION = "0.0.0";
const HELP = "Usage: unlink FILE\n  or:  unlink OPTION\nRemove the specified file.\n\n      --help     display this help and exit\n      --version  output version information and exit\n";

export async function execUnlink(args, ctx) {
  const parsed = parsePrefixArgs(args, {
    short: {},
    long: { help: false, version: false },
  });
  if (parsed.error) return err("unlink", parsed.error, 1, true);
  for (const [k] of parsed.opts) {
    if (k === "help") return out(HELP);
    if (k === "version") return out(`unlink (GNU coreutils) ${VERSION}\n`);
  }
  if (parsed.operands.length === 0) return err("unlink", "missing operand", 1, true);
  if (parsed.operands.length > 1) return err("unlink", `extra operand '${parsed.operands[1]}'`, 1, true);
  const op = parsed.operands[0];
  if (op === "") return err("unlink", "cannot unlink '': No such file or directory", 1);
  const path = normalizePath(ctx.cwd, op);
  const st = await ctx.fs.lstat(path).catch((e) => ({ error: e }));
  if (st.error) return err("unlink", `cannot unlink '${op}': ${errnoText(st.error)}`, 1);
  if (st.isDirectory) return err("unlink", `cannot unlink '${op}': Is a directory`, 1);
  const r = await ctx.fs.rm(path).then((v) => v ?? { ok: true }, (e) => ({ error: e }));
  if (r?.error) return err("unlink", `cannot unlink '${op}': ${errnoText(r.error)}`, 1);
  return out("", "", 0);
}
