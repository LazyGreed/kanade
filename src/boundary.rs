//! Test-only structural checks. `island/` is pure: every file except `island/service.rs`
//! must not name the runtime, the service module, or anything in Kanade outside `island/`.
//! Parsed with syn, so aliases (`use kanade_runtime as ui`), nesting, and test code are all covered.
//! And `wayland_client` stays where a Wayland connection lives: `doctor/` inspects the compositor,
//! `crates/runtime` owns Kanade's, and `crates/lock` has its own for the lock screen (ADR 0025).
//! No other workspace crate, and no other part of `src/`, may name it.
//! And no color literal outside `theme.rs`: components draw theme tokens. Test code may.
//! And every `modules::on(..)` names a Module in the catalog, also when its argument is dynamic:
//! an unknown name is just off.
//! Cargo may rename a dependency, so the checks read the manifests for every name a crate is
//! reachable by instead of assuming its package name.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::iter::Peekable;
use std::path::{Path, PathBuf};

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use syn::ext::IdentExt;
use syn::punctuated::Punctuated;
use syn::visit::{self, Visit};
use syn::{
    Attribute, Expr, ExprCall, ExprMethodCall, ExprPath, Ident, ImplItemFn, Item, ItemMod, ItemUse,
    Lit, LitStr, Macro, Meta, MetaList, Path as SynPath, Token, UseRename, UseTree,
};

fn ident_name(ident: &Ident) -> String {
    ident.unraw().to_string()
}

fn path_is_ident(path: &SynPath, name: &str) -> bool {
    path.leading_colon.is_none()
        && path.segments.len() == 1
        && ident_name(&path.segments[0].ident) == name
}

// Strip labels are source text only. Window titles and app ids must go through content(),
// whose Structure-mode redaction is exercised by the runtime's semantic-tree tests.
#[test]
fn strip_semantic_labels_cannot_publish_window_content() {
    #[derive(Default)]
    struct Labels(Vec<String>);
    impl<'ast> Visit<'ast> for Labels {
        fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
            if ident_name(&call.method) == "label"
                && !matches!(call.args.first(), Some(Expr::Lit(lit)) if matches!(lit.lit, Lit::Str(_)))
            {
                self.0
                    .push("Strip semantic label contains outside content".into());
            }
            visit::visit_expr_method_call(self, call);
        }
    }
    let check = |text: &str| {
        let mut labels = Labels::default();
        labels.visit_file(&syn::parse_file(text).unwrap());
        labels.0
    };
    assert!(!check("fn tile() { node.label(&window.title); }").is_empty());
    assert!(check(include_str!("surfaces/strip.rs")).is_empty());
}

const SERVICE: &str = "service";

// the runtime that draws, which island/ never names, unless Cargo.toml renames it
const RUNTIME: &str = "kanade_runtime";

struct Checker<'names> {
    // how deep the current module sits below `island`, `super` may not climb above 0
    depth: usize,
    // every name the runtime is reachable by from the root package
    runtime: &'names HashSet<String>,
    violations: Vec<String>,
}

impl Checker<'_> {
    // `path` is the segments of a path or a flattened use tree, in order
    fn check_segments(&mut self, segments: &[String]) {
        let first = segments.first().map(String::as_str);

        let supers = segments.iter().take_while(|s| *s == "super").count();

        if first.is_some_and(|name| self.runtime.contains(name)) {
            self.violations
                .push(format!("uses the runtime: {}", segments.join("::")));
        }

        if supers > self.depth {
            self.violations
                .push(format!("`super` escapes island: {}", segments.join("::")));
        }

        // `crate::` is only allowed to stay inside island
        if first == Some("crate") && segments.get(1).map(String::as_str) != Some("island") {
            self.violations.push(format!(
                "depends on Kanade outside island: {}",
                segments.join("::")
            ));
        }

        // multi-segment so a local named `service` is fine, `service::x` and `a::service` are not
        if segments.len() > 1 && segments.iter().any(|s| s == SERVICE) {
            self.violations
                .push(format!("uses service: {}", segments.join("::")));
        }
    }

    fn check_use_segments(&mut self, segments: &[String]) {
        self.check_segments(segments);

        if segments.len() == 1 && segments.iter().any(|s| s == SERVICE) {
            self.violations
                .push(format!("uses service: {}", segments.join("::")));
        }
    }

    // macro bodies are opaque to syn, so rebuild the `a::b::c` paths from tokens and apply
    // the same rules; a lone `kanade_runtime` identifier is rejected anywhere
    fn check_tokens(&mut self, tokens: TokenStream) {
        let mut tokens = tokens.into_iter().peekable();

        while let Some(token) = tokens.next() {
            match token {
                TokenTree::Ident(ident) => {
                    let mut segments = vec![ident_name(&ident)];

                    while let Some(next) = take_path_segment(&mut tokens) {
                        segments.push(next);
                    }

                    if segments.len() == 1 && self.runtime.contains(&segments[0]) {
                        self.violations.push("macro mentions the runtime".into());
                    }

                    self.check_segments(&segments);
                }
                TokenTree::Group(group) => self.check_tokens(group.stream()),
                _ => {}
            }
        }
    }
}

// consumes `:: ident` if it comes next
fn take_path_segment(tokens: &mut Peekable<proc_macro2::token_stream::IntoIter>) -> Option<String> {
    let mut lookahead = tokens.clone();

    let colon =
        |token: Option<TokenTree>| matches!(token, Some(TokenTree::Punct(p)) if p.as_char() == ':');

    if !colon(lookahead.next()) || !colon(lookahead.next()) {
        return None;
    }

    let Some(TokenTree::Ident(ident)) = lookahead.next() else {
        return None;
    };

    *tokens = lookahead;

    Some(ident_name(&ident))
}

fn flatten(tree: &UseTree, prefix: &mut Vec<String>, out: &mut Vec<Vec<String>>) {
    match tree {
        UseTree::Path(path) => {
            prefix.push(ident_name(&path.ident));
            flatten(&path.tree, prefix, out);
            prefix.pop();
        }
        UseTree::Name(name) => out.push([prefix.as_slice(), &[ident_name(&name.ident)]].concat()),
        UseTree::Rename(rename) => {
            out.push([prefix.as_slice(), &[ident_name(&rename.ident)]].concat());
        }
        UseTree::Glob(_) => out.push(prefix.clone()),
        UseTree::Group(group) => {
            for tree in &group.items {
                flatten(tree, prefix, out);
            }
        }
    }
}

impl<'ast> Visit<'ast> for Checker<'_> {
    fn visit_item_use(&mut self, item: &'ast ItemUse) {
        let mut paths = Vec::new();

        flatten(&item.tree, &mut Vec::new(), &mut paths);

        for segments in paths {
            self.check_use_segments(&segments);
        }
    }

    fn visit_path(&mut self, path: &'ast SynPath) {
        let segments: Vec<String> = path.segments.iter().map(|s| ident_name(&s.ident)).collect();

        self.check_segments(&segments);

        visit::visit_path(self, path);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        self.visit_path(&mac.path);

        // include! pulls in a file the checker never sees
        if mac
            .path
            .segments
            .last()
            .is_some_and(|s| ident_name(&s.ident) == "include")
        {
            self.violations
                .push("include! escapes the checked tree".into());
        }

        self.check_tokens(mac.tokens.clone());
    }

    // `#[derive(a::B)]`, `#[cfg_attr(..)]` and friends carry paths as tokens
    fn visit_meta_list(&mut self, list: &'ast MetaList) {
        self.visit_path(&list.path);

        self.check_tokens(list.tokens.clone());
    }

    fn visit_item_mod(&mut self, item: &'ast ItemMod) {
        if has_path_attr(&item.attrs) {
            self.violations
                .push("#[path] module escapes the checked tree".into());
        }

        if item.content.is_some() {
            self.depth += 1;

            visit::visit_item_mod(self, item);

            self.depth -= 1;
        }
    }

    fn visit_item_extern_crate(&mut self, item: &'ast syn::ItemExternCrate) {
        self.violations
            .push(format!("extern crate {}", ident_name(&item.ident)));
    }
}

// `#[path = ..]` directly or smuggled in `#[cfg_attr(.., path = ..)]`, however deeply nested
fn has_path_attr(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        path_is_ident(attr.path(), "path")
            || path_is_ident(attr.path(), "cfg_attr")
                && matches!(&attr.meta, Meta::List(list) if mentions(list.tokens.clone(), "path"))
    })
}

// whether any identifier, in a macro too, is one of `names`; comments are no tokens
fn mentions_any(tokens: TokenStream, names: &HashSet<String>) -> bool {
    tokens.into_iter().any(|token| match token {
        TokenTree::Ident(ident) => names.contains(&ident_name(&ident)),
        TokenTree::Group(group) => mentions_any(group.stream(), names),
        _ => false,
    })
}

// whether any identifier, in a macro too, is `name`
fn mentions(tokens: TokenStream, name: &str) -> bool {
    mentions_any(tokens, &HashSet::from([name.to_owned()]))
}

// violations in one file, `depth` is the file's module depth below `island`
pub fn violations(source: &str, depth: usize) -> Vec<String> {
    violations_as(source, depth, &HashSet::from([RUNTIME.to_owned()]))
}

// the same, against every name the runtime is reachable by
pub fn violations_as(source: &str, depth: usize, runtime: &HashSet<String>) -> Vec<String> {
    let file = syn::parse_file(source).expect("island file must parse");

    let mut checker = Checker {
        depth,
        runtime,
        violations: Vec::new(),
    };

    checker.visit_file(&file);

    checker.violations
}

// every .rs under island except service.rs, with its module depth below island
fn island_files(folder: &Path, depth: usize, out: &mut Vec<(PathBuf, usize)>) {
    let mut entries: Vec<_> = fs::read_dir(folder)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();

    entries.sort();

    for path in entries {
        if path.is_dir() {
            island_files(&path, depth + 1, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            let name = path.file_name().unwrap();

            if depth == 0 && name == "service.rs" {
                continue;
            }

            // mod.rs is the folder's own module, any other file is one level deeper
            let file_depth = if name == "mod.rs" { depth } else { depth + 1 };

            out.push((path, file_depth));
        }
    }
}

#[test]
fn island_is_pure() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let folder = root.join("src/island");
    let runtime = package_names(root, RUNTIME_PACKAGE);

    let mut files = Vec::new();

    island_files(&folder, 0, &mut files);

    assert!(!files.is_empty());

    // service.rs is the only exception, `pub mod service;` in island/mod.rs needs none
    for (path, depth) in files {
        let source = fs::read_to_string(&path).unwrap();

        let found = violations_as(&source, depth, &runtime);

        assert!(found.is_empty(), "{}: {found:?}", path.display());
    }
}

// every .rs under `folder`
fn rust_files(folder: &Path, out: &mut Vec<PathBuf>) {
    for path in fs::read_dir(folder).unwrap().map(|e| e.unwrap().path()) {
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/*
 * Cargo lets a dependency be renamed, `ui = { package = "kanade-runtime" }`, and a crate is then
 * reached by the manifest's name, not the package's. The checks read the manifests for every name
 * a crate is reachable by, and follow `workspace = true` into the workspace's own table.
 */
const RUNTIME_PACKAGE: &str = "kanade-runtime";
const WAYLAND_PACKAGE: &str = "wayland-client";

// a parsed Cargo.toml
fn manifest(path: &Path) -> toml::Value {
    let text =
        fs::read_to_string(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));

    toml::from_str(&text).unwrap_or_else(|error| panic!("{}: {error}", path.display()))
}

// every dependency table: the three kinds, `[workspace.dependencies]`, and the same under `[target.<cfg>]`
fn dependency_tables(manifest: &toml::Value) -> Vec<&toml::Table> {
    fn add<'a>(value: &'a toml::Value, tables: &mut Vec<&'a toml::Table>) {
        const KINDS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];

        for kind in KINDS {
            if let Some(table) = value.get(kind).and_then(toml::Value::as_table) {
                tables.push(table);
            }
        }
    }

    let mut tables = Vec::new();

    add(manifest, &mut tables);

    if let Some(workspace) = manifest.get("workspace") {
        add(workspace, &mut tables);
    }

    if let Some(targets) = manifest.get("target").and_then(toml::Value::as_table) {
        for target in targets.values() {
            add(target, &mut tables);
        }
    }

    tables
}

// the package a dependency entry comes from: `ui = { package = "kanade-runtime" }` is
// kanade-runtime, `kanade-runtime = "0.1"` is itself, and `{ workspace = true }` is whatever the
// workspace's entry of the same name says
fn dependency_package<'a>(
    name: &'a str,
    spec: &'a toml::Value,
    workspace: Option<&'a toml::Table>,
) -> &'a str {
    let Some(table) = spec.as_table() else {
        return name;
    };

    if let Some(package) = table.get("package").and_then(toml::Value::as_str) {
        return package;
    }

    if table.get("workspace").and_then(toml::Value::as_bool) == Some(true)
        && let Some(spec) = workspace.and_then(|workspace| workspace.get(name))
    {
        return dependency_package(name, spec, None);
    }

    name
}

// every name `package` is written as from this manifest: the key of each dependency on it, dashed
// as Cargo writes it, and the library name its manifest gives it, if any
fn crate_names(
    manifest: &toml::Value,
    workspace: Option<&toml::Table>,
    libraries: &HashMap<String, String>,
    package: &str,
) -> HashSet<String> {
    let mut names = HashSet::new();

    for table in dependency_tables(manifest) {
        for (name, spec) in table {
            if dependency_package(name, spec, workspace) != package {
                continue;
            }

            names.insert(name.replace('-', "_"));

            if let Some(library) = libraries.get(package) {
                names.insert(library.clone());
            }
        }
    }

    names
}

// package name -> the name of its library target, from `[lib] name`
fn library_names(manifests: &[(PathBuf, toml::Value)]) -> HashMap<String, String> {
    manifests
        .iter()
        .filter_map(|(_, manifest)| {
            let package = manifest.get("package")?.get("name")?.as_str()?;
            let library = manifest.get("lib")?.get("name")?.as_str()?;

            Some((package.to_owned(), library.replace('-', "_")))
        })
        .collect()
}

// the root package's manifest and each workspace member's
fn workspace_manifests(root: &Path) -> Vec<(PathBuf, toml::Value)> {
    let path = root.join("Cargo.toml");
    let root_manifest = manifest(&path);

    let members: Vec<String> = root_manifest
        .get("workspace")
        .and_then(|workspace| workspace.get("members"))
        .and_then(toml::Value::as_array)
        .map(|members| {
            members
                .iter()
                .filter_map(toml::Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let mut manifests = vec![(path, root_manifest)];

    for member in &members {
        for folder in expand(root, member) {
            let path = folder.join("Cargo.toml");
            let manifest = manifest(&path);

            manifests.push((path, manifest));
        }
    }

    manifests
}

// a member path ending in `/*` is every folder its parent holds
fn expand(root: &Path, member: &str) -> Vec<PathBuf> {
    let Some(parent) = member.strip_suffix("/*") else {
        return vec![root.join(member)];
    };

    let mut folders: Vec<PathBuf> = fs::read_dir(root.join(parent))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.is_dir())
        .collect();

    folders.sort();

    folders
}

// `[workspace.dependencies]`, which a member's `{ workspace = true }` resolves against
fn workspace_dependencies(manifest: &toml::Value) -> Option<&toml::Table> {
    manifest.get("workspace")?.get("dependencies")?.as_table()
}

// every name the root package reaches `package` by
fn package_names(root: &Path, package: &str) -> HashSet<String> {
    let manifests = workspace_manifests(root);
    let libraries = library_names(&manifests);

    let root_manifest = &manifests[0].1;

    crate_names(
        root_manifest,
        workspace_dependencies(root_manifest),
        &libraries,
        package,
    )
}

// a crate is reached only by its name, `extern crate wayland_client as w` too
const WAYLAND: &str = "wayland_client";

// where a Wayland connection lives: doctor inspects the compositor, and the runtime and the lock
// screen each own one (ADR 0025, ADR 0028)
const WAYLAND_HOMES: [&str; 3] = ["crates/lock", "crates/runtime", "src/doctor"];

#[test]
fn wayland_stays_where_it_belongs() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let manifests = workspace_manifests(root);
    let libraries = library_names(&manifests);
    let workspace = workspace_dependencies(&manifests[0].1);

    let mut seen = HashSet::new();

    for (path, manifest) in &manifests {
        let folder = path.parent().unwrap();
        let names = crate_names(manifest, workspace, &libraries, WAYLAND_PACKAGE);

        let mut files = Vec::new();

        for part in ["src", "tests", "examples", "benches"] {
            if folder.join(part).is_dir() {
                rust_files(&folder.join(part), &mut files);
            }
        }

        assert!(!files.is_empty(), "no sources in {}", folder.display());

        for file in files {
            let inside = file.strip_prefix(root).unwrap();

            if let Some(home) = WAYLAND_HOMES.iter().find(|home| inside.starts_with(home)) {
                seen.insert(*home);
                continue;
            }

            let tokens: TokenStream = fs::read_to_string(&file).unwrap().parse().unwrap();

            assert!(
                !mentions_any(tokens, &names),
                "{} uses {WAYLAND_PACKAGE}",
                file.display()
            );
        }
    }

    // every home is scanned, so the check is not vacuous
    for home in WAYLAND_HOMES {
        assert!(seen.contains(home), "no Wayland file under {home}");
    }

    let doctor = fs::read_to_string(root.join("src/doctor/wayland.rs")).unwrap();
    let names = crate_names(&manifests[0].1, workspace, &libraries, WAYLAND_PACKAGE);

    assert!(mentions_any(doctor.parse().unwrap(), &names));
}

// the runtime's color type, and what makes one from literals
const COLOR: &str = "Color";
const CONSTRUCTORS: [&str; 3] = ["rgb", "rgba", "from"];

/*
 * what may name a color in a macro body, where only tokens are left to go by: a constructor, or a
 * field, constant or variable of one, like `surface` or `faded`, so a bare hex literal in a macro
 * is only flagged beside something that says a color is meant
 */
const HINTS: [&str; 9] = [
    "rgb", "rgba", "from", "color", "colour", "theme", "ink", "fill", "tint",
];

// finds colors written as literals: `Color::WHITE`, `Color::rgb(1, 2, 3)`, `"#fff"`
struct Literals {
    // `Color` and whatever a `use` renamed it to
    names: HashSet<String>,
    found: Vec<String>,
}

impl Literals {
    // `segments` name a constant of the color type, like `Color::WHITE` or `kanade_runtime::Color::BLACK`
    fn constant(&self, segments: &[String]) -> bool {
        let [.., ty, name] = segments else {
            return false;
        };

        self.names.contains(ty) && name.starts_with(|c: char| c.is_ascii_uppercase())
    }

    // `segments` name a constructor of the color type, like `Color::rgb`
    fn constructor(&self, segments: &[String]) -> bool {
        let [.., ty, name] = segments else {
            return false;
        };

        self.names.contains(ty) && CONSTRUCTORS.contains(&name.as_str())
    }

    /*
     * macro bodies are opaque to syn, so the same rules run on their tokens. A color type or a
     * constructor is caught wherever it is named; a bare hex literal only where a color is
     * plausibly meant, in a body that also names one, so that an unrelated `"cab"` is not a color
     */
    fn check_tokens(&mut self, tokens: TokenStream) {
        // whether the body names a color at all, which the groups within it inherit
        let names = self.hinted(&tokens);

        self.check_body(tokens, names);
    }

    fn check_body(&mut self, tokens: TokenStream, names: bool) {
        let mut tokens = tokens.into_iter().peekable();

        while let Some(token) = tokens.next() {
            match token {
                TokenTree::Ident(ident) => {
                    let mut segments = vec![ident_name(&ident)];

                    while let Some(next) = take_path_segment(&mut tokens) {
                        segments.push(next);
                    }

                    let literal_arguments = matches!(
                        tokens.peek(),
                        Some(TokenTree::Group(group)) if group.stream().into_iter().any(|token| {
                            matches!(token, TokenTree::Literal(_))
                        })
                    );

                    if self.constant(&segments) || self.constructor(&segments) && literal_arguments
                    {
                        self.found
                            .push(format!("in a macro: {}", segments.join("::")));
                    }
                }
                TokenTree::Literal(literal) => {
                    if names
                        && let Ok(text) = syn::parse_str::<LitStr>(&literal.to_string())
                        && hex(&text.value())
                    {
                        self.found.push(format!("in a macro: {literal}"));
                    }
                }
                // the groups within a body inherit whether it names a color
                TokenTree::Group(group) => self.check_body(group.stream(), names),
                TokenTree::Punct(_) => {}
            }
        }
    }

    /*
     * whether the tokens name a color at all: the color type, a constant of it, a constructor, or
     * a member whose name says one, like `x.color(..)` or `theme::faded(..)`
     */
    fn hinted(&self, tokens: &TokenStream) -> bool {
        let mut tokens = tokens.clone().into_iter().peekable();

        while let Some(token) = tokens.next() {
            match token {
                TokenTree::Group(group) => {
                    if self.hinted(&group.stream()) {
                        return true;
                    }
                }
                TokenTree::Ident(ident) => {
                    let mut segments = vec![ident_name(&ident)];

                    while let Some(next) = take_path_segment(&mut tokens) {
                        segments.push(next);
                    }

                    let named = segments.iter().any(|segment| {
                        let lower = segment.to_lowercase();

                        self.names.contains(segment)
                            || CONSTRUCTORS.contains(&lower.as_str())
                            || HINTS.contains(&lower.as_str())
                    });

                    if named || self.constant(&segments) {
                        return true;
                    }
                }
                _ => {}
            }
        }

        false
    }
}

// what the runtime's `Color::from` reads: 3, 6 or 8 hex digits, any leading `#` optional
fn hex(text: &str) -> bool {
    let digits = text.trim_start_matches('#');

    [3, 6, 8].contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_hexdigit())
}

// `#[test]`, or a `#[cfg(..)]` that holds only under test, like `cfg(all(test, unix))`
fn test_only(attrs: &[Attribute]) -> bool {
    attrs.iter().any(|attr| {
        path_is_ident(attr.path(), "test")
            || path_is_ident(attr.path(), "cfg")
                && attr
                    .parse_args::<Meta>()
                    .is_ok_and(|meta| needs_test(&meta))
    })
}

// a cfg predicate that is false outside test builds
fn needs_test(meta: &Meta) -> bool {
    let Meta::List(list) = meta else {
        return path_is_ident(meta.path(), "test");
    };

    let Ok(args) = list.parse_args_with(Punctuated::<Meta, Token![,]>::parse_terminated) else {
        return false;
    };

    if path_is_ident(&list.path, "all") {
        args.iter().any(needs_test)
    } else if path_is_ident(&list.path, "any") {
        !args.is_empty() && args.iter().all(needs_test)
    } else {
        false
    }
}

fn item_attrs(item: &Item) -> &[Attribute] {
    match item {
        Item::Const(item) => &item.attrs,
        Item::Enum(item) => &item.attrs,
        Item::Fn(item) => &item.attrs,
        Item::Impl(item) => &item.attrs,
        Item::Macro(item) => &item.attrs,
        Item::Mod(item) => &item.attrs,
        Item::Static(item) => &item.attrs,
        Item::Struct(item) => &item.attrs,
        Item::Trait(item) => &item.attrs,
        Item::Use(item) => &item.attrs,
        _ => &[],
    }
}

// an argument that is a literal, also negated, cast or in parentheses
fn literal(expr: &Expr) -> bool {
    match expr {
        Expr::Lit(_) => true,
        Expr::Unary(unary) => literal(&unary.expr),
        Expr::Cast(cast) => literal(&cast.expr),
        Expr::Paren(paren) => literal(&paren.expr),
        _ => false,
    }
}

fn segments(path: &SynPath) -> Vec<String> {
    path.segments.iter().map(|s| ident_name(&s.ident)).collect()
}

// every `use .. Color as X`, so `X::WHITE` is caught too
struct Renames(HashSet<String>);

impl<'ast> Visit<'ast> for Renames {
    fn visit_use_rename(&mut self, rename: &'ast UseRename) {
        if ident_name(&rename.ident) == COLOR {
            self.0.insert(ident_name(&rename.rename));
        }
    }
}

impl<'ast> Visit<'ast> for Literals {
    fn visit_item(&mut self, item: &'ast Item) {
        if !test_only(item_attrs(item)) {
            visit::visit_item(self, item);
        }
    }

    fn visit_impl_item_fn(&mut self, item: &'ast ImplItemFn) {
        if !test_only(&item.attrs) {
            visit::visit_impl_item_fn(self, item);
        }
    }

    fn visit_expr_path(&mut self, expr: &'ast ExprPath) {
        let segments = segments(&expr.path);

        if self.constant(&segments) {
            self.found.push(segments.join("::"));
        }

        visit::visit_expr_path(self, expr);
    }

    fn visit_expr_call(&mut self, call: &'ast ExprCall) {
        if let Expr::Path(func) = &*call.func {
            let segments = segments(&func.path);

            if self.constructor(&segments) && call.args.iter().any(literal) {
                self.found.push(format!("{}(..)", segments.join("::")));
            }
        }

        visit::visit_expr_call(self, call);
    }

    /*
     * a string literal on its own is a color only where the code around it says so: `#` in front,
     * which is how a color is written, a hex string inside a macro that names one, or an argument
     * of a `Color` constructor. Anything else is left alone, since a plain `"cab"` or `"deadbeef"`
     * means nothing about color
     */
    fn visit_lit_str(&mut self, text: &'ast LitStr) {
        if text.value().starts_with('#') && hex(&text.value()) {
            self.found.push(format!("{:?}", text.value()));
        }

        visit::visit_lit_str(self, text);
    }

    fn visit_macro(&mut self, mac: &'ast Macro) {
        self.check_tokens(mac.tokens.clone());
    }

    /*
     * `"#fff".into()` is a color written as a literal, which no `Color` constructor names: a hex
     * string handed to `into` is the one other way the runtime makes one
     */
    fn visit_expr_method_call(&mut self, call: &'ast ExprMethodCall) {
        if ident_name(&call.method) == "into"
            && let Expr::Lit(literal) = &*call.receiver
            && let Lit::Str(text) = &literal.lit
            && hex(&text.value())
        {
            self.found.push(format!("{:?}", text.value()));
        }

        visit::visit_expr_method_call(self, call);
    }
}

// color literals in one file's non-test code
pub fn color_literals(source: &str) -> Vec<String> {
    let file = syn::parse_file(source).expect("source file must parse");

    let mut renames = Renames(HashSet::from([COLOR.to_owned()]));
    renames.visit_file(&file);

    let mut literals = Literals {
        names: renames.0,
        found: Vec::new(),
    };
    literals.visit_file(&file);

    literals.found
}

#[test]
fn colors_stay_in_theme() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let theme = src.join("theme.rs");

    let mut files = Vec::new();

    rust_files(&src, &mut files);

    files.retain(|path| path != &theme);

    assert!(files.iter().any(|path| path.ends_with("view.rs")));

    for path in files {
        let found = color_literals(&fs::read_to_string(&path).unwrap());

        assert!(found.is_empty(), "{}: {found:?}", path.display());
    }

    assert!(!color_literals(&fs::read_to_string(theme).unwrap()).is_empty());
}

// what a `modules::on(..)` call passes, as far as the tokens say
enum Argument {
    // "name"
    Literal(String),
    // NAME, a constant of the file
    Constant(String),
    // <module>.name, which is a catalog name by construction
    Name,
    // self.method(), whose string literals the file holds
    Method(String),
    // anything else, which no check can resolve
    Unknown(String),
}

// the `modules::on(..)` calls in a token stream, macro bodies included
fn module_calls(tokens: TokenStream, out: &mut Vec<Argument>) {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();

    for (at, token) in tokens.iter().enumerate() {
        if let TokenTree::Group(group) = token {
            module_calls(group.stream(), out);
        }

        let [
            TokenTree::Ident(module),
            TokenTree::Punct(first),
            TokenTree::Punct(second),
            TokenTree::Ident(on),
            TokenTree::Group(call),
        ] = tokens[at..].iter().take(5).collect::<Vec<_>>()[..]
        else {
            continue;
        };

        if first.as_char() != ':'
            || second.as_char() != ':'
            || ident_name(module) != "modules"
            || ident_name(on) != "on"
            || call.delimiter() != Delimiter::Parenthesis
        {
            continue;
        }

        out.push(argument(call.stream()));
    }
}

// what one call passes
fn argument(tokens: TokenStream) -> Argument {
    let tokens: Vec<TokenTree> = tokens.into_iter().collect();

    match tokens.as_slice() {
        [TokenTree::Literal(literal)] => match syn::parse_str::<LitStr>(&literal.to_string()) {
            Ok(text) => Argument::Literal(text.value()),
            Err(_) => Argument::Unknown(literal.to_string()),
        },
        [TokenTree::Ident(name)] => Argument::Constant(ident_name(name)),
        [
            TokenTree::Ident(_),
            TokenTree::Punct(dot),
            TokenTree::Ident(field),
        ] if dot.as_char() == '.' && ident_name(field) == "name" => Argument::Name,
        [
            TokenTree::Ident(receiver),
            TokenTree::Punct(dot),
            TokenTree::Ident(method),
            TokenTree::Group(args),
        ] if dot.as_char() == '.'
            && ident_name(receiver) == "self"
            && args.delimiter() == Delimiter::Parenthesis =>
        {
            Argument::Method(ident_name(method))
        }
        _ => Argument::Unknown(
            tokens
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(" "),
        ),
    }
}

// the names a file itself gives: its `const NAME: &str = ".."`, and the string literals of each
// `fn`, so that a dynamic `modules::on(..)` can be resolved
#[derive(Default)]
struct Declarations {
    constants: HashMap<String, String>,
    methods: HashMap<String, Vec<String>>,
    // the fn being visited
    method: Option<String>,
}

impl Declarations {
    fn of(file: &syn::File) -> Self {
        let mut declarations = Self::default();

        declarations.visit_file(file);

        declarations
    }
}

impl<'ast> Visit<'ast> for Declarations {
    fn visit_item_const(&mut self, item: &'ast syn::ItemConst) {
        if let Expr::Lit(literal) = &*item.expr
            && let Lit::Str(text) = &literal.lit
        {
            self.constants.insert(ident_name(&item.ident), text.value());
        }

        visit::visit_item_const(self, item);
    }

    fn visit_item_fn(&mut self, item: &'ast syn::ItemFn) {
        let outer = self.method.replace(ident_name(&item.sig.ident));

        visit::visit_item_fn(self, item);

        self.method = outer;
    }

    fn visit_impl_item_fn(&mut self, item: &'ast ImplItemFn) {
        let outer = self.method.replace(ident_name(&item.sig.ident));

        visit::visit_impl_item_fn(self, item);

        self.method = outer;
    }

    fn visit_lit_str(&mut self, text: &'ast LitStr) {
        if let Some(method) = &self.method {
            self.methods
                .entry(method.clone())
                .or_default()
                .push(text.value());
        }

        visit::visit_lit_str(self, text);
    }
}

// the Module names a file's `modules::on(..)` calls use, and the arguments it cannot resolve
fn module_arguments(source: &str) -> (Vec<String>, Vec<String>) {
    let file = syn::parse_file(source).expect("source file must parse");
    let declarations = Declarations::of(&file);

    let mut calls = Vec::new();

    module_calls(source.parse().unwrap(), &mut calls);

    let mut names = Vec::new();
    let mut unresolved = Vec::new();

    for call in calls {
        match call {
            Argument::Literal(name) => names.push(name),
            Argument::Constant(name) => match declarations.constants.get(&name) {
                Some(value) => names.push(value.clone()),
                None => unresolved.push(format!("{name}, which the file does not define")),
            },
            // a Module's `name` field is its catalog name
            Argument::Name => {}
            Argument::Method(name) => match declarations.methods.get(&name) {
                Some(values) if !values.is_empty() => names.extend(values.iter().cloned()),
                Some(_) => unresolved.push(format!("self.{name}(), which names no Module")),
                None => unresolved.push(format!("self.{name}(), which the file does not define")),
            },
            Argument::Unknown(text) => unresolved.push(format!("cannot resolve {text}")),
        }
    }

    (names, unresolved)
}

#[test]
fn module_names_are_in_the_catalog() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");

    let mut files = Vec::new();

    rust_files(&src, &mut files);

    files.retain(|path| !path.starts_with(src.join("modules")));

    let mut names = Vec::new();

    for path in files {
        let source = fs::read_to_string(&path).unwrap();
        let (found, unresolved) = module_arguments(&source);

        assert!(unresolved.is_empty(), "{}: {unresolved:?}", path.display());

        names.extend(found);
    }

    // the scan finds the calls at all
    assert!(names.len() > 50, "found only {} names", names.len());

    let unknown: Vec<_> = names
        .iter()
        .filter(|name| {
            !crate::modules::ALL
                .iter()
                .any(|module| module.name == name.as_str())
        })
        .collect();

    assert!(unknown.is_empty(), "no such Module: {unknown:?}");
}

#[cfg(test)]
mod checker {
    use super::{
        WAYLAND, color_literals, crate_names, mentions, mentions_any, module_arguments, violations,
        violations_as,
    };
    use std::collections::{HashMap, HashSet};

    fn flagged(source: &str, depth: usize) -> bool {
        !violations(source, depth).is_empty()
    }

    #[test]
    fn catches_direct_and_aliased_kanade_runtime() {
        assert!(flagged("use kanade_runtime::Color;", 1));
        assert!(flagged("use kanade_runtime as ui;", 1));
        assert!(flagged("use ::kanade_runtime::Color;", 1));
        assert!(flagged("use {kanade_runtime::Color, std::fmt};", 1));
        assert!(flagged("fn f() -> kanade_runtime::Color { todo!() }", 1));
        assert!(flagged("extern crate kanade_runtime as ui;", 1));
    }

    #[test]
    fn catches_service_in_any_form() {
        assert!(flagged("use super::service::IslandService;", 1));
        assert!(flagged("use super::service as s;", 1));
        assert!(flagged("use crate::island::service::IslandService;", 1));
        assert!(flagged("use service;", 1));
        assert!(flagged("use service::*;", 1));
        assert!(flagged("use service as s;", 1));
        assert!(flagged("use r#service::x;", 1));
        assert!(flagged("use r#service::*;", 1));
        assert!(flagged("use r#kanade_runtime::x;", 1));
        assert!(flagged("fn f() { let _ = service::IslandService; }", 1));
        assert!(flagged("fn f() { let _ = r#service::IslandService; }", 1));
        assert!(!flagged("fn f() { let service = 1; let _ = service; }", 1));
    }

    #[test]
    fn catches_nested_modules_tests_and_macros() {
        assert!(flagged("mod inner { use kanade_runtime::Color; }", 1));
        assert!(flagged(
            "#[cfg(test)] mod t { use kanade_runtime::Color; }",
            1
        ));
        assert!(flagged(
            "fn f() { println!(\"{}\", kanade_runtime::Color::BLUE); }",
            1
        ));
        assert!(flagged("#[path = \"../view.rs\"] mod v;", 1));
        assert!(flagged("#[path = \"../view.rs\"] mod v;", 0));
        assert!(flagged(
            "#[cfg_attr(test, path = \"../view.rs\")] mod v;",
            1
        ));
        assert!(flagged(
            "#[cfg_attr(test, path = \"../view.rs\")] mod v;",
            0
        ));
        assert!(flagged(
            "#[cfg_attr(a, cfg_attr(b, path = \"../view.rs\"))] mod v;",
            1
        ));
        assert!(flagged(
            "mod inner { #[cfg_attr(test, path = \"../view.rs\")] mod v; }",
            1
        ));
        assert!(flagged(
            "fn f() { let _ = matches!(crate::view::x(), _); }",
            1
        ));
        assert!(flagged(
            "fn f() { let _ = format!(\"{}\", crate::theme::CANVAS_WIDTH); }",
            1
        ));
        assert!(flagged(
            "fn f() { let _ = format!(\"{}\", service::X); }",
            1
        ));
        assert!(flagged(
            "fn f() { let _ = vec![[super::super::theme::X]]; }",
            1
        ));
        assert!(flagged("include!(\"../view.rs\");", 1));
        assert!(flagged(
            "macro_rules! m { () => { $crate::view::x() }; }",
            1
        ));
        assert!(flagged("#[derive(kanade_runtime::Thing)] struct S;", 1));
    }

    #[test]
    fn catches_escaping_kanade() {
        assert!(flagged("use crate::view::island;", 1));
        assert!(flagged("use crate::theme::CANVAS_WIDTH;", 1));
        // island/mod.rs is depth 0, so its `super` is the crate root
        assert!(flagged("use super::theme::CANVAS_WIDTH;", 0));
        assert!(flagged("use super::super::theme::CANVAS_WIDTH;", 1));
    }

    #[test]
    fn finds_a_crate_named_anywhere_but_in_comments() {
        let named = |source: &str| mentions(source.parse().unwrap(), WAYLAND);

        assert!(named("use wayland_client::Connection;"));
        assert!(named("use r#wayland_client::Connection;"));
        assert!(named("extern crate wayland_client as w;"));
        assert!(named(
            "fn f() { let _ = vec![::wayland_client::Connection::connect_to_env()]; }"
        ));
        assert!(!named(
            "// wayland_client\nfn f() { let _ = \"wayland_client\"; }"
        ));

        // a Cargo rename is the name that counts too
        let renamed = HashSet::from(["wl".to_owned()]);
        assert!(mentions_any(
            "use wl::Connection;".parse().unwrap(),
            &renamed
        ));

        let (names, unresolved) = module_arguments(r##"fn f() { r#modules::r#on(r#"island"#); }"##);
        assert_eq!(names, ["island"]);
        assert!(unresolved.is_empty());
    }

    #[test]
    fn resolves_dynamic_module_arguments() {
        let source = r#"
            const MODULE: &str = "hooks";

            impl S {
                fn module(self) -> &'static str {
                    match self {
                        S::A => "audio",
                        S::B => "brightness",
                    }
                }
            }

            fn f(module: &Module, owner: &Module) {
                modules::on("island");
                modules::on(MODULE);
                modules::on(module.name);
                modules::on(owner.name);
                modules::on(self.module());
            }
        "#;

        let (names, unresolved) = module_arguments(source);

        assert!(unresolved.is_empty(), "{unresolved:?}");
        assert_eq!(names, ["island", "hooks", "audio", "brightness"]);
    }

    #[test]
    fn refuses_unresolved_module_arguments() {
        let (_, unresolved) = module_arguments("fn f(x: &str) { modules::on(x); }");
        assert_eq!(unresolved.len(), 1);

        // a constant's value is checked against the catalog by the file test
        let (names, unresolved) =
            module_arguments("const M: &str = \"nope\"; fn f() { modules::on(M); }");
        assert_eq!(names, ["nope"]);
        assert!(unresolved.is_empty());

        let (_, unresolved) = module_arguments("fn f() { modules::on(&format!(\"{}\", x)); }");
        assert_eq!(unresolved.len(), 1);

        let (_, unresolved) =
            module_arguments("impl S { fn f(self) { modules::on(self.module()); } }");
        assert_eq!(unresolved.len(), 1);

        let (_, unresolved) = module_arguments(
            "impl S { fn module(self) {} fn f(self) { modules::on(self.module()); } }",
        );
        assert_eq!(unresolved.len(), 1);
    }

    #[test]
    fn catches_a_cargo_renamed_runtime() {
        let names = HashSet::from(["ui".to_owned()]);

        assert!(!violations_as("use ui::Color;", 1, &names).is_empty());
        assert!(!violations_as("use ui as app;", 1, &names).is_empty());
        assert!(!violations_as("use {ui::Color, std::fmt};", 1, &names).is_empty());
        assert!(!violations_as("fn f() -> ui::Color { todo!() }", 1, &names).is_empty());
        assert!(
            !violations_as(
                "fn f() { let _ = format!(\"{}\", ui::Color::RED); }",
                1,
                &names
            )
            .is_empty()
        );

        // the package name alone is not the manifest's name
        assert!(violations_as("use kanade_runtime::Color;", 1, &names).is_empty());
    }

    #[test]
    fn reads_cargo_renames() {
        let libraries = HashMap::new();
        let manifest: toml::Value = toml::from_str(
            r#"
            [dependencies]
            ui = { package = "kanade-runtime", path = "crates/runtime" }
            wl = { package = "wayland-client" }
            serde = "1"
        "#,
        )
        .unwrap();

        assert_eq!(
            crate_names(&manifest, None, &libraries, "kanade-runtime"),
            HashSet::from(["ui".to_owned()])
        );
        assert_eq!(
            crate_names(&manifest, None, &libraries, "wayland-client"),
            HashSet::from(["wl".to_owned()])
        );
        assert!(crate_names(&manifest, None, &libraries, "serde").contains("serde"));

        // a member inherits the workspace's rename
        let root: toml::Value = toml::from_str(
            r#"
            [workspace.dependencies]
            ui = { package = "kanade-runtime" }
        "#,
        )
        .unwrap();
        let workspace = super::workspace_dependencies(&root);
        let member: toml::Value =
            toml::from_str("[dependencies]\nui = { workspace = true }").unwrap();

        assert_eq!(
            crate_names(&member, workspace, &libraries, "kanade-runtime"),
            HashSet::from(["ui".to_owned()])
        );

        // `[lib] name` is another name the package is reached by
        let libraries = HashMap::from([("kanade-runtime".to_owned(), "shell".to_owned())]);
        let manifest: toml::Value =
            toml::from_str("[dependencies]\nkanade-runtime = { path = \"crates/runtime\" }")
                .unwrap();

        assert!(crate_names(&manifest, None, &libraries, "kanade-runtime").contains("shell"));
    }

    #[test]
    fn catches_color_literals_however_written() {
        let caught = |source: &str| !color_literals(source).is_empty();

        assert!(caught("const C: Color = Color::rgb(1, 2, 3);"));
        assert!(caught("fn f() -> Color { Color::rgba(0, 0, 0, 89) }"));
        assert!(caught("fn f() -> Color { kanade_runtime::Color::WHITE }"));
        assert!(caught(
            "use kanade_runtime::Color as Ink; fn f() -> Ink { Ink::BLACK }"
        ));
        assert!(caught(
            "fn f() -> Color { Color::rgb(c.red(), 0, c.blue()) }"
        ));
        assert!(caught("fn f() -> Color { Color::rgb(-1 as u8, 0, 0) }"));
        assert!(caught("fn f() -> Color { Color::from(\"#ff0000\") }"));
        assert!(caught("fn f() -> Color { \"#fff\".into() }"));
        assert!(caught(r#"fn f() -> Color { "ff0000".into() }"#));
        assert!(caught(r#"fn f() -> Color { "fff".into() }"#));
        assert!(caught(r#"fn f() -> Color { "ff000080".into() }"#));
        assert!(caught("fn f() -> Color { \"##fff\".into() }"));
        assert!(caught(r#"fn f() { let _ = vec![x.color("ff0000")]; }"#));
        assert!(caught(
            r#"fn f() { let _ = vec![Text::new("").color("ff0000")]; }"#
        ));
        assert!(caught(
            r##"fn f() { let _ = vec![theme::faded(Color::WHITE, "#fff")]; }"##
        ));
        assert!(caught("fn f() { let _ = vec![Color::TRANSPARENT]; }"));
        assert!(caught(
            "fn f() { let _ = vec![Text::new(\"\").color(Color::rgb(1, 2, 3))]; }"
        ));
        assert!(caught(
            "fn f() { let _ = children![x.color(\"#123456\".into())]; }"
        ));
        assert!(caught("impl S { fn f() -> Color { Color::RED } }"));
        assert!(caught("#[cfg(not(test))] fn f() -> Color { Color::RED }"));
        assert!(caught(
            "#[cfg(any(test, unix))] fn f() -> Color { Color::RED }"
        ));
        assert!(caught("#[cfg(unix)] fn f() -> Color { Color::RED }"));
        assert!(caught("mod inner { const C: Color = Color::GREEN; }"));
    }

    #[test]
    fn allows_tokens_and_test_code() {
        let caught = |source: &str| !color_literals(source).is_empty();

        assert!(!caught("fn f() -> Color { theme::island().surface }"));
        assert!(!caught(
            "fn f(r: u8, g: u8, b: u8) -> Color { Color::rgb(r, g, b) }"
        ));
        assert!(!caught(
            "fn f(c: Color) -> Color { theme::faded(c, theme::DISABLED) }"
        ));
        assert!(!caught("fn f() { let _ = format!(\"#{}\", 1); }"));
        assert!(!caught("fn f() { let _ = \"#tag\"; }"));
        assert!(!caught(r#"fn f() { let _ = "ffff"; }"#));

        // a hex string that means nothing about color is no color literal
        assert!(!caught(r#"fn f() { let _ = "cab"; let _ = "deadbeef"; }"#));
        assert!(!caught(
            r#"fn f() { let _ = format!("{} {:?}", "cab", vec!["deadbeef"]); }"#
        ));
        assert!(!caught(r#"fn f() { let _ = vec!["cab", "deadbeef"]; }"#));
        assert!(!caught(
            "#[cfg(all(test, target_os = \"linux\"))] mod t { const C: Color = Color::RED; }"
        ));
        assert!(!caught(
            "#[cfg(any(test, all(test, unix)))] fn f() -> Color { Color::RED }"
        ));
        assert!(!caught(
            "#[cfg(test)] mod tests { const C: Color = Color::RED; }"
        ));
        assert!(!caught(
            "#[test] fn t() { assert_ne!(Color::RED, Color::rgb(1, 2, 3)); }"
        ));
        assert!(!caught(
            "impl S { #[cfg(test)] fn f() -> Color { Color::RED } }"
        ));
        assert!(!caught("// Color::WHITE\nfn f() {}"));
    }

    #[test]
    fn allows_pure_code() {
        assert!(!flagged("use std::time::Duration;", 1));
        assert!(!flagged("use super::activity::Activity;", 1));
        assert!(!flagged("use crate::island::activity::Activity;", 1));
        assert!(!flagged("fn f(service: u8) -> u8 { service }", 1));
        assert!(!flagged("mod inner { use super::Thing; }", 1));
        assert!(!flagged(
            "fn f() { let _ = format!(\"{}\", crate::island::x::Y); }",
            1
        ));
        assert!(!flagged(
            "fn f(service: u8) { let _ = format!(\"{}\", service); }",
            1
        ));
        assert!(!flagged("#[derive(Debug, Clone)] struct S;", 1));
        assert!(!flagged("pub mod service;", 0));
        assert!(!flagged("#[cfg_attr(test, derive(Debug))] struct S;", 1));
        assert!(!flagged("#[cfg(test)] mod tests {}", 1));
    }
}
