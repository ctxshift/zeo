use crate::syntax::{self, Diagnostic};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

pub struct Source {
    pub path: PathBuf,
    pub logical: String,
    pub module: String,
    pub text: String,
    pub unit: syntax::Unit,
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
            "",
            if input.is_dir() { None } else { Some(input) },
            &mut BTreeSet::new(),
        )?;
        Ok(project)
    }

    pub fn target(root: &Path, module: &str) -> Result<Self, String> {
        let mut project = Self {
            entry: module.into(),
            sources: Vec::new(),
            modules: BTreeMap::new(),
        };
        project.load_module(root, module, None, &mut BTreeSet::new())?;
        Ok(project)
    }

    fn load_module(
        &mut self,
        root: &Path,
        module: &str,
        single: Option<&Path>,
        visiting: &mut BTreeSet<String>,
    ) -> Result<(), String> {
        if self.modules.contains_key(module) {
            return Ok(());
        }
        visiting.insert(module.into());
        let directory = root.join(module.replace('.', "/"));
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
            let unit = syntax::parse(&text).map_err(|e| e.render(&path, &text))?;
            let mut aliases = BTreeSet::new();
            for import in &unit.imports {
                if !aliases.insert(&import.alias.text) {
                    return Err(
                        Diagnostic::new(import.alias.offset, "duplicate import alias")
                            .render(&path, &text),
                    );
                }
                if visiting.contains(&import.path.text) {
                    return Err(Diagnostic::new(
                        import.path.offset,
                        format!("module import cycle involving '{}'", import.path.text),
                    )
                    .render(&path, &text));
                }
            }
            let file = self.sources.len();
            let filename = path
                .file_name()
                .unwrap()
                .to_str()
                .ok_or("source filename must be UTF-8")?;
            let logical = format!("{module}/{filename}");
            self.sources.push(Source {
                path,
                logical,
                module: module.into(),
                text,
                unit,
            });
            members.push(file);
        }
        for &file in &members {
            let imports: Vec<_> = self.sources[file]
                .unit
                .imports
                .iter()
                .map(|i| (i.path.text.clone(), i.path.offset))
                .collect();
            for (name, offset) in imports {
                self.load_module(root, &name, None, visiting)
                    .map_err(|message| {
                        self.sources[file].diagnostic(Diagnostic::new(offset, message))
                    })?;
            }
        }
        visiting.remove(module);
        self.modules.insert(module.into(), members);
        Ok(())
    }
}

pub fn symbol(identity: &str) -> String {
    let mut name = String::from("chalk_");
    for byte in identity.bytes() {
        name.push_str(&format!("{byte:02x}"));
    }
    name
}
