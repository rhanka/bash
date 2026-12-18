// Internal transport supplied by the granted shell. It sees a copy of the request
// and an abort signal, never a resource handle. No global fetch fallback.
import { utf8, utf8Length } from "./bytes.js";

function failed(code = "network", detail = utf8("fetch failed")) {
  return { code, detail };
}

// Canonical list strides are 16 for headers and 28 for redirect heads.
function checked(B, reply) {
  let left = B.headroom / 2;
  const field = (v) => {
    if (v.length > B.limits.maxStringLength) throw "maxStringLength";
    if (v.length > left) throw "headroom";
    const n = typeof v === "string" ? utf8Length(v) : v.length;
    if (n > B.limits.maxStringLength) throw "maxStringLength";
    if ((left -= n) < 0) throw "headroom";
  };
  if (Object.hasOwn(reply, "code")) {
    field(reply.detail);
    return { tag: "net-failed", val: reply };
  }
  const head = (h) => {
    field(h.url);
    field(h.statusText);
    for (const { name, value } of h.headers) {
      left -= 16;
      field(name);
      field(value);
    }
  };
  head(reply);
  for (const hop of reply.redirectChain) {
    left -= 28;
    head(hop);
  }
  const { status, statusText, url, headers, redirectChain } = reply;
  return { tag: "fetched", val: { status, statusText, url, headers, redirectChain } };
}

export function* serveFetch(x, { epoch, req: { val } }, ext, CHUNK, cancelReason) {
  const { B, fiber, inst } = x;
  const cancel = cancelReason(x);
  if (cancel) return { cancel };
  const body = new Uint8Array(Number(val.inputLen));
  for (let i = 0, next = CHUNK; i < body.length;) {
    const c = inst.call(() => fiber.readCallInput(epoch, 0, Math.min(CHUNK, body.length - i)));
    if (!c.length) return { outcome: { tag: "denied" } };
    body.set(c, i);
    i += c.length;
    if (i >= next) {
      next += CHUNK;
      yield { tick: true };
    }
    const cancel = cancelReason(x);
    if (cancel) return { cancel };
  }
  const served = yield* ext.serveExtension(x, async (scope) => {
    try {
      return await scope.guard(B.fetchHandler)({ ...val, body }, scope.signal);
    } catch (e) {
      // Only explicit wire details can reach the sandbox. Never expose exception messages.
      if (e?.detail instanceof Uint8Array) return failed(e.code, e.detail);
      throw e;
    }
  }, failed());
  if (served.cancel) return served;
  let reply = served.outcome;
  if (reply.body?.length > val.maxResponseBytes) reply = failed("response-too-large", new Uint8Array());
  let outcome;
  try {
    outcome = checked(B, reply);
  } catch (limit) {
    return { outcome: { tag: "limit-exceeded", val: limit } };
  }
  if (outcome.tag === "fetched") {
    const data = reply.body;
    for (let i = 0; i < data.length; i += CHUNK) {
      if (i) yield { tick: true };
      const cancel = cancelReason(x);
      if (cancel) return { cancel };
      inst.call(() => fiber.pushCallData(epoch, "body", data.subarray(i, i + CHUNK)));
    }
  }
  return { outcome };
}
