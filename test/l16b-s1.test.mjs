import assert from "node:assert/strict";
import { test } from "node:test";
import { decide, validate } from "../host/core/net-policy.js";
import {
  MethodNotAllowedError, NetworkAccessDeniedError, RedirectNotAllowedError,
  ResponseTooLargeError, TooManyRedirectsError,
} from "../host/core/net-errors.js";

const origin = "https://example.test";
const url = origin + "/v1";
const scoped = validate({ allowedUrlPrefixes: [url] });
const full = validate({ dangerouslyAllowFullInternetAccess: true, denyPrivateRanges: true });

test("an empty policy never grants a URL, even for default methods", () => {
  const policy = validate({});
  assert.deepEqual(policy, {
    allowedUrlPrefixes: [], allowedMethods: ["GET", "HEAD"], maxRedirects: 20,
    timeoutMs: 30000, maxResponseSize: 10485760, denyPrivateRanges: false,
    dangerouslyAllowFullInternetAccess: false,
  });
  for (const method of ["GET", "HEAD", "POST"]) {
    assert.ok(decide(policy, url, method) instanceof NetworkAccessDeniedError);
  }
  assert.throws(() => validate(Object.create({ dangerouslyAllowFullInternetAccess: true })), TypeError);
});

test("check caps at the host and wire boundaries before use", () => {
  for (const [key, min, max] of [
    ["timeoutMs", 1, 0x7fffffff], ["maxRedirects", 0, 0xffffffff],
    ["maxResponseSize", 0, Number.MAX_SAFE_INTEGER],
  ]) {
    for (const n of [min, max]) assert.equal(validate({ [key]: n })[key], n);
    for (const n of [min - 1, max + 1, NaN, Infinity, 1.1, "1", null, false]) {
      assert.throws(() => validate({ [key]: n }), TypeError);
    }
  }
});

test("reject malformed or unsupported options synchronously, even with broad access", () => {
  for (const bad of [null, 0, true, [], "https", new Date()]) assert.throws(() => validate(bad), TypeError);
  for (const options of [
    { denyPrivateRanges: 1 }, { dangerouslyAllowFullInternetAccess: "true" },
    { allowedMethods: "GET" }, { allowedMethods: ["GET", "TRACE"] }, { allowedMethods: [null] },
    { allowedMethods: Array(1) }, { allowedUrlPrefixes: url }, { allowedUrlPrefixes: [{}] },
    { allowedUrlPrefixes: [new URL(url)] }, { allowedUrlPrefixes: [null] },
  ]) assert.throws(() => validate({ dangerouslyAllowFullInternetAccess: true, ...options }), TypeError);
  for (const suffix of ["?x", "#", "/..", "/%2e.", "/./child"]) {
    assert.throws(() => validate({ allowedUrlPrefixes: [url + suffix] }), TypeError);
  }
});

test("only parsed HTTP(S) origins and exact paths or descendants match", () => {
  for (const target of [url, url + "/", url + "/sub?next=%2F;x", url + "#here",
    "HTTPS://EXAMPLE.TEST:443/v1/sub", new URL(url)]) {
    assert.equal(decide(scoped, target), scoped.allowedUrlPrefixes[0]);
  }
  for (const target of ["http://example.test/v1", origin + ":444/v1", origin + ".other/v1",
    origin + "/V1", url + "0", url + "-admin", url + "/../other", url + "/%2E%2e/other"]) {
    assert.ok(decide(scoped, target) instanceof NetworkAccessDeniedError);
  }
  const root = validate({ allowedUrlPrefixes: [origin] });
  assert.equal(decide(root, url), root.allowedUrlPrefixes[0]);
});

test("ambiguous URLs cannot be configured or requested under any grant", () => {
  for (const target of ["example.test", "/v1", "http://", "https:///a", "https:example.test",
    "ftp://example.test", "file:///etc", "https://name:pwd@example.test/v1", origin + ":65536",
    ...[";param", "\\x", "\r\n", "%", "%00", "%2f", "%5C", "%3b", "%252F", "%c0%af",
      "%25%32%66", "%2F/../ok"].map(s => url + "/" + s)]) {
    assert.throws(() => validate({ allowedUrlPrefixes: [target] }), TypeError, target);
    for (const policy of [scoped, full]) {
      assert.ok(decide(policy, target) instanceof NetworkAccessDeniedError, target);
    }
  }
});

test("method lists replace defaults and broad access preserves address checks", () => {
  const allowedMethods = ["POST", "PUT", "DELETE", "PATCH", "OPTIONS"];
  const policy = validate({ allowedMethods, allowedUrlPrefixes: [url] });
  for (const method of allowedMethods) assert.equal(decide(policy, url, method), policy.allowedUrlPrefixes[0]);
  assert.ok(decide(policy, url, "GET") instanceof MethodNotAllowedError);
  assert.ok(decide(validate({ allowedMethods: [], allowedUrlPrefixes: [url] }), url) instanceof MethodNotAllowedError);
  assert.deepEqual(decide(full, url, "PROPFIND").transform, []);
  assert.ok(decide(full, url, "GET\r\n") instanceof MethodNotAllowedError);
  assert.equal(full.denyPrivateRanges, true);
});

test("transform records and header fields must be well formed and cannot leak in errors", () => {
  for (const transform of [null, {}, [null], [{}], [{ headers: null }], [{ headers: [] }],
    [{ headers: {}, other: true }], [{ headers: { "Bad Name": "secret" } }],
    [{ headers: { x: true } }], [{ headers: { x: "secret\r\ny: two" } }]]) {
    assert.throws(() => validate({ allowedUrlPrefixes: [{ url, transform }] }),
      e => e instanceof TypeError && !e.message.includes("secret"));
  }
});

test("each hop selects only its own frozen transforms, independent of caller mutations", () => {
  const headers = { Authorization: "secret" };
  const transform = [{ headers }, { headers: { "X-Demo": "fixed" } }];
  const config = {
    allowedMethods: ["GET"],
    allowedUrlPrefixes: [origin, { url, transform }, url, url + "/public/"],
  };
  const policy = validate(config);
  headers.Authorization = "changed";
  transform.length = 0;
  config.allowedMethods.push("POST");
  config.allowedUrlPrefixes[1].url = "https://other.test";
  config.allowedUrlPrefixes.length = 0;
  const rule = decide(policy, url + "/child");
  assert.equal(rule, policy.allowedUrlPrefixes[1]);
  assert.equal(rule.transform[0].headers.Authorization, "secret");
  assert.equal(rule.transform[1].headers["X-Demo"], "fixed");
  for (const part of [policy, policy.allowedUrlPrefixes, policy.allowedMethods, rule,
    rule.transform, ...rule.transform, ...rule.transform.map(t => t.headers)]) {
    assert.ok(Object.isFrozen(part));
  }
  assert.equal(decide(policy, url + "/public/item"), policy.allowedUrlPrefixes[3]);
  assert.deepEqual(decide(policy, origin + "/v10").transform, []);
  for (const err of [decide(policy, url, "POST"), decide(policy, "https://other.test")]) {
    assert.ok(err instanceof Error);
    assert.doesNotMatch(err.stack + JSON.stringify(err), /secret|Authorization|X-Demo/);
  }
});

test("network errors carry stable names, codes and hop diagnostics", () => {
  for (const [err, code, message] of [
    [new NetworkAccessDeniedError(url, "private/loopback IP address blocked"), "access-denied",
      "Network access denied: private/loopback IP address blocked: " + url],
    [new MethodNotAllowedError("PUT", ["GET"]), "method-not-allowed", "HTTP method 'PUT' not allowed. Allowed methods: GET"],
    [new RedirectNotAllowedError(url), "redirect-denied", "Redirect target not in allow-list: " + url],
    [new TooManyRedirectsError(1), "too-many-redirects", "Too many redirects (max: 1)"],
    [new ResponseTooLargeError(8), "response-too-large", "Response body too large (max: 8 bytes)"],
  ]) {
    assert.ok(err instanceof Error);
    assert.equal(err.name, err.constructor.name);
    assert.equal(err.code, code);
    assert.equal(err.message, message);
  }
});
