// Shared POSIX/GNU option and integer parsing helpers (browser-safe, zero deps).

export function out(stdout, stderr = "", exitCode = 0, stdoutKind) {
  return stdoutKind ? { stdout, stderr, exitCode, stdoutKind } : { stdout, stderr, exitCode };
}

export function err(name, message, exitCode = 1, hint = false) {
  const suffix = hint ? `Try '${name} --help' for more information.\n` : "";
  return { stdout: "", stderr: `${name}: ${message}\n${suffix}`, exitCode };
}

const INT_RE = /^[+-]?\d+$/;

export function parseIntStrict(value) {
  if (typeof value !== "string" || !INT_RE.test(value)) return null;
  const n = Number(value);
  return Number.isSafeInteger(n) ? n : null;
}

export function parseIntClamped(value, min, max) {
  if (typeof value !== "string" || !INT_RE.test(value)) return null;
  const n = BigInt(value);
  const lo = BigInt(min);
  const hi = BigInt(max);
  if (n < lo) return min;
  if (n > hi) return max;
  return Number(n);
}

/**
 * POSIXLY_CORRECT prefix option scanner: stops at `--` or the first operand.
 * `spec.short` and `spec.long` map option names to booleans (`true` = takes value).
 */
export function parsePrefixArgs(args, spec) {
  const opts = [];
  const shortSpec = spec.short ?? {};
  const longSpec = spec.long ?? {};
  let i = 0;

  for (; i < args.length; i++) {
    const arg = args[i];
    if (arg === "--") {
      i++;
      break;
    }
    if (arg.length < 2 || arg[0] !== "-") break;

    if (arg[1] === "-") {
      const eq = arg.indexOf("=");
      const key = eq === -1 ? arg.slice(2) : arg.slice(2, eq);
      if (!(key in longSpec)) return { opts, operands: [], error: `unrecognized option '${arg}'` };
      if (!longSpec[key]) {
        if (eq !== -1) return { opts, operands: [], error: `option '--${key}' doesn't allow an argument` };
        opts.push([key, true]);
      } else if (eq !== -1) {
        opts.push([key, arg.slice(eq + 1)]);
      } else if (i + 1 < args.length) {
        opts.push([key, args[++i]]);
      } else {
        return { opts, operands: [], error: `option '--${key}' requires an argument` };
      }
      continue;
    }

    for (let j = 1; j < arg.length; j++) {
      const ch = arg[j];
      if (!(ch in shortSpec)) return { opts, operands: [], error: `invalid option -- '${ch}'` };
      if (!shortSpec[ch]) {
        opts.push([ch, true]);
      } else if (j + 1 < arg.length) {
        opts.push([ch, arg.slice(j + 1)]);
        break;
      } else if (i + 1 < args.length) {
        opts.push([ch, args[++i]]);
        break;
      } else {
        return { opts, operands: [], error: `option requires an argument -- '${ch}'` };
      }
    }
  }

  return { opts, operands: args.slice(i) };
}
