//! Iterative, resumable `case` statement evaluator (`Command::Case`, §5.6).
use super::super::param::{Src, WordEval};
use super::super::syntax::{CaseTerm, Span, WordId};
use super::super::*;
use super::Frame;

enum CasePhase {
    Word(WordId),
    Pattern { item_idx: usize, pat_idx: usize },
    AfterBody { item_idx: usize },
}

pub(super) struct CaseState {
    items: Span,
    in_cond: bool,
    phase: CasePhase,
    subject: KBytes,
    ran_body: bool,
    ev: Option<KBox<WordEval>>,
}

impl Fiber {
    #[inline(never)]
    pub(super) fn start_case(&mut self, word: WordId, items: Span, in_cond: bool) -> Result<(), Fail> {
        let st = CaseState {
            items,
            in_cond,
            phase: CasePhase::Word(word),
            subject: KBytes::new_in(&self.live),
            ran_body: false,
            ev: None,
        };
        self.vm.frames.try_push(Frame::Case(KBox::try_new_in(st, &self.live).map_err(|(_, e)| e)?))?;
        Ok(())
    }

    #[inline(never)]
    fn suspend_case(&mut self, ast: &Ast, st: KBox<CaseState>) -> Result<Option<Step>, Fail> {
        let req = self.vm.subst_req.take();
        self.vm.frames.try_push(Frame::Case(st))?;
        let Some(part) = req else { return Ok(Some(Step::OutOfFuel)) };
        self.start_subst(ast, part, 1)?;
        Ok(None)
    }

    #[inline(never)]
    pub(super) fn step_case(&mut self, program: &Program, mut st: KBox<CaseState>) -> Result<Option<Step>, Fail> {
        let ast = &program.ast;
        loop {
            if st.ev.is_none() && !self.tick() {
                self.vm.frames.try_push(Frame::Case(st))?;
                return Ok(Some(Step::OutOfFuel));
            }
            match st.phase {
                CasePhase::Word(word) => {
                    let Some(mut done) = self.word_job(ast, &mut st.ev, |f| f.start_scalar(ast, Src::Word(word), false, false))? else {
                        return self.suspend_case(ast, st);
                    };
                    st.subject = done.take_scalar(self);
                    st.phase = CasePhase::Pattern { item_idx: 0, pat_idx: 0 };
                }
                CasePhase::Pattern { item_idx, pat_idx } => {
                    let items = &ast.case_items[st.items.range()];
                    if item_idx >= items.len() {
                        if !st.ran_body { self.last_exit = 0; }
                        return Ok(None);
                    }
                    let item = items[item_idx];
                    let pats = &ast.word_lists[item.patterns.range()];
                    if pat_idx >= pats.len() {
                        st.phase = CasePhase::Pattern { item_idx: item_idx + 1, pat_idx: 0 };
                        continue;
                    }
                    let pat_word = pats[pat_idx];
                    let Some(mut done) = self.word_job(ast, &mut st.ev, |f| f.start_pattern_word(ast, pat_word))? else {
                        return self.suspend_case(ast, st);
                    };
                    let pat = done.take_scalar(self);
                    if !self.match_glob_pattern(&st.subject, &pat, self.shopt.extglob)? {
                        st.phase = CasePhase::Pattern { item_idx, pat_idx: pat_idx + 1 };
                        continue;
                    }
                    let Some(next_st) = self.enter_case_body(st, item.body, item.terminator, item_idx)? else { return Ok(None) };
                    st = next_st;
                }
                CasePhase::AfterBody { item_idx } => {
                    let items = &ast.case_items[st.items.range()];
                    match items[item_idx].terminator {
                        CaseTerm::DoubleSemi => return Ok(None),
                        CaseTerm::SemiSemiAnd => st.phase = CasePhase::Pattern { item_idx: item_idx + 1, pat_idx: 0 },
                        CaseTerm::SemiAnd => {
                            let next = item_idx + 1;
                            if next >= items.len() { return Ok(None); }
                            let item = items[next];
                            let Some(next_st) = self.enter_case_body(st, item.body, item.terminator, next)? else { return Ok(None) };
                            st = next_st;
                        }
                    }
                }
            }
        }
    }

    #[inline(never)]
    fn enter_case_body(&mut self, mut st: KBox<CaseState>, body: Span, term: CaseTerm, item_idx: usize) -> Result<Option<KBox<CaseState>>, Fail> {
        if body.is_empty() {
            if !st.ran_body { self.last_exit = 0; }
            st.phase = CasePhase::AfterBody { item_idx };
            return Ok(Some(st));
        }
        st.ran_body = true;
        let in_cond = st.in_cond;
        self.vm.frames.try_push(Frame::BodyCatch)?;
        if term != CaseTerm::DoubleSemi {
            st.phase = CasePhase::AfterBody { item_idx };
            self.vm.frames.try_push(Frame::Case(st))?;
        }
        self.vm.frames.try_push(Frame::StmtList { list: body, index: 0, top: false, in_cond })?;
        Ok(None)
    }
}
