//! Exec-time alias expansion for `bc2` (SZ-BC2 S7b).
//! Reuses `fiber/alias.rs` storage, quoting, limit checks and coverage reorder helpers.
use super::*;
use super::alias_unit::AliasFrame;
use super::code::Emitter;
use super::compile::Front;
use super::dispatch::Run;
use crate::fiber::vm::AliasCovRec;

impl Fiber {

    /// Attempts exec-time alias expansion on a bare literal command word.
    /// Returns `Ok(true)` if entered (caller continues the dispatch loop).
    pub(super) fn bc_try_alias(
        &mut self,
        name: &KBytes,
        args: &KVec<KBytes>,
        alias_arg0: bool,
        cov_mark: usize,
        cov_bounds: &[usize],
    ) -> Result<bool, Fail> {
        if !self.shopt.expand_aliases { return Ok(false); }
        let mut eff_value = self.alias_value(name)?;
        if eff_value.is_empty() { return Ok(false); }
        let depth_name = bytes_in(name, &self.live)?;
        let mut eff_name = bytes_in(name, &self.live)?;
        let mut skip = 0usize;
        let mut shape = self.value_shape(&eff_value);
        if eff_value.ends_with(b" ") && shape.single && shape.name_only && alias_arg0 {
            if let Some(first) = args.first() {
                let v2 = self.alias_value(first)?;
                if !v2.is_empty() {
                    eff_name = bytes_in(first, &self.live)?;
                    eff_value = v2;
                    skip = 1;
                    shape = self.value_shape(&eff_value);
                }
            }
        }
        let mut text = KBytes::new_in(&self.scratch);
        self.alias_push(&mut text, &eff_value, &eff_name)?;
        let own_end = text.len() as u32;
        for arg in args.iter().skip(skip) {
            self.alias_push_quoted(&mut text, arg, &eff_name)?;
        }
        let text = bytes_in(&text, &self.live)?;
        self.alias_depth_check(&depth_name)?;
        if self.shell.coverage {
            let multi_cov = if !shape.single {
                self.alias_multi_cov(cov_mark, cov_bounds, shape.target_named && shape.target_key != u32::MAX)?
            } else {
                None
            };
            let (args_at, entered_at) = match multi_cov {
                Some(rec) => rec,
                None if shape.single && shape.named => (cov_bounds.first().copied().unwrap_or(self.coverage.len()), self.coverage.len()),
                None => (self.coverage.len(), self.coverage.len()),
            };
            let target_key = if (shape.single && shape.named) || multi_cov.is_some() { shape.target_key } else { u32::MAX };
            self.vm.bc.alias_seq = self.vm.bc.alias_seq.wrapping_add(1);
            let prog = self.vm.bc.alias_seq as usize;
            let rec = AliasCovRec {
                args_at,
                entered_at,
                dispatch_at: 0,
                prog,
                target_key,
                wg_from: if shape.single { shape.argc } else { shape.target_argc },
                single: shape.single && target_key != u32::MAX,
                consumed: false,
                chained: false,
                finalized: target_key == u32::MAX,
            };
            if let Some(parent) = self.vm.bc.aliases.last() {
                let pprog = parent.cov_prog;
                for pr in self.vm.alias_cov_stack.as_mut_slice().iter_mut().rev() {
                    if pr.prog == pprog { pr.chained = true; break; }
                }
            }
            self.vm.alias_cov_stack.try_push(rec)?;
        }
        self.vm.alias_active.try_push(eff_name)?;
        self.vm.source_depth = self.vm.source_depth.saturating_add(1);
        let fallback_name = bytes_in(name, &self.live)?;
        let mut fallback_args = KVec::with_capacity_in(args.len(), &self.live)?;
        for a in args.iter() { fallback_args.try_push(bytes_in(a, &self.live)?)?; }
        let m = &mut self.vm.bc;
        let old_unit = m.cur_unit;
        let old_own_end = m.own_end;
        m.unit_seq = m.unit_seq.saturating_add(1);
        m.cur_unit = m.unit_seq;
        m.own_end = own_end;
        let mut new_pool = Pool::new(&self.live);
        new_pool.src = text;
        let old_pool = core::mem::replace(&mut m.pool, new_pool);
        let old_chunk = m.chunk.take().ok_or(code::Fault::Invalid)?;
        let old_run = core::mem::replace(&mut m.run, Run::new(&self.live));
        let old_spans = core::mem::replace(&mut m.fn_spans, KVec::new_in(&self.live));
        m.front = Front::new(&self.live);
        m.front.in_alias = true;
        m.writing = Some(Emitter::new(&self.live));
        m.checking = None;
        let cov_prog = m.alias_seq as usize;
        let frame = AliasFrame {
            unit: old_unit,
            own_end: old_own_end,
            pool: old_pool,
            chunk: old_chunk,
            run: old_run,
            fn_spans: old_spans,
            line: self.current_line,
            depth_name,
            fallback_name,
            fallback_args,
            single: shape.single,
            skip_sc: shape.single && shape.named,
            disp_done: false,
            cov_prog,
            target_last: shape.target_named && shape.target_key != u32::MAX,
        };
        m.aliases.try_push(frame)?;
        self.current_line = 1;
        Ok(true)
    }

}
