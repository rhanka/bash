// Shared sandbox path helpers for companion FS commands (browser-safe, zero deps).

/** Collapses ".", ".." and duplicate slashes lexically; empty input stays empty (never cwd). */
export function normalizePath(base, path) {
  if (path === "") return "";
  const full = path.startsWith("/") ? path : `${base}/${path}`;
  const out = [];
  for (const part of full.split("/")) {
    if (part === "" || part === ".") continue;
    if (part === "..") out.pop();
    else out.push(part);
  }
  return `/${out.join("/")}`;
}

export function dirname(path) {
  const i = path.lastIndexOf("/");
  return i <= 0 ? "/" : path.slice(0, i);
}

export function basename(path) {
  const i = path.lastIndexOf("/");
  return i < 0 ? path : path.slice(i + 1);
}

/** Shows an absolute sandbox path relative to `ctx.cwd` when it lies below it. */
export function displayPath(ctx, path) {
  const cwd = ctx.cwd === "/" ? "" : ctx.cwd;
  if (cwd && path.startsWith(cwd + "/")) return path.slice(cwd.length + 1);
  return path;
}

const ERRNO = {
  ENOENT: "No such file or directory", EISDIR: "Is a directory", ENOTDIR: "Not a directory",
  EEXIST: "File exists", ENOTEMPTY: "Directory not empty", ELOOP: "Too many levels of symbolic links",
  EPERM: "Operation not permitted", EACCES: "Permission denied", EBUSY: "Device or resource busy",
};

/** Error message suffix for a failed VFS call, GNU style. */
export function errnoText(e) {
  return ERRNO[e?.code] ?? "I/O error";
}
