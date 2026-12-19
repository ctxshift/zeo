use std::collections::{BTreeMap, BTreeSet};
use std::fmt::{self, Write as _};
use std::rc::Rc;

const MARKER: char = '\u{1f}';

/// A symbolic reference in a term fragment. The emitter composes fragments
/// before every continuation and its captured values are known.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Name(usize);

impl Name {
    pub fn binder(self) -> String {
        format!("{MARKER}b{}{MARKER}", self.0)
    }
}

impl fmt::Display for Name {
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(out, "{MARKER}{}{MARKER}", self.0)
    }
}

#[derive(Default)]
pub(super) struct Definitions {
    symbols: Vec<Symbol>,
    helpers: BTreeMap<Name, Helper>,
}

struct Symbol {
    spelling: String,
    ty: Option<String>,
}

struct Helper {
    parameters: Vec<Name>,
    body: String,
    outcome: Option<Rc<str>>,
}

enum Piece<'a> {
    Text(&'a str),
    Name(Name, bool),
}

fn pieces(code: &str) -> impl Iterator<Item = Piece<'_>> {
    code.split(MARKER).enumerate().map(|(index, part)| {
        if index % 2 == 0 {
            Piece::Text(part)
        } else if let Some(binder) = part.strip_prefix('b') {
            Piece::Name(Name(binder.parse().expect("generated binder")), true)
        } else {
            Piece::Name(Name(part.parse().expect("generated reference")), false)
        }
    })
}

impl Definitions {
    pub fn value(&mut self, stem: &str, ty: String) -> Name {
        self.symbol(stem, Some(ty))
    }

    pub fn continuation(&mut self) -> Name {
        self.symbol("step", None)
    }

    fn symbol(&mut self, stem: &str, ty: Option<String>) -> Name {
        let index = self.symbols.len();
        self.symbols.push(Symbol {
            spelling: format!("_{stem}{index}"),
            ty,
        });
        Name(index)
    }

    pub fn define(&mut self, name: Name, parameters: Vec<Name>, body: String) {
        self.helpers.insert(
            name,
            Helper {
                parameters,
                body,
                outcome: None,
            },
        );
    }

    pub fn type_region(&mut self, entry: Name, outcome: String) {
        let outcome = Rc::<str>::from(outcome);
        for (_, helper) in self.helpers.range_mut(entry..) {
            // Nested regions have already assigned their own outcome type.
            helper.outcome.get_or_insert_with(|| Rc::clone(&outcome));
        }
    }

    fn dependencies(&self, code: &str) -> BTreeSet<Name> {
        pieces(code)
            .filter_map(|piece| match piece {
                Piece::Name(name, false) if self.symbols[name.0].ty.is_none() => Some(name),
                _ => None,
            })
            .collect()
    }

    fn captures(
        code: &str,
        parameters: &[Name],
        lifted: &BTreeMap<Name, BTreeSet<Name>>,
    ) -> BTreeSet<Name> {
        let mut used = BTreeSet::new();
        let mut bound: BTreeSet<_> = parameters.iter().copied().collect();
        for piece in pieces(code) {
            match piece {
                Piece::Name(name, true) => {
                    bound.insert(name);
                }
                Piece::Name(name, false) => {
                    if let Some(inputs) = lifted.get(&name) {
                        used.extend(inputs);
                    } else {
                        used.insert(name);
                    }
                }
                Piece::Text(_) => {}
            }
        }
        used.retain(|name| !bound.contains(name));
        used
    }

    fn resolve(&self, code: &str, root: &str, lifted: &BTreeMap<Name, BTreeSet<Name>>) -> String {
        let mut rendered = String::new();
        for piece in pieces(code) {
            match piece {
                Piece::Text(text) => rendered.push_str(text),
                Piece::Name(name, _) => {
                    let symbol = &self.symbols[name.0];
                    if symbol.ty.is_none() {
                        rendered.push_str(root);
                    }
                    rendered.push_str(&symbol.spelling);
                    if let Some(captures) = lifted.get(&name) {
                        for capture in captures {
                            let _ = write!(rendered, " {}", self.symbols[capture.0].spelling);
                        }
                    }
                }
            }
        }
        rendered
    }

    fn parameters(&self, out: &mut String, names: impl IntoIterator<Item = Name>) {
        for Name(index) in names {
            let symbol = &self.symbols[index];
            let _ = write!(
                out,
                " ({} : {})",
                symbol.spelling,
                symbol.ty.as_deref().expect("value parameter")
            );
        }
    }

    pub fn render(
        &self,
        root: &str,
        outcome: &str,
        parameters: &[Name],
        body: &str,
    ) -> Result<String, &'static str> {
        // Process dependencies first so a caller forwards even the captures it
        // needs solely to call a continuation. This also orders Lean definitions
        // without relying on recursive elaboration.
        let mut waiting = BTreeMap::new();
        let mut callers = BTreeMap::<_, Vec<_>>::new();
        let mut ready = BTreeSet::new();
        for (&name, helper) in &self.helpers {
            let deps = self.dependencies(&helper.body);
            if deps.is_empty() {
                ready.insert(name);
            }
            waiting.insert(name, deps.len());
            for dep in deps {
                callers.entry(dep).or_default().push(name);
            }
        }

        let mut out = String::new();
        let mut lifted = BTreeMap::new();
        while let Some(name) = ready.pop_first() {
            let helper = &self.helpers[&name];
            let captured = Self::captures(&helper.body, &helper.parameters, &lifted);
            // Keep both elaboration and evaluation on the same graph of calls.
            let _ = write!(
                out,
                "@[noinline, zeo_model_unfold] private def {root}{}",
                self.symbols[name.0].spelling
            );
            self.parameters(&mut out, captured.iter().chain(&helper.parameters).copied());
            if helper.parameters.is_empty() {
                out.push_str(" (_ : Unit)");
            }
            self.write_body(
                &mut out,
                helper.outcome.as_deref().unwrap_or(outcome),
                &helper.body,
                root,
                &lifted,
            );
            lifted.insert(name, captured);
            for caller in callers.remove(&name).into_iter().flatten() {
                let remaining = waiting.get_mut(&caller).expect("known caller");
                *remaining -= 1;
                if *remaining == 0 {
                    ready.insert(caller);
                }
            }
        }

        if lifted.len() != self.helpers.len()
            || !self
                .dependencies(body)
                .iter()
                .all(|name| lifted.contains_key(name))
        {
            return Err("unresolved or cyclic continuation dependencies");
        }
        if !Self::captures(body, parameters, &lifted).is_empty() {
            return Err("unbound values in a generated function");
        }
        let _ = write!(out, "@[zeo_model_unfold] def {root}");
        self.parameters(&mut out, parameters.iter().copied());
        self.write_body(&mut out, outcome, body, root, &lifted);
        Ok(out)
    }

    fn write_body(
        &self,
        out: &mut String,
        outcome: &str,
        body: &str,
        root: &str,
        lifted: &BTreeMap<Name, BTreeSet<Name>>,
    ) {
        let _ = writeln!(out, " : {outcome} :=");
        for line in self.resolve(body, root, lifted).lines() {
            let _ = writeln!(out, "  {line}");
        }
        out.push('\n');
    }
}
