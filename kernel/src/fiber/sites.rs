//! Static command-site analysis over the runtime parser's arenas.
use super::syntax::{identifier, ArithExpr, ArithId, Ast, CmdId, Command, CondExpr, CondId, Error, BraceItem, ParamOp, RedirTarget, SimpleCmd, Span, WordId, WordPart};
use crate::mem::{KBytes, KVec};

const FIELD_CAP: usize = 1024;

pub(super) struct Folded {
    pub value: Option<KBytes>,
    pub pilot: bool,
    pub opaque: bool,
}

struct Fold {
    data: [u8; FIELD_CAP],
    len: usize,
    dynamic: bool,
    pilot: bool,
    opaque: bool,
}

impl Fold {
    fn parts(
        &mut self,
        ast: &Ast,
        parts: Span,
        quoted: bool,
        work: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<(), Error> {
        for index in parts.range() {
            work(1).map_err(|()| Error::Work)?;
            let span = match ast.parts[index] {
                WordPart::Literal(span) | WordPart::Escaped(span) | WordPart::SingleQuoted(span) => span,
                WordPart::AnsiCQuoted(span) => {
                    self.pilot = false;
                    work((span.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
                    self.opaque |= core::str::from_utf8(ast.bytes(span)).is_err();
                    span
                }
                WordPart::DoubleQuoted(inner) => {
                    self.parts(ast, inner, true, work)?;
                    continue;
                }
                WordPart::ParamExpand(index) if quoted => {
                    let param = ast.param_expands[index as usize];
                    work((param.parameter.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
                    self.dynamic = true;
                    self.pilot &= param.op.is_none() && identifier(ast.bytes(param.parameter));
                    continue;
                }
                _ => {
                    self.dynamic = true;
                    self.pilot = false;
                    continue;
                }
            };
            work((span.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
            let end = self.len + span.len();
            if let Some(slot) = self.data.get_mut(self.len..end) {
                slot.copy_from_slice(ast.bytes(span));
            }
            self.len = end;
        }
        Ok(())
    }
}

pub(super) fn fold(
    ast: &Ast,
    word: WordId,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<Folded, Error> {
    let mut state = Fold {
        data: [0; FIELD_CAP],
        len: 0,
        dynamic: false,
        pilot: true,
        opaque: false,
    };
    state.parts(ast, ast.words[word.0 as usize].parts, false, work)?;
    let value = if state.dynamic {
        None
    } else {
        let bytes = state.data.get(..state.len).ok_or(Error::Work)?;
        work((bytes.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
        if core::str::from_utf8(bytes).is_ok() {
            Some(crate::util::bytes_in(bytes, ast.bytes.budget())?)
        } else {
            state.opaque = true;
            None
        }
    };
    Ok(Folded { value, pilot: state.pilot, opaque: state.opaque })
}

const SITE_CAP: usize = 128;
const ARGV_CAP: usize = 64;

pub(super) struct Site {
    pub span: Span,
    pub name: Option<KBytes>,
    pub args: KVec<Option<KBytes>>,
    pub dynamic: bool,
    pub indeterminate: bool,
}

pub(super) struct Report {
    pub pilot: bool,
    pub opaque: bool,
    pub sites: KVec<Site>,
}

enum Edge {
    List(Span),
    Command(CmdId, Span),
    Parts(Span, Span),
    Param(u32, Span),
    Arith(ArithId, Span),
    Cond(CondId, Span),
}

struct Walker<'a, 'w> {
    pending: KVec<Edge>,
    ast: &'a Ast,
    work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
    report: Report,
}

impl Report {
    pub(super) fn walk(ast: &Ast, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Self, Error> {
        let mut walker = Walker {
            pending: KVec::new_in(ast.bytes.budget()),
            ast,
            work,
            report: Report {
                pilot: true,
                opaque: false,
                sites: KVec::new_in(ast.bytes.budget()),
            },
        };
        walker.push(Edge::List(ast.root))?;
        while let Some(edge) = walker.pending.pop() {
            walker.charge(1)?;
            match edge {
                Edge::List(list) => walker.list(list)?,
                Edge::Command(id, source) => walker.command(id, source)?,
                Edge::Parts(parts, source) => walker.parts(parts, source)?,
                Edge::Param(index, source) => walker.param(index, source)?,
                Edge::Arith(id, source) => walker.arith(id, source)?,
                Edge::Cond(id, source) => walker.cond(id, source)?,
            }
        }
        for mut index in 1..walker.report.sites.len() {
            while index > 0 {
                walker.charge(1)?;
                let sites = &mut walker.report.sites;
                if sites[index - 1].span.start <= sites[index].span.start {
                    break;
                }
                sites.swap(index - 1, index);
                index -= 1;
            }
        }
        Ok(walker.report)
    }
}

impl Walker<'_, '_> {
    fn charge(&mut self, units: u64) -> Result<(), Error> {
        (self.work)(units).map_err(|()| Error::Work)
    }

    fn push(&mut self, edge: Edge) -> Result<(), Error> {
        self.charge(1)?;
        Ok(self.pending.try_push(edge)?)
    }

    fn list(&mut self, list: Span) -> Result<(), Error> {
        let ast = self.ast;
        for index in list.range() {
            self.charge(1)?;
            let stmt = ast.stmts[ast.stmt_lists[index].0 as usize];
            self.report.pilot &= stmt.ops.is_empty() && !stmt.background && stmt.deferred_error.is_none();
            for index in stmt.pipelines.range() {
                self.charge(1)?;
                let pipe = ast.pipelines[index];
                self.report.pilot &= !pipe.negated && !pipe.timed && pipe.commands.len() <= 2
                    && !pipe.pipe_stderr.range().any(|i| ast.pipe_stderr[i]);
                for index in pipe.commands.range() {
                    self.push(Edge::Command(ast.cmd_lists[index], stmt.root_source.unwrap_or_default()))?;
                }
            }
        }
        Ok(())
    }

    fn command(&mut self, id: CmdId, source: Span) -> Result<(), Error> {
        let ast = self.ast;
        let cmd = ast.commands[id.0 as usize];
        if let Command::Simple(simple) = cmd {
            return self.simple(simple, source);
        }
        self.report.pilot = false;
        match cmd {
            Command::If { clauses, else_body, redirs } => {
                self.redirs(redirs, source)?;
                for index in clauses.range() {
                    let clause = ast.if_clauses[index];
                    self.push(Edge::List(clause.cond))?;
                    self.push(Edge::List(clause.body))?;
                }
                if let Some(body) = else_body {
                    self.push(Edge::List(body))?;
                }
            }
            Command::While { cond, body, redirs } | Command::Until { cond, body, redirs } => {
                self.redirs(redirs, source)?;
                self.push(Edge::List(cond))?;
                self.push(Edge::List(body))?;
            }
            Command::For { words, body, redirs, .. } => {
                self.words(words.unwrap_or_default(), source)?;
                self.redirs(redirs, source)?;
                self.push(Edge::List(body))?;
            }
            Command::CStyleFor { init, cond, update, body, redirs, .. } => {
                for id in [init, cond, update].into_iter().flatten() {
                    self.push(Edge::Arith(id, source))?;
                }
                self.redirs(redirs, source)?;
                self.push(Edge::List(body))?;
            }
            Command::Group { body, redirs } | Command::Subshell { body, redirs } => {
                self.redirs(redirs, source)?;
                self.push(Edge::List(body))?;
            }
            Command::Case { word, items, redirs } => {
                self.word(word, source)?;
                self.redirs(redirs, source)?;
                for index in items.range() {
                    let item = ast.case_items[index];
                    self.words(item.patterns, source)?;
                    self.push(Edge::List(item.body))?;
                }
            }
            Command::FunctionDef { body, redirs, .. } => {
                self.redirs(redirs, source)?;
                self.push(Edge::Command(body, source))?;
            }
            Command::Arithmetic { expr, redirs, .. } => {
                self.push(Edge::Arith(expr, source))?;
                self.redirs(redirs, source)?;
            }
            Command::Conditional { expr, redirs, .. } => {
                self.push(Edge::Cond(expr, source))?;
                self.redirs(redirs, source)?;
            }
            Command::Simple(_) => unreachable!(),
        }
        Ok(())
    }

    fn word(&mut self, word: WordId, source: Span) -> Result<(), Error> {
        self.push(Edge::Parts(self.ast.words[word.0 as usize].parts, source))
    }

    fn words(&mut self, span: Span, source: Span) -> Result<(), Error> {
        for index in span.range() {
            self.word(self.ast.word_lists[index], source)?;
        }
        Ok(())
    }

    fn redirs(&mut self, span: Span, source: Span) -> Result<(), Error> {
        for index in span.range() {
            let word = match self.ast.redirs[index].target {
                RedirTarget::Word(word) | RedirTarget::HereDoc { content: word, .. } => word,
            };
            self.word(word, source)?;
        }
        Ok(())
    }

    fn parts(&mut self, parts: Span, source: Span) -> Result<(), Error> {
        for index in parts.range() {
            self.charge(1)?;
            match self.ast.parts[index] {
                WordPart::DoubleQuoted(inner) => self.push(Edge::Parts(inner, source))?,
                WordPart::CommandSubst { body, .. } | WordPart::ProcessSubst { body, .. } => {
                    self.push(Edge::List(body))?;
                }
                WordPart::BraceExpand(arms) => {
                    for index in arms.range() {
                        self.charge(1)?;
                        if let BraceItem::Word(word) = self.ast.brace_items[index] {
                            self.word(word, source)?;
                        }
                    }
                }
                WordPart::ArithExpand(id) => self.push(Edge::Arith(id, source))?,
                WordPart::ParamExpand(index) => self.push(Edge::Param(index, source))?,
                _ => {}
            }
        }
        Ok(())
    }

    fn param(&mut self, index: u32, source: Span) -> Result<(), Error> {
        let param = self.ast.param_expands[index as usize];
        let word = match param.op {
            Some(ParamOp::DefaultValue { word, .. } | ParamOp::AssignDefault { word, .. }
                | ParamOp::UseAlternative { word, .. }) => Some(word),
            Some(ParamOp::ErrorIfUnset { word, .. } | ParamOp::CaseModification { pattern: word, .. }) => word,
            Some(ParamOp::PatternRemoval { pattern, .. }) => Some(pattern),
            Some(ParamOp::PatternReplacement { pattern, replacement, .. }) => {
                self.word(pattern, source)?;
                replacement
            }
            Some(ParamOp::Substring { offset, length }) => {
                self.push(Edge::Arith(offset, source))?;
                if let Some(length) = length {
                    self.push(Edge::Arith(length, source))?;
                }
                None
            }
            Some(ParamOp::Indirection { inner_op: Some(index) }) => {
                self.push(Edge::Param(index, source))?;
                None
            }
            _ => None,
        };
        if let Some(word) = word {
            self.word(word, source)?;
        }
        Ok(())
    }

    fn cond(&mut self, id: CondId, source: Span) -> Result<(), Error> {
        match self.ast.cond_nodes[id.0 as usize] {
            CondExpr::And { left, right } | CondExpr::Or { left, right } => {
                self.push(Edge::Cond(left, source))?;
                self.push(Edge::Cond(right, source))?;
            }
            CondExpr::Group(id) | CondExpr::Not(id) => self.push(Edge::Cond(id, source))?,
            CondExpr::Binary { left, right, .. } => {
                self.word(left, source)?;
                self.word(right, source)?;
            }
            CondExpr::Unary { operand, .. } | CondExpr::Word(operand) => self.word(operand, source)?,
        }
        Ok(())
    }

    fn arith(&mut self, id: ArithId, source: Span) -> Result<(), Error> {
        let ast = self.ast;
        match ast.arith_nodes[id.0 as usize] {
            ArithExpr::Binary { left, right, .. } => {
                self.push(Edge::Arith(left, source))?;
                self.push(Edge::Arith(right, source))?;
            }
            ArithExpr::Ternary { cond, consequent, alternate } => {
                for id in [cond, consequent, alternate] {
                    self.push(Edge::Arith(id, source))?;
                }
            }
            ArithExpr::Unary { operand, .. } | ArithExpr::Group(operand)
            | ArithExpr::Nested(operand) | ArithExpr::DoubleSubscript { index: operand, .. }
            | ArithExpr::ArrayElement { index: Some(operand), .. } => {
                self.push(Edge::Arith(operand, source))?;
            }
            ArithExpr::Assign { subscript, value, .. } => {
                if let Some(id) = subscript {
                    self.push(Edge::Arith(id, source))?;
                }
                self.push(Edge::Arith(value, source))?;
            }
            ArithExpr::Concat(items) => {
                for index in items.range() {
                    self.push(Edge::Arith(ast.arith_lists[index], source))?;
                }
            }
            ArithExpr::CommandSubst { body, .. } => self.push(Edge::List(body))?,
            _ => {}
        }
        Ok(())
    }

    fn simple(&mut self, simple: SimpleCmd, source: Span) -> Result<(), Error> {
        self.redirs(simple.redirs, source)?;
        for index in simple.assigns.range() {
            self.charge(1)?;
            let assign = self.ast.assigns[index];
            if let Some(word) = assign.value {
                self.word(word, source)?;
            }
            self.words(assign.array.unwrap_or_default(), source)?;
        }
        self.report.pilot &= simple.assigns.is_empty() && simple.redirs.is_empty();
        let Some(word) = simple.name else {
            self.report.pilot = false;
            return Ok(());
        };
        let Some(span) = simple.name_source else {
            self.report.opaque = true;
            self.report.pilot = false;
            return Ok(());
        };
        if self.report.sites.len() == SITE_CAP || simple.args.len() >= ARGV_CAP {
            return Err(Error::Work);
        }
        self.word(word, span)?;
        let name = fold(self.ast, word, self.work)?;
        let mut site = Site {
            span,
            dynamic: name.value.is_none() && !name.opaque,
            indeterminate: name.value.is_none(),
            name: name.value,
            args: KVec::with_capacity_in(simple.args.len(), self.ast.bytes.budget())?,
        };
        self.report.opaque |= name.opaque;
        self.report.pilot &= name.pilot && !site.indeterminate;
        let mut allow_scalar = false;
        for (arg, index) in simple.args.range().enumerate() {
            self.charge(1)?;
            let word = self.ast.word_lists[index];
            self.word(word, source)?;
            let value = fold(self.ast, word, self.work)?;
            self.report.opaque |= value.opaque;
            self.report.pilot &= value.pilot && (value.value.is_some() || allow_scalar);
            site.dynamic |= value.value.is_none() && !value.opaque;
            site.indeterminate |= value.opaque;
            if arg == 0 {
                allow_scalar = site.name.as_deref() == Some(b"printf") && value.value.is_some();
            }
            site.args.try_push(value.value)?;
        }
        self.report.sites.try_push(site)?;
        Ok(())
    }
}
