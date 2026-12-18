import { MethodNotAllowedError, NetworkAccessDeniedError } from "./net-errors.js";

const methods = ["GET", "HEAD", "POST", "PUT", "DELETE", "PATCH", "OPTIONS"];
const token = /^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/;
const unrestricted = Object.freeze({ transform: Object.freeze([]) });

function check(ok, field) {
  if (!ok) throw new TypeError("Invalid network " + field);
}

function record(value, field) {
  check(value && typeof value === "object" &&
    [null, Object.prototype].includes(Object.getPrototypeOf(value)), field);
  // Snapshot own fields only. Inherited options must never grant access.
  return { __proto__: null, ...value };
}

function list(values, field, convert) {
  check(Array.isArray(values), field);
  return Object.freeze(Array.from(values, convert));
}

function transform(value) {
  const item = record(value, "transform");
  check(Object.keys(item).length === 1, "transform");
  const headers = record(item.headers, "headers");
  for (const [name, text] of Object.entries(headers)) {
    check(token.test(name) && typeof text === "string" && !/[^\t\x20-\x7e\x80-\xff]/.test(text), "header");
  }
  return Object.freeze({ headers: Object.freeze(headers) });
}

// Inspect raw delimiters before URL folds backslashes and removes dot segments.
// Query data may contain encoded slashes, but is never part of a path grant.
function parse(text, prefix) {
  if (typeof text !== "string" || !/^https?:\/\/[^/?#]/i.test(text) || /[\x00-\x20\x7f]/.test(text)) return;
  const path = text.split(/[?#]/, 1)[0];
  if (/[\\;]|%(?:2f|5c|3b|25|[01][a-f0-9]|7f)/i.test(path) || /^https?:\/\/[^/]*(?:@|:(?:\/|$))/i.test(path)) return;
  if (prefix && (path !== text || /\/(?:\.|%2e){1,2}(?:\/|$)/i.test(path))) return;
  try {
    decodeURIComponent(path); // Reject malformed escapes and invalid UTF-8.
    return new URL(text);
  } catch {
    return undefined;
  }
}

function entry(value) {
  const { url, transform: rules = [] } = typeof value === "string"
    ? { url: value, transform: [] } : record(value, "prefix");
  const parsed = parse(url, true);
  check(parsed, "prefix");
  return Object.freeze({
    url, origin: parsed.origin, pathname: parsed.pathname,
    transform: list(rules, "transform", transform),
  });
}

/** Validate synchronously, with no DNS, transport or mutable URL objects in the result. */
export function validate(config = {}) {
  const {
    allowedUrlPrefixes = [], allowedMethods = methods.slice(0, 2),
    dangerouslyAllowFullInternetAccess = false, denyPrivateRanges = false,
    timeoutMs = 30000, maxRedirects = 20, maxResponseSize = 10 * 1024 * 1024,
  } = record(config, "options");
  check(typeof dangerouslyAllowFullInternetAccess === "boolean", "dangerouslyAllowFullInternetAccess");
  check(typeof denyPrivateRanges === "boolean", "denyPrivateRanges");
  // Bound the timer to the host's signed 32-bit delay and redirects to the WIT u32.
  check(Number.isInteger(timeoutMs) && timeoutMs > 0 && timeoutMs <= 0x7fffffff, "timeoutMs");
  check(Number.isInteger(maxRedirects) && maxRedirects >= 0 && maxRedirects <= 0xffffffff, "maxRedirects");
  check(Number.isSafeInteger(maxResponseSize) && maxResponseSize >= 0, "maxResponseSize");
  return Object.freeze({
    dangerouslyAllowFullInternetAccess, denyPrivateRanges, timeoutMs, maxRedirects, maxResponseSize,
    allowedUrlPrefixes: list(allowedUrlPrefixes, "allowedUrlPrefixes", entry),
    allowedMethods: list(allowedMethods, "allowedMethods", method => {
      check(methods.includes(method), "allowedMethods");
      return method;
    }),
  });
}

/** Return a frozen rule or a typed Error. Pass the raw URL of each hop before normalization. */
export function decide(policy, url, method = "GET") {
  const text = url instanceof URL ? url.href : url;
  const target = parse(text, false);
  if (!target) return new NetworkAccessDeniedError("<invalid URL>");
  // Most specific prefix wins, preserving declaration order for equal paths.
  let selected;
  for (const rule of policy.allowedUrlPrefixes) {
    const path = rule.pathname;
    if (rule.origin !== target.origin || (selected && selected.pathname.length >= path.length)) continue;
    if (target.pathname === path || target.pathname.startsWith(path.endsWith("/") ? path : path + "/")) {
      selected = rule;
    }
  }
  const full = policy.dangerouslyAllowFullInternetAccess;
  if (!selected && !full) return new NetworkAccessDeniedError(text);
  if (typeof method !== "string" || !token.test(method)) return new MethodNotAllowedError("", policy.allowedMethods);
  if (!full && !policy.allowedMethods.includes(method)) return new MethodNotAllowedError(method, policy.allowedMethods);
  return selected ?? unrestricted;
}
