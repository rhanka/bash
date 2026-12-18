import { lazyBuiltin } from "./host-paths.js";

let ranges;
function privateRanges() {
  if (ranges) return ranges;
  const { BlockList } = lazyBuiltin("node:net");
  // BlockList applies IPv4 rules to IPv4-mapped IPv6 as well. Cover the
  // IPv4-translated and well-known NAT64 prefixes with the same rules, including metadata services.
  const blocked = new BlockList();
  for (const [base, bits] of [
    ["0.0.0.0", 8], ["10.0.0.0", 8], ["100.64.0.0", 10], ["127.0.0.0", 8],
    ["168.63.129.16", 32], ["169.254.0.0", 16], ["172.16.0.0", 12],
    ["192.168.0.0", 16], ["224.0.0.0", 4], ["255.255.255.255", 32],
  ]) {
    blocked.addSubnet(base, bits);
    for (const prefix of ["::ffff:0:", "64:ff9b::"]) {
      blocked.addSubnet(prefix + base, 96 + bits, "ipv6");
    }
  }
  // Includes unspecified, loopback, IPv4-compatible, local-use translation,
  // unique-local, link-local, deprecated site-local and multicast addresses.
  for (const [base, bits] of [
    ["::", 96], ["64:ff9b:1::", 48], ["fc00::", 7], ["fe80::", 10], ["fec0::", 10], ["ff00::", 8],
  ]) blocked.addSubnet(base, bits, "ipv6");
  return ranges = blocked;
}

function denied(reason = "DNS resolution failed") {
  return Object.assign(new Error("Network access denied: " + reason), {
    name: "NetworkAccessDeniedError", code: "access-denied",
  });
}

/**
 * Return only the checked numeric endpoint. The transport retains the
 * original URL for Host and TLS, and must never resolve it a second time.
 */
export async function resolveTarget(url, denyPrivateRanges, lookup) {
  // WHATWG parsing canonicalizes abbreviated, octal and hex IPv4 literals.
  const parsed = URL.parse(url);
  if (!parsed || (parsed.protocol !== "http:" && parsed.protocol !== "https:")) {
    throw denied("invalid URL");
  }
  const host = parsed.hostname;
  const literal = host.startsWith("[") ? host.slice(1, -1) : host;
  const { isIP } = lazyBuiltin("node:net");
  const kind = isIP(literal);
  let answers;
  if (kind) {
    answers = [{ address: literal, family: kind }];
  } else {
    try {
      answers = await (lookup ?? lazyBuiltin("node:dns/promises").lookup)(host, { all: true, order: "verbatim" });
    } catch {
      // Resolver errors can contain host information outside the sandbox.
      throw denied();
    }
  }

  if (!Array.isArray(answers) || !answers.length) throw denied();
  let target;
  const count = answers.length;
  for (let i = 0; i < count; i++) {
    if (i && i % 256 === 0) await lazyBuiltin("node:timers/promises").setImmediate();
    const { address, family } = answers[i] ?? {};
    if ((family !== 4 && family !== 6) || typeof address !== "string" ||
        address.length > 45 || address.includes("%") || isIP(address) !== family) {
      throw denied();
    }
    if (denyPrivateRanges && privateRanges().check(address, family === 4 ? "ipv4" : "ipv6")) {
      parsed.username = parsed.password = "";
      throw denied("private/loopback IP address blocked: " + parsed.href);
    }
    // Snapshot primitives once. Never keep a mutable resolver record or
    // return a public first answer before checking the rest of the set.
    target ??= { address, family };
  }
  return Object.freeze(target);
}
