import assert from "node:assert/strict";
import { getEventListeners } from "node:events";
import http from "node:http";
import { Duplex } from "node:stream";
import { test } from "node:test";
import { validate } from "../host/core/net-policy.js";
import { request } from "../host/node/network.js";

const origin = "http://a.test";
const other = "http://b.test";
const url = origin + "/v1/start";
const grant = { allowedUrlPrefixes: [origin + "/v1"], denyPrivateRanges: true };
const policy = validate(grant);
const endpoint = { address: "192.0.2.1", family: 4 };
const lookup = () => [endpoint];
const header = (name, value) => ({ name, value: Buffer.from(value) });
const redirect = (location, status = 302, body = "") => ({ status, location, body });

function sockets(t, replies) {
  const calls = [];
  t.mock.method(http.Agent.prototype, "createConnection", options => {
    const reply = replies[calls.length];
    const sent = [];
    const socket = new Duplex({
      read() {},
      write(chunk, encoding, next) { sent.push(chunk); next(); },
    });
    calls.push({ address: options.host, socket, wire: () => Buffer.concat(sent).toString("latin1") });
    setImmediate(() => {
      if (!reply || socket.destroyed) return socket.destroy();
      const { status = 200, location, body = "" } = reply;
      const lines = ["HTTP/1.1 " + status + " Result", "Connection: close"];
      if (location) lines.push("Location: " + location);
      lines.push("Content-Length: " + body.length, "", body);
      socket.push(Buffer.from(lines.join("\r\n"), "latin1"));
      socket.push(null);
    });
    return socket;
  });
  return calls;
}

test("check policy before resolving, even for a zero redirect limit", async t => {
  const calls = sockets(t, [redirect("/v1/end")]);
  const dns = t.mock.fn(lookup);
  await assert.rejects(request(validate(), { url }, null, dns), { code: "access-denied" });
  await assert.rejects(request(policy, { url, method: "PUT" }, null, dns), { code: "method-not-allowed" });
  assert.equal(dns.mock.callCount(), 0);
  await assert.rejects(request(policy, { url, maxRedirects: 0 }, null, dns),
    { code: "too-many-redirects", message: "Too many redirects (max: 0)" });
  assert.equal(dns.mock.callCount(), 1);
  assert.equal(calls.length, 1);
});

test("reject ambiguous, ungranted and malformed locations before another lookup", async t => {
  const locations = ["../v10", "//b.test/v1", "file:///v1", "http://", "//user:secret@a.test/v1",
    "bad%2f/../ok", "/v1\\ok", "/v1/%255c", "/v1/bad;param", "/v1/%00"];
  const calls = sockets(t, locations.map(s => redirect(s)));
  const dns = t.mock.fn(lookup);
  for (const location of locations) {
    await assert.rejects(request(policy, { url }, null, dns), e => {
      assert.equal(e.code, "redirect-denied", location);
      assert.doesNotMatch(e.stack + Buffer.from(e.detail), /secret/);
      return true;
    });
  }
  assert.equal(calls.length, locations.length);
  assert.equal(dns.mock.callCount(), calls.length);
});

test("resolve anew on the same origin and pin only checked addresses even with broad access", async t => {
  const calls = sockets(t, [redirect("second"), redirect("third")]);
  const answers = [endpoint.address, "192.0.2.2", "127.1.2.3"];
  const dns = t.mock.fn(() => [{ address: answers.shift(), family: 4 }]);
  const full = validate({ dangerouslyAllowFullInternetAccess: true, denyPrivateRanges: true });
  await assert.rejects(request(full, { url }, null, dns), { code: "access-denied" });
  await assert.rejects(request(full, { url }, null, () => { throw Error("secret"); }), e => {
    assert.equal(e.code, "access-denied");
    assert.doesNotMatch(e.stack + Buffer.from(e.detail), /secret/);
    return true;
  });
  assert.equal(dns.mock.callCount(), 3);
  assert.deepEqual(calls.map(c => c.address), [endpoint.address, "192.0.2.2"]);
});

test("scope overrides to each prefix and permanently strip credentials on origin change", async t => {
  const calls = sockets(t, [
    redirect("private/next"), redirect("../public"), redirect("//b.test/"), redirect(url), {},
  ]);
  const config = validate({ allowedUrlPrefixes: [
    origin,
    { url: origin + "/v1/private", transform: [
      { headers: { Authorization: "private", "X-Key": "first" } },
      { headers: { "x-key": "last" } },
    ] },
    { url: other, transform: [{ headers: { "X-B": "destination" } }] },
  ] });
  const headers = [header("aUThorization", "caller"), header("Cookie", "user"), header("Proxy-Authorization", "proxy"),
    header("X-Key", "one"), header("x-KEY", "two"), header("Accept", "text/plain")];
  const original = headers.map(h => ({ ...h, value: Buffer.from(h.value) }));
  const result = await request(config, { url, headers }, null, lookup);
  assert.deepEqual(headers, original);
  assert.equal(result.url, url);
  assert.deepEqual(result.redirectChain.map(h => h.url), [url, origin + "/v1/private/next", origin + "/v1/public", other + "/"]);
  for (const hop of result.redirectChain) {
    assert.equal(hop.statusText, "Result");
    assert.deepEqual(hop.headers.map(h => h.name), ["connection", "location", "content-length"]);
    assert.equal(Object.hasOwn(hop, "body"), false);
  }
  const wires = calls.map(c => c.wire());
  assert.match(wires[1], /Authorization: private\r\nx-key: last\r\n/);
  assert.doesNotMatch(wires[1], /caller|first|one\r\n|two\r\n/);
  for (const i of [0, 2]) {
    assert.match(wires[i], /aUThorization: caller/);
    assert.match(wires[i], /X-Key: one\r\nx-KEY: two/);
    assert.doesNotMatch(wires[i], /private\r\n|last/);
  }
  for (const i of [3, 4]) {
    assert.doesNotMatch(wires[i], /Authorization:|cookie:|x-key:/i);
    assert.match(wires[i], /Accept: text\/plain/);
  }
  assert.match(wires[3], /X-B: destination/);
  assert.doesNotMatch(wires[4], /destination/);
});
