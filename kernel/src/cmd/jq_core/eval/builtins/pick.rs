//! `pick(paths...)` builtin over syntactic field/index chains (JQB PR 3).
use super::super::super::json::message;
use super::super::super::query::{Args, Node, Program};
use super::super::super::value::{Value, Values};
use super::super::{get, Eval, Meter, QueryFail};
use super::arg_at;

fn ensure_box(cur: Value, key: Value, values: &mut Values) -> Result<Value, QueryFail> {
    Ok(match (cur, key) {
        (v @ Value::Object(_), Value::Text(_)) | (v @ Value::Array(_), Value::Num(_)) => v,
        (Value::Object(_), Value::Num(_)) =>
            return Err(message(values.budget(), &[b"Cannot index object with number"])),
        (Value::Array(_), Value::Text(_)) =>
            return Err(message(values.budget(), &[b"Cannot index array with string"])),
        (_, Value::Text(_)) => Value::Object(values.try_object()?),
        (_, Value::Num(_)) => Value::Array(values.try_array()?),
        _ => cur,
    })
}

fn shallow_box(v: Value, values: &mut Values, meter: &mut Meter) -> Result<Value, QueryFail> {
    match v {
        Value::Object(oid) => {
            let (n, mut pos) = (values.try_object()?, 0);
            while let Some((k, next)) = values.next_key(oid, pos) {
                pos = next;
                meter.iteration()?;
                if let Some(cv) = values.object_get(oid, k) {
                    meter.member(false, 0)?; values.try_set(n, k, cv)?;
                }
            }
            Ok(Value::Object(n))
        }
        Value::Array(aid) => {
            let n = values.try_array()?;
            for i in 0..values.array(aid).len() {
                meter.iteration()?;
                if let Some(&cv) = values.array(aid).get(i) {
                    meter.member(true, i)?; values.try_push(n, cv)?;
                }
            }
            Ok(Value::Array(n))
        }
        _ => Ok(v),
    }
}

fn set_in(out: &mut Value, keys: &[Value], val: Value, shared: bool, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
    let Some(&first) = keys.first() else { return Ok(()) };
    *out = ensure_box(*out, first, values)?;
    if shared { *out = shallow_box(*out, values, meter)?; }
    let mut cur = *out;
    for i in 0..keys.len() {
        let Some(&k) = keys.get(i) else { break };
        let leaf = i + 1 == keys.len();
        let next_val = if leaf {
            val
        } else if let Some(&nk) = keys.get(i + 1) {
            let b = ensure_box(get(values, cur, k), nk, values)?;
            if shared { shallow_box(b, values, meter)? } else { b }
        } else { break };
        match (cur, k) {
            (Value::Object(oid), Value::Text(tid)) => {
                if leaf { meter.member(false, 0)?; }
                values.try_set(oid, tid, next_val)?;
            }
            (Value::Array(aid), Value::Num(n)) => {
                let at = n as usize;
                meter.over(at as u64 + 1, meter.caps.array, b"query array index", false, "maxArrayElements")?;
                if leaf { meter.member(true, at)?; }
                values.try_set_at(aid, at, next_val)?;
            }
            _ => break,
        }
        cur = next_val;
    }
    Ok(())
}

impl Eval {
    #[inline(never)]
    pub(super) fn pick_op(&mut self, args: Args, prog: &Program,
        values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let input = self.current.input;
        let Some(root) = arg_at(prog, args, 0) else { return self.emit(Value::Null) };
        let mut out = Value::Null;
        let mut shared = false;
        self.current.pending.clear();
        self.current.pending.try_push(root)?;
        while let Some(mut nid) = self.current.pending.pop() {
            meter.iteration()?;
            self.items.clear();
            let mut skip = false;
            loop {
                match prog.nodes.as_slice().get(nid as usize).copied() {
                    Some(Node::Comma { left, right }) => {
                        self.current.pending.try_push(right)?;
                        self.current.pending.try_push(left)?;
                        skip = true;
                        break;
                    }
                    Some(Node::Group(inner)) => nid = inner,
                    Some(Node::Empty) => { skip = true; break; }
                    Some(Node::Call { name, args }) if args.is_none_or(|a| a.len == 0) && values.text(name) == b"empty" => { skip = true; break; }
                    Some(Node::Identity) => break,
                    Some(Node::Field { base, name }) => { self.items.try_push(Value::Text(name))?; nid = base; }
                    Some(Node::Index { base, index }) => {
                        let k = match prog.nodes.as_slice().get(index as usize).copied() {
                            Some(Node::Literal(Value::Num(n)))
                                if n.is_finite() && n >= 0.0 && n == crate::num::f64_trunc(n) => Value::Num(n),
                            Some(Node::Literal(Value::Text(t))) => Value::Text(t),
                            _ => return self.emit(input),
                        };
                        self.items.try_push(k)?;
                        nid = base;
                    }
                    _ => return self.emit(input),
                }
            }
            if skip { continue; }
            if self.items.is_empty() {
                out = input;
                shared = true;
                continue;
            }
            self.items.as_mut_slice().reverse();
            let mut val = input;
            for &k in self.items.as_slice() { val = get(values, val, k); }
            set_in(&mut out, self.items.as_slice(), val, shared, values, meter)?;
        }
        self.emit(out)
    }
}
