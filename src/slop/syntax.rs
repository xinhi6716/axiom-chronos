use std::collections::BTreeMap;
use syn::{spanned::Spanned, Attribute, Expr, Item, Meta, UseTree};

pub(super) type Names = Vec<String>;
pub(super) type Bindings = BTreeMap<String, Names>;

pub(super) struct Import {
    pub path: Names,
    pub local: Option<String>,
    pub span: proc_macro2::Span,
    pub prefix_lines: Vec<usize>,
}

pub(super) fn imports(tree: &UseTree, path: &mut Vec<(String, usize)>, out: &mut Vec<Import>) {
    let (local, span, component) = match tree {
        UseTree::Path(node) => {
            path.push((ident(&node.ident), node.ident.span().start().line));
            imports(&node.tree, path, out);
            path.pop();
            return;
        }
        UseTree::Group(node) => {
            for tree in &node.items {
                imports(tree, path, out);
            }
            return;
        }
        UseTree::Name(node) if node.ident == "self" && !path.is_empty() => {
            (path.last().map(|(name, _)| name.clone()), node.span(), None)
        }
        UseTree::Name(node) => (
            Some(ident(&node.ident)),
            node.span(),
            Some(ident(&node.ident)),
        ),
        UseTree::Rename(node) => (
            Some(ident(&node.rename)),
            node.span(),
            (node.ident != "self" || path.is_empty()).then(|| ident(&node.ident)),
        ),
        UseTree::Glob(node) => (None, node.span(), Some("*".into())),
    };
    let mut parts: Names = path.iter().map(|(name, _)| name.clone()).collect();
    parts.extend(component);
    out.push(Import {
        path: parts,
        local,
        span,
        prefix_lines: path.iter().map(|(_, line)| *line).collect(),
    });
}

pub(super) fn bindings<'a>(items: impl IntoIterator<Item = &'a Item>) -> Bindings {
    let mut out = Bindings::new();
    for item in items {
        match item {
            Item::Use(item) if item.leading_colon.is_none() => {
                let mut leaves = Vec::new();
                imports(&item.tree, &mut Vec::new(), &mut leaves);
                for leaf in leaves {
                    if let Some(local) = leaf.local {
                        out.insert(local, leaf.path);
                    }
                }
            }
            Item::ExternCrate(item) => {
                let name = ident(&item.ident);
                let alias = item
                    .rename
                    .as_ref()
                    .map_or_else(|| name.clone(), |(_, id)| ident(id));
                out.insert(alias, vec![name]);
            }
            Item::Mod(item) => {
                out.insert(ident(&item.ident), Vec::new());
            }
            _ => {}
        }
    }
    out
}

/// Names an item list defines or imports by name in its own module (everything a glob import
/// into that module cannot shadow).
pub(super) fn declared<'a>(items: impl IntoIterator<Item = &'a Item>) -> Vec<String> {
    let mut out = Vec::new();
    for item in items {
        let id = match item {
            Item::Const(x) => &x.ident,
            Item::Enum(x) => &x.ident,
            Item::ExternCrate(x) => x.rename.as_ref().map_or(&x.ident, |(_, id)| id),
            Item::Fn(x) => &x.sig.ident,
            Item::Macro(x) => match &x.ident {
                Some(id) => id,
                None => continue,
            },
            Item::Mod(x) => &x.ident,
            Item::Static(x) => &x.ident,
            Item::Struct(x) => &x.ident,
            Item::Trait(x) => &x.ident,
            Item::TraitAlias(x) => &x.ident,
            Item::Type(x) => &x.ident,
            Item::Union(x) => &x.ident,
            Item::Use(x) => {
                let mut leaves = Vec::new();
                imports(&x.tree, &mut Vec::new(), &mut leaves);
                out.extend(leaves.into_iter().filter_map(|leaf| leaf.local));
                continue;
            }
            _ => continue,
        };
        out.push(ident(id));
    }
    out
}

pub(super) fn ident(value: &syn::Ident) -> String {
    let value = value.to_string();
    value.strip_prefix("r#").unwrap_or(&value).to_owned()
}

pub(super) fn parts(path: &syn::Path) -> Names {
    path.segments.iter().map(|seg| ident(&seg.ident)).collect()
}


pub(super) fn requires_test(meta: &Meta) -> bool {
    if let Meta::Path(path) = meta {
        return path.is_ident("test");
    }
    let Meta::List(list) = meta else {
        return false;
    };
    let parser = syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated;
    let Ok(terms) = list.parse_args_with(parser) else {
        return false;
    };
    if list.path.is_ident("all") {
        terms.iter().any(requires_test)
    } else {
        list.path.is_ident("any") && !terms.is_empty() && terms.iter().all(requires_test)
    }
}

pub(super) fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|a| {
        a.path().is_ident("test")
            || (a.path().is_ident("cfg") && a.parse_args::<Meta>().is_ok_and(|m| requires_test(&m)))
    })
}

pub(super) fn ignore_reasons(meta: &Meta, reasons: &mut Vec<String>) -> syn::Result<()> {
    if meta.path().is_ident("ignore") {
        let reason = match meta {
            Meta::NameValue(value) => match &value.value {
                Expr::Lit(expr) => match &expr.lit {
                    syn::Lit::Str(reason) => reason.value(),
                    _ => String::new(),
                },
                _ => String::new(),
            },
            _ => String::new(),
        };
        reasons.push(reason);
    } else if let Meta::List(list) = meta {
        if list.path.is_ident("cfg_attr") {
            let args = list.parse_args_with(
                syn::punctuated::Punctuated::<Meta, syn::Token![,]>::parse_terminated,
            )?;
            for meta in args.iter().skip(1) {
                ignore_reasons(meta, reasons)?;
            }
        }
    }
    Ok(())
}
