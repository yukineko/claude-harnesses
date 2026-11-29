//! The binding pass: every name binding of the program, counted, so the
//! judging pass resolves a name only when the program binds it exactly one
//! way.

use std::collections::HashMap;

use rustpython_parser::ast::{Expr, ExprName};
use rustpython_parser::text_size::{TextRange, TextSize};

use super::walk::{self, Bind, Visit};

/// Everything the program binds a name to.
#[derive(Default)]
pub(super) struct NameInfo {
    /// Qualified names of the imports binding it.
    pub imports: Vec<String>,
    /// Values of the module-level single-target assignments binding it.
    /// With the end offset of each assignment statement, in source order.
    pub top: Vec<(Expr, TextSize)>,
    /// Any other binding.
    pub other: usize,
}

/// What a name resolves to.
pub(super) enum Resolved<'a> {
    /// No binding in the program: a builtin, or a name the program never
    /// defines.
    Unbound,
    /// Bound only by imports, all of the same qualified name.
    Module(&'a str),
    /// Bound exactly once, by a module-level `name = value`.
    Value(&'a Expr),
    /// Bound some other way, or more than one way.
    Ambiguous { imported: bool },
}

#[derive(Default)]
pub(super) struct Bindings {
    names: HashMap<String, NameInfo>,
    /// Ranges of code that runs later than where it is written.
    deferred: Vec<TextRange>,
    pub failure: Option<String>,
}

impl Bindings {
    pub(super) fn collect(body: &[rustpython_parser::ast::Stmt]) -> Bindings {
        let mut b = Bindings::default();
        walk::module(&mut b, body);
        b
    }

    pub(super) fn resolve(&self, name: &str) -> Resolved<'_> {
        let Some(info) = self.names.get(name) else {
            return Resolved::Unbound;
        };
        if let Some(first) = info.imports.first() {
            if info.other == 0 && info.top.is_empty() && info.imports.iter().all(|q| q == first) {
                return Resolved::Module(first);
            }
            return Resolved::Ambiguous { imported: true };
        }
        match (info.top.as_slice(), info.other) {
            ([(v, _)], 0) => Resolved::Value(v),
            _ => Resolved::Ambiguous { imported: false },
        }
    }

    /// [`Bindings::resolve`] for a name read at `n`. A name whose every
    /// binding is a module-level `name = value` statement (several of them:
    /// a sequential rebind) is, at a read in the straight-line module body,
    /// the value of the last such statement that ends before the read. A read
    /// in code that runs later (a `def` / `class` body, a lambda, a generator
    /// expression) sees whatever the name holds by then, so it stays
    /// ambiguous; so does a read before the first assignment, and any name
    /// with a binding that is not a module-level assignment (a loop, `if`,
    /// `with`, function or `del` binding).
    pub(super) fn resolve_at(&self, n: &ExprName) -> Resolved<'_> {
        let name = n.id.as_str();
        let single = self.resolve(name);
        let Some(info) = self.names.get(name) else {
            return single;
        };
        if !matches!(single, Resolved::Ambiguous { imported: false })
            || info.other != 0
            || !info.imports.is_empty()
        {
            return single;
        }
        let at = n.range.start();
        if self.deferred.iter().any(|d| d.contains(at)) {
            return single;
        }
        match info.top.iter().rev().find(|(_, end)| *end <= at) {
            Some((v, _)) => Resolved::Value(v),
            None => single,
        }
    }
}

impl Visit for Bindings {
    fn bind(&mut self, name: &str, how: Bind<'_>) {
        let info = self.names.entry(name.to_string()).or_default();
        match how {
            Bind::Import(q) => info.imports.push(q),
            Bind::TopAssign(v, end) => info.top.push((v.clone(), end)),
            Bind::Other => info.other += 1,
        }
    }

    fn deferred(&mut self, range: TextRange) {
        self.deferred.push(range);
    }

    fn fail(&mut self, why: String) {
        self.failure.get_or_insert(why);
    }
}
