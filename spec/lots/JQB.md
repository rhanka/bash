# Lot JQB — jq builtins parity

Baseline audit: `tmp/conductor/web/REPORT-jq.md` (core WASM: 894,718 B gzip vs just-bash 353 KB;
R4 panic sites in `jq_core`: 0).
Authority: `just-bash` 3.6.0 via black-box oracle adapter runs + jq 1.7 manual.

## yq sharing check

`kernel/src/cmd/yq.rs` imports `super::jq_core` directly (`jq_core::parse`, `Values`, `Meter`,
`Caps`, `QueryFail`), and `kernel/src/cmd/parts/y_run.rs` executes filters via `jq_core::Eval`.
Therefore `yq` inherits the exact same missing-builtin gap, and every builtin added to
`jq_core` automatically becomes available to `yq` without extra code.

## Already supported by both engines (14 names)

`$ENV`, `$__loc__`, `del`, `delpaths`, `empty`, `env`, `env.PATH`, `error`, `getpath`, `not`,
`null`, `path`, `select`, `setpath`.

Absent from both engines (9 jq 1.7 names; not parity gaps against just-bash 3.6.0):
`gamma`, `halt`, `halt_error`, `input`, `input_filename`, `inputs`, `localtime`, `modulemeta`,
`stderr`.

## Size strategy

Keep every builtin compact, iterative (no Rust recursion), and metered (`Meter::charge`,
`iteration`, `member`, `sort`, `string`). Reuse existing `Eval` helpers (`compact`, `add`,
`split`, `equal`, `recurse`, `values.keys_view`, `Reader::new(..., Single, ...)`). Use a single
dispatch table/match with zero duplicated sorting or formatting logic. Avoid `unwrap`/`expect`/
`assert!` so R4 delta stays 0. Prefer small jq-defined helpers only when smaller than native code
(for `in`, `inside`, `with_entries`, `values`, etc., native arms are smaller because they avoid
parsing a prelude on every invocation).

## Ordered PR plan (122 missing builtins)

| PR | Builtins | Count | Est. LOC | Est. gzip delta |
|---|---|---:|---:|---:|
| **PR 1 (merged)** | Core values, lookups, conversions, strings, collections, entries, HOF/paths | 57 | 1,278 (actual) | +13,406 B (measured) |
| **PR 2 (merged)** | Format strings (`@*`), codepoints, search (`index`/`rindex`/`indices`), regex (`test`/`match`/`capture`/`scan`/`splits`/`sub`/`gsub`) | 22 | 618 new (993 diff) | +6,645 B (measured) |
| **PR 3 (merged)** | Remaining helpers, control & structural combinators (`toboolean`, `trim*`, `bsearch`, `IN`, `INDEX`, `isempty`, `skip`, `until`, `while`, `repeat`, `recurse_down`, `walk`, `combinations`, `transpose`, `pick`, `isvalid`) | 18 | 692 new (967 diff) | +4,313 B (measured) |
| **PR 4 (merged)** | Math & IEEE-754 classification builtins (`floor`, `sqrt`, `pow`, `log`, `infinite`, `nan`, `isinfinite`, `isnan`, `isnormal`, `frexp`, `ldexp`, `significand`) | 12 | 496 ins (553 diff) | +1,436 B (measured) |
| **PR 5 (this PR)** | Dates, streaming (`*stream`), `builtins`, `debug`, `input_line_number` | 13 | 904 ins (917 diff) | +6,235 B (measured) |
| **Total** | | **122** | | **+32,035 B (measured)** |

### PR 1 — Core high-usage builtins (57)

- **Type & predicates (10):** `type`, `values`, `nulls`, `arrays`, `objects`, `iterables`,
  `booleans`, `numbers`, `strings`, `scalars`
- **Inspection & lookup (6):** `length`, `utf8bytelength`, `keys`, `keys_unsorted`, `has`, `in`
- **Conversions (5):** `tostring`, `tonumber`, `tojson`, `fromjson`, `reverse`
- **Strings (8):** `join`, `split`, `ascii_downcase`, `ascii_upcase`, `startswith`, `endswith`,
  `ltrimstr`, `rtrimstr`
- **Collections & ordering (12):** `flatten`, `sort`, `sort_by`, `group_by`, `unique`,
  `unique_by`, `min`, `max`, `min_by`, `max_by`, `contains`, `inside`
- **Entries (3):** `to_entries`, `from_entries`, `with_entries`
- **HOF / streams / paths (13):** `map`, `map_values`, `add`, `any`, `all`, `range`, `first`,
  `last`, `nth`, `limit`, `recurse`, `paths`, `leaf_paths`

### PR 2 — Format strings, codepoints, search & regex (22)

- **Format strings (9):** `@base64`, `@base64d`, `@csv`, `@tsv`, `@sh`, `@uri`, `@html`, `@json`,
  `@text` (just-bash 3.6.0 rejects `@fmt "..."` interpolation as a parse error).
- **Codepoints (3):** `ascii`, `explode`, `implode`.
- **Search (3):** `index`, `rindex`, `indices`.
- **Regex (7):** `test`, `match`, `capture`, `scan`, `sub`, `gsub`, `splits` (reuses `crate::regex`).
- **Edge fix:** `tonumber` normalizes `-0` to `0` (`ltrimstr`/`rtrimstr` coercion already landed in PR 1).

### PR 3 — Remaining helpers & control (18)

`toboolean`, `trim`, `ltrim`, `rtrim`, `bsearch`, `IN`, `INDEX`, `isempty`, `skip`, `until`,
`while`, `repeat`, `recurse_down`, `walk`, `combinations`, `transpose`, `pick`, `isvalid`.

### PR 4 — Math & float classification (12)

`floor`, `sqrt`, `pow`, `log`, `infinite`, `nan`, `isinfinite`, `isnan`, `isnormal`, `frexp`,
`ldexp`, `significand`.

### PR 5 — Dates, streams & introspection (13)

`now`, `todate`, `fromdate`, `gmtime`, `mktime`, `strftime`, `strptime`, `tostream`,
`fromstream`, `truncate_stream`, `builtins`, `debug`, `input_line_number`.

## PR 1 oracle-verified edge semantics

- `length`: array/object size, string UTF-16 units, `null` -> `0`, number -> `abs`, bool -> `null`.
- `utf8bytelength`: UTF-8 byte length; non-string exits 5 with
  `jq: parse error: <kind> (<compact>) only strings have UTF-8 byte length`.
- `keys` sorts object keys by UTF-16 units; `keys_unsorted` keeps `keys_in_order`.
- `has(k)`: on array accepts numeric index or numeric string `"0"`; on object requires string key.
- `tonumber`: trims whitespace, rejects `""`, `"Infinity"` -> `null`; non-string errors with
  `object` for `null`/array/object, `boolean` for bool, `<compact>` for invalid string.
- `fromjson`: non-string returns input; invalid string exits 5 with `Invalid JSON: <raw>`.
- `join`: `null` renders as `""`; arrays/objects error with `cannot join: contains arrays or objects`.
- `flatten(-n)` / `nth(-n)` / `limit(-n)` exit 5 with oracle messages.
- `sort`: `null < bool < number < string < array < object`; objects compare sorted keys then values.
- `group_by` and `unique` preserve first-seen order; `unique_by` sorts by key.
- `map` on non-array -> `null`; `map_values` on object keeps first output, on array keeps all.
- `from_entries`: accepts `key`/`Key`/`name`/`Name`/`k` (stringified) and `value`/`Value`/`v` (default `null`), skipping null/missing candidates except a present-but-null `k` (key `"null"`). `add(f)` sums outputs of `f` (first arg only).
- `range`: `step == 0` -> empty; `recurse(f)` stops on `null`; `recurse(f; cond)` checks `cond` first.
- `leaf_paths`: empty containers emit nothing; scalars emit `[[]]`.
- `reverse` on strings reverses UTF-16 code units (lone surrogates render escaped per `V-L15a1-1`).
- Zero-arg user `def`s shadow builtins (parameterized calls dispatch builtins before `user_call`, matching the oracle).
- String collation in `sort`/`sort_by`/`min`/`max`/`min_by`/`max_by`/`unique_by` uses UTF-16 code units (`V115`, sandbox — no host locale tables).
- `range` coerces non-numeric start/end/step arguments to numbers (`V116`, upstream-defect — JS `+` quirk on raw start/string step).

## PR 2 oracle-verified edge semantics

- `@base64`/`@uri`/`@html`/`@sh` return `null` on non-string; `@base64d` normalizes `-_`, ignores
  non-alphabet bytes, maps invalid UTF-8 to U+FFFD, returns `""` on invalid input.
- `@csv`/`@tsv` return `null` on non-array and render cells via JS stringification (`null` -> `""`,
  objects error with `Cannot convert object to primitive value`); `@tsv` leaves `\` and `\r` unescaped.
- `just-bash` 3.6.0 rejects `@fmt "..."` string interpolation as a parse error (`Unexpected token STRING`).
- `ascii` returns the first UTF-16 code unit; `implode` replaces out-of-range/surrogates with U+FFFD.
- `index`/`rindex`/`indices` use UTF-16 offsets on strings; `index("")` on `""` returns `null`; `indices("")` exits 5 with `Invalid array length`.
- `match` returns the first match only (even with `"g"`) with `captures[].offset = null` and `name = null`.
- `capture` omits unmatched optional groups; `scan` emits `null` for unmatched capture slots and `""` for repeated groups that matched empty.
- `splits` discards results on a zero-length match at end-of-string (non-EOF zero-width matches such as `^` and `\B` split normally); `sub`/`gsub` strip `\` before any byte (keeping trailing `\`), expand `$0`..`$N` to the longest digit run `<= captureCount` after leading zeros (full match + rest when out of range; `$$`/`$&` stay literal), expand `${name}` for existing group names (unmatched -> `""`, unknown/unterminated -> literal), and return input unchanged on invalid regex.
- `implode` emits `number (null) can't be imploded, unicode codepoint needs to be numeric` for non-string, non-numeric elements (matching just-bash 3.6.0).
- `split/2` ignores flags and splits literally; `tojson` emits `"0"` for `-0`.

## PR 3 oracle-verified edge semantics

- `toboolean` accepts only booleans and exact `"true"`/`"false"`; `trim`/`ltrim`/`rtrim` reuse `is_js_ws_cp` and reject non-strings with `trim input must be a string`.
- `bsearch` uses lower-bound search (first match, else `-ins - 1`); non-arrays error with `<kind> (<compact>) cannot be searched from`.
- `combinations` on non-arrays is empty; `combinations(n)` evaluates `n` first, uses only its first output, rejects empty/non-integer/negative/non-finite `n` on array inputs (accepts `-0` as `0`); `transpose` returns `null` on non-arrays and pads non-array rows with `null`.
- `INDEX(stream)` sets `out[js_string(v)] = v` (1-arg behaves as `INDEX(stream; .)`); `INDEX(stream; key)` uses the first key output and last-write-wins.
- `isempty`/`isvalid` catch runtime errors via `swallow` (`isempty(1, error("e"))` noted in `V124`); `skip(1)` emits empty; `skip(n; gen)` truncates `n` (`NaN` -> `0`, `+Inf` -> skip all, `< 0` errors).
- `until`/`while` use standard jq truthiness (`null`/`false` falsy; numbers including `0`/`1` are truthy — `while(.; .+1)` stops on strings/arrays/objects because `x + 1` evaluates to `null`) and take the first output of `update` (stopping if empty; `until` emits `cur` on empty `update`); `repeat` stops on `empty` (not `null`); `recurse_down` (0-arg) emits `null` too.
- `walk(f)` runs bottom-up: on nested scalars it evaluates `f` (propagating errors) and discards the return value, keeping the original scalar (matching just-bash 3.6.0, unlike jq's `def walk(f)` which keeps `f`'s output); on arrays/objects it keeps the first output (unchanged on nested empty, `null` on root empty), and on scalar roots it keeps the first output (`null` on empty).
- `pick` rebuilds nested containers over literal field/non-negative integer index chains (`pick(.)` returns the input via copy-on-write on mutation; `pick(empty)` returns `null`; conflicting container types error with `Cannot index array with string` / `Cannot index object with number`; negative indices, non-integer numeric indices noted in `V125`, slices, and `[]` return input unchanged).

## PR 4 oracle-verified edge semantics

- `floor`, `sqrt`, `log`, `frexp`, and `significand` return `null` on non-numeric inputs; `sqrt` uses a `no_std` correctly rounded `u128` integer square root in `kernel/src/num/math.rs`, which also shares `ln_f64`, `exp_f64`, `log2_f64`, `ldexp_f64`, and `pow_f64` with `awk`.
- `infinite` and `nan` have `type == "number"`, render as `"null"` in `tostring`/`tojson`, and compare equal to each other and `null` via `comparable()`.
- Host-language (JS) quirks reproduced byte-for-byte from `just-bash` 3.6.0 (differing from the jq 1.7 manual):
  - `isinfinite` returns `true` for `infinite`, `-infinite`, and `nan` (`typeof v === "number" && !Number.isFinite(v)`).
  - `isnormal` returns `true` for subnormals (`5e-324`, `2.225073858507201e-308`) as well as normal finite non-zero numbers (`Number.isFinite(v) && v !== 0`).
  - `frexp` uses `e = floor(log2(|x|)) + 1` and `m = x / 2^e`, overflowing `2^e` to `Infinity` so `1e308` yields `[0, 1024]` and `1.7976931348623157e308` yields `[0, 1025]`; `significand` returns `NaN` on `0`/`-0` (`0 / 0 = NaN`) and non-finite inputs (`inf / inf = NaN`, rendering as `null` in JSON with `type == "number"` and `isnan == true`, propagating through arithmetic), and `0` near `Number.MAX_VALUE` (`1.7976931348623155e308`, `1.7976931348623157e308`).
  - `frexp` on non-finite numbers returns `[x, x]` (`infinite` -> two infinities, `nan` -> two NaNs).
  - `ldexp` takes the pipeline input as mantissa and its first argument as exponent (coerced via `to_num`, ignoring extra arguments) and computes `m * ldexp_f64(1.0, e)` to match `just-bash` 3.6.0's `m * Math.pow(2, e)` overflow/underflow boundaries (`0.5|ldexp(1024)` -> `Infinity`, `0|ldexp(1024)` -> `NaN`, `2|ldexp(-1075)` -> `0`, `3|ldexp(-1074.5)` -> `1.5e-323`); `pow(x; y)` takes two filter arguments (first output each, returning `null` on non-numbers, empty, or missing arguments) and uses `no_std` double-double `dd_exp(dd_mul(y, dd_ln(x)))` (with exact `ldexp_f64` for power-of-two bases and integer exponents) so subnormal results (`pow(2;-1074)` -> `5e-324`, `pow(10;-323)` -> `1e-323`) and large exponents with bases near `1` (`pow(1.0001;-10000)` -> `0.3678978343771642`, `pow(1.0000001;1000000000)` -> `2.6881038582144647e+43`) remain accurately rounded.
  - `log`, `pow` (also shared by `awk`'s `^` at full `%.17g` precision), and non-integer `ldexp` use compact `no_std` double-double helpers in `kernel/src/num/math.rs` that can differ by 1 ulp where the oracle's host JS `Math.log`/`Math.pow` differs from the correctly rounded value (see `DIVERGENCES.md` `V126`–`V128`).

## PR 5 oracle-verified edge semantics

- `now` reads the sandbox clock (`HostReq::Clock` when `G_REAL_CLOCK` is granted, else `virt_ms`), scanned in `cli.rs` alongside `env`/`$ENV` so queries without `now` make no host calls.
- `todate`/`gmtime`/`strftime` reuse `crate::format::civil_from_timestamp` and `date_parse::days_from_civil`, floor finite numeric timestamps within `[-8640000000000, 8640000000000]` seconds, and match `just-bash` 3.6.0 UTC/JS `Date.UTC` quirks:
  - `todate` formats `0..=9999` as 4-digit years, `> 9999` as `+YYYYYY`, `< 0` as `-YYYYYY`; non-number inputs error with `todate requires a number input`.
  - `gmtime` returns `null` on non-numbers, computes `yday` against `Date.UTC(year, 0, 1)` (years `0..=99` shift to `1900..=1999`, giving `-693961` for year `0`, and `-271821` yields `null`).
  - `fromdate` and `strptime` strictly accept `%Y-%m-%dT%H:%M:%SZ` with years `>= 100` (other `strptime` formats error with `strptime format is not supported: <fmt>`).
  - `mktime` and `strftime` accept arrays of length `>= 2` (defaulting day to `1`, time to `00:00:00`, shifting years `0..=99` to `1900..=1999`, normalizing overflowing months/days/times); year and month must be numbers, while day/hour/minute/second follow JS number coercion (a `null` day defaults to `1`, other `null` elements coerce to `0`, objects raise `Cannot convert object to primitive value`) and extreme year/month/hour/minute magnitudes return `null` before combining; `mktime` returns `null` on non-finite elements; `strftime` expands `%Y` (unpadded), `%m`, `%d`, `%H`, `%M`, `%S`, `%Z` (`UTC`), `%A`, `%B`, `%%` (the `%` from `%%` does not consume the following specifier, so `%%Y` expands the year; other specifiers stay literal; non-finite array elements render `NaN`/`undefined`).
- `tostream` emits `[path, value]` for scalars and empty containers in insertion order, ending with `[[]]`.
- `fromstream` emits one value (`null` when empty), skips closing markers, charges `maxQueryDepth` on each path length plus one work unit per component, validates every component (non-string/non-number components raise the catchable `stream path components must be strings or integers`; negative, fractional, non-finite, or over-limit numbers fail with the `maxArrayElements` limit), skips `__proto__`/`constructor`/`prototype` on objects and string keys on arrays while staying on the same container for the rest of the path, skips scalar descents, and stringifies numeric keys on existing objects.
- `truncate_stream` strips `floor(n)` path elements from pipeline input (JS `slice(n)` for negative `n`; empty for `NaN`/`+Infinity`; `-Infinity` keeps full paths). Missing arguments: `fromstream` returns its input, `truncate_stream` emits nothing, and `strftime`/`strptime` emit `null`.
- `builtins` emits the exact 135-entry oracle array; `debug` is an identity no-op (no stderr); `input_line_number` emits `1`.
