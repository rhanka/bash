import { lazyBuiltin } from "./host-paths.js";
import { latin1FromBytes, unsafeBytesFromLatin1 } from "../core/bytes.js";
import { ResponseTooLargeError } from "../core/net-errors.js";

function failure(code = "network", message = "fetch failed") {
  return Object.assign(new Error(message), { code });
}

function timeout() {
  return failure("timeout", "The operation was aborted");
}

function cancelled(signal) {
  return signal.reason?.name === "TimeoutError" ? timeout() : new DOMException("The operation was aborted", "AbortError");
}

// The validated URL controls the authority. Only the transport controls framing.
function fields(host, method, headers, length) {
  const list = ["Host", host, "Connection", "close"];
  for (const { name, value } of headers) {
    if (/^(host|connection|content-length|transfer-encoding|upgrade|expect|trailer|proxy-connection)$/i.test(name)) continue;
    list.push(name, typeof value === "string" ? value : latin1FromBytes(value));
  }
  if (length || /^(POST|PUT|PATCH)$/.test(method)) list.push("Content-Length", String(length));
  return list;
}

function response(res, url, body) {
  const headers = [];
  const pairs = res.rawHeaders;
  for (let i = 0; i < pairs.length; i += 2) {
    headers.push({ name: pairs[i].toLowerCase(), value: unsafeBytesFromLatin1(pairs[i + 1]) });
  }
  return { status: res.statusCode, statusText: res.statusMessage, url, headers, body };
}

/**
 * One N2 endpoint and one WIT request plus body. N4 supplies the remaining
 * byte budget and deadline signal across hops. Never follow Location here.
 */
export async function exchange(target, request, signal, cap = 10 * 1024 * 1024) {
  const { isIP } = lazyBuiltin("node:net");
  const { address, family } = target;
  const { method = "GET", headers = [], body, timeoutMs = 30000 } = request;
  if (signal?.aborted) throw cancelled(signal);
  const url = URL.parse(request.url);
  if (request.maxResponseBytes != null && request.maxResponseBytes < cap) cap = request.maxResponseBytes;
  if (typeof cap === "bigint") cap = Number(cap);
  const tls = url?.protocol === "https:";
  if ((!tls && url?.protocol !== "http:") || url.username || url.password ||
      !family || family !== isIP(address) || !Number.isSafeInteger(cap) || cap < 0 ||
      !Number.isInteger(timeoutMs) || timeoutMs > 0x7fffffff || /^CONNECT$/i.test(method)) throw failure();
  const deadline = performance.now() + timeoutMs;
  const client = lazyBuiltin(tls ? "node:https" : "node:http");
  if (signal?.aborted) throw cancelled(signal);
  if (performance.now() >= deadline) throw timeout();

  return new Promise((resolve, reject) => {
    let req, done = false;
    const timer = setTimeout(() => finish(timeout()), deadline - performance.now());
    const abort = () => finish(cancelled(signal));
    const fail = () => { if (!done) finish(failure()); };
    function finish(error, result) {
      if (done) return;
      done = true;
      clearTimeout(timer);
      signal?.removeEventListener("abort", abort);
      if (error) {
        req?.destroy();
        reject(error);
      } else resolve(result);
    }

    function receive(res) {
      res.on("error", fail);
      res.on("aborted", fail);
      const length = res.headers["content-length"];
      if (method !== "HEAD" && res.statusCode !== 304 && res.statusCode !== 204 && Number(length) > cap) {
        return finish(new ResponseTooLargeError(cap));
      }

      let bytes = new Uint8Array(0), used = 0;
      res.on("data", chunk => {
        if (done) return;
        if (chunk.length > cap - used) return finish(new ResponseTooLargeError(cap));
        // Do not retain a list of arbitrarily many tiny chunks, or preallocate
        // from an untrusted Content-Length.
        if (used + chunk.length > bytes.length) {
          const size = Math.max(4096, used + chunk.length, 2 * bytes.length);
          try {
            const next = new Uint8Array(Math.min(size, cap));
            next.set(bytes);
            bytes = next;
          } catch {
            return fail();
          }
        }
        bytes.set(chunk, used);
        used += chunk.length;
      });
      res.on("end", () => {
        if (done) return;
        if (!res.complete) return fail();
        if (performance.now() >= deadline) return finish(timeout());
        finish(null, response(res, url.href, bytes.subarray(0, used)));
      });
    }

    signal?.addEventListener("abort", abort, { once: true });
    try {
      // Numeric hostname bypasses DNS. An isolated agent cannot reuse a
      // socket from another decision. Never use an IP literal as TLS SNI.
      const outgoing = fields(url.host, method, headers, body?.length ?? 0);
      if (performance.now() >= deadline) return finish(timeout());
      req = client.request({
        hostname: address, family, agent: false, port: url.port || (tls ? 443 : 80),
        servername: isIP(url.hostname) || url.hostname.startsWith("[") ? "" : url.hostname,
        rejectUnauthorized: true, method, path: url.pathname + url.search,
        headers: outgoing,
      }, receive);
      req.on("error", fail);
      req.on("close", fail);
      req.end(body);
    } catch {
      fail();
    }
  });
}
