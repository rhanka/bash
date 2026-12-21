// Lexer and recursive-descent parser for bc (clean-room from POSIX/GNU bc(1)).
import { BcError } from "./bc-num.js";

const TWO = new Set(["==", "!=", "<=", ">=", "&&", "||", "++", "--", "+=", "-=", "*=", "/=", "%=", "^="]);
const KW = new Set(["if", "else", "while", "for", "break", "continue", "return", "define", "auto", "print", "quit", "halt"]);
const isNumCh = (c) => (c >= "0" && c <= "9") || (c >= "A" && c <= "Z");

export function tokenize(src) {
  const toks = [];
  for (let i = 0; i < src.length; ) {
    const ch = src[i];
    if (ch === " " || ch === "\t" || ch === "\r") { i++; continue; }
    if (ch === "\\" && src[i + 1] === "\n") { i += 2; continue; }
    if (ch === "#") { while (i < src.length && src[i] !== "\n") i++; continue; }
    if (ch === "/" && src[i + 1] === "*") {
      const end = src.indexOf("*/", i + 2);
      if (end === -1) throw new BcError("EOF in comment");
      i = end + 2; continue;
    }
    if (ch === "\n") { toks.push({ t: "nl", v: "\n" }); i++; continue; }
    if (ch === '"') {
      const j = src.indexOf('"', i + 1);
      if (j === -1) throw new BcError("EOF in string");
      toks.push({ t: "str", v: src.slice(i + 1, j) }); i = j + 1; continue;
    }
    if (isNumCh(ch) || (ch === "." && isNumCh(src[i + 1] ?? ""))) {
      let j = i, dot = false;
      while (j < src.length && (isNumCh(src[j]) || (src[j] === "." && !dot && (dot = true)))) j++;
      toks.push({ t: "num", v: src.slice(i, j) }); i = j; continue;
    }
    if (ch >= "a" && ch <= "z") {
      let j = i + 1;
      while (j < src.length && /[a-z0-9_]/.test(src[j])) j++;
      const v = src.slice(i, j);
      toks.push({ t: KW.has(v) ? v : "id", v }); i = j; continue;
    }
    const two = src.slice(i, i + 2);
    if (TWO.has(two)) { toks.push({ t: two, v: two }); i += 2; }
    else { toks.push({ t: ch, v: ch }); i++; }
  }
  toks.push({ t: "eof", v: "" });
  return toks;
}

export function parseProgram(src, mathlib = false) {
  const toks = tokenize(src);
  let pos = 0;
  const peek = () => toks[pos] ?? { t: "eof", v: "" };
  const eat = () => toks[pos++];
  const expect = (t) => { const tk = eat(); if (tk.t !== t) throw new BcError(`syntax error: expected '${t}', got '${tk.v || tk.t}'`); return tk; };
  const skipSep = () => { while (peek().t === ";" || peek().t === "nl") eat(); };
  const skipNl = () => { while (peek().t === "nl") eat(); };
  const isEnd = () => /^(eof|}|;|nl)$/.test(peek().t);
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
  const ASSIGN = new Set(["=", "+=", "-=", "*=", "/=", "%=", "^="]);
  const parseExpr = () => { const l = parseOr(); return ASSIGN.has(peek().t) ? { t: "assign", op: eat().t, l, r: parseExpr() } : l; };
  const bin = (next, ops) => () => { let l = next(); while (ops.includes(peek().t)) l = { t: "bin", op: eat().t, l, r: next() }; return l; };
  const parseOr = bin(() => parseAnd(), ["||"]);
  const parseAnd = bin(() => parseNot(), ["&&"]);
  const parseNot = () => (peek().t === "!" ? (eat(), { t: "un", op: "!", e: parseNot() }) : parseCmp());
  const parseCmp = bin(() => parseAdd(), ["==", "!=", "<", "<=", ">", ">="]);
  const parseAdd = bin(() => parseMul(), ["+", "-"]);
  const parseMul = bin(() => parseNeg(), ["*", "/", "%"]);
  const parseNeg = () => (peek().t === "-" ? (eat(), { t: "un", op: "-", e: parseNeg() }) : parsePow());
  const parsePow = () => { const l = parsePrim(); return peek().t === "^" ? (eat(), { t: "bin", op: "^", l, r: parseNeg() }) : l; };
  function parsePrim() {
    const tk = peek();
    if (tk.t === "++" || tk.t === "--") { eat(); return { t: "inc", op: tk.t, pre: true, l: parsePrim() }; }
    if (tk.t === "num") return { t: "num", v: eat().v };
    if (tk.t === ".") { eat(); return { t: "id", v: "last" }; }
    if (tk.t === "(") { eat(); const e = parseExpr(); expect(")"); return { t: "paren", e }; }
    if (tk.t === "id") {
      eat(); let node = { t: "id", v: tk.v };
      if (peek().t === "(") {
        eat(); const args = [];
        if (peek().t !== ")") do { args.push(parseExpr()); } while (peek().t === "," && eat());
        expect(")"); return { t: "call", name: tk.v, args };
      }
      if (peek().t === "[") { eat(); const idx = parseExpr(); expect("]"); node = { t: "arr", name: tk.v, idx }; }
      return peek().t === "++" || peek().t === "--" ? { t: "inc", op: eat().t, pre: false, l: node } : node;
    }
    throw new BcError(`syntax error near '${tk.v || tk.t}'`);
  }
  return parseList("eof");
}
