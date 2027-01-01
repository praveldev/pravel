//! `pravel info`: what an application is made of, read from its sources without building it (rules IN1 to IN4): the
//! modules with their lists, the classes with their dependencies, and the routes. It is made for a program that has to
//! find its way in a project, such as an AI assistant, and prints text for people too.

use std::{collections::HashSet, io::Write, path::Path};

use proc_macro2::{Delimiter, Span, TokenStream, TokenTree};
use serde_json::{Map, Value, json};
use syn::{
    Attribute, Expr, Fields, FnArg, GenericArgument, ImplItem, Item, ItemImpl, Lit, Meta,
    PathArguments, Signature, Token, Type, Visibility,
    parse::{ParseStream, Parser},
    punctuated::Punctuated,
    spanned::Spanned,
};

use crate::{
    blocks,
    cargo::Cargo,
    edit::{entries, entry_name},
    plan::shown,
    project::{Package, Project},
    skills,
    sources::{self, Crate},
    task::{Task, is_pravel},
};

/// The most characters of an expression that are shown. A factory can be a whole function.
const SHOWN: usize = 160;

/// The attributes that bind enhancers, with the names in the result.
const ENHANCERS: [(&str, &str); 4] = [
    ("use_guards", "guards"),
    ("use_interceptors", "interceptors"),
    ("use_pipes", "pipes"),
    ("use_filters", "filters"),
];

/// The attributes of routes, with the method in the result.
const METHODS: [(&str, &str); 9] = [
    ("get", "GET"),
    ("post", "POST"),
    ("put", "PUT"),
    ("patch", "PATCH"),
    ("delete", "DELETE"),
    ("head", "HEAD"),
    ("options", "OPTIONS"),
    ("all", "ALL"),
    ("sse", "SSE"),
];

/// The attributes of handlers that answer no HTTP request, with the kind in the result.
const MESSAGES: [(&str, &str); 4] = [
    ("message_pattern", "message"),
    ("event_pattern", "event"),
    ("subscribe_message", "socket"),
    ("command", "command"),
];

/// Where something is written.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
struct Place {
    /// The file, relative to the package, with `/`.
    file: String,
    /// The line, from 1.
    line: usize,
}

/// A module of the application.
#[derive(Debug)]
struct ModuleInfo {
    /// The name of the struct.
    name: String,
    /// Where it is.
    place: Place,
    /// Whether it is an `impl Module for`, whose lists are code and are not read.
    by_hand: bool,
    /// Whether it has `#[global]`, so that every module can inject what it exports.
    is_global: bool,
    /// The lists of `#[module]`, each with its entries as they are written.
    lists: Vec<(String, Vec<Value>)>,
    /// The names of the classes that `controllers` and `providers` name.
    classes: Vec<String>,
}

/// A class that pravel creates: a controller, a gateway or an injectable.
#[derive(Debug)]
struct ClassInfo {
    /// The name.
    name: String,
    /// The module of the crate it is written in, by its number: classes of one name can be in several.
    scope: usize,
    /// `controller`, `gateway`, `commands` or `injectable`.
    kind: &'static str,
    /// Where it is.
    place: Place,
    /// The types it gets from the container.
    needs: Vec<String>,
    /// The traits it implements in the same file.
    implements: Vec<String>,
    /// The enhancers of all its routes.
    enhancers: Vec<(&'static str, Vec<String>)>,
    /// Its routes and handlers.
    routes: Vec<RouteInfo>,
}

/// A route of a controller, or a handler of messages.
#[derive(Debug)]
struct RouteInfo {
    /// The HTTP method, or the kind of message.
    method: &'static str,
    /// Whether it answers HTTP requests.
    is_http: bool,
    /// The whole path of the route, or the pattern of the messages.
    path: String,
    /// The versions it answers, as they are written.
    versions: Vec<String>,
    /// The name of the method.
    handler: String,
    /// Its line.
    line: usize,
    /// The enhancers of this route alone.
    enhancers: Vec<(&'static str, Vec<String>)>,
}

/// What was read from a package.
#[derive(Debug, Default)]
struct Info {
    /// The modules, in the order of the sources.
    modules: Vec<ModuleInfo>,
    /// The classes, in the order of the sources.
    classes: Vec<ClassInfo>,
    /// The calls that change every route, such as `set_global_prefix("api")`.
    settings: Vec<(String, Place)>,
}

/// Prints what the package is made of to `out`, as JSON on one line with `--json`. Returns 0, or 1 with `--json` when it
/// cannot be read, and then the result has only `error`. Without `--json` that fails with a message.
pub fn run(task: &Task, cargo: &Cargo, cwd: &Path, out: &mut dyn Write) -> Result<u8, String> {
    let text = read_project(task, cargo, cwd);
    if !task.json {
        write!(out, "{}", text?.1).ok();
        return Ok(0);
    }
    let (code, value) = match text {
        Ok((value, _)) => (0, value),
        Err(message) => (1, json!({ "error": message })),
    };
    writeln!(out, "{value}").ok();
    Ok(code)
}

/// Reads the package that the task names, and returns the result as JSON and as text.
fn read_project(task: &Task, cargo: &Cargo, cwd: &Path) -> Result<(Value, String), String> {
    let project = Project::parse(&cargo.metadata(cwd, false)?)?;
    let package = project.select(task.app.as_deref(), cwd, false)?;
    let info = Info::of(package)?;
    let (mut value, mut text) = (info.json(package), info.text(package));
    // Rule SK12: an assistant runs this first, so it learns here that its instructions are old.
    let outdated = skills::stale(&project, package);
    if !outdated.is_empty() {
        text.push_str(&format!("\n{}\n", skills::notice(&outdated)));
        if let Some(fields) = value.as_object_mut() {
            fields.insert("skills_outdated".to_owned(), json!(outdated));
        }
    }
    Ok((value, text))
}

impl Info {
    /// Reads the library and the binaries of a package. Fails when a source does not read.
    fn of(package: &Package) -> Result<Self, String> {
        let mut info = Self::default();
        let mut files = HashSet::new();
        for target in &package.targets {
            let is_bin = target.kinds.iter().any(|kind| kind == "bin");
            if !is_bin && !target.kinds.iter().any(|kind| kind.ends_with("lib")) {
                continue;
            }
            let krate = sources::read_crate(&target.root, &target.name, is_bin, &mut files);
            let krate = krate.ok_or_else(|| {
                format!(
                    "a source file of `{}` is missing or does not parse. `pravel check` says which",
                    package.name
                )
            })?;
            info.add(&krate, &package.dir);
        }
        // A binary can compile the files of the library again.
        let mut seen = HashSet::new();
        info.modules
            .retain(|one| seen.insert((one.name.clone(), one.place.clone())));
        info.classes
            .retain(|one| seen.insert((one.name.clone(), one.place.clone())));
        info.settings.retain(|one| seen.insert(one.clone()));
        Ok(info)
    }

    /// Adds what a crate declares outside its tests.
    fn add(&mut self, krate: &Crate, root: &Path) {
        let mut classes: Vec<ClassInfo> = Vec::new();
        for (scope, module) in krate.modules.iter().enumerate() {
            let file = shown(module.file.strip_prefix(root).unwrap_or(&module.file));
            let place = |span: Span| Place {
                file: file.clone(),
                line: span.start().line,
            };
            let calls = module.settings.iter();
            self.settings
                .extend(calls.map(|(text, span)| (one_line(text), place(*span))));
            for item in &module.items {
                match item {
                    Item::Struct(item) => {
                        let at = place(item.ident.span());
                        if let Some(attribute) = find(&item.attrs, "module") {
                            let name = item.ident.to_string();
                            let mut module = ModuleInfo::read(name, at, attribute);
                            module.is_global = find(&item.attrs, "global").is_some();
                            self.modules.push(module);
                        } else if find(&item.attrs, "injectable").is_some() {
                            let name = item.ident.to_string();
                            if let Some(class) = class(&mut classes, scope, &name, at)
                                && class.needs.is_empty()
                            {
                                class.needs = fields(&item.fields);
                            }
                        }
                    }
                    Item::Impl(block) => {
                        let at = place(block.self_ty.span());
                        if sources::declares_module(item) {
                            let name = text(block.self_ty.span());
                            self.modules.push(match find(&block.attrs, "module") {
                                Some(attribute) => ModuleInfo::read(name, at, attribute),
                                None => ModuleInfo::by_hand(name, at),
                            });
                        } else {
                            read_block(&mut classes, scope, block, at);
                        }
                    }
                    _ => {}
                }
            }
            // The traits can come before the block that makes the class one of pravel.
            for item in &module.items {
                if let Item::Impl(block) = item
                    && let Some((_, path, _)) = &block.trait_
                    && let Some(name) = class_name(&block.self_ty)
                    && let Some(class) = classes
                        .iter_mut()
                        .find(|class| class.scope == scope && class.name == name)
                {
                    class.implements.push(text(path.span()));
                }
            }
        }
        self.classes.extend(classes);
    }

    /// Returns the names of the modules that list a class, found by its name.
    fn listed_in(&self, class: &str) -> Vec<&str> {
        self.modules
            .iter()
            .filter(|module| module.classes.iter().any(|name| name == class))
            .map(|module| module.name.as_str())
            .collect()
    }

    /// Returns the result as JSON. Lists that are empty are left out of modules, classes and routes, except
    /// `listed_in`, where empty means something.
    fn json(&self, package: &Package) -> Value {
        let modules: Vec<Value> = self.modules.iter().map(ModuleInfo::json).collect();
        let classes: Vec<Value> = self
            .classes
            .iter()
            .map(|class| class.json(&self.listed_in(&class.name)))
            .collect();
        let settings: Vec<Value> = self
            .settings
            .iter()
            .map(|(call, place)| json!({"call": call, "file": place.file, "line": place.line}))
            .collect();
        json!({
            "package": package.name,
            "version": package.version,
            "extensions": extensions(package),
            "modules": modules,
            "classes": classes,
            "settings": settings,
        })
    }

    /// Returns the result as text for people.
    fn text(&self, package: &Package) -> String {
        let mut text = format!("{} {}\n", package.name, package.version);
        let extensions = extensions(package);
        if !extensions.is_empty() {
            text.push_str(&format!("extensions: {}\n", extensions.join(", ")));
        }
        for (call, place) in &self.settings {
            text.push_str(&format!("{call}  {}:{}\n", place.file, place.line));
        }
        for module in &self.modules {
            let note = match (module.by_hand, module.is_global) {
                (true, _) => "  (written by hand; its lists are not read)",
                (false, true) => "  (global)",
                (false, false) => "",
            };
            let Place { file, line } = &module.place;
            text.push_str(&format!("\n{}  {file}:{line}{note}\n", module.name));
            for (key, entries) in &module.lists {
                let entries: Vec<String> = entries.iter().map(entry_text).collect();
                text.push_str(&format!("  {key}: {}\n", entries.join(", ")));
            }
        }
        for class in &self.classes {
            let Place { file, line } = &class.place;
            text.push_str(&format!(
                "\n{}  {}  {file}:{line}\n",
                class.name, class.kind
            ));
            let listed = self.listed_in(&class.name);
            if listed.is_empty() && class.kind != "injectable" {
                text.push_str("  in no module: it does nothing until one lists it\n");
            } else if !listed.is_empty() {
                text.push_str(&format!("  in {}\n", listed.join(", ")));
            }
            for (key, values) in class.lists() {
                if !values.is_empty() {
                    text.push_str(&format!("  {key}: {}\n", values.join(", ")));
                }
            }
            for route in &class.routes {
                text.push_str(&route.text());
            }
        }
        text
    }
}

/// Returns the packages of pravel that a package depends on, without the framework itself and its test support.
fn extensions(package: &Package) -> Vec<&str> {
    let mut names: Vec<&str> = package
        .dependencies
        .iter()
        .map(|(name, _)| name.as_str())
        .filter(|name| is_pravel(name) && !["pravel", "pravel-testing"].contains(name))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// Writes an entry of a list of a module for people.
fn entry_text(entry: &Value) -> String {
    match entry {
        Value::Object(fields) => {
            let field = |(key, value): (&String, &Value)| {
                format!("{key}: {}", value.as_str().unwrap_or_default())
            };
            let fields: Vec<String> = fields.iter().map(field).collect();
            format!("{{ {} }}", fields.join(", "))
        }
        other => other.as_str().unwrap_or_default().to_owned(),
    }
}

impl ModuleInfo {
    /// Creates a module without lists: an `impl Module for`.
    fn by_hand(name: String, place: Place) -> Self {
        Self {
            name,
            place,
            by_hand: true,
            is_global: false,
            lists: Vec::new(),
            classes: Vec::new(),
        }
    }

    /// Reads the lists of `#[module(key = [..], ..)]`. An empty one is left out.
    fn read(name: String, place: Place, attribute: &Attribute) -> Self {
        let mut module = Self {
            by_hand: false,
            ..Self::by_hand(name, place)
        };
        let Meta::List(list) = &attribute.meta else {
            return module;
        };
        let tokens: Vec<TokenTree> = list.tokens.clone().into_iter().collect();
        for part in entries(&tokens) {
            let [TokenTree::Ident(key), _, TokenTree::Group(group)] = part else {
                continue;
            };
            let key = key.to_string();
            let inside: Vec<TokenTree> = group.stream().into_iter().collect();
            let mut read = Vec::new();
            for entry in entries(&inside) {
                let fields = custom(entry);
                if key == "controllers" || key == "providers" {
                    let names = ["provide", "use_class"];
                    let named = fields
                        .iter()
                        .filter(|(key, _)| names.contains(&key.as_str()));
                    module.classes.extend(match fields.is_empty() {
                        true => entry_name(entry).into_iter().collect(),
                        false => named
                            .filter_map(|(_, value)| entry_name(value))
                            .collect::<Vec<_>>(),
                    });
                }
                read.push(match fields.is_empty() {
                    true => json!(tokens_text(entry)),
                    false => fields
                        .into_iter()
                        .map(|(key, value)| (key, json!(tokens_text(value))))
                        .collect::<Map<_, _>>()
                        .into(),
                });
            }
            if !read.is_empty() {
                module.lists.push((key, read));
            }
        }
        module
    }

    /// Returns the module as JSON.
    fn json(&self) -> Value {
        let mut fields = Map::new();
        fields.insert("name".to_owned(), json!(self.name));
        fields.insert("file".to_owned(), json!(self.place.file));
        fields.insert("line".to_owned(), json!(self.place.line));
        if self.by_hand {
            fields.insert("by_hand".to_owned(), json!(true));
        }
        if self.is_global {
            fields.insert("global".to_owned(), json!(true));
        }
        for (key, entries) in &self.lists {
            fields.insert(key.clone(), json!(entries));
        }
        Value::Object(fields)
    }
}

/// The keys of an entry in braces, in `providers` and `middleware`.
const ENTRY_KEYS: [&str; 9] = [
    "provide",
    "use_class",
    "use_value",
    "use_factory",
    "use_existing",
    "inject",
    "apply",
    "exclude",
    "for_routes",
];

/// Reads the fields of an entry `{ provide: .., use_class: .. }`. Returns none for an entry without braces.
fn custom(entry: &[TokenTree]) -> Vec<(String, Vec<TokenTree>)> {
    let [TokenTree::Group(group)] = entry else {
        return Vec::new();
    };
    if group.delimiter() != Delimiter::Brace {
        return Vec::new();
    }
    let inside: Vec<TokenTree> = group.stream().into_iter().collect();
    let mut fields: Vec<(String, Vec<TokenTree>)> = Vec::new();
    for part in entries(&inside) {
        match (part, fields.last_mut()) {
            ([TokenTree::Ident(key), TokenTree::Punct(colon), value @ ..], _)
                if colon.as_char() == ':' && ENTRY_KEYS.iter().any(|known| key == known) =>
            {
                fields.push((key.to_string(), value.to_vec()));
            }
            // A comma between the parameters of a factory.
            (_, Some((_, value))) => value.extend(part.iter().cloned()),
            _ => {}
        }
    }
    fields
}

impl ClassInfo {
    /// Returns its dependencies, traits and enhancers with their names in the result.
    fn lists(&self) -> impl Iterator<Item = (&'static str, &Vec<String>)> {
        [("needs", &self.needs), ("implements", &self.implements)]
            .into_iter()
            .chain(self.enhancers.iter().map(|(key, values)| (*key, values)))
    }

    /// Returns the class as JSON, with the modules that list it.
    fn json(&self, listed_in: &[&str]) -> Value {
        let mut value = json!({
            "name": self.name,
            "kind": self.kind,
            "file": self.place.file,
            "line": self.place.line,
            "listed_in": listed_in,
        });
        if let Some(fields) = value.as_object_mut() {
            for (key, values) in self.lists().filter(|(_, values)| !values.is_empty()) {
                fields.insert(key.to_owned(), json!(values));
            }
            if !self.routes.is_empty() {
                let routes: Vec<Value> = self.routes.iter().map(RouteInfo::json).collect();
                fields.insert("routes".to_owned(), json!(routes));
            }
        }
        value
    }
}

impl RouteInfo {
    /// Returns the route as JSON: `method` and `path` of HTTP, or `kind` and `pattern` of messages.
    fn json(&self) -> Value {
        let (method, path) = match self.is_http {
            true => ("method", "path"),
            false => ("kind", "pattern"),
        };
        let mut fields = Map::new();
        fields.insert(method.to_owned(), json!(self.method));
        fields.insert(path.to_owned(), json!(self.path));
        fields.insert("handler".to_owned(), json!(self.handler));
        fields.insert("line".to_owned(), json!(self.line));
        if !self.versions.is_empty() {
            fields.insert("versions".to_owned(), json!(self.versions));
        }
        for (key, values) in &self.enhancers {
            fields.insert((*key).to_owned(), json!(values));
        }
        Value::Object(fields)
    }

    /// Returns the route as a line for people.
    fn text(&self) -> String {
        let mut text = format!(
            "  {} {} -> {}, line {}",
            self.method, self.path, self.handler, self.line
        );
        if !self.versions.is_empty() {
            text.push_str(&format!("; versions: {}", self.versions.join(", ")));
        }
        for (key, values) in &self.enhancers {
            text.push_str(&format!("; {key}: {}", values.join(", ")));
        }
        text.push('\n');
        text
    }
}

/// Returns the class `name` of the module `scope`, which is added as an injectable at `place` when it is new. It is
/// always there.
fn class<'a>(
    classes: &'a mut Vec<ClassInfo>,
    scope: usize,
    name: &str,
    place: Place,
) -> Option<&'a mut ClassInfo> {
    let known = classes
        .iter()
        .position(|class| class.scope == scope && class.name == name);
    let at = known.unwrap_or(classes.len());
    if known.is_none() {
        classes.push(ClassInfo {
            name: name.to_owned(),
            scope,
            kind: "injectable",
            place,
            needs: Vec::new(),
            implements: Vec::new(),
            enhancers: Vec::new(),
            routes: Vec::new(),
        });
    }
    classes.get_mut(at)
}

/// Reads a block with `#[injectable]`, `#[controller]`, `#[gateway]` or `#[commands]` into its class.
fn read_block(classes: &mut Vec<ClassInfo>, scope: usize, block: &ItemImpl, place: Place) {
    let Some((kind, attribute)) = block
        .attrs
        .iter()
        .find_map(|attribute| Some((blocks::macro_of(attribute)?, attribute)))
    else {
        return;
    };
    let Some(name) = class_name(&block.self_ty) else {
        return;
    };
    let Some(class) = class(classes, scope, &name, place.clone()) else {
        return;
    };
    let needs = needs(block);
    if !needs.is_empty() {
        class.needs = needs;
    }
    if kind == "injectable" {
        return;
    }
    class.kind = kind;
    class.place = place;
    class.enhancers = enhancers(&block.attrs);
    let arguments = arguments(attribute);
    let prefix = arguments.iter().find(|one| !matches!(one, Expr::Assign(_)));
    let prefix = prefix.map(written).unwrap_or_default();
    let of_class = arguments.iter().find_map(|one| match one {
        Expr::Assign(assign) => Some(versions(&assign.right)),
        _ => None,
    });
    for item in &block.items {
        let ImplItem::Fn(function) = item else {
            continue;
        };
        let own = find(&function.attrs, "version").map(|attribute| {
            self::arguments(attribute)
                .iter()
                .flat_map(versions)
                .collect()
        });
        for attribute in &function.attrs {
            let Some((method, is_http, path)) = route(attribute, &prefix, kind) else {
                continue;
            };
            let versions = own.clone().or_else(|| of_class.clone());
            class.routes.push(RouteInfo {
                method,
                is_http,
                path,
                versions: versions.filter(|_| is_http).unwrap_or_default(),
                handler: function.sig.ident.to_string(),
                line: function.sig.ident.span().start().line,
                enhancers: enhancers(&function.attrs),
            });
        }
    }
}

/// Reads the attribute of a route or a handler: the method or kind, whether it is HTTP, and the whole path or pattern.
/// Returns `None` for another attribute.
fn route(attribute: &Attribute, prefix: &str, class: &str) -> Option<(&'static str, bool, String)> {
    let name = attribute.path().segments.last()?.ident.to_string();
    let first = arguments(attribute).first().map(written);
    let known = |list: &[(&str, &'static str)]| {
        list.iter()
            .find(|(attribute, _)| *attribute == name)
            .map(|(_, shown)| *shown)
    };
    if let Some(kind) = known(&MESSAGES) {
        let pattern = first.unwrap_or_default();
        // A command of a window has the name of its class in front.
        return Some(match kind == "command" && !prefix.is_empty() {
            true => (kind, false, format!("{prefix}.{pattern}")),
            false => (kind, false, pattern),
        });
    }
    if class != "controller" {
        return None;
    }
    let method = match name.as_str() {
        "route" => "ROUTE",
        _ => known(&METHODS)?,
    };
    let parts = [prefix, first.as_deref().unwrap_or_default()];
    let parts = parts.iter().map(|part| part.trim_matches('/'));
    let parts: Vec<&str> = parts.filter(|part| !part.is_empty()).collect();
    Some((method, true, format!("/{}", parts.join("/"))))
}

/// Finds the attribute whose last name is `name`.
fn find<'a>(attributes: &'a [Attribute], name: &str) -> Option<&'a Attribute> {
    attributes.iter().find(|attribute| {
        let last = attribute.path().segments.last();
        last.is_some_and(|last| last.ident == name)
    })
}

/// Reads the arguments of an attribute as expressions. Returns none when they are something else.
fn arguments(attribute: &Attribute) -> Vec<Expr> {
    let Meta::List(list) = &attribute.meta else {
        return Vec::new();
    };
    let parser = Punctuated::<Expr, Token![,]>::parse_terminated;
    let read = parser.parse2(list.tokens.clone());
    read.map(|list| list.into_iter().collect())
        .unwrap_or_default()
}

/// Returns the text of a string, or another expression as `<..>`: its value is not known without building.
fn written(expression: &Expr) -> String {
    match literal(expression) {
        Some(text) => text,
        None => format!("<{}>", text(expression.span())),
    }
}

/// Returns the value of a string literal.
fn literal(expression: &Expr) -> Option<String> {
    match expression {
        Expr::Lit(literal) => match &literal.lit {
            Lit::Str(text) => Some(text.value()),
            _ => None,
        },
        _ => None,
    }
}

/// Reads one version or a list of them.
fn versions(expression: &Expr) -> Vec<String> {
    match expression {
        Expr::Array(list) => list.elems.iter().flat_map(versions).collect(),
        other => vec![literal(other).unwrap_or_else(|| text(other.span()))],
    }
}

/// Reads the enhancers among attributes. One that is not there is left out.
fn enhancers(attributes: &[Attribute]) -> Vec<(&'static str, Vec<String>)> {
    let read = |(name, key): &(&'static str, &'static str)| {
        let Meta::List(list) = &find(attributes, name)?.meta else {
            return None;
        };
        let tokens: Vec<TokenTree> = list.tokens.clone().into_iter().collect();
        let listed = entries(&tokens);
        Some((*key, listed.into_iter().map(tokens_text).collect()))
    };
    ENHANCERS.iter().filter_map(read).collect()
}

/// Returns the name of the class of a block, without its path and type arguments.
fn class_name(class: &Type) -> Option<String> {
    match class {
        Type::Path(path) => path.path.segments.last().map(|last| last.ident.to_string()),
        _ => None,
    }
}

/// Reads what a class gets from the container: the parameters of `fn constructor(..);` or of `new`.
fn needs(block: &ItemImpl) -> Vec<String> {
    let of = |signature: &Signature| -> Vec<String> {
        let typed = signature.inputs.iter().filter_map(|input| match input {
            FnArg::Typed(one) => Some(dependency(&one.ty)),
            FnArg::Receiver(_) => None,
        });
        typed.collect()
    };
    let read = |item: &ImplItem| match item {
        ImplItem::Fn(function) if function.sig.ident == "new" => Some(of(&function.sig)),
        // Without a body it is not Rust, so `syn` leaves the tokens.
        ImplItem::Verbatim(tokens) => signature(tokens.clone())
            .filter(|found| found.ident == "constructor")
            .map(|found| of(&found)),
        _ => None,
    };
    block.items.iter().find_map(read).unwrap_or_default()
}

/// Reads a function without a body.
fn signature(tokens: TokenStream) -> Option<Signature> {
    let read = |input: ParseStream| {
        input.call(Attribute::parse_outer)?;
        input.parse::<Visibility>()?;
        let signature = input.parse::<Signature>()?;
        input.parse::<TokenStream>()?;
        Ok(signature)
    };
    read.parse2(tokens).ok()
}

/// Reads the dependencies of a struct with `#[injectable]`: its named fields of the type `Arc<..>`.
fn fields(fields: &Fields) -> Vec<String> {
    let Fields::Named(fields) = fields else {
        return Vec::new();
    };
    let shared = fields.named.iter().filter_map(|field| shared(&field.ty));
    shared.map(|inner| text(inner.span())).collect()
}

/// Returns a dependency as its type without `Arc`.
fn dependency(of: &Type) -> String {
    text(shared(of).unwrap_or(of).span())
}

/// Returns the type inside `Arc<..>`.
fn shared(of: &Type) -> Option<&Type> {
    let Type::Path(path) = of else {
        return None;
    };
    let last = path
        .path
        .segments
        .last()
        .filter(|last| last.ident == "Arc")?;
    match &last.arguments {
        PathArguments::AngleBracketed(arguments) => match arguments.args.first() {
            Some(GenericArgument::Type(inner)) => Some(inner),
            _ => None,
        },
        _ => None,
    }
}

/// Returns tokens as they are written, on one line.
fn tokens_text(tokens: impl AsRef<[TokenTree]>) -> String {
    let tokens = tokens.as_ref();
    let (Some(first), Some(last)) = (tokens.first(), tokens.last()) else {
        return String::new();
    };
    match first.span().join(last.span()) {
        Some(span) => text(span),
        None => one_line(&tokens.iter().cloned().collect::<TokenStream>().to_string()),
    }
}

/// Returns the source of a span, on one line.
fn text(span: Span) -> String {
    one_line(&span.source_text().unwrap_or_default())
}

/// Puts a text on one line and shortens a long one.
fn one_line(text: &str) -> String {
    let line = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match line.char_indices().nth(SHOWN) {
        Some((end, _)) => format!("{}..", line.get(..end).unwrap_or_default()),
        None => line,
    }
}
