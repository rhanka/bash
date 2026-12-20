//! Static command-site analysis over the runtime parser's arenas.
#[cfg(any(test, not(feature = "bc2")))]
use super::syntax::{identifier, ANALYSIS_ARGV, ArithExpr, ArithId, Ast, CmdId, Command, CondExpr, CondId, BraceItem, ParamOp, RedirOp, RedirTarget, SimpleCmd, WordId, WordPart};
use super::syntax::{Error, Span};
use crate::mem::{Budget, KBytes, KVec};

pub(crate) const SOURCE_CAP: usize = 16_384;
const FIELD_CAP: usize = 1024;

#[cfg(any(test, not(feature = "bc2")))]
pub(super) struct Folded {
    pub value: Option<KBytes>,
    pub pilot: bool,
    pub opaque: bool,
}

#[cfg(any(test, not(feature = "bc2")))]
struct Fold {
    data: [u8; FIELD_CAP],
    len: usize,
    dynamic: bool,
    pilot: bool,
    opaque: bool,
}

#[cfg(any(test, not(feature = "bc2")))]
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

#[cfg(any(test, not(feature = "bc2")))]
pub(super) fn fold(
    ast: &Ast,
    word: WordId,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> Result<Folded, Error> {
    let mut state = Fold {
        data: [0; FIELD_CAP],
        len: 0,
        dynamic: false,
        pilot: !ast.words[word.0 as usize].localized,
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

#[cfg(any(test, not(feature = "bc2")))]
const SITE_CAP: usize = 128;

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

#[cfg(any(test, not(feature = "bc2")))]
enum Edge {
    List(Span),
    Command(CmdId, Span),
    Parts(Span, Span),
    Param(u32, Span),
    Arith(ArithId, Span),
    Cond(CondId, Span),
}

#[cfg(any(test, not(feature = "bc2")))]
struct Walker<'a, 'w> {
    pending: KVec<Edge>,
    functions: KVec<Span>,
    ast: &'a Ast,
    work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
    report: Report,
}

impl Report {
    pub(super) fn analyze(
        source: &[u8], heredoc_limit: u64, budget: &Budget,
        work: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<Self, Error> {
        if source.len() > SOURCE_CAP {
            return Err(Error::Work);
        }
        #[cfg(feature = "bc2")] { return super::bc2::sites::analyze(source, heredoc_limit, budget, work); }
        #[cfg(not(feature = "bc2"))] { let ast = Ast::parse_analysis(source, heredoc_limit, budget, work)?; Self::walk(&ast, work) }
    }

    #[cfg(any(test, not(feature = "bc2")))]
    pub(super) fn walk(ast: &Ast, work: &mut dyn FnMut(u64) -> Result<(), ()>) -> Result<Self, Error> {
        let mut walker = Walker {
            pending: KVec::new_in(ast.bytes.budget()),
            functions: KVec::new_in(ast.bytes.budget()),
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
        walker.classify_dispatch()?;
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

#[cfg(any(test, not(feature = "bc2")))]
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
            if stmt.origin_unknown || stmt.deferred_error.is_some() {
                self.opaque_site(stmt.root_source.unwrap_or_default())?;
                continue;
            }
            self.report.pilot &= stmt.ops.is_empty() && !stmt.background && stmt.deferred_error.is_none();
            for index in stmt.pipelines.range() {
                self.charge(1)?;
                let pipe = ast.pipelines[index];
                self.report.pilot &= !pipe.has_negation && !pipe.timed && pipe.commands.len() <= 2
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
            Command::For { words, body, redirs, select_source, .. } => {
                if let Some(span) = select_source {
                    self.opaque_site(span)?;
                }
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
            Command::FunctionDef { name, body, redirs } => {
                self.functions.try_push(name)?;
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
            Command::AnalysisCoprocess { body, source: coproc } => {
                let span = coproc.unwrap_or(source);
                self.opaque_site(span)?;
                self.push(Edge::Command(body, span))?;
            }
            Command::Simple(_) => unreachable!(),
        }
        Ok(())
    }

    fn word(&mut self, word: WordId, source: Span) -> Result<(), Error> {
        let word = self.ast.words[word.0 as usize];
        self.push(Edge::Parts(word.parts, word.source.unwrap_or(source)))
    }

    fn words(&mut self, span: Span, source: Span) -> Result<(), Error> {
        for index in span.range() {
            self.word(self.ast.word_lists[index], source)?;
        }
        Ok(())
    }

    fn redirs(&mut self, span: Span, source: Span) -> Result<(), Error> {
        for index in span.range() {
            self.charge(1)?;
            let redir = self.ast.redirs[index];
            let word = match redir.target {
                RedirTarget::Word(word) => {
                    let target = fold(self.ast, word, self.work)?;
                    self.report.opaque |= target.opaque;
                    let shallow = match target.value {
                        Some(path) => self.shallow_target(&path)?,
                        None => false,
                    };
                    self.report.pilot &= span.len() == 1 && redir.op == RedirOp::Out
                        && redir.fd.unwrap_or(1) == 1 && redir.fd_var.is_none() && target.pilot && shallow;
                    word
                }
                RedirTarget::HereDoc { content, .. } => {
                    self.report.pilot = false;
                    content
                }
            };
            self.word(word, source)?;
        }
        Ok(())
    }

    fn shallow_target(&mut self, path: &[u8]) -> Result<bool, Error> {
        self.charge((path.len() as u64).div_ceil(32))?;
        if path.contains(&0) {
            return Ok(false);
        }
        // Track the depth and root component of the normalized path relative to /input.
        let mut depth = usize::from(!path.starts_with(b"/"));
        let mut scratch = false;
        for component in path.split(|&b| b == b'/') {
            self.charge(1)?;
            match component {
                b"" | b"." => {}
                b".." => depth = depth.saturating_sub(1),
                _ => {
                    if depth == 0 {
                        scratch = component == b"scratch";
                    }
                    depth += 1;
                }
            }
        }
        Ok(!scratch || depth <= 2)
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
                WordPart::Glob { pattern } => {
                    self.raw_operand(pattern, source)?;
                }
                WordPart::ArithExpand { expr, .. } => self.push(Edge::Arith(expr, source))?,
                WordPart::ParamExpand(index) => self.push(Edge::Param(index, source))?,
                _ => {}
            }
        }
        Ok(())
    }

    fn param(&mut self, index: u32, source: Span) -> Result<(), Error> {
        let param = self.ast.param_expands[index as usize];
        self.charge((param.parameter.len() as u64).div_ceil(32))?;
        if self.ast.bytes(param.parameter).contains(&b'[') {
            self.opaque_site(source)?;
        }
        let word = match param.op {
            Some(ParamOp::BadSubstitution { .. } | ParamOp::LengthSliceError
                | ParamOp::Transform { operator: b'P' }) => {
                self.opaque_site(source)?;
                None
            }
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
            | ArithExpr::Nested(operand) | ArithExpr::TextWord { expr: operand, .. } => {
                self.push(Edge::Arith(operand, source))?;
            }
            ArithExpr::DoubleSubscript { index, .. } => {
                self.opaque_site(source)?;
                self.push(Edge::Arith(index, source))?;
            }
            ArithExpr::ArrayElement { index, string_key, .. } => {
                self.arith_subscript(index, string_key, source)?;
            }
            ArithExpr::Assign { subscript, string_key, value, .. } => {
                self.arith_subscript(subscript, string_key, source)?;
                self.push(Edge::Arith(value, source))?;
            }
            ArithExpr::Concat(items) => {
                for index in items.range() {
                    self.push(Edge::Arith(ast.arith_lists[index], source))?;
                }
            }
            ArithExpr::CommandSubst { body, .. } => self.push(Edge::List(body))?,
            ArithExpr::BracedExp(_) | ArithExpr::DynamicBase { .. }
            | ArithExpr::DynamicNumber { .. } | ArithExpr::NumberSubscript { .. }
            | ArithExpr::SyntaxError { .. } => self.opaque_site(source)?,
            _ => {}
        }
        Ok(())
    }

    fn arith_subscript(&mut self, index: Option<ArithId>, key: Option<Span>, source: Span) -> Result<(), Error> {
        if let Some(index) = index {
            self.push(Edge::Arith(index, source))?;
        }
        if let Some(key) = key {
            self.raw_operand(key, source)?;
        }
        Ok(())
    }

    fn raw_operand(&mut self, operand: Span, source: Span) -> Result<(), Error> {
        self.charge((operand.len() as u64).div_ceil(32))?;
        if self.ast.bytes(operand).iter().any(|b| matches!(b, b'$' | b'`' | b'<' | b'>')) {
            self.opaque_site(source)?;
        }
        Ok(())
    }

    fn opaque_site(&mut self, span: Span) -> Result<(), Error> {
        self.report.opaque = true;
        self.report.pilot = false;
        if span.is_empty() {
            return Ok(());
        }
        for index in 0..self.report.sites.len() {
            self.charge(1)?;
            let site = &self.report.sites[index];
            if site.span == span && site.name.is_none() && site.args.is_empty() {
                return Ok(());
            }
        }
        if self.report.sites.len() == SITE_CAP {
            return Err(Error::Work);
        }
        self.report.sites.try_push(Site {
            span,
            name: None,
            args: KVec::new_in(self.ast.bytes.budget()),
            dynamic: true,
            indeterminate: true,
        })?;
        Ok(())
    }

    fn classify_dispatch(&mut self) -> Result<(), Error> {
        for site in self.report.sites.iter_mut() {
            (self.work)(1).map_err(|()| Error::Work)?;
            let Some(name) = site.name.as_deref() else { continue };
            (self.work)((name.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
            // Shell builtins and slice commands with no operand that can dispatch shell code.
            let mut hidden = !matches!(name,
                b":" | b"true" | b"false" | b"[" | b"test" | b"echo"
                | b"pwd" | b"ls" | b"cat" | b"grep" | b"printf" | b"mcp_read");
            for &function in self.functions.iter() {
                if hidden {
                    break;
                }
                let candidate = self.ast.bytes(function);
                let units = 1 + if name.len() == candidate.len() { name.len() as u64 / 32 } else { 0 };
                (self.work)(units).map_err(|()| Error::Work)?;
                hidden = candidate == name;
            }
            site.indeterminate |= hidden;
            self.report.opaque |= hidden;
        }
        self.report.pilot &= !self.report.opaque;
        Ok(())
    }

    fn simple(&mut self, simple: SimpleCmd, source: Span) -> Result<(), Error> {
        self.redirs(simple.redirs, source)?;
        for index in simple.assigns.range() {
            self.charge(1)?;
            let assign = self.ast.assigns[index];
            if assign.subscript.is_some() {
                self.opaque_site(source)?;
            }
            if let Some(word) = assign.value {
                self.word(word, source)?;
            }
            self.words(assign.array.unwrap_or_default(), source)?;
        }
        self.report.pilot &= simple.assigns.is_empty();
        let Some(word) = simple.name else {
            self.report.pilot = false;
            return Ok(());
        };
        let Some(span) = simple.name_source else {
            return self.opaque_site(source);
        };
        if self.report.sites.len() == SITE_CAP || simple.args.len() >= ANALYSIS_ARGV {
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

pub(crate) const REPORT_CAP: usize = 65_536;

struct Encoder<'a, 'w> {
    output: &'a mut [u8],
    len: usize,
    work: &'w mut dyn FnMut(u64) -> Result<(), ()>,
}

impl Encoder<'_, '_> {
    fn write(&mut self, bytes: &[u8]) -> Result<(), Error> {
        (self.work)(1 + (bytes.len() as u64).div_ceil(32)).map_err(|()| Error::Work)?;
        let end = self.len + bytes.len();
        let dest = self.output.get_mut(self.len..end).ok_or(Error::Work)?;
        dest.copy_from_slice(bytes);
        self.len = end;
        Ok(())
    }

    fn field(&mut self, field: Option<&[u8]>) -> Result<(), Error> {
        if let Some(bytes) = field {
            if bytes.len() > FIELD_CAP {
                return Err(Error::Work);
            }
            self.write(&(bytes.len() as u16).to_le_bytes())?;
            self.write(bytes)
        } else {
            self.write(&u16::MAX.to_le_bytes())
        }
    }
}

impl Report {
    pub(super) fn encode(
        &self,
        output: &mut [u8],
        work: &mut dyn FnMut(u64) -> Result<(), ()>,
    ) -> Result<usize, Error> {
        let capacity = output.len().min(REPORT_CAP);
        let mut wire = Encoder { output: &mut output[..capacity], len: 0, work };
        wire.write(&[if self.opaque { 3 } else { 0 }, u8::from(self.pilot)])?;
        wire.write(&(self.sites.len() as u16).to_le_bytes())?;
        for site in self.sites.iter() {
            wire.write(&site.span.start.to_le_bytes())?;
            wire.write(&site.span.end.to_le_bytes())?;
            wire.write(&[u8::from(site.dynamic) | (u8::from(site.indeterminate) << 1)])?;
            wire.write(&(site.args.len() as u16).to_le_bytes())?;
            wire.field(site.name.as_deref())?;
            for arg in site.args.iter() {
                wire.field(arg.as_deref())?;
            }
        }
        Ok(wire.len)
    }
}

#[cfg(target_arch = "wasm32")]
pub(crate) fn analyze_wire(
    source: &[u8], output: &mut [u8], live_limit: u32, heredoc_limit: u32,
    work: &mut dyn FnMut(u64) -> Result<(), ()>,
) -> i32 {
    let Ok(budget) = Budget::root(crate::limits::id_of_index(crate::limits::I_LIVE_BYTES), live_limit.into()) else {
        return -1;
    };
    match Report::analyze(source, heredoc_limit.into(), &budget, work) {
        Ok(report) => report.encode(output, work).map_or(-1, |len| len as i32),
        Err(Error::Lexer { .. } | Error::Parser { .. }) if output.len() >= 4 && work(1).is_ok() => {
            output[..4].copy_from_slice(&[1, 0, 0, 0]);
            4
        }
        Err(_) => -1,
    }
}
