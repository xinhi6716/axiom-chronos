use proc_macro2::Span;
use std::ops::Range;
use syn::{
    spanned::Spanned,
    visit::{self, Visit},
    Expr, Item, ItemFn, Visibility,
};

pub struct Variant {
    pub kind: &'static str,
    pub subject: String,
    pub source: String,
}

fn edit(source: &str, mut edits: Vec<(Range<usize>, String)>) -> Option<String> {
    edits.sort_by_key(|e| e.0.start);
    let mut end = source.len();
    let mut result = source.to_owned();
    for (range, text) in edits.into_iter().rev() {
        if range.end > end || source.get(range.clone()).is_none() {
            return None;
        }
        end = range.start;
        result.replace_range(range, &text);
    }
    Some(result)
}

struct Uses<'a> {
    name: &'a syn::Ident,
    calls: Vec<(Span, Span)>,
    opaque: bool,
}
impl<'ast> Visit<'ast> for Uses<'_> {
    fn visit_expr_call(&mut self, e: &'ast syn::ExprCall) {
        if let Expr::Path(p) = &*e.func {
            if p.path.is_ident(self.name) {
                self.calls.push((p.span(), e.span()));
            }
        }
        visit::visit_expr_call(self, e);
    }
    fn visit_macro(&mut self, m: &'ast syn::Macro) {
        self.opaque |= m
            .tokens
            .to_string()
            .split(|c: char| !c.is_alphanumeric() && c != '_')
            .any(|s| s == self.name.to_string());
    }
}

pub fn variants(old: &str, new: &str) -> Result<Vec<Variant>, syn::Error> {
    let old_ast = syn::parse_file(old)?;
    let ast = syn::parse_file(new)?;
    let funcs = |items: Vec<Item>| {
        items
            .into_iter()
            .filter_map(|i| match i {
                Item::Fn(f) if f.attrs.is_empty() => Some(f),
                _ => None,
            })
            .collect::<Vec<ItemFn>>()
    };
    let before = funcs(old_ast.items);
    let functions = funcs(ast.items);
    let mut variants = Vec::new();
    let mut changed_private = vec![];
    let mut revert = Vec::new();
    for f in &functions {
        let name = &f.sig.ident;
        let body = f.block.span().byte_range();
        let prior = before
            .iter()
            .find(|p| p.sig.ident == *name)
            .map(|p| &old[p.block.span().byte_range()]);
        if prior == Some(&new[body.clone()]) {
            continue;
        }
        revert.push((
            body,
            prior
                .unwrap_or("{ panic!(\"reverted implementation\") }")
                .into(),
        ));
        if !matches!(&f.vis, Visibility::Inherited) {
            continue;
        }
        changed_private.push(f);
        let mut uses = Uses {
            name,
            calls: Vec::new(),
            opaque: false,
        };
        for other in &functions {
            uses.visit_block(&other.block);
        }
        if uses.opaque {
            continue;
        }
        let renamed = format!("__axiom_probe_{name}");
        if !new.contains(&renamed) {
            let edits = std::iter::once(name.span())
                .chain(uses.calls.iter().map(|c| c.0))
                .map(|span| (span.byte_range(), renamed.clone()))
                .collect();
            if let Some(source) = edit(new, edits) {
                variants.push(Variant {
                    kind: "rename",
                    subject: name.to_string(),
                    source,
                });
            }
        }
        if uses.calls.len() == 1
            && f.sig.inputs.is_empty()
            && f.sig.generics.params.is_empty()
            && f.sig.asyncness.is_none()
            && f.sig.unsafety.is_none()
            && f.sig.abi.is_none()
            && f.sig.constness.is_none()
            && matches!(
                f.block.stmts.as_slice(),
                [syn::Stmt::Expr(Expr::Lit(_), None)]
            )
        {
            let expr = match &f.block.stmts[0] {
                syn::Stmt::Expr(e, _) => e,
                _ => unreachable!(),
            };
            if let Some(source) = edit(
                new,
                vec![
                    (f.span().byte_range(), String::new()),
                    (
                        uses.calls[0].1.byte_range(),
                        new[expr.span().byte_range()].into(),
                    ),
                ],
            ) {
                variants.push(Variant {
                    kind: "inline",
                    subject: name.to_string(),
                    source,
                });
            }
        }
        for stmt in &f.block.stmts {
            let syn::Stmt::Local(local) = stmt else {
                continue;
            };
            let syn::Pat::Ident(p) = &local.pat else {
                continue;
            };
            let var = p.ident.to_string();
            let renamed = format!("__axiom_local_{var}");
            struct LocalUses {
                name: String,
                spans: Vec<Span>,
                opaque: bool,
            }
            impl<'ast> Visit<'ast> for LocalUses {
                fn visit_expr_path(&mut self, e: &'ast syn::ExprPath) {
                    if e.path.is_ident(self.name.as_str()) {
                        self.spans.push(e.span());
                    }
                }
                fn visit_macro(&mut self, _: &'ast syn::Macro) {
                    self.opaque = true;
                }
            }
            let mut uses = LocalUses {
                name: var.clone(),
                spans: vec![p.ident.span()],
                opaque: false,
            };
            uses.visit_block(&f.block);
            let body = &new[f.block.span().byte_range()];
            if !uses.opaque
                && !new.contains(&renamed)
                && body
                    .split(|c: char| !c.is_alphanumeric() && c != '_')
                    .filter(|s| *s == var)
                    .count()
                    == uses.spans.len()
                && uses
                    .spans
                    .iter()
                    .skip(1)
                    .all(|s| s.byte_range().start >= local.span().byte_range().end)
            {
                if let Some(source) = edit(
                    new,
                    uses.spans
                        .into_iter()
                        .map(|s| (s.byte_range(), renamed.clone()))
                        .collect(),
                ) {
                    variants.push(Variant {
                        kind: "rename_local",
                        subject: var,
                        source,
                    });
                }
            }
        }
    }
    if !revert.is_empty() {
        if let Some(source) = edit(new, revert) {
            variants.insert(
                0,
                Variant {
                    kind: "revert",
                    subject: "implementation".into(),
                    source,
                },
            );
        }
    }
    for pair in changed_private.windows(2) {
        let a = pair[0].span().byte_range();
        let b = pair[1].span().byte_range();
        if new[a.end..b.start].trim().is_empty() {
            if let Some(source) = edit(
                new,
                vec![(a.clone(), new[b.clone()].into()), (b, new[a].into())],
            ) {
                variants.push(Variant {
                    kind: "reorder",
                    subject: pair[0].sig.ident.to_string(),
                    source,
                });
            }
        }
    }
    Ok(variants)
}
