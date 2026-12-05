// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX

//! Production source scope shared by structural audits. Platform and unknown
//! feature conditions remain possible; only proven test/dev conditions disappear.

use ix_trace_rs::implements;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::{Path, PathBuf},
};
use syn::{
    parse::Parser, punctuated::Punctuated, visit_mut::VisitMut, Attribute, Item, Meta, Token,
};

#[derive(Clone, Copy, PartialEq, Eq)]
enum Presence {
    Present,
    Absent,
    Conditional,
}

#[implements("FR-019-AC-13", "FR-028-AC-5")]
fn presence(meta: &Meta) -> Presence {
    match meta {
        Meta::Path(path) if path.is_ident("test") => Presence::Absent,
        Meta::NameValue(value) if value.path.is_ident("feature") => match &value.value {
            syn::Expr::Lit(literal)
                if matches!(&literal.lit, syn::Lit::Str(name)
                    if matches!(name.value().as_str(), "test-support" | "fault-injection")) =>
            {
                Presence::Absent
            }
            _ => Presence::Conditional,
        },
        Meta::List(list)
            if list.path.is_ident("all")
                || list.path.is_ident("any")
                || list.path.is_ident("not") =>
        {
            let terms = Punctuated::<Meta, Token![,]>::parse_terminated
                .parse2(list.tokens.clone())
                .expect("cfg terms must parse");
            if list.path.is_ident("not") {
                assert_eq!(terms.len(), 1, "cfg not has one operand");
                return match presence(&terms[0]) {
                    Presence::Present => Presence::Absent,
                    Presence::Absent => Presence::Present,
                    Presence::Conditional => Presence::Conditional,
                };
            }
            let all = list.path.is_ident("all");
            let mut conditional = false;
            for term in terms {
                match presence(&term) {
                    Presence::Absent if all => return Presence::Absent,
                    Presence::Present if !all => return Presence::Present,
                    Presence::Conditional => conditional = true,
                    _ => {}
                }
            }
            if conditional {
                Presence::Conditional
            } else if all {
                Presence::Present
            } else {
                Presence::Absent
            }
        }
        _ => Presence::Conditional,
    }
}

#[implements("FR-019-AC-13", "FR-028-AC-5")]
fn included(attrs: &[Attribute]) -> bool {
    attrs
        .iter()
        .filter(|attr| attr.path().is_ident("cfg"))
        .all(|attr| {
            presence(&attr.parse_args::<Meta>().expect("cfg predicate must parse"))
                != Presence::Absent
        })
}

fn attributes(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::ExternCrate(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::ForeignMod(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::TraitAlias(item) => &item.attrs,
        Item::Type(item) => &item.attrs,
        Item::Union(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

struct Production;
impl VisitMut for Production {
    #[implements("FR-019-AC-13", "FR-028-AC-5")]
    fn visit_item_mut(&mut self, item: &mut Item) {
        if included(attributes(item)) {
            syn::visit_mut::visit_item_mut(self, item);
        } else {
            *item = Item::Verbatim(Default::default());
        }
    }
    #[implements("FR-019-AC-13", "FR-028-AC-5")]
    fn visit_file_mut(&mut self, file: &mut syn::File) {
        if !included(&file.attrs) {
            file.items.clear();
            return;
        }
        file.items.retain(|item| included(attributes(item)));
        syn::visit_mut::visit_file_mut(self, file);
    }
    #[implements("FR-019-AC-13", "FR-028-AC-5")]
    fn visit_item_mod_mut(&mut self, module: &mut syn::ItemMod) {
        if let Some((_, items)) = &mut module.content {
            items.retain(|item| included(attributes(item)));
        }
        syn::visit_mut::visit_item_mod_mut(self, module);
    }
    #[implements("FR-019-AC-13", "FR-028-AC-5")]
    fn visit_item_impl_mut(&mut self, implementation: &mut syn::ItemImpl) {
        implementation.items.retain(|item| {
            included(match item {
                syn::ImplItem::Const(item) => &item.attrs,
                syn::ImplItem::Fn(item) => &item.attrs,
                syn::ImplItem::Type(item) => &item.attrs,
                syn::ImplItem::Macro(item) => &item.attrs,
                _ => &[],
            })
        });
        syn::visit_mut::visit_item_impl_mut(self, implementation);
    }
    #[implements("FR-019-AC-13", "FR-028-AC-5")]
    fn visit_item_trait_mut(&mut self, declaration: &mut syn::ItemTrait) {
        declaration.items.retain(|item| {
            included(match item {
                syn::TraitItem::Const(item) => &item.attrs,
                syn::TraitItem::Fn(item) => &item.attrs,
                syn::TraitItem::Type(item) => &item.attrs,
                syn::TraitItem::Macro(item) => &item.attrs,
                _ => &[],
            })
        });
        syn::visit_mut::visit_item_trait_mut(self, declaration);
    }
    #[implements("FR-019-AC-13", "FR-028-AC-5")]
    fn visit_item_enum_mut(&mut self, enumeration: &mut syn::ItemEnum) {
        enumeration.variants = std::mem::take(&mut enumeration.variants)
            .into_iter()
            .filter(|variant| included(&variant.attrs))
            .collect();
        syn::visit_mut::visit_item_enum_mut(self, enumeration);
    }
    #[implements("FR-019-AC-13", "FR-028-AC-5")]
    fn visit_fields_named_mut(&mut self, fields: &mut syn::FieldsNamed) {
        fields.named = std::mem::take(&mut fields.named)
            .into_iter()
            .filter(|field| included(&field.attrs))
            .collect();
        syn::visit_mut::visit_fields_named_mut(self, fields);
    }
    #[implements("FR-019-AC-13", "FR-028-AC-5")]
    fn visit_fields_unnamed_mut(&mut self, fields: &mut syn::FieldsUnnamed) {
        fields.unnamed = std::mem::take(&mut fields.unnamed)
            .into_iter()
            .filter(|field| included(&field.attrs))
            .collect();
        syn::visit_mut::visit_fields_unnamed_mut(self, fields);
    }
}

#[implements("FR-019-AC-13", "FR-028-AC-5")]
pub fn project(file: &syn::File) -> syn::File {
    let mut file = file.clone();
    Production.visit_file_mut(&mut file);
    file
}

#[implements("FR-056-AC-8")]
pub fn source_roots(repository: &Path) -> [PathBuf; 2] {
    [
        repository.join("src"),
        repository.join("crates/filament-contract-model/src"),
    ]
}

pub struct Source {
    pub path: PathBuf,
    pub syntax: syn::File,
}

#[implements("FR-019-AC-5", "FR-019-AC-13", "FR-028-AC-5")]
pub fn redirected_module(attrs: &[Attribute], containing_dir: &Path) -> Option<PathBuf> {
    let mut paths = Vec::new();
    for attr in attrs {
        module_paths(&attr.meta, Presence::Present, &mut paths);
    }
    assert!(paths.len() <= 1, "multiple active module paths");
    paths.pop().map(|path| containing_dir.join(path))
}

#[implements("FR-019-AC-5", "FR-019-AC-13", "FR-028-AC-5")]
fn module_paths(meta: &Meta, certainty: Presence, paths: &mut Vec<String>) {
    if certainty == Presence::Absent {
        return;
    }
    match meta {
        Meta::NameValue(value) if value.path.is_ident("path") => {
            assert!(
                certainty == Presence::Present,
                "potentially active conditional module path must be resolved before auditing"
            );
            let syn::Expr::Lit(value) = &value.value else {
                panic!("module path is literal")
            };
            let syn::Lit::Str(value) = &value.lit else {
                panic!("module path is a string")
            };
            paths.push(value.value());
        }
        Meta::List(list) if list.path.is_ident("cfg_attr") => {
            let terms = Punctuated::<Meta, Token![,]>::parse_terminated
                .parse2(list.tokens.clone())
                .expect("conditional attributes must parse");
            let mut terms = terms.into_iter();
            let predicate = terms.next().expect("cfg_attr predicate");
            let active = match (certainty, presence(&predicate)) {
                (Presence::Absent, _) | (_, Presence::Absent) => Presence::Absent,
                (Presence::Present, Presence::Present) => Presence::Present,
                _ => Presence::Conditional,
            };
            for attr in terms {
                module_paths(&attr, active, paths);
            }
        }
        _ => {}
    }
}

#[implements("FR-019-AC-13", "FR-028-AC-5")]
pub fn sources(root: &Path) -> Vec<Source> {
    let mut pending = crate_targets(root)
        .into_iter()
        .map(|path| {
            let module_dir = path.parent().expect("crate target directory").to_path_buf();
            (path, module_dir)
        })
        .collect::<Vec<_>>();
    let mut found = BTreeMap::new();
    let mut seen = BTreeSet::new();
    while let Some((path, module_dir)) = pending.pop() {
        let path = path
            .canonicalize()
            .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
        if !seen.insert(path.clone()) {
            continue;
        }
        let text = fs::read_to_string(&path).expect("production source readable");
        let syntax = project(&syn::parse_file(&text).expect("production source parses"));
        modules(
            &syntax.items,
            path.parent().expect("source parent"),
            &module_dir,
            &mut pending,
        );
        found.insert(path.clone(), Source { path, syntax });
    }
    found.into_values().collect()
}

#[implements("FR-019-AC-13", "FR-028-AC-5")]
fn crate_targets(root: &Path) -> Vec<PathBuf> {
    let manifest = root.parent().expect("crate directory").join("Cargo.toml");
    if manifest.is_file() {
        let manifest = manifest.canonicalize().expect("owning Cargo manifest");
        let output = std::process::Command::new(env!("CARGO"))
            .args([
                "metadata",
                "--locked",
                "--offline",
                "--no-deps",
                "--format-version",
                "1",
                "--manifest-path",
            ])
            .arg(&manifest)
            .output()
            .expect("Cargo declared target metadata");
        assert!(
            output.status.success(),
            "Cargo target metadata: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        let metadata: serde_json::Value =
            serde_json::from_slice(&output.stdout).expect("Cargo metadata JSON");
        let package = metadata["packages"]
            .as_array()
            .expect("Cargo packages")
            .iter()
            .find(|package| {
                package["manifest_path"].as_str().is_some_and(|path| {
                    Path::new(path)
                        .canonicalize()
                        .is_ok_and(|path| path == manifest)
                })
            })
            .expect("package owning the audited source root");
        let mut targets = Vec::new();
        for target in package["targets"].as_array().expect("Cargo targets") {
            let kinds = target["kind"].as_array().expect("target kinds");
            if kinds.iter().any(|kind| {
                matches!(
                    kind.as_str(),
                    Some("lib" | "rlib" | "dylib" | "cdylib" | "staticlib" | "proc-macro" | "bin")
                )
            }) {
                targets.push(PathBuf::from(
                    target["src_path"].as_str().expect("target source path"),
                ));
            } else {
                assert!(
                    kinds.iter().all(|kind| matches!(
                        kind.as_str(),
                        Some("example" | "test" | "bench" | "custom-build")
                    )),
                    "unclassified Cargo target kind: {kinds:?}"
                );
            }
        }
        assert!(
            !targets.is_empty(),
            "Cargo must declare a production library or binary root"
        );
        return targets;
    }
    let mut targets = [root.join("lib.rs"), root.join("main.rs")]
        .into_iter()
        .filter(|path| path.is_file())
        .collect::<Vec<_>>();
    let bins = root.join("bin");
    if bins.is_dir() {
        for entry in fs::read_dir(bins).expect("binary source directory") {
            let path = entry.expect("binary source entry").path();
            if path.extension().is_some_and(|ext| ext == "rs") {
                targets.push(path);
            } else if path.is_dir() && path.join("main.rs").is_file() {
                targets.push(path.join("main.rs"));
            }
        }
    }
    assert!(
        !targets.is_empty(),
        "no conventional production crate root found"
    );
    targets
}

#[implements("FR-019-AC-13", "FR-028-AC-5")]
fn modules(
    items: &[Item],
    containing_dir: &Path,
    module_dir: &Path,
    pending: &mut Vec<(PathBuf, PathBuf)>,
) {
    for item in items {
        let Item::Mod(module) = item else { continue };
        let name = module.ident.to_string();
        let redirected = redirected_module(&module.attrs, containing_dir);
        if let Some((_, items)) = &module.content {
            let nested = redirected.unwrap_or_else(|| module_dir.join(&name));
            modules(items, &nested, &nested, pending);
            continue;
        }
        let path = redirected.unwrap_or_else(|| {
            let file = module_dir.join(format!("{name}.rs"));
            if file.is_file() {
                file
            } else {
                module_dir.join(&name).join("mod.rs")
            }
        });
        let parent = path.parent().expect("module parent");
        let nested = if path.file_name().is_some_and(|file| file == "mod.rs") {
            parent.to_path_buf()
        } else {
            parent.join(path.file_stem().expect("module stem"))
        };
        pending.push((path, nested));
    }
}
