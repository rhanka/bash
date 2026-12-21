// bc - arbitrary-precision calculator language (GNU bc(1) semantics, clean-room).
import { err, out } from "../shared/opts.js";
import { createParser } from "./bc-lang.js";
import { BC_MATH_LIB } from "./bc-lib.js";
import { BcError, ONE, ZERO, bcAdd, bcCmp, bcDiv, bcFromInt, bcIsZero, bcLength, bcMod, bcMul, bcNeg, bcPow, bcScale, bcSqrt, bcSub, bcToInt, formatBcNum, parseBcNum, wrapBcLine } from "./bc-num.js";
import { errnoText, normalizePath } from "./paths.js";

const NAME = "bc", VERSION = "bc 0.0.0\n";
const HELP = "usage: bc [options] [file ...]\n  -h  --help         print this usage and exit\n  -l  --mathlib      use the predefined math routines\n  -q  --quiet        don't print initial banner\n  -s  --standard     non-standard bc constructs are errors\n  -w  --warn         warn about non-standard bc constructs\n  -v  --version      print version information and exit\n";
const BRK = { sig: "brk" }, CONT = { sig: "cont" }, QUIT = { sig: "quit" };
const unesc = (s) => s.replace(/\\([ntrbfq\\])/g, (_, c) => ({ n: "\n", t: "\t", r: "\r", b: "\b", f: "\f", q: '"', "\\": "\\" })[c]);
const SHORT = { h: "help", l: "mathlib", q: "quiet", s: "standard", w: "warn", v: "version" };

function parseArgs(args) {
  const flags = { mathlib: false, quiet: false, standard: false, warn: false, help: false, version: false }, files = [];
  let dd = false;
  for (const a of args) {
    if (dd || a.length < 2 || a[0] !== "-") { files.push(a); continue; }
    if (a === "--") { dd = true; continue; }
    if (a[1] === "-") {
      const k = a.slice(2);
      if (!(k in flags)) return { error: `invalid option -- '${a}'` };
      flags[k] = true; continue;
    }
    for (const c of a.slice(1)) { if (!SHORT[c]) return { error: `invalid option -- '${c}'` }; flags[SHORT[c]] = true; }
  }
  return { flags, files };
}

function createRuntime(maxIters) {
  const vars = new Map(), arrs = new Map(), funcs = new Map();
  let scale = 0, ibase = 10, obase = 10, last = ZERO, stdout = "", stderr = "", iters = 0, depth = 0, curFunc = "(main)", fatal = false;
  const rtWarn = (m) => { stderr += `Runtime warning (func=${curFunc}, adr=1): ${m}\n`; };
  const tick = () => { if (++iters > maxIters) throw new BcError("loop iteration limit exceeded", "lim"); };
  const getArr = (n) => arrs.get(n) ?? (arrs.set(n, new Map()), arrs.get(n));
  const getVar = (n) => (n === "scale" ? bcFromInt(scale) : n === "ibase" ? bcFromInt(ibase) : n === "obase" ? bcFromInt(obase) : n === "last" ? last : vars.get(n) ?? ZERO);
  const clamp = (name, x, min, max) => {
    if (x < 0) { rtWarn(`negative ${name}, set to ${min}`); return min; }
    if (x < min) { rtWarn(`${name} too small, set to ${min}`); return min; }
    if (max && x > max) { rtWarn(`${name} too large, set to ${max}`); return max; }
    return x;
  };
  const setVar = (n, v) => {
    if (n === "scale") return bcFromInt((scale = clamp("scale", bcToInt(v), 0, 0)));
    if (n === "ibase") return bcFromInt((ibase = clamp("ibase", bcToInt(v), 2, 36)));
    if (n === "obase") return bcFromInt((obase = clamp("obase", bcToInt(v), 2, 0)));
    if (n === "last") return (last = v);
    vars.set(n, v); return v;
  };
  const readL = (l) => (l.t === "id" ? getVar(l.v) : getArr(l.name).get(bcToInt(evalExpr(l.idx))) ?? ZERO);
  const writeL = (l, v) => (l.t === "id" ? setVar(l.v, v) : (getArr(l.name).set(bcToInt(evalExpr(l.idx)), v), v));
  const applyOp = (op, a, b) => {
    if (op === "+") return bcAdd(a, b);
    if (op === "-") return bcSub(a, b);
    if (op === "*") return bcMul(a, b, scale);
    if (op === "/") return bcDiv(a, b, scale);
    if (op === "%") return bcMod(a, b, scale);
    if (op === "^") return bcPow(a, b, scale, rtWarn);
    const c = bcCmp(a, b);
    return bcFromInt(op === "==" ? c === 0 : op === "!=" ? c !== 0 : op === "<" ? c < 0 : op === "<=" ? c <= 0 : op === ">" ? c > 0 : c >= 0);
  };
  function callFn(name, args) {
    if (name === "sqrt" || name === "length" || name === "scale") {
      if (args.length !== 1) throw new BcError(`${name}: wrong number of arguments`);
      const v = evalExpr(args[0]);
      return name === "sqrt" ? bcSqrt(v, scale) : name === "length" ? bcLength(v) : bcScale(v);
    }
    const fn = funcs.get(name);
    if (!fn) throw new BcError(`Function ${name} not defined.`);
    if (args.length !== fn.params.length) throw new BcError("Parameter number mismatch");
    if (++depth > 256) { depth--; throw new BcError("Recursion depth exceeded", "lim"); }
    const argVals = args.map((a, i) => (fn.params[i].arr && a.t === "id" ? arrs.get(a.v) ?? new Map() : evalExpr(a)));
    const saved = [...fn.params, ...fn.autos].map((sl) => {
      const old = sl.arr ? arrs.get(sl.name) : vars.get(sl.name);
      sl.arr ? arrs.set(sl.name, new Map()) : vars.set(sl.name, ZERO);
      return [sl.name, sl.arr, old];
    });
    fn.params.forEach((p, i) => (p.arr ? arrs.set(p.name, new Map(argVals[i])) : vars.set(p.name, argVals[i])));
    const savedIbase = ibase, prevFunc = curFunc;
    if (fn.mathlib) ibase = 10;
    curFunc = name;
    try {
      const sig = execList(fn.body);
      return sig === QUIT ? QUIT : sig && sig.sig === "ret" ? sig.val : ZERO;
    } catch (e) {
      if (e instanceof BcError && !e.fn) e.fn = curFunc;
      throw e;
    } finally {
      ibase = savedIbase; curFunc = prevFunc; depth--;
      for (const [n, isArr, old] of saved) {
        const m = isArr ? arrs : vars;
        old === undefined ? m.delete(n) : m.set(n, old);
      }
    }
  }
  function evalExpr(e) {
    if (e.t === "num") return parseBcNum(e.v, ibase);
    if (e.t === "id") return getVar(e.v);
    if (e.t === "arr") return readL(e);
    if (e.t === "paren") return evalExpr(e.e);
    if (e.t === "un") return e.op === "-" ? bcNeg(evalExpr(e.e)) : bcFromInt(bcIsZero(evalExpr(e.e)));
    if (e.t === "inc") {
      const cur = readL(e.l), next = e.op === "++" ? bcAdd(cur, ONE) : bcSub(cur, ONE);
      writeL(e.l, next); return e.pre ? next : cur;
    }
    if (e.t === "assign") return writeL(e.l, e.op === "=" ? evalExpr(e.r) : applyOp(e.op.slice(0, -1), readL(e.l), evalExpr(e.r)));
    if (e.t === "bin") {
      if (e.op === "&&") return bcIsZero(evalExpr(e.l)) ? ZERO : bcFromInt(!bcIsZero(evalExpr(e.r)));
      if (e.op === "||") return !bcIsZero(evalExpr(e.l)) ? ONE : bcFromInt(!bcIsZero(evalExpr(e.r)));
      return applyOp(e.op, evalExpr(e.l), evalExpr(e.r));
    }
    if (e.t === "call") { const r = callFn(e.name, e.args); if (r === QUIT) throw QUIT; return r; }
    return ZERO;
  }
  function execStmt(s) {
    if (s.t === "def") { funcs.set(s.name, s); return null; }
    if (s.t === "block") return execList(s.body);
    if (s.t === "break") return BRK;
    if (s.t === "continue") return CONT;
    if (s.t === "quit") return QUIT;
    if (s.t === "ret") return { sig: "ret", val: s.e ? evalExpr(s.e) : ZERO };
    if (s.t === "str") { stdout += s.v; return null; }
    if (s.t === "print") { for (const a of s.args) stdout += a.t === "str" ? unesc(a.v) : wrapBcLine(formatBcNum(evalExpr(a), obase)); return null; }
    if (s.t === "expr") { const v = evalExpr(s.e); if (s.print) { last = v; stdout += wrapBcLine(formatBcNum(v, obase)) + "\n"; } return null; }
    if (s.t === "if") return !bcIsZero(evalExpr(s.cond)) ? execStmt(s.then) : s.els ? execStmt(s.els) : null;
    if (s.t === "while") {
      while (!bcIsZero(evalExpr(s.cond))) { tick(); const sig = execStmt(s.body); if (sig === BRK) break; if (sig && sig !== CONT) return sig; }
      return null;
    }
    if (s.t === "for") {
      if (s.init) evalExpr(s.init);
      while (!s.cond || !bcIsZero(evalExpr(s.cond))) { tick(); const sig = execStmt(s.body); if (sig === BRK) break; if (sig && sig !== CONT) return sig; if (s.upd) evalExpr(s.upd); }
      return null;
    }
    return null;
  }
  const execList = (list) => { for (const s of list) { const sig = execStmt(s); if (sig) return sig; } return null; };
  function run(src, mathlib = false, source = "(standard_in)") {
    const p = createParser(src, mathlib);
    for (;;) {
      try {
        const s = p.next();
        if (!s) return false;
        if (execStmt(s) === QUIT) return true;
      } catch (e) {
        if (e === QUIT) return true;
        if (!(e instanceof BcError) || e.k === "lim") { fatal = true; stderr += `Runtime error: ${e instanceof BcError ? e.message : "internal error"}\n`; return true; }
        if (e.k === "eofc") { stderr += `${e.message}\n`; return false; }
        if (e.k === "eofs") { stderr += `${source} ${e.line}: ${e.message}\n${source} ${e.line}: syntax error\n`; return false; }
        stderr += e.k === "syn" ? `${source} ${e.line}: syntax error\n` : `Runtime error (func=${e.fn ?? curFunc}, adr=1): ${e.message}\n`;
        p.skipLine();
      }
    }
  }
  return { run, result: () => out(stdout, stderr, fatal ? 1 : 0) };
}

export async function execBc(args, ctx) {
  const parsed = parseArgs(args);
  if (parsed.error) return err(NAME, parsed.error, 1, true);
  if (parsed.flags.help) return out(HELP);
  if (parsed.flags.version) return out(VERSION);
  const rt = createRuntime(ctx.limits?.maxLoopIterations ?? 100000);
  if (parsed.flags.mathlib) rt.run(BC_MATH_LIB, true);
  for (const file of parsed.files) {
    try { if (rt.run(await ctx.fs.readFile(normalizePath(ctx.cwd, file)), false, file)) return rt.result(); }
    catch (e) { return err(NAME, `File ${file} is unavailable: ${errnoText(e)}`, 1); }
  }
  if (parsed.files.length === 0 || ctx.stdin?.length) rt.run(ctx.stdin ?? "");
  return rt.result();
}
