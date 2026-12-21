// Virtual process info and sandbox limit readers (no host access).

export const DEFAULT_PROC = Object.freeze({ pid: 1, ppid: 0, uid: 1000, gid: 1000 });

function parseFirstInt(value, fallback) {
  if (!value) return fallback;
  const n = Number(value.trim().split(/\s+/)[0]);
  return Number.isSafeInteger(n) && n >= 0 ? n : fallback;
}

export function parseProcStatus(text) {
  const info = { ...DEFAULT_PROC };
  if (typeof text !== "string") return info;
  for (const line of text.split("\n")) {
    const colon = line.indexOf(":");
    if (colon === -1) continue;
    const key = line.slice(0, colon);
    const val = line.slice(colon + 1);
    if (key === "Pid") info.pid = parseFirstInt(val, info.pid);
    else if (key === "PPid") info.ppid = parseFirstInt(val, info.ppid);
    else if (key === "Uid") info.uid = parseFirstInt(val, info.uid);
    else if (key === "Gid") info.gid = parseFirstInt(val, info.gid);
  }
  return info;
}

export async function readProcInfo(ctx) {
  try {
    const text = await ctx.fs.readFile("/proc/self/status");
    return parseProcStatus(text);
  } catch {
    return { ...DEFAULT_PROC };
  }
}

export function readLimit(ctx, key, fallback = 0) {
  const v = ctx?.limits?.[key];
  return typeof v === "number" && Number.isFinite(v) && v >= 0 ? v : fallback;
}
