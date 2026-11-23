use axiom::base::proc::cmd;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};
use syn::{Item, UseTree, Visibility};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Protocol {
    Service,
    Workshop,
}

pub fn protocol_file(file: &str) -> Option<Protocol> {
    match file {
        "src/service/client.rs" | "src/service/protocol.rs" => Some(Protocol::Service),
        "src/workshop/manifest.rs" | "src/workshop/permissions.rs" | "src/workshop/protocol.rs" => {
            Some(Protocol::Workshop)
        }
        _ => None,
    }
}

type ModulePath = Vec<String>;

struct Module {
    file: String,
    definitions: BTreeSet<String>,
    imports: Vec<(Option<String>, ModulePath)>,
}

pub struct ProtocolDefinitions<'a> {
    repo: &'a Path,
    commit: &'a str,
    paths: BTreeSet<String>,
    modules: BTreeMap<ModulePath, Module>,
}

fn git(repo: &Path, args: &[&str]) -> Result<String, String> {
    let output = cmd("git")
        .current_dir(repo)
        .args(args)
        .output()
        .map_err(|err| format!("git {}: {err}", args[0]))?;
    if !output.status.success() {
        return Err(format!(
            "git {}: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout).map_err(|err| format!("git {}: {err}", args[0]))
}

fn ident(id: &syn::Ident) -> String {
    id.to_string().trim_start_matches("r#").to_owned()
}

fn import_paths(
    tree: &UseTree,
    prefix: &mut ModulePath,
    imports: &mut Vec<(Option<String>, ModulePath)>,
) {
    match tree {
        UseTree::Path(node) => {
            prefix.push(ident(&node.ident));
            import_paths(&node.tree, prefix, imports);
            prefix.pop();
        }
        UseTree::Group(node) => {
            for child in &node.items {
                import_paths(child, prefix, imports);
            }
        }
        UseTree::Name(node) => {
            let name = ident(&node.ident);
            if name == "self" {
                if let Some(alias) = prefix.last() {
                    imports.push((Some(alias.clone()), prefix.clone()));
                }
            } else {
                let mut path = prefix.clone();
                path.push(name.clone());
                imports.push((Some(name), path));
            }
        }
        UseTree::Rename(node) => {
            let mut path = prefix.clone();
            if node.ident != "self" {
                path.push(ident(&node.ident));
            }
            imports.push((Some(ident(&node.rename)), path));
        }
        UseTree::Glob(_) => imports.push((None, prefix.clone())),
    }
}

fn absolute_path(module: &[String], import: &[String]) -> Option<ModulePath> {
    let (prefix, rest) = match import.first()?.as_str() {
        "crate" => (&module[..0], &import[1..]),
        "self" => (module, &import[1..]),
        "super" => {
            let parents = import.iter().take_while(|name| *name == "super").count();
            (
                &module[..module.len().checked_sub(parents)?],
                &import[parents..],
            )
        }
        _ => (module, import),
    };
    Some(prefix.iter().chain(rest).cloned().collect())
}

impl<'a> ProtocolDefinitions<'a> {
    pub fn load(repo: &'a Path, commit: &'a str) -> Result<Self, String> {
        let listing = git(
            repo,
            &[
                "ls-tree",
                "-r",
                "--name-only",
                "-z",
                commit,
                "--",
                "src/service",
                "src/service.rs",
                "src/workshop",
                "src/workshop.rs",
            ],
        )?;
        Ok(Self {
            repo,
            commit,
            paths: listing.split_terminator('\0').map(str::to_owned).collect(),
            modules: BTreeMap::new(),
        })
    }

    fn index_module(&mut self, path: ModulePath, file: &str, items: Vec<Item>) {
        let mut definitions = BTreeSet::new();
        let mut imports = Vec::new();
        for item in items {
            let name = match item {
                Item::Use(node) => {
                    let crate_visible = match &node.vis {
                        Visibility::Public(_) => true,
                        Visibility::Restricted(scope) => {
                            scope.path.is_ident("crate")
                                || (path.len() == 1 && scope.path.is_ident("super"))
                        }
                        Visibility::Inherited => false,
                    };
                    if crate_visible {
                        import_paths(&node.tree, &mut Vec::new(), &mut imports);
                    }
                    continue;
                }
                Item::Mod(node) => {
                    let name = ident(&node.ident);
                    if let Some((_, items)) = node.content {
                        let mut nested = path.clone();
                        nested.push(name.clone());
                        self.index_module(nested, file, items);
                    }
                    name
                }
                Item::Const(node) => ident(&node.ident),
                Item::Enum(node) => ident(&node.ident),
                Item::Fn(node) => ident(&node.sig.ident),
                Item::Static(node) => ident(&node.ident),
                Item::Struct(node) => ident(&node.ident),
                Item::Trait(node) => ident(&node.ident),
                Item::TraitAlias(node) => ident(&node.ident),
                Item::Type(node) => ident(&node.ident),
                Item::Union(node) => ident(&node.ident),
                _ => continue,
            };
            definitions.insert(name);
        }
        self.modules.insert(
            path,
            Module {
                file: file.to_owned(),
                definitions,
                imports,
            },
        );
    }

    fn module(&mut self, path: &[String]) -> Result<Option<&Module>, String> {
        if !self.modules.contains_key(path) {
            let stem = format!("src/{}", path.join("/"));
            let files = [format!("{stem}.rs"), format!("{stem}/mod.rs")];
            if let Some(file) = files.iter().find(|file| self.paths.contains(*file)) {
                let source = git(
                    self.repo,
                    &["cat-file", "blob", &format!("{}:{file}", self.commit)],
                )?;
                let parsed =
                    syn::parse_file(&source).map_err(|err| format!("parse {file}: {err}"))?;
                self.index_module(path.to_vec(), file, parsed.items);
            }
        }
        Ok(self.modules.get(path))
    }

    pub fn resolve(&mut self, symbol: &str) -> Result<Option<Protocol>, String> {
        let path = symbol.split("::").map(str::to_owned).collect::<Vec<_>>();
        let mut visited = BTreeSet::new();
        let files = self.defining_protocols(&path, &mut visited)?;
        Ok(match files.iter().next() {
            Some(only) if files.len() == 1 => *only,
            _ => None,
        })
    }

    fn defining_protocols(
        &mut self,
        path: &[String],
        visited: &mut BTreeSet<ModulePath>,
    ) -> Result<BTreeSet<Option<Protocol>>, String> {
        if !matches!(
            path.first().map(String::as_str),
            Some("service" | "workshop")
        ) {
            return Ok(BTreeSet::from([None]));
        }
        if !visited.insert(path.to_vec()) {
            return Ok(BTreeSet::from([None]));
        }
        let mut current = &path[..1];
        let mut found = BTreeSet::new();
        while let Some(module) = self.module(current)? {
            let protocol = protocol_file(&module.file);
            let Some(name) = path.get(current.len()) else {
                found.insert(protocol);
                break;
            };
            let rest = &path[current.len() + 1..];
            if name != "*" && module.definitions.contains(name) {
                let next = &path[..current.len() + 1];
                if self.module(next)?.is_some() {
                    current = next;
                    continue;
                }
                found.insert(protocol);
                break;
            }
            let mut named = Vec::new();
            let mut globs = Vec::new();
            let wildcard = name == "*";
            if wildcard {
                found.insert(protocol);
            }
            for (alias, import) in &module.imports {
                let Some(mut target) = absolute_path(current, import) else {
                    found.insert(None);
                    continue;
                };
                match alias {
                    Some(alias) if wildcard || alias == name => {
                        target.extend_from_slice(rest);
                        named.push(target);
                    }
                    None => {
                        target.push(name.clone());
                        target.extend_from_slice(rest);
                        globs.push(target);
                    }
                    _ => {}
                }
            }
            if wildcard || named.is_empty() {
                named.extend(globs);
            }
            for target in named {
                found.extend(self.defining_protocols(&target, visited)?);
            }
            break;
        }
        visited.remove(path);
        Ok(found)
    }
}
