use std::{
    collections::BTreeSet,
    fs,
    path::{Component, Path, PathBuf},
};
use syn::{spanned::Spanned, Expr, Item, Lit};

pub(super) fn relative_path(path: &Path) -> bool {
    !path.as_os_str().is_empty() && path.components().all(|c| matches!(c, Component::Normal(_)))
}

pub(super) fn path_in(repo: &Path, path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    if !relative_path(path) {
        return None;
    }
    let target = repo.join(path).canonicalize().ok()?;
    target
        .starts_with(repo.canonicalize().ok()?)
        .then_some(target)
}

pub(super) fn rust_test(repo: &Path, reference: &str) -> Option<(String, bool)> {
    let (file, name) = reference.split_once("::")?;
    if !file.ends_with(".rs") || !(file.starts_with("tests/") || file.starts_with("src/")) {
        return None;
    }
    let source = path_in(repo, file)?;
    let root = repo.canonicalize().ok()?;
    find_in_file(&root, &source, name, &mut BTreeSet::new())
}

fn find_in_file(
    root: &Path,
    file: &Path,
    name: &str,
    active: &mut BTreeSet<PathBuf>,
) -> Option<(String, bool)> {
    let file = file.canonicalize().ok()?;
    if !file.starts_with(root) || !active.insert(file.clone()) {
        return None;
    }
    let result = fs::read_to_string(&file).ok().and_then(|text| {
        let parsed = syn::parse_file(&text).ok()?;
        find(&parsed.items, name, &text, file.parent()?, root, active)
    });
    active.remove(&file);
    result
}

fn find(
    items: &[Item],
    name: &str,
    text: &str,
    dir: &Path,
    root: &Path,
    active: &mut BTreeSet<PathBuf>,
) -> Option<(String, bool)> {
    let (first, rest) = name.split_once("::").unwrap_or((name, ""));
    for item in items {
        let found = match item {
            Item::Fn(f)
                if rest.is_empty()
                    && f.sig.ident == first
                    && f.attrs.iter().any(|a| {
                        let path = a.path();
                        path.is_ident("test") || (path.segments.len() == 2
                            && path.segments[0].ident == "gpui_kit"
                            && path.segments[1].ident == "test")
                    }) =>
            {
                let span = f.span();
                let start = span.start().line;
                let end = span.end().line;
                let body = text
                    .lines()
                    .skip(start - 1)
                    .take(end - start + 1)
                    .collect::<Vec<_>>()
                    .join("\n");
                let ignored = f.attrs.iter().any(|a| a.path().is_ident("ignore"));
                return Some((body, ignored));
            }
            Item::Mod(m) if rest.is_empty() => m
                .content
                .as_ref()
                .and_then(|(_, items)| find(items, name, text, dir, root, active)),
            Item::Mod(m) if m.ident == first => match &m.content {
                Some((_, items)) => find(items, rest, text, dir, root, active),
                None => module_path(m)
                    .and_then(|path| find_in_file(root, &dir.join(path), rest, active)),
            },
            Item::Macro(m) if m.mac.path.is_ident("include") => m
                .mac
                .parse_body::<syn::LitStr>()
                .ok()
                .and_then(|path| find_in_file(root, &dir.join(path.value()), name, active)),
            _ => None,
        };
        if found.is_some() {
            return found;
        }
    }
    None
}

fn module_path(module: &syn::ItemMod) -> Option<String> {
    let attr = module.attrs.iter().find(|a| a.path().is_ident("path"))?;
    let Expr::Lit(lit) = &attr.meta.require_name_value().ok()?.value else {
        return None;
    };
    match &lit.lit {
        Lit::Str(path) => Some(path.value()),
        _ => None,
    }
}
