import assert from "node:assert/strict";
import { getEventListeners } from "node:events";
import http from "node:http";
import https from "node:https";
import { Duplex } from "node:stream";
import { test } from "node:test";
import { resolveTarget } from "../host/node/net-address.js";
import { exchange } from "../host/node/net-request.js";
import { ResponseTooLargeError } from "../host/core/net-errors.js";

const url = "http://origin.test:8080/v1/a?x=1";
const target = { address: "192.0.2.3", family: 4 };
const network = { code: "network", message: "fetch failed" };
const timeout = { code: "timeout", message: "The operation was aborted" };

// Exercise the real request writer and response parser without opening a socket.
function sockets(t, reply) {
  const calls = [];
  for (const transport of [http, https]) {
    t.mock.method(transport.Agent.prototype, "createConnection", function (options) {
      const sent = [];
      const socket = new Duplex({
        read() {},
        write(chunk, encoding, next) { sent.push(chunk); next(); },
      });
      calls.push({ transport, agent: this, options, socket, sent });
      setImmediate(() => {
        if (socket.destroyed) return;
        if (typeof reply === "function") return reply(socket);
        socket.push(Buffer.from(reply, "latin1"));
        socket.push(null);
      });
      return socket;
    });
  }
  return calls;
}

const empty = "HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";
const field = (name, value) => ({ name, value: Uint8Array.from(Buffer.from(value, "latin1")) });

test("pin the checked DNS answer while retaining the HTTPS origin and port", async t => {
  const calls = sockets(t, empty);
  const url = "https://origin.test:8443/path?q=s%20t#ignored";
  let lookups = 0;
  const lookup = () => [++lookups === 1 ? target : { address: "127.0.0.1", family: 4 }];
  const endpoint = await resolveTarget(url, true, lookup);
  const headers = [
    field("Host", "elsewhere.test"), field("CONNECTION", "keep-alive"),
    field("Transfer-Encoding", "chunked"), field("content-length", "0"),
    field("X-Test", "one"), field("X-Test", "two"),
  ];
  const body = Uint8Array.of(0, 255, 128);
  for (let i = 0; i < 2; i++) {
    await exchange(endpoint, { url, method: "PATCH", body, headers });
  }
  assert.equal(lookups, 1);
  assert.equal(calls.length, 2);
  assert.notEqual(calls[0].agent, calls[1].agent);
  for (const { transport, options, agent, sent } of calls) {
    assert.equal(transport, https);
    assert.equal(options.host, target.address);
    assert.equal(options.family, target.family);
    assert.equal(Number(options.port), 8443);
    assert.equal(options.servername, "origin.test");
    assert.equal(options.rejectUnauthorized, true);
    assert.equal(agent.keepAlive, false);
    const wire = Buffer.concat(sent);
    assert.equal(wire.subarray(0, -3).toString(), [
      "PATCH /path?q=s%20t HTTP/1.1", "Host: origin.test:8443", "Connection: close",
      "X-Test: one", "X-Test: two", "Content-Length: 3", "", "",
    ].join("\r\n"));
    assert.deepEqual(wire.subarray(-3), Buffer.from(body));
  }
});

test("literal IPv6 uses brackets in Host only and sends no SNI", async t => {
  const calls = sockets(t, empty);
  const url = "https://[2001:db8::1]/v1/ok";
  await exchange(await resolveTarget(url, false), { url });
  const [{ options, sent }] = calls;
  assert.equal(options.host, "2001:db8::1");
  assert.equal(options.family, 6);
  assert.equal(options.servername, "");
  assert.match(Buffer.concat(sent).toString(), /Host: \[2001:db8::1\]\r\n/);
});

test("redirect is returned once with duplicate fields in wire order and binary body", async t => {
  const calls = sockets(t, [
    "HTTP/1.1 302 Try Here", "Set-Cookie: x=1", "Location: /other", "Set-Cookie: y=2",
    "X-Byte: \xff", "Content-Length: 2", "", "\x00\xff",
  ].join("\r\n"));
  const reply = await exchange(target, { url, followRedirects: true }, undefined, 2);
  assert.equal(calls.length, 1);
  assert.equal(calls[0].transport, http);
  for (const { value } of reply.headers) assert.equal(value.buffer.byteLength, value.length);
  assert.deepEqual(reply, {
    status: 302, statusText: "Try Here", url, body: Uint8Array.of(0, 255),
    headers: [
      field("set-cookie", "x=1"), field("location", "/other"), field("set-cookie", "y=2"),
      field("x-byte", "\xff"), field("content-length", "2"),
    ],
  });
});

test("reject bad endpoints, unsupported URLs and invalid fields without leaking secrets", async t => {
  const calls = sockets(t, empty);
  for (const endpoint of [{ address: "other.test", family: 4 }, { ...target, family: 6 }]) {
    await assert.rejects(exchange(endpoint, { url }), network);
  }
  for (const request of [
    { url: "ftp://origin.test/" }, { url: "https://user:secret@origin.test/" },
    { url, method: "CONNECT" }, { url, headers: [field("Auth", "secret\r\nInjected: 1")] },
  ]) {
    await assert.rejects(exchange(target, request), error => {
      assert.equal(error.code, "network");
      assert.equal(error.message, "fetch failed");
      assert.doesNotMatch(error.stack, /secret/);
      assert.equal(error.cause, undefined);
      return true;
    });
  }
  assert.equal(calls.length, 0);
});

test("bound chunked bodies by bytes across chunks, including the WIT request cap", async t => {
  const calls = sockets(t, socket => {
    socket.push("HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n1000\r\n");
    socket.push(Buffer.alloc(4096, 65));
    setImmediate(() => socket.push("\r\n1\r\n!\r\n0\r\n\r\n"));
  });
  const { body } = await exchange(target, { url }, undefined, 4097);
  assert.deepEqual(Buffer.from(body), Buffer.from("A".repeat(4096) + "!"));
  for (const [cap, maxResponseBytes] of [[4096, 8192n], [8192, 4096n]]) {
    await assert.rejects(exchange(target, { url, maxResponseBytes }, undefined, cap), error => {
      assert.ok(error instanceof ResponseTooLargeError);
      assert.equal(error.code, "response-too-large");
      assert.equal(error.message, "Response body too large (max: 4096 bytes)");
      assert.equal(error.body, undefined);
      return true;
    });
    assert.ok(calls.at(-1).socket.destroyed);
  }
});

test("zero cap allows HEAD metadata but aborts a declared nonempty GET before body", async t => {
  const calls = sockets(t, socket => {
    socket.push("HTTP/1.1 200 OK\r\nContent-Length: 1\r\n\r\n");
  });
  const res = await exchange(target, { url, method: "HEAD" }, undefined, 0);
  assert.equal(res.body.length, 0);
  assert.deepEqual(res.headers, [field("content-length", "1")]);
  await assert.rejects(exchange(target, { url }, undefined, 0), ResponseTooLargeError);
  assert.ok(calls[1].socket.destroyed);
});

test("premature close rejects even after data was received", async t => {
  sockets(t, "HTTP/1.1 200 OK\r\nContent-Length: 5\r\n\r\nabc");
  await assert.rejects(exchange(target, { url }), network);
});

test("absolute deadline covers connection and streaming even during progress", async t => {
  const calls = sockets(t, socket => {
    socket.push("HTTP/1.1 200 OK\r\nContent-Length: 10000\r\n\r\n");
    const timer = setInterval(() => socket.push("a"), 5);
    socket.once("close", () => clearInterval(timer));
  });
  await assert.rejects(exchange(target, { url, timeoutMs: 0 }), timeout);
  assert.equal(calls.length, 0);
  await assert.rejects(exchange(target, { url, timeoutMs: 50 }), timeout);
  assert.ok(calls[0].socket.destroyed);
});

test("cancellation closes the socket and detaches listeners without exposing the reason", async t => {
  const controller = new AbortController();
  const { signal } = controller;
  const calls = sockets(t, socket => {
    socket.push("HTTP/1.1 200 OK\r\nContent-Length: 3\r\n\r\na");
    setImmediate(() => controller.abort(new Error("private")));
  });
  const aborted = { name: "AbortError", message: "The operation was aborted" };
  await assert.rejects(exchange(target, { url }, signal), aborted);
  assert.ok(calls[0].socket.destroyed);
  assert.deepEqual(getEventListeners(signal, "abort"), []);
  await assert.rejects(exchange(target, { url }, signal), aborted);
  await assert.rejects(exchange(target, { url }, AbortSignal.abort(new DOMException("", "TimeoutError"))), timeout);
  assert.equal(calls.length, 1);
});

test("completion releases the caller's abort listener on every hop", async t => {
  sockets(t, empty);
  const { signal } = new AbortController();
  for (let i = 0; i < 12; i++) {
    const res = await exchange(target, { url }, signal, 0);
    assert.equal(res.body.length, 0);
    assert.deepEqual(getEventListeners(signal, "abort"), []);
  }
});
