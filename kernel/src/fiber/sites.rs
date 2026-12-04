//! Static command-site analysis over the runtime parser's arenas.
use super::syntax::{identifier, Ast, CmdId, Command, Error, SimpleCmd, Span, WordId, WordPart};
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
            return self.simple(simple);
        }
        self.report.pilot = false;
        match cmd {
            Command::If { clauses, else_body, .. } => {
                for index in clauses.range() {
                    let clause = ast.if_clauses[index];
                    self.push(Edge::List(clause.cond))?;
                    self.push(Edge::List(clause.body))?;
                }
                if let Some(body) = else_body {
                    self.push(Edge::List(body))?;
                }
            }
            Command::While { cond, body, .. } | Command::Until { cond, body, .. } => {
                self.push(Edge::List(cond))?;
                self.push(Edge::List(body))?;
            }
            Command::For { body, .. } | Command::CStyleFor { body, .. }
            | Command::Group { body, .. } | Command::Subshell { body, .. } => {
                self.push(Edge::List(body))?;
            }
            Command::Case { items, .. } => {
                for index in items.range() {
                    self.push(Edge::List(ast.case_items[index].body))?;
                }
            }
            Command::FunctionDef { body, .. } => self.push(Edge::Command(body, source))?,
            Command::Arithmetic { .. } | Command::Conditional { .. } => {}
            Command::Simple(_) => unreachable!(),
        }
        Ok(())
    }

    fn simple(&mut self, simple: SimpleCmd) -> Result<(), Error> {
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
            let value = fold(self.ast, self.ast.word_lists[index], self.work)?;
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
