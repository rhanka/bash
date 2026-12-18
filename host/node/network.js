import { latin1FromBytes, utf8 } from "../core/bytes.js";
import { RedirectNotAllowedError, ResponseTooLargeError, TooManyRedirectsError } from "../core/net-errors.js";
import { exchange } from "./net-request.js";
import { resolveTarget } from "./net-address.js";
import { decide, validate } from "../core/net-policy.js";

// Always start from caller fields, never the previous hop's transformed list.
function applyHeaders(fields, rules) {
  if (!rules.length) return fields;
  const overrides = new Map();
  for (const rule of rules) {
    for (const [name, value] of Object.entries(rule.headers)) {
      overrides.set(name.toLowerCase(), { name, value });
    }
  }
  return fields.filter(h => !overrides.has(h.name.toLowerCase())).concat([...overrides.values()]);
}

// Keep the raw path for decide(). URL resolution alone would fold backslashes
// and could erase a forbidden escape followed by a parent segment.
function redirectUrl(base, location) {
  if (/^[a-z][a-z0-9+.-]*:/i.test(location)) return location;
  if (location.startsWith("//")) return base.protocol + location;
  if (location.startsWith("/")) return base.origin + location;
  const path = base.origin + base.pathname;
  if (location.startsWith("?")) return path + location;
  if (!location || location.startsWith("#")) return path + base.search + location;
  return path.slice(0, path.lastIndexOf("/") + 1) + location;
}

function timedOut() {
  return Object.assign(new Error("The operation was aborted"), { code: "timeout" });
}

async function follow(policy, req, signal, deadline, lookup, remaining) {
  let { url, method = "GET", body, headers = [] } = req;
  if (url instanceof URL) url = url.href;
  const max = Math.min(policy.maxRedirects, req.maxRedirects ?? policy.maxRedirects);
  const redirectChain = [];
  let previous;
  function timeLeft() {
    signal.throwIfAborted();
    const left = Math.ceil(deadline - performance.now());
    if (left <= 0) throw timedOut();
    return left;
  }

  for (;;) {
    timeLeft();
    const rule = decide(policy, url, method);
    if (rule instanceof Error) {
      if (previous && rule.code === "access-denied") {
        const parsed = URL.parse(url);
        throw new RedirectNotAllowedError(parsed && !parsed.username && !parsed.password ? parsed.href : "<invalid URL>");
      }
      throw rule;
    }
    const current = new URL(url);
    if (previous && previous.origin !== current.origin) {
      // Even custom fields may carry credentials. Retain only negotiation
      // and body metadata, including on a later return to the first origin.
      headers = headers.filter(h => /^(accept(-encoding|-language)?|user-agent|content-(type|language|encoding))$/i.test(h.name));
    }
    timeLeft();
    const target = await resolveTarget(current, policy.denyPrivateRanges, lookup);
    timeLeft();
    const outgoing = applyHeaders(headers, rule.transform);
    const reply = await exchange(target, {
      url: current.href, method, headers: outgoing, body, timeoutMs: timeLeft(),
    }, signal, remaining);
    timeLeft();
    const { status, statusText, headers: received } = reply;
    const location = received.find(h => h.name === "location");
    if (req.followRedirects === false || !location || ![301, 302, 303, 307, 308].includes(status)) {
      return { ...reply, redirectChain };
    }
    if (redirectChain.length >= max) throw new TooManyRedirectsError(max);
    remaining -= reply.body.length;
    redirectChain.push({ url: reply.url, status, statusText, headers: received });
    if (((status === 301 || status === 302) && method === "POST") ||
        (status === 303 && method !== "HEAD" && method !== "GET")) {
      method = "GET";
      body = undefined;
      headers = headers.filter(h => !/^content-/i.test(h.name));
    }
    previous = current;
    url = redirectUrl(current, latin1FromBytes(location.value));
  }
}

/** One deadline includes imports and DNS. A late resolver cannot start an exchange.
 * Reject with explicit WIT detail only for public policy and transport failures. */
export async function request(policy, req, signal, lookup) {
  const timeout = req.timeoutMs ?? policy.timeoutMs;
  const ms = Math.min(policy.timeoutMs, timeout || 30000);
  const cap = Math.min(policy.maxResponseSize, Number(req.maxResponseBytes ?? policy.maxResponseSize));
  const deadline = performance.now() + ms;
  const controller = new AbortController();
  const stop = controller.signal;
  const cancel = () => controller.abort(signal.reason?.name === "TimeoutError"
    ? timedOut() : new DOMException("The operation was aborted", "AbortError"));
  const timer = setTimeout(() => controller.abort(timedOut()), ms);
  signal?.addEventListener("abort", cancel, { once: true });
  try {
    if (signal?.aborted) cancel();
    stop.throwIfAborted();
    const aborted = new Promise((_, reject) => {
      stop.addEventListener("abort", () => reject(stop.reason), { once: true });
    });
    return await Promise.race([follow(policy, req, stop, deadline, lookup, cap), aborted]);
  } catch (error) {
    if (stop.aborted) error = stop.reason;
    if (error.name === "AbortError") throw error;
    if (error.code === "response-too-large") {
      error = new ResponseTooLargeError(cap);
    } else if (!["access-denied", "method-not-allowed", "redirect-denied", "too-many-redirects", "timeout"].includes(error.code)) {
      error = Object.assign(new Error("fetch failed"), { code: "network" });
    }
    error.detail = utf8(error.message);
    throw error;
  } finally {
    clearTimeout(timer);
    signal?.removeEventListener("abort", cancel);
  }
}

export function networkHandler(config) {
  const policy = validate(config);
  return (req, signal) => request(policy, req, signal);
}
