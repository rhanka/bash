// Lexer and recursive-descent parser for bc (clean-room from POSIX/GNU bc(1)).
import { BcError } from "./bc-num.js";

const TWO = new Set(["==", "!=", "<=", ">=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "%=", "^="]);
const KW = new Set(["if", "else", "while", "for", "break", "continue", "return", "define", "auto", "print", "quit", "halt"]);
const ASSIGN = new Set(["=", "+=", "-=", "*=", "/=", "%=", "^="]);
const isNumCh = (c) => (c >= "0" && c <= "9") || (c >= "A" && c <= "Z");
const countNl = (s, a, b) => { let n = 0; for (let k = a; k < b; k++) if (s[k] === "\n") n++; return n; };

export function tokenize(src) {
  const toks = [];
  let line = 1;
  const push = (t, v) => toks.push({ t, v, line });
  for (let i = 0; i < src.length; ) {
    const ch = src[i];
    if (ch === " " || ch === "\t" || ch === "\r") { i++; continue; }
    if (ch === "\\" && src[i + 1] === "\n") { i += 2; line++; continue; }
    if (ch === "#") { while (i < src.length && src[i] !== "\n") i++; continue; }
    if (ch === "/" && src[i + 1] === "*") {
      const end = src.indexOf("*/", i + 2);
      if (end === -1) { toks.push({ t: "err", k: "eofc", v: "EOF encountered in a comment.", line }); break; }
      line += countNl(src, i + 2, end); i = end + 2; continue;
    }
    if (ch === "\n") { push("nl", "\n"); line++; i++; continue; }
    if (ch === '"') {
      const j = src.indexOf('"', i + 1);
      if (j === -1) { toks.push({ t: "err", k: "eofs", v: 'illegal character: "', line }); break; }
      push("str", src.slice(i + 1, j)); line += countNl(src, i + 1, j); i = j + 1; continue;
    }
    if (isNumCh(ch) || (ch === "." && isNumCh(src[i + 1] ?? ""))) {
      let j = i, dot = false;
      while (j < src.length && (isNumCh(src[j]) || (src[j] === "." && !dot && (dot = true)))) j++;
      push("num", src.slice(i, j)); i = j; continue;
    }
    if (ch >= "a" && ch <= "z") {
      let j = i + 1;
      while (j < src.length && /[a-z0-9_]/.test(src[j])) j++;
      const v = src.slice(i, j);
      push(KW.has(v) ? v : "id", v); i = j; continue;
    }
    const two = src.slice(i, i + 2);
    if (TWO.has(two)) { push(two, two); i += 2; }
    else { push(ch, ch); i++; }
  }
  push("eof", "");
  return toks;
}

export function createParser(src, mathlib = false) {
  const toks = tokenize(src);
  let pos = 0;
  const peek = () => toks[pos] ?? toks[toks.length - 1];
  const eat = () => toks[pos++];
  const errTok = (tk) => { const e = new BcError(tk.v, tk.k); e.line = tk.line; throw e; };
  const syn = (tk = peek()) => { const e = new BcError("syntax error", "syn"); e.line = tk.line + (tk.t === "nl" ? 1 : 0); throw e; };
  const expect = (t) => { const tk = peek(); if (tk.t === "err") errTok(eat()); if (tk.t !== t) syn(tk); return eat(); };
  const skipSep = () => { while (peek().t === ";" || peek().t === "nl") eat(); };
  const skipNl = () => { while (peek().t === "nl") eat(); };
  const isEnd = () => /^(eof|}|;|nl)$/.test(peek().t);
  const isLval = (n) => n && (n.t === "id" || n.t === "arr");
  const parseList = (stop = "eof") => { const body = []; while (skipSep(), peek().t !== stop && peek().t !== "eof") body.push(parseStmt()); return body; };
  const parseBlock = () => { expect("{"); const body = parseList("}"); expect("}"); return { t: "block", body }; };
  const parseParam = () => { const name = expect("id").v; const arr = peek().t === "[" && (eat(), expect("]"), true); return { name, arr }; };
  function parseDef() {
    eat(); const name = expect("id").v; expect("(");
    const params = [];
    if (peek().t !== ")") do { params.push(parseParam()); } while (peek().t === "," && eat());
    expect(")"); skipNl(); expect("{"); skipSep();
    const autos = [];
    while (peek().t === "auto") { eat(); do { autos.push(parseParam()); } while (peek().t === "," && eat()); skipSep(); }
    const body = parseList("}"); expect("}");
    return { t: "def", name, params, autos, body, mathlib };
  }
  function parseStmt() {
    const tk = peek();
    if (tk.t === "err") errTok(eat());
    if (tk.t === "{") return parseBlock();
    if (tk.t === "define") return parseDef();
    if (tk.t === "break" || tk.t === "continue") { eat(); return { t: tk.t }; }
    if (tk.t === "quit" || tk.t === "halt") { eat(); return { t: "quit" }; }
    if (tk.t === "return") { eat(); return { t: "ret", e: isEnd() ? null : parseExpr() }; }
    if (tk.t === "print") {
      eat(); const args = [];
      do { args.push(peek().t === "str" ? { t: "str", v: eat().v } : parseExpr()); } while (peek().t === "," && eat());
      return { t: "print", args };
    }
    if (tk.t === "if") {
      eat(); expect("("); const cond = parseExpr(); expect(")"); skipNl();
      const then = parseStmt();
      let els = null;
      if (peek().t === "else") { eat(); skipNl(); els = parseStmt(); }
      return { t: "if", cond, then, els };
    }
    if (tk.t === "while") { eat(); expect("("); const cond = parseExpr(); expect(")"); skipNl(); return { t: "while", cond, body: parseStmt() }; }
    if (tk.t === "for") {
      eat(); expect("(");
      const init = peek().t === ";" ? null : parseExpr(); expect(";");
      const cond = peek().t === ";" ? null : parseExpr(); expect(";");
      const upd = peek().t === ")" ? null : parseExpr(); expect(")"); skipNl();
      return { t: "for", init, cond, upd, body: parseStmt() };
    }
    if (tk.t === "str") return { t: "str", v: eat().v };
    const e = parseExpr();
    return { t: "expr", e, print: e.t !== "assign" };
  }
  const parseExpr = () => {
    const l = parseOr();
    if (!ASSIGN.has(peek().t)) return l;
    if (!isLval(l)) syn();
    return { t: "assign", op: eat().t, l, r: parseExpr() };
  };
  const bin = (next, ops) => () => { let l = next(); while (ops.includes(peek().t)) l = { t: "bin", op: eat().t, l, r: next() }; return l; };
  const parseOr = bin(() => parseAnd(), ["||"]);
  const parseAnd = bin(() => parseNot(), ["&&"]);
  const parseNot = () => (peek().t === "!" ? (eat(), { t: "un", op: "!", e: parseNot() }) : parseCmp());
  const parseCmp = bin(() => parseAdd(), ["==", "!=", "<", "<=", ">", ">="]);
  const parseAdd = bin(() => parseMul(), ["+", "-"]);
  const parseMul = bin(() => parsePow(), ["*", "/", "%"]);
  const parsePow = () => { const l = parseNeg(); return peek().t === "^" ? (eat(), { t: "bin", op: "^", l, r: parsePow() }) : l; };
  const parseNeg = () => (peek().t === "-" ? (eat(), { t: "un", op: "-", e: parseNeg() }) : parsePrim());
  function parsePrim() {
    const tk = peek();
    if (tk.t === "err") errTok(eat());
    if (tk.t === "++" || tk.t === "--") { eat(); const l = parsePrim(); if (!isLval(l)) syn(tk); return { t: "inc", op: tk.t, pre: true, l }; }
    if (tk.t === "num") return { t: "num", v: eat().v };
    if (tk.t === ".") { eat(); return { t: "id", v: "last" }; }
    if (tk.t === "(") { eat(); const e = parseExpr(); expect(")"); return { t: "paren", e }; }
    if (tk.t === "id") {
      eat(); let node = { t: "id", v: tk.v };
      if (peek().t === "(") {
        eat(); const args = [];
        if (peek().t !== ")") do { args.push(parseExpr()); } while (peek().t === "," && eat());
        expect(")");
        if ((tk.v === "sqrt" || tk.v === "length" || tk.v === "scale") && args.length !== 1) syn(tk);
        return { t: "call", name: tk.v, args };
      }
      if (peek().t === "[") { eat(); const idx = parseExpr(); expect("]"); node = { t: "arr", name: tk.v, idx }; }
      return peek().t === "++" || peek().t === "--" ? { t: "inc", op: eat().t, pre: false, l: node } : node;
    }
    syn(tk);
  }
  return {
    next() { skipSep(); if (peek().t === "eof") return null; if (peek().t === "err") errTok(eat()); const s = parseStmt(); if (!isEnd() && peek().t !== "err") syn(); return s; },
    skipLine() { while (peek().t !== "eof" && eat().t !== "nl") {} },
  };
}
