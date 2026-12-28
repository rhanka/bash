// Source inventories only. Each row starts its own compression stream.
import { createHash } from 'node:crypto';
import { readdirSync, readFileSync } from 'node:fs';
import { join } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { brotliCompressSync, constants, gzipSync } from 'node:zlib';

const kernel = fileURLToPath(new URL('../../kernel/', import.meta.url));
const utf8 = new TextDecoder('utf-8', { fatal: true });
const read = path => utf8.decode(readFileSync(join(kernel, path)));

// Scan without gaps. Keep strings, characters and raw strings opaque so that
// comments and apparent declarations inside them cannot affect discovery.
function tokenize(source, file) {
  const text = source.replaceAll('\r\n', '\n');
  const token = /\s+|\/\/[^\n]*|\/\*|b?r(#*)"|b?"(?:[^"\\]|\\[^])*"|b?'(?:[^'\\]|\\(?:x\w\w|u\{[\w]+\}|[^]))'|\w+|[^]/uy;
  const tokens = [];
  for (let i = 0; i < text.length;) {
    token.lastIndex = i;
    const [part, hashes] = token.exec(text);
    i = token.lastIndex;
    if (part === '/*') {
      let depth = 1;
      while (depth && i < text.length) {
        if (text.startsWith('/*', i)) { depth++; i += 2; }
        else if (text.startsWith('*/', i)) { depth--; i += 2; }
        else i++;
      }
      if (depth) throw Error(file + ': unterminated comment');
    } else if (hashes !== undefined) {
      const end = text.indexOf('"' + hashes, i);
      if (end < 0) throw Error(file + ': unterminated raw string');
      i = end + 1 + hashes.length;
      tokens.push('<raw string>');
    } else if (part === '"') {
      throw Error(file + ': unterminated string');
    } else if (!/^\s|^\/\//.test(part)) {
      tokens.push(part);
    }
  }
  return tokens;
}

// Small grammar for the pinned declarations. Consume through the closing
// delimiter, including every separator, before accepting an expression.
class Rust {
  constructor(source, file) {
    this.file = file;
    this.tokens = tokenize(source, file);
    this.i = 0;
  }

  fail(expected) {
    const found = this.tokens[this.i]?.slice(0, 50) ?? 'EOF';
    throw Error(this.file + ': expected ' + expected + ', found ' + found);
  }

  take(word) {
    if (this.tokens[this.i] !== word) return false;
    this.i++;
    return true;
  }

  skipTestItem() {
    if (this.tokens[this.i] !== '#' ||
        this.tokens.slice(this.i, this.i + 7).join('') !== '#[cfg(test)]') return false;
    this.i += 7;
    let depth = 0;
    while (this.i < this.tokens.length) {
      const token = this.tokens[this.i++];
      if (!depth && token === ';') return true;
      if (token === '{') depth++;
      if (token === '}' && --depth === 0) return true;
    }
    this.fail('end of test item');
  }

  expect(words) {
    for (const word of tokenize(words, this.file)) if (!this.take(word)) this.fail(word);
  }

  seek(words) {
    const parts = tokenize(words, this.file);
    const hits = [];
    this.tokens.forEach((t, i) => {
      if (t === parts[0] && parts.every((p, j) => this.tokens[i + j] === p)) hits.push(i);
    });
    if (hits.length !== 1) this.fail('one ' + words);
    this.i = hits[0] + parts.length;
  }

  list(end, parse) {
    const items = [];
    while (!this.take(end)) {
      items.push(parse());
      if (this.take(end)) break;
      this.expect(',');
    }
    return items;
  }

  string(bytes = false) {
    const literal = this.tokens[this.i];
    if (!literal?.startsWith(bytes ? 'b"' : '"')) this.fail('quoted string');
    const body = literal.slice(bytes ? 2 : 1, -1);
    if (body.includes('\r') || (bytes && /[^\x00-\x7f]/.test(body))) this.fail('valid literal');
    this.i++;
    const escapes = { n: '\n', t: '\t', r: '\r', '"': '"', "'": "'", '\\': '\\', 0: '\0' };
    return body.replace(/\\(x[0-7][0-9a-fA-F]|[^])/gu, (_, c) => {
      if (c.length === 3) return String.fromCharCode(parseInt(c.slice(1), 16));
      if (!Object.hasOwn(escapes, c)) throw Error(this.file + ': unsupported escape \\' + c);
      return escapes[c];
    });
  }

  pairs(name) {
    this.seek(name);
    this.expect(': & [ ( & str , & str ) ] = & [');
    const pairs = this.list(']', () => {
      this.expect('(');
      const key = this.string();
      this.expect(',');
      const value = this.string();
      this.expect(')');
      return [key, value];
    });
    this.expect(';');
    return pairs;
  }
}

function helpConstants(r) {
  const entries = [];
  let suffix;
  for (r.i = 0; r.i < r.tokens.length;) {
    if (r.skipTestItem()) continue;
    if (r.tokens[r.i] === 'macro_rules' && r.tokens[r.i + 2] === 'help_text') {
      if (suffix !== undefined) r.fail('single help_text macro');
      r.expect('macro_rules! help_text { ($head:literal) => { concat!($head,');
      suffix = r.list(')', () => r.string()).join('');
      r.expect('} ; }');
      continue;
    }
    if (!r.take('const')) { r.i++; continue; }
    const name = r.tokens[r.i];
    if (!name?.includes('HELP')) continue;
    r.i++;
    r.expect(': & str =');
    let text;
    if (r.take('concat')) {
      r.expect('! (');
      text = r.list(')', () => r.string()).join('');
    } else if (r.take('help_text')) {
      if (suffix === undefined) r.fail('help_text definition');
      r.expect('! (');
      text = r.string() + suffix;
      r.expect(')');
    } else {
      text = r.string();
    }
    r.expect(';');
    entries.push({ file: r.file, name, text });
  }
  return entries;
}

export function decodeHelp(source, file = 'fixture.rs') {
  return helpConstants(new Rust(source, file));
}

function pages(help, topics) {
  help.seek('const USAGE');
  help.expect(': & str =');
  const usage = help.string();
  help.expect(';');
  help.seek('const SOURCE');
  help.expect(': & [ u8 ] =');
  const source = help.string(true);
  help.expect(';');
  help.seek('const BODIES');
  help.expect(': [ & [ u8 ] ; 59 ] = [');
  const bodies = help.list(']', () => help.take('SOURCE') ? null : help.string(true));
  help.expect(';');
  help.seek('pages.text[pos] =');
  help.expect("b'\\n'; pos += 1; let body = BODIES[i];");
  const pairs = topics.pairs('static TOPICS');
  if (pairs.length !== 59 || bodies.length !== pairs.length) help.fail('59 matching pages');
  const lines = pairs.map(([name, synopsis], i) => {
    if ((bodies[i] === null) !== (name === '.' || name === 'source')) help.fail('SOURCE for . and source');
    return synopsis;
  });
  return {
    usage, source, lines,
    literals: bodies.filter(b => b !== null),
    texts: lines.map((line, i) => line + '\n' + (bodies[i] ?? source)),
  };
}

function stateful(r) {
  r.seek('fn help');
  r.expect("(&self) -> &'static [u8] { match self {");
  const texts = ['Alias', 'History', 'Unalias'].map(name => {
    r.expect('Self : : ' + name + ' = >');
    const text = r.string(true);
    r.expect(',');
    return text;
  });
  r.expect('} }');
  return texts;
}

function commandSpecs(r) {
  r.seek('pub const SPEC');
  r.expect(': & [');
  if (r.take('super')) r.expect(': :');
  r.expect('CommandSpec ] = & [');
  // build.rs uses plain quoted fields, with no Rust escape decoding.
  function plain() {
    if (r.tokens[r.i]?.includes('\\')) r.fail('plain registry literal');
    return r.string();
  }
  const specs = r.list(']', () => {
    r.expect('CommandSpec { name :');
    const name = plain();
    r.expect(', kind : CommandKind : :');
    if (!r.take('Standard')) r.expect('Network');
    r.expect(', flags : & [');
    const flags = r.list(']', plain);
    r.expect(', start');
    if (r.take(':')) {
      if (r.file === 'gzip.rs') {
        const dialect = name[0].toUpperCase() + name.slice(1);
        r.expect('| ctx , args | start ( ctx , args , Dialect : : ' + dialect + ' )');
      } else if (r.file === 'status.rs') {
        r.expect('| _ , _ | Ok ( CmdPoll : : Done ( ' + (name === 'true' ? 0 : 1) + ' ) )');
      } else {
        if (!/^[a-z_]\w*$/.test(r.tokens[r.i] ?? '')) r.fail('start function');
        r.i++;
      }
    }
    r.take(',');
    r.expect('}');
    return { name, flags };
  });
  r.expect(';');
  if (!specs.length) r.fail('nonempty SPEC');
  return specs;
}

function coverage(r, specs) {
  const groups = r.pairs('const BASE_FEATURES');
  // Check the ordering and formatting rules mirrored below.
  r.seek('specs.sort_by');
  r.expect('(|a, b| a.0.cmp(&b.0));');
  r.seek('for (prefix, names) in BASE_FEATURES');
  r.expect('{ features.extend(names.split_ascii_whitespace().map(|n| format!("{prefix}:{n}")),); }');
  r.expect('for (name, _, _, flags) in &specs {');
  r.expect('features.extend(flags.iter().map(|flag| format!("cmd:flag:{name}:{flag}"))); }');
  r.expect('features.push(');
  const tail = r.string();
  r.expect('.to_owned());');
  r.expect('assert!');
  const base = groups.flatMap(([prefix, words]) =>
    words.split(/[ \t\n\r\f]+/).filter(Boolean).map(word => prefix + ':' + word));
  specs.sort((a, b) => Buffer.compare(Buffer.from(a.name), Buffer.from(b.name)));
  const flags = specs.flatMap(({ name, flags }) => flags.map(flag => 'cmd:flag:' + name + ':' + flag));
  const names = [...base, ...flags, tail];
  if (new Set(names).size !== names.length || new Set(specs.map(s => s.name)).size !== specs.length)
    throw Error('Duplicate feature or command');
  const prefix = 'bash:builtin:';
  const builtinOffset = base.findIndex(n => n.startsWith(prefix));
  const builtins = base.filter(n => n.startsWith(prefix)).map(n => n.slice(prefix.length));
  return { names, base, flags, specs, builtinOffset, builtins };
}

function measure(parts) {
  const data = Buffer.from(parts.join(''));
  return {
    count: parts.length,
    raw: data.length,
    gzip: gzipSync(data, { level: 9 }).length,
    br: brotliCompressSync(data, { params: { [constants.BROTLI_PARAM_QUALITY]: 11 } }).length,
    sha256: createHash('sha256').update(data).digest('hex'),
  };
}

export function inventory(load = read) {
  const files = readdirSync(join(kernel, 'src/cmd'), { recursive: true })
    .filter(path => path.endsWith('.rs') && !/(^|\/)tests[._/]/.test(path)).sort();
  const entries = [];
  const specs = [];
  const special = new Map();
  for (const file of files) {
    const r = new Rust(load('src/cmd/' + file), file);
    entries.push(...helpConstants(r));
    if (!file.includes('/') && file !== 'mod.rs') specs.push(...commandSpecs(r));
    if (['help.rs', 'parts/topics.rs', 'stateful.rs'].includes(file)) special.set(file, r);
  }
  const page = pages(special.get('help.rs'), special.get('parts/topics.rs'));
  const extras = [page.usage, ...stateful(special.get('stateful.rs'))];
  const texts = entries.map(e => e.text);
  const standalone = [...texts, ...extras];
  const pilot = entries.filter(e => ['jq_core/cli.rs', 'yq.rs'].includes(e.file)).map(e => e.text);
  const split = entries.filter(e => e.file !== 'grep.rs').map(e => e.text);
  const registry = coverage(new Rust(load('build.rs'), 'build.rs'), specs);
  const rows = {
    help: measure(texts),
    pilot: measure(pilot),
    standalone: measure(standalone),
    declarations: measure([...standalone, page.source, ...page.literals, ...page.lines]),
    pages: measure(page.texts),
    combined: measure([...standalone, ...page.texts]),
    asset: measure([...split, ...extras, ...page.texts]),
    coverage: measure(registry.names),
    coverageJson: { ...measure([JSON.stringify(registry.names)]), count: registry.names.length },
    builtins: measure(registry.builtins),
  };
  const counts = {
    commands: specs.length, base: registry.base.length, flags: registry.flags.length,
    builtinOffset: registry.builtinOffset, literalBodies: page.literals.length,
    synopses: page.lines.length, indexRecords: page.lines.length + 1,
  };
  return { rows, counts, entries, extras, page, registry };
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const { rows, counts } = inventory();
  console.log(JSON.stringify({ rows, counts }, null, 2));
}
