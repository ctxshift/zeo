use crate::syntax::{self, Diagnostic};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub struct Source {
    pub path: PathBuf,
    pub logical: String,
    pub module: String,
    pub text: String,
    pub unit: syntax::Unit,
    pub imports: BTreeMap<String, String>,
}

pub struct Project {
    pub entry: String,
    pub sources: Vec<Source>,
    pub modules: BTreeMap<String, Vec<usize>>,
}

impl Source {
    pub fn location(&self, offset: usize) -> String {
        let before = &self.text[..offset];
        format!(
            "{}:{}:{}",
            self.path.display(),
            before.bytes().filter(|&b| b == b'\n').count() + 1,
            before.rsplit('\n').next().unwrap().chars().count() + 1
        )
    }
    pub fn diagnostic(&self, error: Diagnostic) -> String {
        error.render(&self.path, &self.text)
    }
}

impl Project {
    pub fn load(input: &Path) -> Result<Self, String> {
        let root = if input.is_dir() {
            input
        } else {
            input
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(Path::new("."))
        };
        let mut project = Self {
            entry: String::new(),
            sources: Vec::new(),
            modules: BTreeMap::new(),
        };
        project.load_module(
            root,
            None,
            "",
            "",
            if input.is_dir() { None } else { Some(input) },
            &mut BTreeSet::new(),
        )?;
        Ok(project)
    }

    pub fn target(graph: &crate::packages::Graph, module: &str) -> Result<Self, String> {
        let mut project = Self {
            entry: module_key(&graph.root, module),
            sources: Vec::new(),
            modules: BTreeMap::new(),
        };
        let root = &graph.packages[&graph.root].directory;
        project.load_module(
            root,
            Some(graph),
            &graph.root,
            module,
            None,
            &mut BTreeSet::new(),
        )?;
        Ok(project)
    }

    fn load_module(
        &mut self,
        root: &Path,
        graph: Option<&crate::packages::Graph>,
        package: &str,
        module: &str,
        single: Option<&Path>,
        visiting: &mut BTreeSet<String>,
    ) -> Result<(), String> {
        let key = module_key(package, module);
        if visiting.contains(&key) {
            return Err(format!("module import cycle involving '{module}'"));
        }
        if self.modules.contains_key(&key) {
            return Ok(());
        }
        visiting.insert(key.clone());
        let source_root = graph
            .map(|graph| {
                let node = &graph.packages[package];
                node.directory.join(&node.manifest.package.source_root)
            })
            .unwrap_or_else(|| root.to_owned());
        let directory = source_root.join(module.replace('.', "/"));
        let mut paths = if let Some(path) = single {
            vec![path.to_owned()]
        } else {
            std::fs::read_dir(&directory)
                .map_err(|e| format!("{}: {e}", directory.display()))?
                .map(|entry| entry.map(|entry| entry.path()))
                .collect::<Result<Vec<_>, _>>()
                .map_err(|e| e.to_string())?
                .into_iter()
                .filter(|path| path.is_file() && path.extension().is_some_and(|e| e == "lang"))
                .collect()
        };
        paths.sort();
        let published = graph.and_then(|graph| {
            let node = &graph.packages[package];
            node.payload.as_ref().map(|payload| (node, payload))
        });
        if let Some((node, payload)) = published {
            let mut expected: Vec<_> = payload
                .iter()
                .filter(|(_, digest)| digest.as_str() != "directory")
                .map(|(name, _)| node.directory.join(name))
                .filter(|path| {
                    path.parent() == Some(directory.as_path())
                        && path.extension().is_some_and(|e| e == "lang")
                })
                .collect();
            expected.sort();
            if paths != expected {
                return Err(format!(
                    "{}: locked package source membership changed during resolution; retry",
                    directory.display()
                ));
            }
        }
        if paths.is_empty() {
            return Err(format!(
                "{}: module has no .lang files",
                directory.display()
            ));
        }
        let mut members = Vec::new();
        for path in paths {
            let text =
                std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            if let Some((node, payload)) = published {
                let relative = path
                    .strip_prefix(&node.directory)
                    .unwrap()
                    .to_str()
                    .ok_or("source path must be UTF-8")?
                    .replace('\\', "/");
                if payload.get(&relative) != Some(&crate::fingerprint::bytes(text.as_bytes())) {
                    return Err(format!(
                        "{}: locked package source integrity changed during resolution; retry",
                        path.display()
                    ));
                }
            }
            let unit = syntax::parse(&text).map_err(|e| e.render(&path, &text))?;
            let mut aliases = BTreeSet::new();
            for import in &unit.imports {
                if !aliases.insert(&import.alias.text) {
                    return Err(
                        Diagnostic::new(import.alias.offset, "duplicate import alias")
                            .render(&path, &text),
                    );
                }
            }
            let file = self.sources.len();
            let filename = path
                .file_name()
                .unwrap()
                .to_str()
                .ok_or("source filename must be UTF-8")?;
            let logical = format!("{key}/{filename}");
            self.sources.push(Source {
                path,
                logical,
                module: key.clone(),
                text,
                unit,
                imports: BTreeMap::new(),
            });
            members.push(file);
        }
        for &file in &members {
            let imports: Vec<_> = self.sources[file]
                .unit
                .imports
                .iter()
                .map(|i| (i.path.text.clone(), i.path.offset, i.alias.text.clone()))
                .collect();
            for (name, offset, alias) in imports {
                let (first, rest) = name.split_once('.').unwrap_or((&name, ""));
                let dependency =
                    graph.and_then(|graph| graph.packages[package].dependencies.get(first));
                let (import_package, import_module) = if let Some(dependency) = dependency {
                    (dependency.as_str(), rest)
                } else {
                    (package, name.as_str())
                };
                self.sources[file]
                    .imports
                    .insert(alias, module_key(import_package, import_module));
                self.load_module(root, graph, import_package, import_module, None, visiting)
                    .map_err(|message| {
                        self.sources[file].diagnostic(Diagnostic::new(offset, message))
                    })?;
            }
        }
        visiting.remove(&key);
        self.modules.insert(key, members);
        Ok(())
    }
}

pub fn symbol(identity: &str) -> String {
    format!("chalk_{}", crate::fingerprint::bytes(identity.as_bytes()))
}

fn module_key(package: &str, module: &str) -> String {
    if package.is_empty() {
        module.into()
    } else {
        format!("{package}:{module}")
    }
}
