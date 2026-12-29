import { once } from "node:events";
import { createServer, validateHeaderValue } from "node:http";
import { setTimeout as delay } from "node:timers/promises";

const HOST = "127.0.0.1";
const PROFILES = new Map([
  ["none", { rtt: 0, bytesPerSecond: 0 }],
  ["legacy-20ms", { rtt: 20, bytesPerSecond: 625_000 }],
  ["4g-80ms", { rtt: 80, bytesPerSecond: 625_000 }],
]);
const FAULTS = new Set([null, 404, 500, "truncated", "oversized", "corrupt", "stall"]);

function assetOf(path, file) {
  if (typeof path !== "string" || !path.startsWith("/") || /[?#]/.test(path)) {
    throw new TypeError("Expected an absolute HTTP asset path");
  }
  const { body, contentType = "application/wasm", cacheControl = "no-store", fault = null,
    contentEncoding, stallMs = 30_000, holdHeaders = false, holdBody = false } = file;
  if (!(body instanceof Uint8Array) || !FAULTS.has(fault) ||
      !Number.isInteger(stallMs) || stallMs < 0 || stallMs > 2_147_483_647 ||
      typeof holdHeaders !== "boolean" || typeof holdBody !== "boolean" ||
      typeof contentType !== "string" || typeof cacheControl !== "string") {
    throw new TypeError(`Invalid asset options for ${path}`);
  }
  validateHeaderValue("Content-Type", contentType);
  validateHeaderValue("Cache-Control", cacheControl);
  if (contentEncoding !== undefined && !["gzip", "br"].includes(contentEncoding)) {
    throw new TypeError("Invalid asset encoding");
  }
  if (body.length === 0 && (fault === "truncated" || fault === "corrupt")) {
    throw new TypeError(`Fault requires a nonempty asset for ${path}`);
  }
  const headers = new AbortController();
  const bodyBarrier = new AbortController();
  if (!holdHeaders) headers.abort();
  if (!holdBody) bodyBarrier.abort();
  return { body: Buffer.from(body), contentType, cacheControl, contentEncoding, fault, stallMs, headers, bodyBarrier };
}

async function awaitRelease(barrier, signal) {
  const released = AbortSignal.any([barrier.signal, signal]);
  if (!released.aborted) await once(released, "abort");
  signal.throwIfAborted();
}

async function sendBody(response, body, rate, entry, signal) {
  if (!rate) {
    response.end(body);
    entry.bytesSent = body.length;
    return;
  }
  const chunkSize = rate / 100;
  const start = performance.now();
  for (let offset = 0; offset < body.length; offset += chunkSize) {
    const chunk = body.subarray(offset, offset + chunkSize);
    const due = start + (offset + chunk.length) * 1000 / rate;
    const waitMs = Math.ceil(due - performance.now());
    if (waitMs > 0) await delay(waitMs, undefined, { signal });
    signal.throwIfAborted();
    const ready = response.write(chunk);
    entry.bytesSent += chunk.length;
    if (!ready) await once(response, "drain", { signal });
  }
  response.end();
}

/**
 * Serve a Map or record of URL paths to in-memory asset descriptors.
 * Barriers are one-shot per path. Releasing a barrier also permits future requests.
 * Log status stays at zero until headers are sent. Byte counts describe body writes.
 */
export async function createPilotServer({ files, profile = "none", port = 0 }) {
  const network = PROFILES.get(profile);
  if (!network) throw new TypeError(`Unknown pilot network profile: ${profile}`);
  if (!Number.isInteger(port) || port < 0 || port > 65_535) throw new TypeError("Invalid pilot server port");
  if (!files || typeof files !== "object" || Array.isArray(files)) {
    throw new TypeError("Expected a map or record of pilot assets");
  }
  const assets = new Map();
  for (const [path, file] of files instanceof Map ? files : Object.entries(files)) {
    assets.set(path, assetOf(path, file));
  }
  const log = [];
  const sockets = new Set();
  const server = createServer(async (request, response) => {
    const path = request.url.split("?", 1)[0];
    const asset = assets.get(path);
    const fault = asset ? asset.fault : 404;
    const entry = { path, status: 0, bytesSent: 0, contentType: null,
      startedAt: Date.now(), finishedAt: null, fault };
    log.push(entry);

    const abort = new AbortController();
    const { signal } = abort;
    response.once("close", () => abort.abort());
    try {
      if (network.rtt) await delay(network.rtt, undefined, { signal });
      if (fault === "stall") await delay(asset.stallMs, undefined, { signal });
      if (asset) await awaitRelease(asset.headers, signal);

      const status = fault === 404 || fault === 500 ? fault : 200;
      const contentType = status === 200 ? asset.contentType : "text/plain; charset=utf-8";
      let body = status === 200 ? asset.body : Buffer.from(status === 404 ? "Not found\n" : "Server error\n");
      let contentLength = body.length;
      if (fault === "truncated") {
        body = body.subarray(0, body.length - 1);
        response.setHeader("Connection", "close");
      } else if (fault === "oversized") {
        body = Buffer.concat([body, Buffer.of(0)]);
        contentLength = body.length;
      } else if (fault === "corrupt") {
        body = Buffer.from(body);
        body[0] ^= 1;
      }
      response.writeHead(status, {
        "Content-Type": contentType,
        "Cache-Control": status === 200 ? asset.cacheControl : "no-store",
        "Content-Length": contentLength,
        Vary: "Accept-Encoding",
        ...(status === 200 && asset.contentEncoding ? { "Content-Encoding": asset.contentEncoding } : {}),
      });
      response.flushHeaders();
      entry.status = status;
      entry.contentType = contentType;
      if (asset) await awaitRelease(asset.bodyBarrier, signal);
      if (request.method === "HEAD") response.end();
      else await sendBody(response, body, network.bytesPerSecond, entry, signal);
    } catch (error) {
      if (!signal.aborted) response.destroy(error);
    } finally {
      entry.finishedAt = Date.now();
    }
  });
  server.on("connection", (socket) => {
    sockets.add(socket);
    socket.once("close", () => sockets.delete(socket));
  });
  server.listen(port, HOST);
  await once(server, "listening");

  function release(path, barrier) {
    const asset = assets.get(path);
    if (!asset) throw new Error(`Unknown pilot asset: ${path}`);
    asset[barrier].abort();
  }

  let closing;
  return {
    url: `http://${HOST}:${server.address().port}`,
    get log() { return log.map((entry) => ({ ...entry })); },
    resetLog() { log.length = 0; },
    releaseHeaders(path) { release(path, "headers"); },
    releaseBody(path) { release(path, "bodyBarrier"); },
    close() {
      if (!closing) {
        closing = new Promise((resolve, reject) => {
          server.close((error) => error ? reject(error) : resolve());
          for (const socket of sockets) socket.destroy();
        });
      }
      return closing;
    },
  };
}
