//! Reuse successful diagnostics only for independent TypeScript modules.
//! No AST nodes, type IDs or symbols survive the current checked program.
use super::inputs;
use serde::{Deserialize, Serialize};
use source_frontend::{
    core::Diagnostic,
    execute::incremental::program_to_snapshot::file_affects_global_scope,
    prelude::{Node, source_file_info, source_file_text},
    program,
};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

#[derive(Serialize, Deserialize)]
pub(super) struct Snapshot {
    context: String,
    modules: BTreeMap<String, Module>,
}

#[derive(Serialize, Deserialize)]
struct Module {
    version: String,
    dependencies: BTreeSet<String>,
}

impl Snapshot {
    fn collect(files: &[Node]) -> Option<Self> {
        let mut modules = BTreeMap::new();
        let mut names = BTreeSet::new();
        for &file in files {
            let info = source_file_info(file);
            if info.is_declaration_file {
                // A declaration that imports a changing module can make its
                // types visible globally, including via module augmentation.
                if !info.imports.is_empty()
                    || !info.module_augmentations.is_empty()
                    || !info.referenced_files.is_empty()
                {
                    return None;
                }
                continue;
            }
            let name = info.file_name.as_str();
            if !(name.ends_with(".ts") || name.ends_with(".mts"))
                || info.external_module_indicator.is_nil()
                || !info.module_augmentations.is_empty()
                || !info.referenced_files.is_empty()
                || file_affects_global_scope(file)
            {
                return None;
            }
            names.insert(name.to_owned());
            // Use the complete checker import list (including type-only
            // references, dynamic imports and re-exports), not runtime edges.
            let mut dependencies = BTreeSet::new();
            for &import in &info.imports {
                let resolved = program::get_resolved_module_from_module_specifier(file, import)?;
                let target = program::get_source_file_for_resolved_module(&resolved);
                if target.is_nil() {
                    return None;
                }
                if !source_file_info(target).is_declaration_file {
                    dependencies.insert(source_file_info(target).path.as_str().to_owned());
                }
            }
            let version = blake3::hash(source_file_text(file).as_bytes())
                .to_hex()
                .to_string();
            if modules
                .insert(
                    info.path.as_str().to_owned(),
                    Module {
                        version,
                        dependencies,
                    },
                )
                .is_some()
            {
                return None;
            }
        }
        if modules.len() < 2 {
            return None;
        }
        let context = inputs::context(&names)?;
        Some(Self { context, modules })
    }

    fn affected(&self, old: &Self) -> Option<BTreeSet<String>> {
        if self.context != old.context || self.modules.len() != old.modules.len() {
            return None;
        }
        let mut importers = BTreeMap::<&str, Vec<&str>>::new();
        let mut pending = VecDeque::new();
        for (name, module) in &self.modules {
            let prior = old.modules.get(name)?;
            if module.dependencies != prior.dependencies {
                return None;
            }
            if module.version != prior.version {
                pending.push_back(name.as_str());
            }
            for dependency in &module.dependencies {
                self.modules.get(dependency)?;
                importers.entry(dependency).or_default().push(name);
            }
        }
        let mut dirty = BTreeSet::new();
        while let Some(name) = pending.pop_front() {
            if dirty.insert(name.to_owned()) {
                pending.extend(importers.get(name).into_iter().flatten().copied());
            }
        }
        Some(dirty)
    }
}

pub(crate) fn diagnostics(permissive: bool) -> Vec<Diagnostic> {
    if !permissive && inputs::active() {
        let files = program::source_files();
        if let Some(snapshot) = Snapshot::collect(&files) {
            let total = snapshot.modules.len();
            let dirty = inputs::exchange(snapshot, Snapshot::affected);
            if let Some(dirty) = dirty.filter(|d| d.len() < total) {
                if super::tracing() {
                    eprintln!(
                        "js-rust: semantic modules checked={} reused={}",
                        dirty.len(),
                        total - dirty.len()
                    );
                }
                // Keep ambient diagnostics live. Syntax, config, program
                // and global diagnostics have already run unconditionally.
                let mut diagnostics = Vec::new();
                for file in files {
                    let info = source_file_info(file);
                    if info.is_declaration_file || dirty.contains(info.path.as_str()) {
                        diagnostics.extend(program::get_semantic_diagnostics(file));
                    }
                }
                return program::sort_and_deduplicate_diagnostics(diagnostics);
            }
        }
    }
    program::get_semantic_diagnostics(Node::NIL)
}
