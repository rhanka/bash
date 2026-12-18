import assert from "node:assert/strict";
import { test } from "node:test";
import { resolveTarget } from "../host/node/net-address.js";

const origin = "https://example.test:8443/a?x=1";
const v4 = { address: "8.8.4.4", family: 4 };
const v6 = { address: "2606:4700:4700::1111", family: 6 };
const denied = { name: "NetworkAccessDeniedError", code: "access-denied" };
const blocked = { ...denied, message: /private\/loopback IP address blocked/ };

test("literals are normalized before filtering and never sent to DNS", async () => {
  let calls = 0;
  const lookup = () => { calls++; return [v4]; };
  for (const host of [
    "127.1", "0177.0.0.1", "0X7f000001", "2130706433", "%31%32%37.0.0.1.",
    "0xa000001", "[::1]", "[::ffff:127.0.0.1]", "[0:0:0:0:0:FFFF:A00:1]",
  ]) {
    await assert.rejects(resolveTarget("http://" + host, true, lookup), blocked, host);
  }
  assert.deepEqual(await resolveTarget("http://127.1", false, lookup), { address: "127.0.0.1", family: 4 });
  assert.deepEqual(await resolveTarget(new URL("https://[" + v6.address + "]:8443"), true, lookup), v6);
  assert.deepEqual(await resolveTarget("http://[::ffff:8.8.4.4]", true, lookup),
    { address: "::ffff:808:404", family: 6 });
  for (const url of ["", "http://[::", "file:///x", "ftp://example.test", "http://256.1.1.1"]) {
    await assert.rejects(resolveTarget(url, false, lookup), denied);
  }
  assert.equal(calls, 0);
});

test("private, metadata and local ranges apply equally to answers and mapped addresses", async () => {
  for (const ip of [
    "0.0.0.0", "0.255.255.255", "10.0.0.0", "10.255.255.255", "100.64.0.0", "100.127.255.255",
    "100.100.100.200", "127.255.255.255", "168.63.129.16", "169.254.0.0", "169.254.169.254",
    "169.254.255.255", "172.16.0.0", "172.31.255.255", "192.168.0.0", "192.168.255.255",
    "224.0.0.1", "255.255.255.255",
  ]) {
    for (const address of [ip, "::FFFF:" + ip, "::ffff:0:" + ip, "64:ff9b::" + ip]) {
      const record = { address, family: address === ip ? 4 : 6 };
      await assert.rejects(resolveTarget(origin, true, () => [record]), blocked, address);
      assert.deepEqual(await resolveTarget(origin, false, () => [record]), record);
    }
  }
  for (const address of [
    "::", "0:0:0:0:0:0:0:1", "::127.0.0.1", "fc00::", "fdff:ffff::1", "fd00:ec2::254",
    "fe80::", "febf:ffff::1", "fec0::1", "ff02::1", "::ffff:a9fe:a9fe", "64:ff9b:1::1",
  ]) {
    await assert.rejects(resolveTarget(origin, true, () => [{ address, family: 6 }]), blocked, address);
  }
});

test("adjacent addresses outside the blocked ranges remain usable", async () => {
  for (const ip of [
    "9.255.255.255", "11.0.0.0", "100.63.255.255", "100.128.0.0", "126.255.255.255",
    "128.0.0.0", "168.63.129.17", "169.253.255.255", "169.255.0.0", "172.15.255.255",
    "172.32.0.0", "192.167.255.255", "192.169.0.0",
  ]) {
    for (const address of [ip, "::ffff:" + ip, "::ffff:0:" + ip, "64:ff9b::" + ip]) {
      const record = { address, family: address === ip ? 4 : 6 };
      assert.deepEqual(await resolveTarget(origin, true, () => [record]), record);
    }
  }
});

test("the first validated address is pinned once per hop, independent of mutable records", async () => {
  const answer = { ...v6, ttl: 3 };
  const url = new URL(origin);
  let calls = 0;
  const lookup = async (name, options) => {
    calls++;
    assert.equal(name, "example.test");
    assert.equal(options.all, true);
    return [answer, v4];
  };
  const target = await resolveTarget(url, true, lookup);
  assert.equal(calls, 1);
  assert.ok(Object.isFrozen(target));
  assert.throws(() => { target.family = 4; }, TypeError);
  answer.address = "::1";
  url.hostname = "other.test";
  assert.deepEqual(target, v6);
  await assert.rejects(resolveTarget(origin, true, lookup), blocked);
  assert.equal(calls, 2);
  assert.deepEqual(target, v6);
});

test("one bad record rejects the entire hop even after a batch of public answers", async () => {
  const local = { address: "::ffff:7f00:1", family: 6 };
  for (const answers of [[v4, local], [local, v6], [...Array(512).fill(v6), local]]) {
    await assert.rejects(resolveTarget(origin, true, async () => answers), blocked);
  }
});

test("large answer sets yield to pending timers without publishing a partial result", async () => {
  let yielded = false;
  setImmediate(() => { yielded = true; });
  const records = Array(513).fill(v4);
  const target = await resolveTarget(origin, true, () => records);
  assert.ok(yielded);
  assert.deepEqual(target, v4);
});

test("failed or malformed DNS answers fail closed even with private ranges allowed", async () => {
  const failure = { ...denied, message: "Network access denied: DNS resolution failed" };
  for (const answers of [
    null, [], v4, [null], [v4, {}], [{ address: v4.address, family: 6 }],
    [{ address: v6.address, family: "6" }], [{ address: "bad", family: 0 }],
    [{ address: "127.1", family: 4 }], [{ address: "example.test", family: 4 }],
    [{ address: "fe80::1%eth0", family: 6 }], [{ address: ["::1"], family: 6 }],
  ]) {
    await assert.rejects(resolveTarget(origin, false, () => answers), failure);
  }
  for (const lookup of [
    () => { throw new Error("resolver detail"); },
    async () => { throw new Error("resolver detail"); },
  ]) await assert.rejects(resolveTarget(origin, false, lookup), failure);
});

test("denial diagnostics omit URL credentials and resolved addresses", async () => {
  const url = new URL(origin);
  url.username = "user";
  url.password = "secret";
  await assert.rejects(resolveTarget(url, true, () => [{ address: "10.0.0.1", family: 4 }]), {
    ...denied, message: "Network access denied: private/loopback IP address blocked: " + origin,
  });
  assert.equal(url.password, "secret");
});
