//! What there is to cover, taken from the thing itself so that nothing can be forgotten: the routes
//! from the router, what their handlers read from the source, the tools and their arguments from
//! `tools/list`, the commands from clap.

use std::collections::BTreeMap;
use std::path::Path as File;

use axum::Router;
use serde_json::Value;
use syn::visit::{self, Visit};
use syn::{Expr, Fields, Item, Lit, Type, UseTree};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    Path,
    Query,
    Header,
    Json,
    Form,
    /// The whole body, as it is.
    Raw,
    /// An image, which makes the form a multipart one.
    Image,
    /// Of a tool.
    Argument,
    /// Of a command, `--name value`.
    Option,
    /// Of a command, by its place.
    Positional,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Shape {
    /// What it means is said by its name, in `meaning`. Everything else here speaks for itself.
    Text,
    Number,
    Flag,
    Choice(Vec<String>),
    List(Box<Shape>),
    Object(Vec<Param>),
    /// An enum with values inside, `{"before": "FM-3"}`.
    Variants(Vec<(String, Option<Shape>)>),
    /// An enum that a field tells apart, with what each takes: a form with several buttons.
    Actions(String, Vec<(String, Vec<Param>)>),
}

#[derive(Debug, Clone, PartialEq)]
pub struct Param {
    /// As it is sent, or with `form.` before it if the path has one of this name.
    pub name: String,
    pub place: Place,
    pub shape: Shape,
    pub required: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Surface {
    Http { method: String, path: String },
    Tool,
    Command,
}

/// One thing that somebody can ask for.
#[derive(Debug, Clone, PartialEq)]
pub struct Operation {
    /// `PATCH /api/v1/workspaces/{ws}`, `get_card`, `card show`, and the action if it has several:
    /// `update_claim release`. Each does something else, so each is asked apart.
    pub name: String,
    /// Without the action.
    pub base: String,
    pub surface: Surface,
    pub params: Vec<Param>,
}

impl Operation {
    pub fn reads(&self) -> bool {
        matches!(&self.surface, Surface::Http { method, .. } if method == "GET")
    }

    pub fn is_api(&self) -> bool {
        matches!(&self.surface, Surface::Http { path, .. } if path.starts_with("/api/"))
    }

    /// One for each of its actions, or of the types of thing that it can be about, or itself.
    fn by_action(self) -> Vec<Self> {
        let actions = self.params.iter().enumerate().find_map(|(at, param)| {
            let actions = match &param.shape {
                Shape::Actions(tag, actions) => (tag.clone(), actions.clone()),
                Shape::Choice(names)
                    if param.required
                        && ["action", "type", "what"].contains(&param.name.as_str()) =>
                {
                    let names = names.iter().map(|name| (name.clone(), Vec::new()));
                    (param.name.clone(), names.collect())
                }
                _ => return None,
            };
            Some((at, actions))
        });
        let Some((at, (tag, actions))) = actions else {
            return vec![self];
        };
        let one = |(action, fields): (String, Vec<Param>)| {
            let mut op = self.clone();
            op.name = format!("{} {action}", self.base);
            op.params[at].name = tag.clone();
            op.params[at].shape = Shape::Choice(vec![action]);
            op.params.extend(fields);
            for at in 1..op.params.len() {
                let (before, rest) = op.params.split_at_mut(at);
                let param = &mut rest[0];
                if before.iter().any(|other| other.name == param.name) {
                    param.name = format!("form.{}", param.name);
                }
            }
            op
        };
        actions.into_iter().map(one).collect()
    }

    pub fn takes(&self, name: &str) -> bool {
        self.params.iter().any(|param| param.name == name)
    }
}

// ---- Routes ----

/// The handlers that take headers, and the ones that they read. A `HeaderMap` does not say.
const HEADERS: &[(&str, &[&str])] = &[
    (
        "GET /api/v1/workspaces/{ws}/attachments/{id}/content",
        &["if-none-match", "if-range", "range"],
    ),
    (
        "GET /w/{ws}/files/{id}",
        &["if-none-match", "if-range", "range"],
    ),
    ("GET /w/{ws}/files/{id}/thumbnail", &["if-none-match"]),
    (
        "GET /w/{ws}/frames/{frame}/versions/{version}/document",
        &["sec-fetch-dest", "if-none-match"],
    ),
    // For the length.
    ("POST /api/v1/workspaces/{ws}/cards/{card}/attachments", &[]),
    ("POST /api/v1/workspaces/{ws}/pages/{page}/attachments", &[]),
    ("PUT /upload/{secret}/{name}", &[]),
    ("POST /upload/{secret}/{name}", &[]),
    (
        "GET /api/v1/workspaces/{ws}/events/stream",
        &["last-event-id"],
    ),
    ("GET /w/{ws}/events", &["last-event-id"]),
    // Whether canvas.js asks, which gets JSON.
    ("POST /w/{ws}/frames/{frame}/comments", &["accept"]),
    ("POST /w/{ws}/frames/{frame}/comments/at", &["accept"]),
    (
        "POST /w/{ws}/frames/{frame}/comments/{comment}",
        &["accept"],
    ),
    (
        "POST /w/{ws}/frames/{frame}/comments/{comment}/edit",
        &["accept"],
    ),
    (
        "POST /w/{ws}/frames/{frame}/comments/{comment}/state",
        &["accept"],
    ),
    // For the client's address.
    ("POST /login", &[]),
    ("POST /api/v1/codes/exchange", &[]),
    ("POST /admin/users/{name}", &[]),
    ("POST /admin/workspaces/{name}", &[]),
    ("POST /admin/agents/{ws}/{name}", &[]),
    // For the server's own.
    ("GET /w/{ws}/connect", &[]),
    ("POST /w/{ws}/connect", &[]),
    ("GET /w/{ws}/connect/{agent}/{token}", &[]),
];

/// The extractors that parse a body by hand: into which struct, and from what.
const PARSES: &[(&str, &[&str], Place)] =
    &[("Posted", &["web", "comments", "Unsent"], Place::Form)];

/// The handlers that take the whole request, and where it is covered.
const WHOLE: &[&str] = &[
    // By the tools.
    "POST /mcp",
];

/// Every route and method of the router, with what its handler reads.
pub fn routes(router: &Router) -> Vec<Operation> {
    let source = Source::read();
    let handlers = source.handlers();
    registered(router)
        .into_iter()
        .flat_map(|(method, path)| {
            let name = format!("{method} {path}");
            let handler = handlers.get(&name).unwrap_or_else(|| {
                panic!("{name} is in the router, but tests/isolation/inventory.rs does not find its `.route(…)` in src/")
            });
            let mut params: Vec<Param> = path
                .split('/')
                .filter_map(|part| part.strip_prefix('{')?.strip_suffix('}'))
                .map(|name| Param {
                    name: name.trim_start_matches('*').to_owned(),
                    place: Place::Path,
                    shape: Shape::Text,
                    required: true,
                })
                .collect();
            params.extend(source.reads(&name, handler));
            let surface = Surface::Http { method, path };
            let op = Operation {
                base: name.clone(),
                name,
                surface,
                params,
            };
            let mut ops = op.clone().by_action();
            if handler.function.is_some() && source.takes_images(handler) {
                // Another reader of the same form.
                let mut op = op;
                op.name += " with an image";
                op.params.push(Param {
                    name: "images".into(),
                    place: Place::Image,
                    shape: Shape::Choice(vec!["a.png".into()]),
                    required: true,
                });
                ops.push(op);
            }
            ops
        })
        .collect()
}

/// The methods and paths, as axum prints them: it has no other way to ask.
fn registered(router: &Router) -> Vec<(String, String)> {
    let text = format!("{router:?}");
    // Up to the routers of the fallbacks, which have no routes.
    let text = text.split("fallback_router").next().unwrap();
    let id = |text: &str| text.split(')').next().unwrap().to_owned();
    let (routes, paths) = text.split_once("paths: {").expect("the paths of a router");
    let methods: BTreeMap<String, Vec<String>> = routes
        .split("RouteId(")
        .skip(1)
        .map(|route| {
            let allow = route.split("allow_header: Bytes(b\"").nth(1);
            let allow = allow
                .expect("the methods of a route")
                .split('"')
                .next()
                .unwrap();
            let methods = allow.split(',').filter(|method| *method != "HEAD");
            (id(route), methods.map(str::to_owned).collect())
        })
        .collect();
    let mut found = Vec::new();
    for route in paths.split("RouteId(").skip(1) {
        let path = route.split('"').nth(1).expect("the path of a route");
        for method in &methods[&id(route)] {
            found.push((method.clone(), path.to_owned()));
        }
    }
    found.sort();
    assert!(
        found.contains(&("GET".into(), "/healthz".into())) && found.len() >= methods.len(),
        "axum prints its routers in another way now: {text}"
    );
    found
}

/// The files of src/, by module: `["api", "board"]`.
struct Source(BTreeMap<Vec<String>, syn::File>);

struct Handler {
    module: Vec<String>,
    /// None for a closure without arguments.
    function: Option<String>,
}

impl Source {
    fn read() -> Self {
        fn walk(dir: &File, module: &[String], into: &mut BTreeMap<Vec<String>, syn::File>) {
            for entry in std::fs::read_dir(dir).unwrap() {
                let path = entry.unwrap().path();
                let stem = path.file_stem().unwrap().to_str().unwrap().to_owned();
                let mut inner = module.to_vec();
                if !matches!(stem.as_str(), "mod" | "lib" | "main") {
                    inner.push(stem);
                }
                if path.is_dir() {
                    walk(&path, &inner, into);
                } else if path.extension().is_some_and(|kind| kind == "rs")
                    && path.file_name().unwrap() != "main.rs"
                {
                    let text = std::fs::read_to_string(&path).unwrap();
                    into.insert(inner, syn::parse_file(&text).unwrap());
                }
            }
        }
        let mut files = BTreeMap::new();
        let root = File::new(env!("CARGO_MANIFEST_DIR")).join("src");
        walk(&root, &[], &mut files);
        Self(files)
    }

    /// `METHOD /path` to the handler, from every `.route(…)`.
    fn handlers(&self) -> BTreeMap<String, Handler> {
        #[derive(Default)]
        struct Calls {
            routes: Vec<(String, Expr)>,
            nests: Vec<(String, Expr)>,
        }
        impl<'a> Visit<'a> for Calls {
            fn visit_expr_method_call(&mut self, call: &'a syn::ExprMethodCall) {
                let mut args = call.args.iter();
                if let (Some(Expr::Lit(path)), Some(what)) = (args.next(), args.next())
                    && let Lit::Str(path) = &path.lit
                {
                    let found = (path.value(), what.clone());
                    match call.method.to_string().as_str() {
                        "route" => self.routes.push(found),
                        "nest" => self.nests.push(found),
                        _ => {}
                    }
                }
                visit::visit_expr_method_call(self, call);
            }
        }
        let mut calls = Vec::new();
        for (module, file) in &self.0 {
            let mut found = Calls::default();
            found.visit_file(file);
            calls.push((module, found));
        }
        // `.nest("/api/v1", api::router())`: the prefix of what is in that module.
        let mut prefixes = BTreeMap::new();
        for (path, what) in calls.iter().flat_map(|(_, found)| &found.nests) {
            let Expr::Call(call) = what else {
                panic!("nest {path}: give it a module's router()")
            };
            prefixes.insert(path_of(&call.func)[0].clone(), path.clone());
        }
        let mut handlers = BTreeMap::new();
        for (module, found) in calls {
            let prefix = module.first().and_then(|first| prefixes.get(first));
            for (path, what) in found.routes {
                for (method, handler) in methods(&what) {
                    let name = format!("{method} {}{path}", prefix.map_or("", |path| path));
                    let handler = match handler {
                        Expr::Closure(closure) if closure.inputs.is_empty() => Handler {
                            module: module.clone(),
                            function: None,
                        },
                        Expr::Path(_) => {
                            let mut path = path_of(handler);
                            let function = path.pop();
                            let module = match path.is_empty() {
                                true => module.clone(),
                                false => self.absolute(module, &path),
                            };
                            Handler { module, function }
                        }
                        _ => panic!("{name}: make its handler a function"),
                    };
                    handlers.insert(name, handler);
                }
            }
        }
        handlers
    }

    /// Whether a handler takes a comment, whose form may bring images.
    fn takes_images(&self, handler: &Handler) -> bool {
        let function = self.function(handler);
        function.is_some_and(|function| {
            function.sig.inputs.iter().any(|input| match input {
                syn::FnArg::Typed(input) => generic(&input.ty).0 == "Posted",
                _ => false,
            })
        })
    }

    fn function(&self, handler: &Handler) -> Option<&syn::ItemFn> {
        let name = handler.function.as_ref()?;
        let items = &self.0.get(&handler.module)?.items;
        items.iter().find_map(|item| match item {
            Item::Fn(item) if item.sig.ident == name => Some(item),
            _ => None,
        })
    }

    /// What a handler takes from the request, besides its path.
    fn reads(&self, name: &str, handler: &Handler) -> Vec<Param> {
        if handler.function.is_none() {
            return Vec::new();
        }
        let module = &handler.module;
        let function = self.function(handler);
        let function =
            function.unwrap_or_else(|| panic!("{name}: its handler is not in {module:?}"));
        let mut params = Vec::new();
        for input in &function.sig.inputs {
            let syn::FnArg::Typed(input) = input else {
                panic!("{name}: a handler with self")
            };
            let (mut kind, mut inner) = generic(self.meant(module, &input.ty));
            // A handler that sees to the refusal itself reads the same.
            while matches!(kind.as_str(), "Result" | "Option") {
                (kind, inner) = generic(inner[0]);
            }
            let parses = PARSES.iter().find(|(name, ..)| *name == kind);
            if let Some((_, path, place)) = parses {
                let path: Vec<String> = path.iter().map(|part| (*part).to_owned()).collect();
                let Some((at, Item::Struct(found))) = self.find(&path) else {
                    panic!("{name}: no struct {path:?}, which PARSES names")
                };
                params.extend(self.fields(at, &found.fields, *place));
                continue;
            }
            // Each of the structs of a query, `Caller<(Filter, PageRequest)>`.
            if let ("Caller" | "Params", [Type::Tuple(structs)]) = (kind.as_str(), &inner[..]) {
                for one in &structs.elems {
                    let Shape::Object(fields) = self.shape(module, one, Place::Query) else {
                        panic!("{name}: reads a query without fields")
                    };
                    params.extend(fields);
                }
                continue;
            }
            let mut fields = |place| match self.shape(module, inner.first().unwrap(), place) {
                Shape::Object(fields) => params.extend(fields),
                shape @ Shape::Actions(..) => params.push(Param {
                    name: String::new(),
                    place,
                    shape,
                    required: true,
                }),
                // `Path<String>` and the like have no names.
                other => panic!("{name}: reads {other:?}, which has no fields"),
            };
            match (kind.as_str(), inner.len()) {
                ("Query", 1) => fields(Place::Query),
                ("Body" | "OptionalBody" | "Json", 1) => fields(Place::Json),
                ("CsrfForm" | "Form", 1) => fields(Place::Form),
                // Parsed by hand, into the structs that the handler names.
                ("Bytes" | "RawForm", 0) => {
                    let place = if kind == "Bytes" {
                        Place::Json
                    } else {
                        Place::Form
                    };
                    let found = self.mentioned(module, function, place);
                    assert!(
                        !found.is_empty(),
                        "{name}: parse its body into a struct of the same file that derives Deserialize"
                    );
                    params.extend(found);
                }
                ("Body", 0) => params.push(Param {
                    name: "content".into(),
                    place: Place::Raw,
                    shape: Shape::Text,
                    required: true,
                }),
                ("HeaderMap", 0) => {
                    let (_, headers) = HEADERS
                        .iter()
                        .find(|(handler, _)| *handler == name)
                        .unwrap_or_else(|| {
                            panic!("{name}: say which headers it reads, in HEADERS of tests/isolation/inventory.rs")
                        });
                    params.extend(headers.iter().map(|header| Param {
                        name: (*header).into(),
                        place: Place::Header,
                        shape: Shape::Text,
                        required: false,
                    }));
                }
                ("Request", 0) if WHOLE.contains(&name) => {}
                (
                    "State" | "Path" | "Caller" | "Cx" | "Superadmin" | "Session" | "Language"
                    | "CookieJar" | "Extensions" | "Method" | "Uri",
                    _,
                ) => {}
                _ => panic!(
                    "{name}: say in tests/isolation/inventory.rs what a handler that takes {kind} reads"
                ),
            }
        }
        params
    }

    /// What a `type` of this module stands for, or the type itself.
    fn meant<'a>(&'a self, module: &[String], ty: &'a Type) -> &'a Type {
        let (name, _) = generic(ty);
        let alias = self.0[module].items.iter().find_map(|item| match item {
            Item::Type(item) if item.ident == name => Some(&*item.ty),
            _ => None,
        });
        alias.unwrap_or(ty)
    }

    /// The fields of the structs of this file that a function's body names and that can be parsed.
    fn mentioned(&self, module: &[String], function: &syn::ItemFn, place: Place) -> Vec<Param> {
        #[derive(Default)]
        struct Names(Vec<String>);
        impl<'a> Visit<'a> for Names {
            fn visit_ident(&mut self, name: &'a syn::Ident) {
                self.0.push(name.to_string());
            }
        }
        let mut names = Names::default();
        names.visit_block(&function.block);
        let here = self.0[module].items.iter().filter_map(|item| match item {
            Item::Struct(item) if derives(&item.attrs, "Deserialize") => Some(item),
            _ => None,
        });
        here.filter(|item| names.0.contains(&item.ident.to_string()))
            .flat_map(|item| self.fields(module, &item.fields, place))
            .collect()
    }

    /// A path in a `use`, or in the code of a module, from the root of the crate.
    fn absolute(&self, module: &[String], path: &[String]) -> Vec<String> {
        let mut at: Vec<String> = module.to_vec();
        let mut rest = path;
        match path[0].as_str() {
            "crate" => {
                at.clear();
                rest = &path[1..];
            }
            "self" => rest = &path[1..],
            "super" => {
                while rest.first().is_some_and(|part| part == "super") {
                    at.pop();
                    rest = &rest[1..];
                }
            }
            first => {
                if let Some(imported) = self.imports(module).remove(first) {
                    at = imported;
                    rest = &path[1..];
                }
            }
        }
        at.extend(rest.iter().cloned());
        at
    }

    /// Each name that a module imports from this crate, and where from.
    fn imports(&self, module: &[String]) -> BTreeMap<String, Vec<String>> {
        fn flat(tree: &UseTree, path: Vec<String>, into: &mut BTreeMap<String, Vec<String>>) {
            let with = |name: &syn::Ident| [path.clone(), vec![name.to_string()]].concat();
            match tree {
                UseTree::Path(tree) => flat(&tree.tree, with(&tree.ident), into),
                UseTree::Group(group) => {
                    for tree in &group.items {
                        flat(tree, path.clone(), into);
                    }
                }
                UseTree::Name(name) if name.ident == "self" => {
                    into.insert(path.last().unwrap().clone(), path);
                }
                UseTree::Name(name) => {
                    into.insert(name.ident.to_string(), with(&name.ident));
                }
                UseTree::Rename(name) => {
                    into.insert(name.rename.to_string(), with(&name.ident));
                }
                UseTree::Glob(_) => {}
            }
        }
        let mut found = BTreeMap::new();
        for item in &self.0[module].items {
            if let Item::Use(item) = item {
                flat(&item.tree, Vec::new(), &mut found);
            }
        }
        found.retain(|_, path| matches!(path[0].as_str(), "crate" | "super" | "self"));
        for path in found.values_mut() {
            *path = self.absolute(module, path);
        }
        found
    }

    /// The struct or enum of that name in the module, or in one under it that it exports from.
    fn find(&self, path: &[String]) -> Option<(&Vec<String>, &Item)> {
        let (name, module) = path.split_last()?;
        let mut files: Vec<_> = self
            .0
            .iter()
            .filter(|(at, _)| at.starts_with(module))
            .collect();
        files.sort_by_key(|(at, _)| at.len());
        files.into_iter().find_map(|(at, file)| {
            let found = file.items.iter().find(|item| match item {
                Item::Struct(item) => item.ident == name,
                Item::Enum(item) => item.ident == name,
                _ => false,
            });
            found.map(|item| (at, item))
        })
    }

    fn shape(&self, module: &[String], ty: &Type, place: Place) -> Shape {
        let (name, inner) = generic(ty);
        match (name.as_str(), inner.as_slice()) {
            ("String", _) => return Shape::Text,
            ("bool", _) => return Shape::Flag,
            ("usize" | "i64" | "u64" | "i32" | "u32" | "u16" | "u8" | "f64", _) => {
                return Shape::Number;
            }
            ("Option" | "Box", [inner]) => return self.shape(module, inner, place),
            ("Vec", [inner]) => return Shape::List(Box::new(self.shape(module, inner, place))),
            // build.rs writes it, from texts/languages.toml.
            ("Language", _) => {
                let codes = feedme::Language::offered().map(|language| language.code().to_owned());
                return Shape::Choice(codes.collect());
            }
            _ => {}
        }
        let Type::Path(path) = ty else {
            panic!("a parameter of a type that has no name, in {module:?}")
        };
        let path: Vec<String> = path
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect();
        let here = [module, path.as_slice()].concat();
        let found = self
            .find(&self.absolute(module, &path))
            .or_else(|| self.find(&here));
        match found {
            Some((at, Item::Struct(item))) => Shape::Object(self.fields(at, &item.fields, place)),
            Some((at, Item::Enum(item))) if derives(&item.attrs, "Deserialize") => {
                let lower = serde(&item.attrs).contains("lowercase");
                let snake = serde(&item.attrs).contains("snake_case");
                let tag = tagged(&serde(&item.attrs));
                let named = |variant: &syn::Variant| {
                    let name = variant.ident.to_string();
                    match (renamed(&serde(&variant.attrs)), lower, snake) {
                        (Some(name), ..) => name,
                        (_, true, _) => name.to_lowercase(),
                        (_, _, true) => snake_case(&name),
                        _ => name,
                    }
                };
                if let Some(tag) = tag {
                    let action =
                        |variant| (named(variant), self.fields(at, &variant.fields, place));
                    return Shape::Actions(tag, item.variants.iter().map(action).collect());
                }
                let variants = item.variants.iter().map(|variant| {
                    let name = named(variant);
                    let inner = match &variant.fields {
                        Fields::Unit => None,
                        Fields::Unnamed(one) if one.unnamed.len() == 1 => {
                            Some(self.shape(at, &one.unnamed[0].ty, place))
                        }
                        _ => panic!("{name}: an enum that inventory.rs cannot read yet"),
                    };
                    (name, inner)
                });
                let variants: Vec<_> = variants.collect();
                if variants.iter().all(|(_, inner)| inner.is_none()) {
                    Shape::Choice(variants.into_iter().map(|(name, _)| name).collect())
                } else {
                    Shape::Variants(variants)
                }
            }
            // Parsed by hand from a text.
            Some(_) => Shape::Text,
            None => panic!("no type {} in {module:?}", path.join("::")),
        }
    }

    fn fields(&self, module: &[String], fields: &Fields, place: Place) -> Vec<Param> {
        let mut params = Vec::new();
        for field in fields {
            let (kind, _) = generic(&field.ty);
            let serde = serde(&field.attrs);
            let shape = self.shape(module, &field.ty, place);
            if serde.contains("flatten") {
                let Shape::Object(mut fields) = shape else {
                    panic!("{module:?}: flattens what has no fields")
                };
                if kind == "Option" {
                    fields.iter_mut().for_each(|field| field.required = false);
                }
                params.extend(fields);
                continue;
            }
            let name = || field.ident.as_ref().expect("a named field").to_string();
            params.push(Param {
                name: renamed(&serde).unwrap_or_else(name),
                place,
                shape,
                required: kind != "Option" && !serde.contains("default"),
            });
        }
        params
    }
}

fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_uppercase() && !out.is_empty() {
            out.push('_');
        }
        out.extend(c.to_lowercase());
    }
    out
}

/// What is inside `#[serde(…)]`, as text.
fn serde(attrs: &[syn::Attribute]) -> String {
    let lists = attrs
        .iter()
        .filter_map(|attr| attr.meta.require_list().ok());
    let lists = lists.filter(|list| list.path.is_ident("serde"));
    lists
        .map(|list| list.tokens.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// The name in a `rename = "…"`.
fn renamed(serde: &str) -> Option<String> {
    quoted(serde, "rename = \"")
}

/// The field in a `tag = "…"`.
fn tagged(serde: &str) -> Option<String> {
    quoted(serde, "tag = \"")
}

fn quoted(text: &str, after: &str) -> Option<String> {
    text.split(after)
        .nth(1)?
        .split('"')
        .next()
        .map(str::to_owned)
}

fn derives(attrs: &[syn::Attribute], name: &str) -> bool {
    let lists = attrs
        .iter()
        .filter_map(|attr| attr.meta.require_list().ok());
    lists
        .filter(|list| list.path.is_ident("derive"))
        .any(|list| {
            list.tokens
                .to_string()
                .split([',', ' '])
                .any(|one| one == name)
        })
}

/// `get(show).patch(edit)`, as methods and handlers.
fn methods(what: &Expr) -> Vec<(String, &Expr)> {
    const METHODS: [&str; 5] = ["get", "post", "put", "patch", "delete"];
    let (name, args, mut found) = match what {
        Expr::Call(call) => (path_of(&call.func).pop().unwrap(), &call.args, Vec::new()),
        Expr::MethodCall(call) => (call.method.to_string(), &call.args, methods(&call.receiver)),
        _ => return Vec::new(),
    };
    if METHODS.contains(&name.as_str()) {
        found.push((name.to_uppercase(), &args[0]));
    }
    found
}

fn path_of(expr: &Expr) -> Vec<String> {
    match expr {
        Expr::Path(path) => path
            .path
            .segments
            .iter()
            .map(|s| s.ident.to_string())
            .collect(),
        _ => panic!("not a path, in a router"),
    }
}

/// A type's name and what it is generic over.
fn generic(ty: &Type) -> (String, Vec<&Type>) {
    let Type::Path(path) = ty else {
        return (String::new(), Vec::new());
    };
    let last = path.path.segments.last().unwrap();
    let inner = match &last.arguments {
        syn::PathArguments::AngleBracketed(inner) => inner
            .args
            .iter()
            .filter_map(|arg| match arg {
                syn::GenericArgument::Type(ty) => Some(ty),
                _ => None,
            })
            .collect(),
        _ => Vec::new(),
    };
    (last.ident.to_string(), inner)
}

// ---- Tools ----

/// From the answer to `tools/list`.
pub fn tools(list: &Value) -> Vec<Operation> {
    let tools = list["result"]["tools"].as_array().expect("a list of tools");
    let operation = |tool: &Value| Operation {
        name: tool["name"].as_str().unwrap().to_owned(),
        base: tool["name"].as_str().unwrap().to_owned(),
        surface: Surface::Tool,
        params: arguments(&tool["inputSchema"]),
    };
    tools
        .iter()
        .map(operation)
        .flat_map(Operation::by_action)
        .collect()
}

fn arguments(schema: &Value) -> Vec<Param> {
    let required: Vec<&str> = schema["required"]
        .as_array()
        .map(|names| names.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    let Some(properties) = schema["properties"].as_object() else {
        return Vec::new();
    };
    let param = |(name, schema): (&String, &Value)| Param {
        name: name.clone(),
        place: Place::Argument,
        shape: argument(name, schema),
        required: required.contains(&name.as_str()),
    };
    properties.iter().map(param).collect()
}

fn argument(name: &str, schema: &Value) -> Shape {
    if let Some(values) = schema["enum"].as_array() {
        let text = |value: &Value| value.as_str().unwrap().to_owned();
        return Shape::Choice(values.iter().map(text).collect());
    }
    match schema["type"].as_str() {
        Some("string") => Shape::Text,
        Some("integer" | "number") => Shape::Number,
        Some("boolean") => Shape::Flag,
        Some("array") => Shape::List(Box::new(argument(name, &schema["items"]))),
        Some("object") => Shape::Object(arguments(schema)),
        _ => panic!("say in tests/isolation/inventory.rs how to read {name}: {schema}"),
    }
}

// ---- Commands ----

/// The commands that talk to no server; the bridge, which passes `/mcp` on as it is; and the one that
/// saves a token, after asking what `whoami` does or for the token of a code.
const LOCAL: &[&str] = &["admin", "serve", "completions", "help", "mcp", "login"];

pub fn commands() -> Vec<Operation> {
    fn walk(command: &clap::Command, path: &[&str], into: &mut Vec<Operation>) {
        let mut subcommands = command.get_subcommands().peekable();
        if subcommands.peek().is_none() {
            into.push(Operation {
                name: path.join(" "),
                base: path.join(" "),
                surface: Surface::Command,
                params: command.get_arguments().filter_map(option).collect(),
            });
        }
        for inner in subcommands {
            if inner.get_name() != "help" {
                walk(inner, &[path, &[inner.get_name()]].concat(), into);
            }
        }
    }
    let mut root = feedme::cli::command();
    root.build();
    let mut found = Vec::new();
    for command in root.get_subcommands() {
        if !LOCAL.contains(&command.get_name()) {
            walk(command, &[command.get_name()], &mut found);
        }
    }
    found.into_iter().flat_map(Operation::by_action).collect()
}

fn option(arg: &clap::Arg) -> Option<Param> {
    use clap::ArgAction::{Append, Help, HelpLong, HelpShort, SetTrue, Version};
    // Which server, and how to print: nothing that it is asked.
    // A command's own argument of the same name is another thing.
    let global =
        arg.is_global_set() && ["json", "url", "allow_http"].contains(&arg.get_id().as_str());
    if global || matches!(arg.get_action(), Help | HelpLong | HelpShort | Version) {
        return None;
    }
    let values = arg.get_possible_values();
    let shape = match arg.get_action() {
        SetTrue => Shape::Flag,
        _ if !values.is_empty() => Shape::Choice(
            values
                .iter()
                .map(|value| value.get_name().to_owned())
                .collect(),
        ),
        Append => Shape::List(Box::new(Shape::Text)),
        _ => Shape::Text,
    };
    Some(Param {
        name: arg.get_id().to_string(),
        place: if arg.is_positional() {
            Place::Positional
        } else {
            Place::Option
        },
        shape,
        required: arg.is_required_set(),
    })
}

#[test]
fn only_the_global_arguments_are_left_out() {
    let url = || clap::Arg::new("url").long("url");
    let mut root = clap::Command::new("feedme")
        .arg(url().global(true))
        .arg(clap::Arg::new("other").long("other").global(true))
        .subcommand(clap::Command::new("without"))
        .subcommand(clap::Command::new("with").arg(url()));
    root.build();
    let params = |name: &str| -> Vec<String> {
        let command = root.find_subcommand(name).unwrap();
        let params = command.get_arguments().filter_map(option);
        params.map(|param| param.name).collect()
    };
    assert_eq!(params("without"), ["other"]);
    let mut own = params("with");
    own.sort();
    assert_eq!(own, ["other", "url"]);
}
