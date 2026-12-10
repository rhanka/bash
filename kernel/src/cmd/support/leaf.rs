//! Shared resumable frame for the L16c leaf commands (comm, join, column, fold, expand, unexpand).
use super::lines::LineScan;
use super::Inputs;
use super::super::{CmdCtx, CmdFrame, CmdPoll};
use crate::fiber::Outcome;
use crate::fiber::Fail;
use crate::mem::{Budget, KBytes, KChunks, KVec};

pub(crate) enum LeafPhase { Acquire, Collect, Process, Merge, Emit, Flush }

pub(crate) enum LeafKind { Comm, Expand, Unexpand, Fold, Column, Join }

pub(crate) struct LeafFrame {
    pub kind: LeafKind,
    pub inputs: Inputs, pub lines: LineScan, pub phase: LeafPhase,
    pub out_buf: KChunks, pub written: u64,
    pub sep: Option<KBytes>, pub out_sep: Option<KBytes>,
    pub width: u64, pub table: bool, pub no_merge: bool,
    pub breaks: bool, pub bytes_mode: bool, pub initial: bool, pub all: bool,
    pub stops: KVec<u64>,
    pub text_lines: KVec<KBytes>, pub cur: KBytes, pub cur_open: bool,
    pub suppress: [bool; 3], pub left: KVec<KBytes>, pub right: KVec<KBytes>,
    pub f1: u64, pub f2: u64, pub ignore: bool, pub a_flag: [bool; 2], pub v_flag: [bool; 2],
    pub e_str: Option<KBytes>, pub format: KVec<KBytes>,
    pub left_all: KVec<KBytes>, pub left_start: KVec<usize>, pub left_count: KVec<usize>, pub left_keys: KVec<KBytes>,
    pub right_all: KVec<KBytes>, pub right_start: KVec<usize>, pub right_count: KVec<usize>, pub right_keys: KVec<KBytes>,
    pub matched: KVec<bool>, pub mi: usize, pub mj: usize,
}

pub(crate) fn leaf_frame(kind: LeafKind, inputs: Inputs, budget: &Budget) -> LeafFrame {
    LeafFrame {
        kind, inputs, lines: LineScan::new(budget), phase: LeafPhase::Acquire,
        out_buf: KChunks::new_in(budget), written: 0,
        sep: None, out_sep: None,
        width: 80, table: false, no_merge: false,
        breaks: false, bytes_mode: false, initial: false, all: false,
        stops: KVec::new_in(budget),
        text_lines: KVec::new_in(budget), cur: KBytes::new_in(budget), cur_open: false,
        suppress: [false; 3], left: KVec::new_in(budget), right: KVec::new_in(budget),
        f1: 1, f2: 1, ignore: false, a_flag: [false; 2], v_flag: [false; 2],
        e_str: None, format: KVec::new_in(budget),
        left_all: KVec::new_in(budget), left_start: KVec::new_in(budget), left_count: KVec::new_in(budget), left_keys: KVec::new_in(budget),
        right_all: KVec::new_in(budget), right_start: KVec::new_in(budget), right_count: KVec::new_in(budget), right_keys: KVec::new_in(budget),
        matched: KVec::new_in(budget), mi: 0, mj: 0,
    }
}

impl CmdFrame for LeafFrame {
    #[inline(never)]
    fn resume(&mut self, ctx: &mut CmdCtx<'_>, outcome: Option<Outcome<'_>>) -> Result<CmdPoll, Fail> {
        match self.kind {
            LeafKind::Comm => self.resume_comm(ctx, outcome),
            LeafKind::Expand => self.resume_expand(ctx, outcome),
            LeafKind::Unexpand => self.resume_unexpand(ctx, outcome),
            LeafKind::Fold => self.resume_fold(ctx, outcome),
            LeafKind::Column => self.resume_column(ctx, outcome),
            LeafKind::Join => self.resume_join(ctx, outcome),
        }
    }
}
