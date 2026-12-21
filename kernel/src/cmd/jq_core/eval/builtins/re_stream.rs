//! Streaming and replacement regex builtins (`scan`, `splits`, `sub`, `gsub`) for JQB PR 2.
use super::super::super::value::{scalar, Value, Values};
use super::super::{count_units, Eval, Meter, QueryFail, DONE};
use super::regex::{cap_at, run_cap};
use super::text_of;
use crate::mem::{Budget, KBytes};
use crate::regex::{Captures, CompiledRegex};

fn expand_repl(re: &CompiledRegex, repl: &[u8], hay: &[u8], caps: &Captures, ncap: usize, out: &mut KBytes) -> Result<(), QueryFail> {
    let mut i = 0;
    while let Some(&b) = repl.get(i) {
        if b == b'\\' {
            if let Some(&next) = repl.get(i + 1) { out.try_push(next)?; i += 2; continue; }
        } else if b == b'$' {
            match repl.get(i + 1) {
                Some(b'0'..=b'9') => {
                    let mut j = i + 1;
                    while repl.get(j) == Some(&b'0') { j += 1; }
                    let (mut idx, mut end) = (0usize, j);
                    while let Some(&d @ b'0'..=b'9') = repl.get(end) {
                        let next = idx.saturating_mul(10).saturating_add((d - b'0') as usize);
                        if next > ncap { break; } idx = next; end += 1;
                    }
                    if let Some(s) = cap_at(hay, caps, idx) { out.try_extend_from_slice(s)?; } i = end; continue;
                }
                Some(b'{') => if let Some(rel) = repl.get(i + 2..).and_then(|s| s.iter().position(|&c| c == b'}')) {
                    if let Some(idx) = re.group_index(repl.get(i + 2..i + 2 + rel).unwrap_or(&[])) {
                        if let Some(s) = cap_at(hay, caps, idx) { out.try_extend_from_slice(s)?; }
                        i += rel + 3; continue;
                    }
                },
                _ => {}
            }
        }
        out.try_push(b)?; i += 1;
    }
    Ok(())
}

impl Eval {
    #[inline(never)]
    pub(super) fn re_scan(&mut self, re: &mut CompiledRegex, hs: &[u8], budget: &Budget, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let (ncap, mut at) = (re.capture_count(), 0usize);
        while at <= hs.len() {
            meter.iteration()?;
            let Some(caps) = run_cap(re, hs, at, budget, meter)? else { break };
            let sp = caps.full();
            let item = if ncap > 0 {
                let arr = values.try_array()?;
                for i in 1..=ncap {
                    meter.member(true, i - 1)?;
                    let v = cap_at(hs, &caps, i).map_or(Ok(Value::Null), |s| text_of(values, s))?; values.try_push(arr, v)?;
                } Value::Array(arr)
            } else { text_of(values, hs.get(sp.start..sp.end).unwrap_or(&[]))? };
            self.check_slot(self.current.acc.len(), meter)?; self.acc(item)?;
            if sp.end == sp.start { if sp.end >= hs.len() { break; } at = sp.end.saturating_add(scalar(hs, sp.end).1); } else { at = sp.end; }
        } self.phase(DONE); Ok(())
    }

    #[inline(never)]
    pub(super) fn re_splits(&mut self, re: &mut CompiledRegex, hs: &[u8], budget: &Budget, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let (mut at, mut cur) = (0usize, 0usize);
        loop {
            meter.iteration()?;
            let mut failed = false;
            let hit = re.find_at(hs, at, budget, &mut |w| {
                if meter.charge_step(w).is_err() { failed = true; Err(()) } else { Ok(()) }
            }).ok().flatten();
            if failed { meter.charge(0)?; }
            let Some(sp) = hit else {
                let v = text_of(values, hs.get(cur..).unwrap_or(&[]))?;
                self.check_slot(self.current.acc.len(), meter)?; self.acc(v)?; break;
            };
            if sp.end == sp.start && sp.end >= hs.len() { self.current.acc.clear(); break; }
            let v = text_of(values, hs.get(cur..sp.start).unwrap_or(&[]))?;
            self.check_slot(self.current.acc.len(), meter)?; self.acc(v)?; cur = sp.end;
            at = if sp.end == sp.start { sp.end.saturating_add(scalar(hs, sp.end).1) } else { sp.end };
        }
        self.phase(DONE); Ok(())
    }

    #[inline(never)]
    pub(super) fn re_sub(&mut self, re: &mut CompiledRegex, hs: &[u8], global: bool, budget: &Budget, values: &mut Values, meter: &mut Meter) -> Result<(), QueryFail> {
        let repl_id = self.coerce_text(values, self.get(1, 0).unwrap_or(Value::Null), meter)?;
        let (mut repl, mut out) = (KBytes::new_in(budget), KBytes::new_in(budget)); repl.try_extend_from_slice(values.text(repl_id))?;
        let (ncap, mut at, mut cur) = (re.capture_count(), 0usize, 0usize);
        while at <= hs.len() {
            meter.iteration()?;
            let Some(caps) = run_cap(re, hs, at, budget, meter)? else { break };
            let sp = caps.full();
            out.try_extend_from_slice(hs.get(cur..sp.start).unwrap_or(&[]))?;
            expand_repl(re, repl.as_slice(), hs, &caps, ncap, &mut out)?; meter.string(count_units(out.as_slice()) as u64)?;
            cur = sp.end; if !global { break; }
            if sp.end == sp.start {
                if sp.end >= hs.len() { break; }
                let step = scalar(hs, sp.end).1;
                out.try_extend_from_slice(hs.get(sp.end..sp.end + step).unwrap_or(&[]))?;
                cur = sp.end + step; at = cur;
            } else { at = sp.end; }
        }
        out.try_extend_from_slice(hs.get(cur..).unwrap_or(&[]))?;
        meter.string(count_units(out.as_slice()) as u64)?;
        let v = text_of(values, out.as_slice())?; self.emit(v)
    }
}
