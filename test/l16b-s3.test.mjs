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
const field = (name, value) => ({ name, value: Buffer.from(value, "latin1") });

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
