import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import { decodeHelp, inventory } from '../tools/size-trials/inventory.mjs';

const { rows, counts, entries, extras, page, registry } = inventory();
const bytes = text => Buffer.byteLength(text);

test('independent source streams at 06ca847161 with exact compressed sizes on reference versions', () => {
  // Number of items, UTF-8 bytes, gzip-9, Brotli-11, SHA-256 of uncompressed bytes.
  const expected = {
    help: [60, 41141, 12775, 10945, 'ea37e34c4e39d33bec3d523840842314f33017d9df7edf0d8fa5b3007ab48dce'],
    pilot: [2, 4642, 1690, 1410, '240da1e92d4753f149e780d0e7fecc8eb522bbd850d0fcaeae5ab4bd88ac1825'],
    standalone: [64, 41749, 12948, 11092, 'e43a03d2be58ed50475789c5cec4b38c423668b588f000aee1b584c21fa1adfb'],
    declarations: [181, 61940, 18853, 16271, '34c3c26708487fd9ffc5364c5b7164e66164e6d518e68f377650fdaabd7e8d97'],
    pages: [59, 20526, 6444, 5360, '67a71a001b480cc42295d99fcb8c5a7d3fa54bb3b9739d1557a3b596e6f16986'],
    combined: [123, 62275, 18887, 16295, '63efb7b40079dc347932afbcb6d514c5f0a9db48dfeeb0479d345bde165aa1fd'],
    asset: [122, 60588, 18541, 16005, '2325ec7e8cbccf0ad95b1a78a9634f037ae79de680d2cb6e6d7d83a9ffb6dbd4'],
    coverage: [489, 8233, 1940, 1592, 'd935de709f9c741bb8397bc150c32d5b2bb1a5e62090cc745e20df24559a7993'],
    coverageJson: [489, 9701, 2002, 1629, '77e859836b904d5533f64c170ca60e8edf2a970e725f6bc8677df011c1e5f344'],
    builtins: [59, 292, 205, 173, 'bd3a53bdd44f7f49c420c556db87fcb074ffaf6e96ddb666a2f48b2091789574'],
  };
  for (const [key, [count, raw, gzip, br, sha256]] of Object.entries(expected)) {
    const { gzip: actualGzip, br: actualBr, ...source } = rows[key];
    assert.deepEqual(source, { count, raw, sha256 }, key);
    for (const [codec, size] of Object.entries({ gzip: actualGzip, br: actualBr })) {
      assert.ok(Number.isSafeInteger(size) && size > 0 && size < raw, `${key}.${codec} size ${size}`);
    }
    if (process.versions.node === '22.22.1' && process.versions.zlib === '1.3.1') {
      assert.equal(actualGzip, gzip, `${key}.gzip`);
    }
    if (process.versions.brotli === '1.2.0') {
      assert.equal(actualBr, br, `${key}.br`);
    }
  }
  assert.deepEqual(counts, {
    commands: 83, base: 181, flags: 307, builtinOffset: 12,
    literalBodies: 57, synopses: 59, indexRecords: 60,
  });
});

test('paths, declaration order, pilot boundaries and eager grep', () => {
  const paths = entries.map(e => e.file);
  assert.deepEqual(paths, [...paths].sort());
  const from = file => entries.filter(e => e.file === file);
  assert.deepEqual(from('bash.rs').map(e => e.name), ['HELP_BASH', 'HELP_SH']);
  assert.deepEqual(from('hashsum.rs').map(e => e.name), ['HELP_MD5', 'HELP_SHA1', 'HELP_SHA256']);
  assert.deepEqual(from('support/tests_hashsum.rs'), []);
  assert.deepEqual(['jq_core/cli.rs', 'yq.rs', 'grep.rs'].map(file => bytes(from(file)[0].text)),
    [1161, 3481, 1687]);
  assert.equal(rows.combined.raw - rows.asset.raw, 1687);
  assert.deepEqual(extras.map(bytes), [208, 117, 137, 146]);
});

test('each page includes its synopsis, LF and body, with SOURCE shared twice', () => {
  assert.equal(bytes(page.source), 276);
  assert.equal(bytes(page.literals.join('')), 17377);
  assert.equal(bytes(page.lines.join('')), 2538);
  const bodies = page.texts.map((text, i) => {
    const prefix = page.lines[i] + '\n';
    assert.ok(text.startsWith(prefix));
    return text.slice(prefix.length);
  });
  assert.equal(bodies.filter(body => body === page.source).length, 2);
  assert.deepEqual(bodies.filter(body => body !== page.source), page.literals);
});

test('compact JSON pins every ID, including declared flag order and the final addition', () => {
  const { specs, base, flags, names, builtins } = registry;
  assert.equal(new Set(names).size, 489);
  assert.ok(specs.some(s => s.name === 'curl'));
  assert.deepEqual(specs.map(s => s.name), specs.map(s => s.name).sort());
  assert.deepEqual(names.slice(0, 181), base);
  assert.equal(names[0], 'bash:cmd:SimpleCommand');
  assert.equal(names[180], 'jq:node:Def');
  assert.deepEqual(names.slice(181, 488), flags);
  assert.equal(names[181], 'cmd:flag:awk:-F');
  assert.equal(names[487], 'cmd:flag:zcat:-v');
  assert.equal(names[488], 'cmd:flag:unalias:-a');
  assert.deepEqual(names.slice(12, 71), builtins.map(name => 'bash:builtin:' + name));
  assert.equal(builtins[0], ':');
  assert.equal(builtins[58], 'caller');
});

test('comments, quoted decoys and test items do not introduce constants', () => {
  const source = String.raw`
    /* /* nested */ const HELP: &str = bogus!(); */
    const OTHER: &str = r#"const HELP: &str = bogus!();"#;
    #[cfg(test)] mod tests { const HELP: &str = bogus!(); }
    // const HELP: &str = bogus!();
    const MY_HELP: &str = concat!("a; // ", "\x41\n", "λ\"\\",);
  `;
  assert.deepEqual(decodeHelp(source).map(e => e.text), ['a; // A\nλ"\\']);
});

test('unknown syntax cannot yield a partial help inventory', () => {
  for (const expr of [
    'other!("x")', 'help_text!("x")', 'r#"raw"#', 'b"bytes"', '"bad\\q"', '"\\x80"',
    'concat!("a", include_str!("x"))', 'concat!("a" "b")', '"a".trim()', '"unfinished',
  ]) {
    assert.throws(() => decodeHelp('const HELP: &str = "ok"; const HELP2: &str = ' + expr + ';'),
      /fixture\.rs:/, expr);
  }
  assert.throws(() => decodeHelp('macro_rules! help_text { ($head:literal) => { other!() }; }'),
    /expected concat/);
});

test('reject unsupported bodies, stateful arms, registry flags and coverage generators', () => {
  for (const [file, before, after, error] of [
    ['src/cmd/help.rs', 'SOURCE, // .', 'unknown!(), // .', /help.rs: expected quoted/],
    ['src/cmd/stateful.rs', 'Self::Alias =>', 'Self::Alias => extra!()', /stateful.rs: expected quoted/],
    ['src/cmd/awk.rs', '"-F"', 'flag!()', /awk.rs: expected quoted/],
    ['build.rs', 'format!("{prefix}:{n}")', 'unknown!()', /build.rs: expected format/],
  ]) {
    assert.throws(() => inventory(path => {
      const src = readFileSync(new URL('../kernel/' + path, import.meta.url), 'utf8');
      return path === file ? src.replace(before, after) : src;
    }), error);
  }
});
