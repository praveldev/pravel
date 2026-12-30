//! Edits of the user's Rust sources (rule CG3). Nothing here touches the file system.
//!
//! An edit inserts text at positions that `syn` found. The source is never printed from a syntax tree, so comments,
//! blank lines and formatting stay as the user wrote them. Every edit is parsed again before it is returned.

use proc_macro2::{Group, TokenTree};
use syn::{
    Expr, ImplItem, Item, MacroDelimiter, Stmt, Token, UseTree, parse::Parser,
    punctuated::Punctuated, spanned::Spanned,
};

use crate::cargo;

/// Adds `class` to the list `key` of the only `#[module]` in `source`, for example `controllers = [CatsController]`.
/// Returns `source` unchanged when it is listed. Without the key, `key = [class]` becomes the last argument.
///
/// Fails with the reason when the module cannot be edited safely: the reason reads after the name of the file.
pub fn add_to_module(source: &str, key: &str, class: &str) -> Result<String, String> {
    check_text(source)?;
    let file = parse(source)?;
    let (attribute, list) = locate(&file, key)?;
    let result = match list {
        Some(list) if lists(&list.tokens, class) => return Ok(source.to_owned()),
        Some(list) => insert_entry(source, &list, class)?,
        None => insert_entry(source, &attribute, &format!("{key} = [{class}]"))?,
    };
    let verified = parse(&result)
        .and_then(|file| locate(&file, key))
        .is_ok_and(|(_, list)| list.is_some_and(|list| lists(&list.tokens, class)));
    if !verified {
        return Err("could not be edited safely".to_owned());
    }
    Ok(result)
}

/// The first entry of the list `key` of the only `#[module]` in `source` that has the name `class` and is written in none
/// of the ways of `spellings`, for example `crate::shared::Store` or `Store<Item>` for `Store`: the new class would be
/// taken for listed, or listed beside another of its name. `None` when there is none, also for a file that
/// [`add_to_module`] does not edit, which says so itself.
pub fn entry_in_the_way(
    source: &str,
    key: &str,
    class: &str,
    spellings: &[String],
) -> Option<String> {
    check_text(source).ok()?;
    let (_, list) = locate(&parse(source).ok()?, key).ok()?;
    let tokens = list?.tokens;
    let entry = entries(&tokens).into_iter().find(|entry| {
        let written: String = entry.iter().map(ToString::to_string).collect();
        entry_name(entry).as_deref() == Some(class) && !spellings.contains(&written)
    })?;
    let range = start_of(entry.first()?)..end_of(entry.last()?);
    source.get(range).map(str::to_owned)
}

/// Whether the list `key` of the only `#[module]` in `source` names `class`, and only by `super::` or `crate::` paths.
/// Such an entry needs no `use`. A plain name and a `self::` path need one, because they name what is in scope.
pub fn listed_by_path(source: &str, key: &str, class: &str) -> bool {
    let list = check_text(source)
        .and_then(|()| parse(source))
        .and_then(|file| locate(&file, key));
    let Ok((_, Some(list))) = list else {
        return false;
    };
    let mut named = entries(&list.tokens)
        .into_iter()
        .filter(|entry| entry_name(entry).as_deref() == Some(class))
        .peekable();
    named.peek().is_some()
        && named.all(|entry| {
            let written: String = entry.iter().map(ToString::to_string).collect();
            written.starts_with("super::") || written.starts_with("crate::")
        })
}

/// How a top-level `mod name` of `source` is written when it does not stand for the file or folder of that name next to
/// it: "with a body", "with `#[path]`" or "with `#[cfg]`". `None` without such a `mod`, and for a text that does not
/// parse.
pub fn unusual_mod(source: &str, name: &str) -> Option<&'static str> {
    let file = syn::parse_file(source).ok()?;
    file.items.iter().find_map(|item| {
        let Item::Mod(item) = item else { return None };
        if item.ident != name {
            return None;
        }
        if item.content.is_some() {
            return Some("with a body");
        }
        item.attrs.iter().find_map(|attr| {
            let has_path = || {
                matches!(&attr.meta, syn::Meta::List(list) if list.tokens.clone().into_iter()
                    .any(|token| matches!(token, TokenTree::Ident(ident) if ident == "path")))
            };
            if attr.path().is_ident("path") || (attr.path().is_ident("cfg_attr") && has_path()) {
                Some("with `#[path]`")
            } else {
                attr.path().is_ident("cfg").then_some("with `#[cfg]`")
            }
        })
    })
}

/// Adds a top-level `use` or `mod` line unless it is there already, in the place `rustfmt` keeps it in: sorted among
/// the neighbouring lines of the same kind. `use` lines are never merged. Fails when `source` does not parse or `line`
/// is neither a `use` nor a `mod` declaration.
pub fn add_item(source: &str, line: &str) -> Result<String, String> {
    check_text(source)?;
    let file = parse(source)?;
    let new_item: Item =
        syn::parse_str(line).map_err(|error| format!("`{line}` is not a Rust item: {error}"))?;
    if item_present(&file, &new_item) {
        return Ok(source.to_owned());
    }
    let new = describe(&new_item)
        .ok_or_else(|| format!("`{line}` is neither a `use` nor a `mod` line"))?;
    let eol = line_ending(source);
    let runs = runs_of(&file, source, &new_item);
    let (position, text) = place(&file, source, &runs, &new, line, eol);
    let result = splice(source, vec![(position, text)])?;
    let verified = parse(&result).is_ok_and(|file| item_present(&file, &new_item));
    if !verified {
        return Err("could not be edited safely".to_owned());
    }
    Ok(result)
}

/// Whether the top level of `source` declares `name` itself (rule CG6): an item of that name, or a class written as an
/// `impl` block with a macro attribute (`#[controller("")] impl Name {}`), which declares the struct. A name that is
/// only imported does not count. A text that does not parse declares nothing, because the edit that follows fails
/// on it and says so.
pub fn declares(source: &str, name: &str) -> bool {
    let Ok(file) = syn::parse_str::<syn::File>(source) else {
        return false;
    };
    file.items.iter().any(|item| {
        let ident = match item {
            Item::Struct(item) => Some(&item.ident),
            Item::Enum(item) => Some(&item.ident),
            Item::Union(item) => Some(&item.ident),
            Item::Trait(item) => Some(&item.ident),
            Item::Type(item) => Some(&item.ident),
            Item::Fn(item) => Some(&item.sig.ident),
            Item::Const(item) => Some(&item.ident),
            Item::Static(item) => Some(&item.ident),
            Item::Mod(item) => Some(&item.ident),
            Item::Impl(item) if !item.attrs.is_empty() => match &*item.self_ty {
                syn::Type::Path(path) => path.path.get_ident(),
                _ => None,
            },
            _ => None,
        };
        ident.is_some_and(|ident| ident == name)
    })
}

/// Whether the top level of `source` declares a type or a trait named `name`, or a crate under that name: items that a
/// `mod name` would clash with. Functions, constants and statics do not. A text that does not parse declares nothing.
pub fn declares_type(source: &str, name: &str) -> bool {
    let Ok(file) = syn::parse_file(source) else {
        return false;
    };
    file.items.iter().any(|item| {
        let ident = match item {
            Item::Struct(item) => Some(&item.ident),
            Item::Enum(item) => Some(&item.ident),
            Item::Union(item) => Some(&item.ident),
            Item::Trait(item) => Some(&item.ident),
            Item::TraitAlias(item) => Some(&item.ident),
            Item::Type(item) => Some(&item.ident),
            Item::ExternCrate(item) => Some(item.rename.as_ref().map_or(&item.ident, |new| &new.1)),
            _ => None,
        };
        ident.is_some_and(|ident| ident == name)
    })
}

/// Whether a top-level `use` of `source` brings in `name` from another path than `path`, as in `use crate::old::Name;`
/// or `use old::Other as Name;` when `path` is `crate::cats::Name` (rule CG6). The same path is no clash, so that the
/// line that a command adds can be there already. A text that does not parse imports nothing.
pub fn imports_elsewhere(source: &str, name: &str, path: &str) -> bool {
    let Ok(file) = syn::parse_file(source) else {
        return false;
    };
    let mut found = Vec::new();
    for item in &file.items {
        if let Item::Use(item) = item {
            leaves(&item.tree, &[], &mut found);
        }
    }
    found
        .iter()
        .any(|leaf| leaf.binding.as_deref() == Some(name) && leaf.path.join("::") != path)
}

/// Adds `entry` at the end of the `vec![..]` that `fn migrations()` of the only `impl MigratorTrait` in `source`
/// returns. Fails with the reason when the function has another body: the reason reads after the name of the file.
///
/// A list on one line that grows beyond the width at which `rustfmt` keeps a list together gets a line for each entry.
pub fn add_migration(source: &str, entry: &str) -> Result<String, String> {
    check_text(source)?;
    let list = migrations(&parse(source)?)?;
    let is_one_line = source
        .get(list.open_end..list.close_start)
        .is_some_and(|inside| !inside.contains(['\n', '/']));
    let mut written: Vec<&str> = entries(&list.tokens)
        .into_iter()
        .filter_map(|tokens| source.get(start_of(tokens.first()?)..end_of(tokens.last()?)))
        .collect();
    written.push(entry);
    // 60 is the `array_width` of `rustfmt`.
    let result = if is_one_line && written.join(", ").chars().count() > 60 {
        let eol = line_ending(source);
        let indent = indentation(source, list.open_end);
        let lines: String = written
            .iter()
            .map(|one| format!("{eol}{indent}    {one},"))
            .collect();
        let (Some(before), Some(after)) =
            (source.get(..list.open_end), source.get(list.close_start..))
        else {
            return Err("could not be edited safely".to_owned());
        };
        format!("{before}{lines}{eol}{indent}{after}")
    } else {
        insert_entry(source, &list, entry)?
    };
    let count = |list: Delimited| entries(&list.tokens).len();
    if parse(&result).and_then(|file| migrations(&file)).map(count) != Ok(written.len()) {
        return Err("could not be edited safely".to_owned());
    }
    Ok(result)
}

/// Adds `call`, such as `.migrations::<crate::migrations::Migrator>()`, behind the only `OrmOptions::new(..)` in the
/// `impl ModuleOptions for` `marker`. Fails with the reason when there is none or more than one. The chain is broken
/// where `rustfmt` would break it.
pub fn add_orm_option(source: &str, marker: &str, call: &str) -> Result<String, String> {
    let blocks = options_blocks(source, marker)?;
    let stream: proc_macro2::TokenStream = source
        .parse()
        .map_err(|_| "does not parse as Rust".to_owned())?;
    let mut found = Vec::new();
    options_calls(stream, &mut found);
    found.retain(|(start, _)| blocks.iter().any(|block| block.contains(start)));
    let [(start, end)] = found.as_slice() else {
        let many = if found.is_empty() {
            "no"
        } else {
            "more than one"
        };
        return Err(format!(
            "has {many} `OrmOptions::new(..)` in the `impl ModuleOptions for {marker}`"
        ));
    };
    let (Some(written), Some(rest)) = (source.get(*start..*end), source.get(*end..)) else {
        return Err("could not be edited safely".to_owned());
    };
    let space = rest
        .get(..rest.len() - rest.trim_start().len())
        .unwrap_or_default();
    let has_more = rest.trim_start().starts_with('.');
    let tail = rest.split(['\r', '\n']).next().unwrap_or_default();
    let line = *start - line_start(source, *start) + written.len() + call.len() + tail.len();
    let text = if has_more && space.contains('\n') {
        // The chain has a line for each call already.
        format!("{space}{call}")
    } else if line > 100 || has_more && written.len() + call.len() > 60 {
        // 100 is the `max_width` of `rustfmt`, and 60 its `chain_width` for a chain of several calls.
        let eol = line_ending(source);
        format!("{eol}{}    {call}", indentation(source, *start))
    } else {
        call.to_owned()
    };
    let result = splice(source, vec![(*end, text)])?;
    if parse(&result).is_err() {
        return Err("could not be edited safely".to_owned());
    }
    Ok(result)
}

/// Returns the byte ranges of every `impl ModuleOptions for` `marker`. Fails when there is none.
fn options_blocks(source: &str, marker: &str) -> Result<Vec<std::ops::Range<usize>>, String> {
    check_text(source)?;
    let file = parse(source)?;
    let blocks: Vec<_> = file
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Impl(block) => {
                let (_, path, _) = block.trait_.as_ref()?;
                let is_of = matches!(&*block.self_ty, syn::Type::Path(of)
                    if of.path.segments.last().is_some_and(|last| last.ident == marker));
                (is_of && path_ends_with(path, "ModuleOptions")).then(|| block.span().byte_range())
            }
            _ => None,
        })
        .collect();
    if blocks.is_empty() {
        return Err(format!("has no `impl ModuleOptions for {marker}`"));
    }
    Ok(blocks)
}

/// Lists the entity of `path` for the database `marker`: `.register(path)` at the end of the chain in the only
/// `.entities(|x| ..)` or `.synchronize(|x| ..)` of its `impl ModuleOptions for`, or the call `.entities(..)` when it
/// has neither (rule CO24). Fails when the body of the closure is not a chain of calls. A file that was formatted stays
/// so.
pub fn add_entity(source: &str, marker: &str, path: &str) -> Result<String, String> {
    if source.contains("\r\n") {
        // `rustfmt` answers with the line ends of its own choice, so both are compared with `\n`.
        let plain = source.replace("\r\n", "\n");
        let edited = add_entity(&plain, marker, path)?;
        return Ok(match edited == plain {
            true => source.to_owned(),
            false => edited.replace('\n', "\r\n"),
        });
    }
    let blocks = options_blocks(source, marker)?;
    let stream: proc_macro2::TokenStream = source
        .parse()
        .map_err(|_| "does not parse as Rust".to_owned())?;
    let mut found = Vec::new();
    entity_lists(stream, &mut found);
    found.retain(|list| {
        let start = list.span().byte_range().start;
        blocks.iter().any(|block| block.contains(&start))
    });
    let result = match found.as_slice() {
        [] => {
            let call = format!(".entities(|list| list.register({path}))");
            add_orm_option(source, marker, &call)?
        }
        [list] => {
            let other = || "lists its entities with more than a chain of calls".to_owned();
            // The closure can have a comma after it.
            let arguments = Punctuated::<Expr, Token![,]>::parse_terminated
                .parse2(list.stream())
                .map_err(|_| other())?;
            let (Some(Expr::Closure(closure)), 1) = (arguments.first(), arguments.len()) else {
                return Err(other());
            };
            // `rustfmt` puts a chain that is too long for one line into a block.
            let chain = match &*closure.body {
                Expr::Block(block) if block.label.is_none() && block.attrs.is_empty() => {
                    match block.block.stmts.as_slice() {
                        [Stmt::Expr(only, None)] => only,
                        _ => return Err(other()),
                    }
                }
                body => body,
            };
            let mut body = chain;
            while let Expr::MethodCall(call) = body {
                body = &call.receiver;
            }
            let is_chain = matches!((body, closure.inputs.first()), (Expr::Path(of), Some(syn::Pat::Ident(input)))
                if of.path.is_ident(&input.ident));
            if !is_chain || closure.inputs.len() != 1 {
                return Err(other());
            }
            let range = chain.span().byte_range();
            let registered = format!("register({path})");
            if source
                .get(range.clone())
                .is_some_and(|body| body.contains(&registered))
            {
                return Ok(source.to_owned());
            }
            splice(source, vec![(range.end, format!(".register({path})"))])?
        }
        _ => return Err("lists its entities more than once".to_owned()),
    };
    if parse(&result).is_err() {
        return Err("could not be edited safely".to_owned());
    }
    let is_formatted = cargo::rustfmt(source).is_some_and(|formatted| formatted == source);
    Ok(match is_formatted {
        true => cargo::rustfmt(&result).unwrap_or(result),
        false => result,
    })
}

/// Collects the parentheses of every `.entities(..)` and `.synchronize(..)` with something inside, however deep.
fn entity_lists(stream: proc_macro2::TokenStream, found: &mut Vec<Group>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => entity_lists(group.stream(), found),
            TokenTree::Punct(dot) if dot.as_char() == '.' => {
                if let (Some(TokenTree::Ident(word)), Some(TokenTree::Group(group))) =
                    (tokens.get(at + 1), tokens.get(at + 2))
                    && (word == "entities" || word == "synchronize")
                    && !group.stream().is_empty()
                {
                    found.push(group.clone());
                }
            }
            _ => {}
        }
    }
}

/// Collects the byte ranges of every `OrmOptions::new(..)` among the tokens, however deep.
fn options_calls(stream: proc_macro2::TokenStream, found: &mut Vec<(usize, usize)>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (at, token) in tokens.iter().enumerate() {
        match token {
            TokenTree::Group(group) => options_calls(group.stream(), found),
            TokenTree::Ident(word) if word == "OrmOptions" => {
                let colon = |token: Option<&TokenTree>| matches!(token, Some(TokenTree::Punct(p)) if p.as_char() == ':');
                if colon(tokens.get(at + 1))
                    && colon(tokens.get(at + 2))
                    && matches!(tokens.get(at + 3), Some(TokenTree::Ident(new)) if new == "new")
                    && let Some(TokenTree::Group(arguments)) = tokens.get(at + 4)
                {
                    found.push((start_of(token), arguments.span().byte_range().end));
                }
            }
            _ => {}
        }
    }
}

/// Finds the inside of the `vec![..]` that is the whole body of `fn migrations()` of the only `impl MigratorTrait`.
fn migrations(file: &syn::File) -> Result<Delimited, String> {
    let mut found = file.items.iter().filter_map(|item| match item {
        Item::Impl(block) => {
            let (_, path, _) = block.trait_.as_ref()?;
            path_ends_with(path, "MigratorTrait").then_some(block)
        }
        _ => None,
    });
    let (Some(block), None) = (found.next(), found.next()) else {
        return Err("has no single `impl MigratorTrait`".to_owned());
    };
    let body = block.items.iter().find_map(|item| match item {
        ImplItem::Fn(function) if function.sig.ident == "migrations" => Some(&function.block),
        _ => None,
    });
    let list = match body.map(|body| body.stmts.as_slice()) {
        Some([Stmt::Macro(only)]) if only.semi_token.is_none() => Some(&only.mac),
        Some([Stmt::Expr(Expr::Macro(only), None)]) => Some(&only.mac),
        _ => None,
    };
    let other = || "has a `fn migrations()` that is more than a `vec![..]`".to_owned();
    let list = list
        .filter(|list| list.path.is_ident("vec"))
        .ok_or_else(other)?;
    let span = match &list.delimiter {
        MacroDelimiter::Paren(delimiter) => delimiter.span,
        MacroDelimiter::Brace(delimiter) => delimiter.span,
        MacroDelimiter::Bracket(delimiter) => delimiter.span,
    };
    let tokens: Vec<TokenTree> = list.tokens.clone().into_iter().collect();
    // `vec![one; count]` is no list.
    let is_repeat = |token: &TokenTree| matches!(token, TokenTree::Punct(p) if p.as_char() == ';');
    if tokens.iter().any(is_repeat) {
        return Err(other());
    }
    Ok(Delimited {
        open_end: span.open().byte_range().end,
        close_start: span.close().byte_range().start,
        tokens,
    })
}

/// Refuses text that this module does not edit: a byte order mark or a `#!` line at the start.
fn check_text(source: &str) -> Result<(), String> {
    if source.starts_with('\u{feff}') {
        return Err("starts with a byte order mark".to_owned());
    }
    let is_shebang = source.starts_with("#!")
        && !source
            .get(2..)
            .is_some_and(|rest| rest.trim_start().starts_with('['));
    if is_shebang {
        return Err("starts with a `#!` line".to_owned());
    }
    Ok(())
}

/// Parses a Rust file. Fails with the position and message of the first syntax error.
fn parse(source: &str) -> Result<syn::File, String> {
    syn::parse_file(source).map_err(|error| {
        let start = error.span().start();
        format!(
            "does not parse as Rust (line {}, column {}: {error})",
            start.line,
            start.column + 1
        )
    })
}

/// The line ending of a file: `\r\n` when the first line ends so, else `\n`.
fn line_ending(source: &str) -> &'static str {
    match source.find('\n') {
        Some(index)
            if source
                .get(..index)
                .is_some_and(|before| before.ends_with('\r')) =>
        {
            "\r\n"
        }
        _ => "\n",
    }
}

/// The inside of a pair of delimiters: byte positions just after the opening and at the closing one, and the tokens.
struct Delimited {
    /// Byte position just after the opening delimiter.
    open_end: usize,
    /// Byte position of the closing delimiter.
    close_start: usize,
    /// The tokens between them.
    tokens: Vec<TokenTree>,
}

impl Delimited {
    /// Describes the inside of `group`.
    fn of(group: &Group) -> Self {
        Self {
            open_end: group.span_open().byte_range().end,
            close_start: group.span_close().byte_range().start,
            tokens: group.stream().into_iter().collect(),
        }
    }
}

/// Finds the only `#[module(..)]` struct and returns the inside of its attribute and, when present, of the bracket
/// list `key = [..]` in it. Fails when the file has no single such struct or the attribute cannot be edited.
fn locate(file: &syn::File, key: &str) -> Result<(Delimited, Option<Delimited>), String> {
    let mut found = Vec::new();
    for item in &file.items {
        match item {
            Item::Struct(item) => {
                found.extend(
                    item.attrs
                        .iter()
                        .filter(|attr| path_ends_with(attr.path(), "module")),
                );
            }
            Item::Impl(item) => {
                let is_module = item
                    .trait_
                    .as_ref()
                    .is_some_and(|(_, path, _)| path_ends_with(path, "Module"));
                if is_module {
                    return Err("contains a hand-written `impl Module`".to_owned());
                }
            }
            _ => {}
        }
    }
    let (Some(attribute), None) = (found.first(), found.get(1)) else {
        return Err("has no single `#[module(..)]` struct".to_owned());
    };
    let syn::Meta::List(list) = &attribute.meta else {
        return Err("has `#[module]` without parentheses".to_owned());
    };
    let span = list.delimiter.span();
    let inside = Delimited {
        open_end: span.open().byte_range().end,
        close_start: span.close().byte_range().start,
        tokens: list.tokens.clone().into_iter().collect(),
    };
    let list = find_list(&inside.tokens, key)?;
    Ok((inside, list))
}

/// Whether the last segment of `path` is `name`.
fn path_ends_with(path: &syn::Path, name: &str) -> bool {
    path.segments
        .last()
        .is_some_and(|segment| segment.ident == name)
}

/// Finds `key = [..]` among the arguments. Fails when `key` is there with a value that is not a bracket list.
fn find_list(tokens: &[TokenTree], key: &str) -> Result<Option<Delimited>, String> {
    for (index, token) in tokens.iter().enumerate() {
        let TokenTree::Ident(ident) = token else {
            continue;
        };
        let is_assignment =
            matches!(tokens.get(index + 1), Some(TokenTree::Punct(p)) if p.as_char() == '=');
        if *ident != key || !is_assignment {
            continue;
        }
        return match tokens.get(index + 2) {
            Some(TokenTree::Group(group))
                if group.delimiter() == proc_macro2::Delimiter::Bracket =>
            {
                Ok(Some(Delimited::of(group)))
            }
            _ => Err(format!(
                "has `{key}` with a value that is not a list in brackets"
            )),
        };
    }
    Ok(None)
}

/// Whether the entries of a list contain `class`, compared by the last name of the path before any generics.
fn lists(tokens: &[TokenTree], class: &str) -> bool {
    entries(tokens)
        .into_iter()
        .any(|entry| entry_name(entry).as_deref() == Some(class))
}

/// Splits a list at its commas, except those between `<` and `>`, which separate generic arguments.
pub fn entries(tokens: &[TokenTree]) -> Vec<&[TokenTree]> {
    let mut depth = 0_usize;
    let mut arrow = false;
    tokens
        .split(|token| {
            if let TokenTree::Punct(punct) = token {
                match punct.as_char() {
                    '<' => depth += 1,
                    // The `>` of `->` closes nothing.
                    '>' if !arrow => depth = depth.saturating_sub(1),
                    _ => {}
                }
                arrow = punct.as_char() == '-';
            } else {
                arrow = false;
            }
            depth == 0 && is_comma(token)
        })
        .filter(|entry| !entry.is_empty())
        .collect()
}

/// Whether a token is a comma.
fn is_comma(token: &TokenTree) -> bool {
    matches!(token, TokenTree::Punct(p) if p.as_char() == ',')
}

/// The last name of an entry such as `crate::cats::CatsService` or `ClientProxy<Math>`. `None` for a `{ .. }` entry.
pub fn entry_name(entry: &[TokenTree]) -> Option<String> {
    let mut name = None;
    for token in entry {
        match token {
            TokenTree::Ident(ident) => name = Some(ident.to_string()),
            TokenTree::Punct(p) if p.as_char() == '<' => break,
            TokenTree::Group(_) => break,
            _ => {}
        }
    }
    name
}

/// Byte position where a token starts.
fn start_of(token: &TokenTree) -> usize {
    match token {
        TokenTree::Group(group) => group.span_open().byte_range().start,
        other => other.span().byte_range().start,
    }
}

/// Byte position just after a token.
fn end_of(token: &TokenTree) -> usize {
    match token {
        TokenTree::Group(group) => group.span_close().byte_range().end,
        other => other.span().byte_range().end,
    }
}

/// Byte position of the start of the line that contains `position`.
fn line_start(source: &str, position: usize) -> usize {
    source
        .get(..position)
        .and_then(|before| before.rfind('\n'))
        .map_or(0, |index| index + 1)
}

/// The spaces and tabs at the start of the line that contains `position`.
fn indentation(source: &str, position: usize) -> &str {
    let rest = source.get(line_start(source, position)..).unwrap_or("");
    let length = rest.len() - rest.trim_start_matches([' ', '\t']).len();
    rest.get(..length).unwrap_or("")
}

/// Inserts `text` into the delimited list `inside`, after its last entry (rule CG3, steps 3 and 4).
///
/// On one line the entry follows after a comma. When the closing delimiter has a line of its own, the entry gets a
/// line of its own, indented like the entry before it, and a trailing comma only where the list had one.
fn insert_entry(source: &str, inside: &Delimited, text: &str) -> Result<String, String> {
    let eol = line_ending(source);
    let close_line = line_start(source, inside.close_start);
    let own_line = close_line >= inside.open_end
        && source
            .get(close_line..inside.close_start)
            .is_some_and(|before| before.trim().is_empty());
    let (trailing_comma, last_entry_token) = match inside.tokens.split_last() {
        Some((last, rest)) if is_comma(last) => (Some(last), rest.last()),
        Some((last, _)) => (None, Some(last)),
        None => (None, None),
    };
    let edits = match (last_entry_token, own_line) {
        (None, true) => {
            let indent = format!("{}    ", indentation(source, inside.close_start));
            vec![(close_line, format!("{indent}{text},{eol}"))]
        }
        (None, false) => vec![(inside.open_end, text.to_owned())],
        (Some(last), true) => {
            let indent = indentation(source, start_of(last));
            let comma = if trailing_comma.is_some() { "," } else { "" };
            let mut edits = vec![(close_line, format!("{indent}{text}{comma}{eol}"))];
            if trailing_comma.is_none() {
                edits.push((end_of(last), ",".to_owned()));
            }
            edits
        }
        (Some(last), false) => match trailing_comma {
            Some(comma) => vec![(end_of(comma), format!(" {text},"))],
            None => vec![(end_of(last), format!(", {text}"))],
        },
    };
    splice(source, edits)
}

/// Inserts every `(position, text)` into `source`. The positions refer to `source`, in any order.
fn splice(source: &str, mut edits: Vec<(usize, String)>) -> Result<String, String> {
    edits.sort_by_key(|edit| std::cmp::Reverse(edit.0));
    let mut result = source.to_owned();
    for (position, text) in edits {
        if !result.is_char_boundary(position) {
            return Err("could not be edited safely".to_owned());
        }
        result.insert_str(position, &text);
    }
    Ok(result)
}

/// One name that a `use` tree brings in.
struct Leaf {
    /// The full path, `*` last for a glob.
    path: Vec<String>,
    /// The name the path is known by, if any.
    binding: Option<String>,
}

/// Collects the names that a `use` tree brings in.
fn leaves(tree: &UseTree, prefix: &[String], out: &mut Vec<Leaf>) {
    let extend = |ident: String| {
        let mut path = prefix.to_vec();
        path.push(ident);
        path
    };
    match tree {
        UseTree::Path(path) => leaves(&path.tree, &extend(path.ident.to_string()), out),
        UseTree::Name(name) if name.ident == "self" => out.push(Leaf {
            path: prefix.to_vec(),
            binding: prefix.last().cloned(),
        }),
        UseTree::Name(name) => out.push(Leaf {
            path: extend(name.ident.to_string()),
            binding: Some(name.ident.to_string()),
        }),
        UseTree::Rename(rename) => out.push(Leaf {
            path: extend(rename.ident.to_string()),
            binding: (rename.rename != "_").then(|| rename.rename.to_string()),
        }),
        UseTree::Glob(_) => out.push(Leaf {
            path: extend("*".to_owned()),
            binding: None,
        }),
        UseTree::Group(group) => {
            for item in &group.items {
                leaves(item, prefix, out);
            }
        }
    }
}

/// Whether the top level of `file` has the `use` or `mod` line `new` already. A `use` counts as present when its
/// path is imported, or when another path is imported under the same name.
fn item_present(file: &syn::File, new: &Item) -> bool {
    match new {
        Item::Use(new) => {
            let mut wanted = Vec::new();
            leaves(&new.tree, &[], &mut wanted);
            let mut existing = Vec::new();
            for item in &file.items {
                if let Item::Use(item) = item {
                    leaves(&item.tree, &[], &mut existing);
                }
            }
            wanted.iter().all(|want| {
                existing.iter().any(|have| {
                    have.path == want.path
                        || (want.binding.is_some() && have.binding == want.binding)
                })
            })
        }
        Item::Mod(new) => file
            .items
            .iter()
            .any(|item| matches!(item, Item::Mod(item) if item.ident == new.ident)),
        _ => false,
    }
}

/// An item of the kind being added, with where it is and how `rustfmt` sorts it.
struct Placed {
    /// Byte position where the item starts.
    start: usize,
    /// Byte position just after the item.
    end: usize,
    /// Whether it is a path of this crate (`crate`, `self`, `super`) as opposed to another crate.
    local: bool,
    /// The sort key: the rank of the first segment, then the path.
    key: (u8, String),
}

/// Describes a `use` or `mod` item; `None` for any other item and for a `mod` with a body.
fn describe(item: &Item) -> Option<Placed> {
    let range = item.span().byte_range();
    match item {
        Item::Use(item) => {
            let mut segments = Vec::new();
            sort_segments(&item.tree, &mut segments);
            let rank = match segments.first().map(String::as_str) {
                Some("self") => 0,
                Some("super") => 1,
                Some("crate") => 2,
                _ => 3,
            };
            Some(Placed {
                start: range.start,
                end: range.end,
                local: rank < 3,
                key: (rank, segments.join("::")),
            })
        }
        Item::Mod(item) if item.content.is_none() => Some(Placed {
            start: range.start,
            end: range.end,
            local: true,
            key: (0, item.ident.to_string()),
        }),
        _ => None,
    }
}

/// The segments by which `rustfmt` sorts a `use` tree: the path up to the first `{..}` group or glob, which sort
/// after every name.
fn sort_segments(tree: &UseTree, segments: &mut Vec<String>) {
    match tree {
        UseTree::Path(path) => {
            segments.push(path.ident.to_string());
            sort_segments(&path.tree, segments);
        }
        UseTree::Name(name) => segments.push(name.ident.to_string()),
        UseTree::Rename(rename) => segments.push(rename.ident.to_string()),
        UseTree::Glob(_) => segments.push("\u{10fffe}".to_owned()),
        UseTree::Group(_) => segments.push("\u{10ffff}".to_owned()),
    }
}

/// Groups the items of the kind of `new` into runs: neighbours without a blank line or another item between them.
fn runs_of(file: &syn::File, source: &str, new: &Item) -> Vec<Vec<Placed>> {
    let same_kind = |item: &Item| {
        matches!(
            (item, new),
            (Item::Use(_), Item::Use(_)) | (Item::Mod(_), Item::Mod(_))
        )
    };
    let mut runs: Vec<Vec<Placed>> = Vec::new();
    let mut previous_end: Option<usize> = None;
    for item in &file.items {
        let placed = if same_kind(item) {
            describe(item)
        } else {
            None
        };
        let Some(placed) = placed else {
            previous_end = None;
            continue;
        };
        let continues = previous_end.is_some_and(|end| {
            source
                .get(end..placed.start)
                .is_some_and(|between| !has_blank_line(between))
        });
        previous_end = Some(placed.end);
        match runs.last_mut() {
            Some(run) if continues => run.push(placed),
            _ => runs.push(vec![placed]),
        }
    }
    runs
}

/// Whether the text between two items contains a line with nothing on it.
fn has_blank_line(between: &str) -> bool {
    let mut lines: Vec<&str> = between.split('\n').collect();
    lines.pop();
    lines.iter().skip(1).any(|line| line.trim().is_empty())
}

/// Finds where the line `line` goes and what exactly to insert there.
fn place(
    file: &syn::File,
    source: &str,
    runs: &[Vec<Placed>],
    new: &Placed,
    line: &str,
    eol: &str,
) -> (usize, String) {
    let Some(run) = runs.last() else {
        return top_of_file(file, source, line, eol);
    };
    let same: Vec<&Placed> = run
        .iter()
        .filter(|placed| placed.local == new.local)
        .collect();
    if let Some(greater) = same.iter().position(|placed| placed.key > new.key) {
        let before = greater.checked_sub(1).and_then(|index| same.get(index));
        return match (before, same.get(greater)) {
            (Some(before), _) => after_line(source, before.end, line, eol, false),
            (None, Some(first)) => (line_start(source, first.start), format!("{line}{eol}")),
            (None, None) => (source.len(), format!("{eol}{line}")),
        };
    }
    match (same.last(), run.last()) {
        (Some(last), _) => after_line(source, last.end, line, eol, false),
        (None, Some(last)) => after_line(source, last.end, line, eol, true),
        (None, None) => (source.len(), format!("{eol}{line}")),
    }
}

/// Inserts `line` on the line after the one where `end` is. With `blank`, a blank line goes in front of it.
/// A block comment that starts after the item makes the line go right behind the item instead.
fn after_line(source: &str, end: usize, line: &str, eol: &str, blank: bool) -> (usize, String) {
    let rest = source.get(end..).unwrap_or("");
    let lead = if blank { eol } else { "" };
    let (this_line, has_newline) = match rest.find('\n') {
        Some(index) => (rest.get(..index).unwrap_or(""), true),
        None => (rest, false),
    };
    if this_line.contains("/*") {
        return (end, format!("{eol}{lead}{line}"));
    }
    if has_newline {
        (end + this_line.len() + 1, format!("{lead}{line}{eol}"))
    } else {
        (source.len(), format!("{eol}{lead}{line}"))
    }
}

/// The place for the first `use` or `mod` line: after the inner attributes and `//!` comments, else at the start.
fn top_of_file(file: &syn::File, source: &str, line: &str, eol: &str) -> (usize, String) {
    let Some(last) = file.attrs.last() else {
        let gap = if source.is_empty() { "" } else { eol };
        return (0, format!("{line}{eol}{gap}"));
    };
    let (position, mut text) = after_line(source, last.span().byte_range().end, line, eol, true);
    let next_line = source.get(position..).unwrap_or("");
    let next_is_blank =
        next_line.is_empty() || next_line.starts_with('\n') || next_line.starts_with("\r\n");
    if text.ends_with(eol) && !next_is_blank {
        text.push_str(eol);
    }
    (position, text)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A `Migrator` whose `fn migrations()` has this body.
    fn migrator(body: &str) -> String {
        format!(
            "struct Migrator;\n\nimpl MigratorTrait for Migrator {{\n    /// All.\n    fn migrations() -> \
             Vec<Box<dyn MigrationTrait>> {{\n        {body}\n    }}\n}}\n"
        )
    }

    /// `add_migration`: an empty list, one entry, several lines, a comma at the end and comments.
    #[test]
    fn add_migration_appends_to_the_list() {
        for (before, after) in [
            ("vec![]", "vec![Box::new(b::Migration)]"),
            (
                "vec![Box::new(a::Migration)]",
                "vec![Box::new(a::Migration), Box::new(b::Migration)]",
            ),
            (
                "vec![\n            Box::new(a::Migration),\n        ]",
                "vec![\n            Box::new(a::Migration),\n            Box::new(b::Migration),\n        ]",
            ),
            (
                "vec![\n            Box::new(a::Migration)\n        ]",
                "vec![\n            Box::new(a::Migration),\n            Box::new(b::Migration)\n        ]",
            ),
            (
                "vec![\n            // First.\n            Box::new(a::Migration), // a\n        ]",
                "vec![\n            // First.\n            Box::new(a::Migration), // a\n            \
                 Box::new(b::Migration),\n        ]",
            ),
        ] {
            let edited = add_migration(&migrator(before), "Box::new(b::Migration)").unwrap();
            assert_eq!(edited, migrator(after), "{before}");
        }
    }

    /// `add_migration`: a list that gets too long for one line is written with a line for each entry.
    #[test]
    fn add_migration_breaks_a_long_list() {
        let one = "Box::new(m20261230_101500_create_products::Migration)";
        let two = "Box::new(m20261230_101600_create_orders::Migration)";
        let edited = add_migration(&migrator(&format!("vec![{one}]")), two).unwrap();
        let lines = format!("vec![\n            {one},\n            {two},\n        ]");
        assert_eq!(edited, migrator(&lines));
    }

    /// `add_migration`: any other body, no `Migrator` or two of them are refused.
    #[test]
    fn add_migration_refuses_other_bodies() {
        for body in [
            "Vec::new()",
            "let all = vec![];\n        all",
            "vec![one(); 2]",
            "return vec![];",
        ] {
            let error = add_migration(&migrator(body), "x").unwrap_err();
            assert!(error.contains("more than a `vec![..]`"), "{body}: {error}");
        }
        let two = migrator("vec![]").repeat(2);
        for source in ["", two.as_str()] {
            let error = add_migration(source, "x").unwrap_err();
            assert!(error.contains("no single `impl MigratorTrait`"), "{error}");
        }
    }

    /// CO24: the entity goes to the end of the list that there is, or into a new `.entities(..)`; anything else is
    /// refused.
    #[test]
    fn co24_add_entity() {
        let block = |chain: &str| {
            format!(
                "impl ModuleOptions for Main {{\n    /// Options.\n    async fn create((): ()) -> Result<OrmOptions> {{\n        \
                 Ok({chain})\n    }}\n}}\n"
            )
        };
        let one = block("OrmOptions::new(u).entities(|x| x.register(A))");
        let two = add_entity(&one, "Main", "B").unwrap();
        assert!(
            two.contains(".register(A)") && two.contains(".register(B)"),
            "{two}"
        );
        assert_eq!(cargo::rustfmt(&two).unwrap(), two);
        assert_eq!(add_entity(&two, "Main", "B").unwrap(), two);
        let synchronized = block("OrmOptions::new(u).synchronize(|x| x.register(A))");
        let edited = add_entity(&synchronized, "Main", "B").unwrap();
        assert!(
            edited.contains(".register(B)") && !edited.contains("entities"),
            "{edited}"
        );
        let without = block("OrmOptions::new(u).migrations::<M>()");
        let edited = add_entity(&without, "Main", "crate::a::A").unwrap();
        assert!(
            edited.contains(".entities(|list| list.register(crate::a::A))"),
            "{edited}"
        );
        assert_eq!(cargo::rustfmt(&edited).unwrap(), edited);
        let trailing = block("OrmOptions::new(u).entities(|x| x.register(A),)");
        let edited = add_entity(&trailing, "Main", "B").unwrap();
        assert!(edited.contains(".register(B)"), "{edited}");
        for chain in [
            "OrmOptions::new(u).entities(all)",
            "OrmOptions::new(u).entities(|x| all(x))",
            "OrmOptions::new(u).entities(|x| { x.register(A); x })",
            "OrmOptions::new(u).entities(|x| y.register(A))",
        ] {
            assert!(add_entity(&block(chain), "Main", "B").is_err(), "{chain}");
        }
    }

    /// CO24: one entity after the other goes into the list, also once `rustfmt` has made a block of it, and a file with
    /// the line ends of Windows keeps them.
    #[test]
    fn co24_add_entity_three_times() {
        let block = "impl ModuleOptions for Main {\n    /// Options.\n    async fn create((): ()) -> Result<OrmOptions> \
                     {\n        Ok(OrmOptions::new(u))\n    }\n}\n";
        let paths = [
            "crate::products::Product",
            "crate::order_items::OrderItem",
            "crate::categories::Category",
        ];
        for eol in ["\n", "\r\n"] {
            let mut text = block.replace('\n', eol);
            for path in paths {
                text = add_entity(&text, "Main", path).unwrap();
                assert_eq!(add_entity(&text, "Main", path).unwrap(), text);
            }
            for path in paths {
                assert!(text.contains(&format!("register({path})")), "{text}");
            }
            assert_eq!(text.matches('\n').count(), text.matches(eol).count());
            let plain = text.replace("\r\n", "\n");
            assert_eq!(cargo::rustfmt(&plain).unwrap().replace("\r\n", "\n"), plain);
        }
    }

    /// `add_orm_option`: the call goes behind the only `OrmOptions::new(..)`, broken where `rustfmt` breaks it.
    #[test]
    fn add_orm_option_adds_the_call() {
        let block = |body: &str| {
            format!(
                "impl ModuleOptions for Main {{\n    async fn create() {{\n        {body}\n    }}\n}}\n"
            )
        };
        for (before, after) in [
            ("Ok(OrmOptions::new(u))", "Ok(OrmOptions::new(u).m())"),
            (
                "Ok(pravel_orm::OrmOptions::new(url()))",
                "Ok(pravel_orm::OrmOptions::new(url()).m())",
            ),
            (
                "Ok(OrmOptions::new(url)\n            .pool(1))",
                "Ok(OrmOptions::new(url)\n            .m()\n            .pool(1))",
            ),
        ] {
            let edited = add_orm_option(&block(before), "Main", ".m()").unwrap();
            assert_eq!(edited, block(after), "{before}");
        }
        let call = ".migrations::<crate::migrations::Migrator>()";
        let short = block("Ok(OrmOptions::new(url))");
        let edited = add_orm_option(&short, "Main", call).unwrap();
        assert_eq!(edited, block(&format!("Ok(OrmOptions::new(url){call})")));
        // A line that would be wider than `rustfmt` allows is broken.
        let url = "\"sqlite:a_file_with_a_long_name.db?mode=rwc\"";
        let long = format!("Ok(OrmOptions::new({url}))");
        let edited = add_orm_option(&block(&long), "Main", call).unwrap();
        let broken = format!("Ok(OrmOptions::new({url})\n            {call})");
        assert_eq!(edited, block(&broken));
        // The same with the line ends of Windows.
        let windows = block(&long).replace('\n', "\r\n");
        let edited = add_orm_option(&windows, "Main", call).unwrap();
        assert_eq!(edited, block(&broken).replace('\n', "\r\n"));
    }

    /// `add_orm_option`: none, two, another marker and a text that does not parse are refused.
    #[test]
    fn add_orm_option_refuses() {
        let block =
            |body: &str| format!("impl ModuleOptions for Main {{\n    fn f() {{ {body} }}\n}}\n");
        for (source, reason) in [
            (block("make()"), "has no `OrmOptions::new(..)`"),
            (
                block("(OrmOptions::new(a), OrmOptions::new(b))"),
                "has more than one `OrmOptions::new(..)`",
            ),
            (String::new(), "has no `impl ModuleOptions for Main`"),
            ("impl {".to_owned(), "does not parse"),
        ] {
            let error = add_orm_option(&source, "Main", ".m()").unwrap_err();
            assert!(error.contains(reason), "{source}: {error}");
        }
        // Another block of the file does not count.
        let other = format!(
            "{}fn f() {{ OrmOptions::new(a); }}\n",
            block("OrmOptions::new(a)")
        );
        assert!(add_orm_option(&other, "Main", ".m()").is_ok());
    }

    /// Adds `class` to the `providers` list and returns the new text, failing the test on an error.
    fn providers(source: &str, class: &str) -> String {
        add_to_module(source, "providers", class).unwrap()
    }

    /// CG6-a: items and classes written as `impl` blocks declare their name; imports and plain `impl` blocks do not.
    #[test]
    fn cg6_a_declared_names() {
        let source = "use other::Imported;\n#[module()]\npub struct Module;\n#[injectable]\nimpl Service {}\n\
                      impl Plain {}\nfn helper() {}\nenum Kind {}\n";
        for name in ["Module", "Service", "helper", "Kind"] {
            assert!(declares(source, name), "{name}");
        }
        for name in ["Imported", "Plain", "Missing"] {
            assert!(!declares(source, name), "{name}");
        }
        assert!(!declares("this is not Rust", "Module"));
    }

    /// CG6-c: a `use` brings in a name from another path or under a rename; the line a command adds does not.
    #[test]
    fn cg6_c_imports_from_elsewhere() {
        let source = "use crate::legacy::Old;\nuse legacy::{Other as Renamed, cats::Cats};\nuse crate::{a::Same, b::*};\n";
        for (name, path) in [
            ("Old", "crate::cats::Old"),
            ("Renamed", "legacy::Renamed"),
            ("Cats", "crate::cats::Cats"),
        ] {
            assert!(imports_elsewhere(source, name, path), "{name}");
        }
        for (name, path) in [
            ("Old", "crate::legacy::Old"),
            ("Cats", "legacy::cats::Cats"),
            ("Same", "crate::a::Same"),
            ("Missing", "x::Missing"),
        ] {
            assert!(!imports_elsewhere(source, name, path), "{name}");
        }
        assert!(!imports_elsewhere("this is not Rust", "Old", "x::Old"));
    }

    /// CG3-a: an empty `#[module()]` gets the key as its only argument.
    #[test]
    fn cg3_a_empty_attribute_gets_the_key() {
        let before = "#[module()]\npub struct M;\n";
        assert_eq!(
            providers(before, "X"),
            "#[module(providers = [X])]\npub struct M;\n"
        );
    }

    /// CG3-a: one-line lists, with and without a trailing comma, and an empty list.
    #[test]
    fn cg3_a_one_line_lists() {
        let cases = [
            ("providers = [A]", "providers = [A, X]"),
            ("providers = [A, B]", "providers = [A, B, X]"),
            ("providers = [A, B,]", "providers = [A, B, X,]"),
            ("providers = [A, B ]", "providers = [A, B, X ]"),
            ("providers = []", "providers = [X]"),
            ("providers = [ ]", "providers = [X ]"),
            (
                "providers = [crate::a::A, Generic<B>]",
                "providers = [crate::a::A, Generic<B>, X]",
            ),
            (
                "providers = [{ provide: A, use_class: B }]",
                "providers = [{ provide: A, use_class: B }, X]",
            ),
        ];
        for (list, expected) in cases {
            let before = format!("#[module({list})]\npub struct M;\n");
            let after = format!("#[module({expected})]\npub struct M;\n");
            assert_eq!(providers(&before, "X"), after, "{list}");
        }
    }

    /// CG3-a: a key that is missing becomes the last argument, next to other keys and in a multi-line attribute.
    #[test]
    fn cg3_a_missing_key() {
        let before = "#[module(imports = [I], controllers = [C])]\npub struct M;\n";
        let after = "#[module(imports = [I], controllers = [C], providers = [X])]\npub struct M;\n";
        assert_eq!(providers(before, "X"), after);
        let before = "#[module(\n    imports = [I],\n)]\npub struct M;\n";
        let after = "#[module(\n    imports = [I],\n    providers = [X],\n)]\npub struct M;\n";
        assert_eq!(providers(before, "X"), after);
        let before = "#[module(\n    imports = [I]\n)]\npub struct M;\n";
        let after = "#[module(\n    imports = [I],\n    providers = [X]\n)]\npub struct M;\n";
        assert_eq!(providers(before, "X"), after);
    }

    /// CG3-a: several lines, with and without a final comma, take a new line with the indentation of the last entry.
    #[test]
    fn cg3_a_multi_line_lists() {
        let with_comma =
            "#[module(\n    providers = [\n        A,\n        B,\n    ],\n)]\npub struct M;\n";
        let expected = "#[module(\n    providers = [\n        A,\n        B,\n        X,\n    ],\n)]\npub struct M;\n";
        assert_eq!(providers(with_comma, "X"), expected);
        let without =
            "#[module(\n    providers = [\n        A,\n        B\n    ],\n)]\npub struct M;\n";
        let expected = "#[module(\n    providers = [\n        A,\n        B,\n        X\n    ],\n)]\npub struct M;\n";
        assert_eq!(providers(without, "X"), expected);
        let tabs = "#[module(providers = [\n\tA,\n])]\npub struct M;\n";
        assert_eq!(
            providers(tabs, "X"),
            "#[module(providers = [\n\tA,\n\tX,\n])]\npub struct M;\n"
        );
        let empty = "#[module(\n    providers = [\n    ],\n)]\npub struct M;\n";
        let expected = "#[module(\n    providers = [\n        X,\n    ],\n)]\npub struct M;\n";
        assert_eq!(providers(empty, "X"), expected);
    }

    /// CG3-a: comments with brackets and commas stay, also behind the last entry, and a trailing comment does not
    /// swallow the new entry.
    #[test]
    fn cg3_a_comments_inside_lists() {
        let before = "#[module(\n    // [not a list], providers = [Z]\n    providers = [\n        A, // first ]\n        B // last [\n    ], /* ] */\n)]\npub struct M;\n";
        let after = "#[module(\n    // [not a list], providers = [Z]\n    providers = [\n        A, // first ]\n        B, // last [\n        X\n    ], /* ] */\n)]\npub struct M;\n";
        assert_eq!(providers(before, "X"), after);
        let before = "#[module(providers = [A, /* ] */ B])]\npub struct M;\n";
        assert_eq!(
            providers(before, "X"),
            "#[module(providers = [A, /* ] */ B, X])]\npub struct M;\n"
        );
        let before = "#[module(providers = [\n    A, // one\n])]\npub struct M;\n";
        assert_eq!(
            providers(before, "X"),
            "#[module(providers = [\n    A, // one\n    X,\n])]\npub struct M;\n"
        );
    }

    /// CG3-a: the attribute may be a path such as `pravel::module`, and text with non-ASCII letters may precede it.
    #[test]
    fn cg3_a_path_and_non_ascii_text() {
        let before = "// Café, é, 日本語\n/// Doc é\n#[pravel::module(providers = [A])]\npub struct Mô;\n// ü\n";
        let after = "// Café, é, 日本語\n/// Doc é\n#[pravel::module(providers = [A, X])]\npub struct Mô;\n// ü\n";
        assert_eq!(providers(before, "X"), after);
        let before = "const S: &str = \"é\";\n#[module(\n    providers = [\n        Ä,\n    ],\n)]\npub struct M;\n";
        let after = "const S: &str = \"é\";\n#[module(\n    providers = [\n        Ä,\n        X,\n    ],\n)]\npub struct M;\n";
        assert_eq!(providers(before, "X"), after);
    }

    /// CG3-a: a file with CRLF line ends keeps them in everything that is inserted.
    #[test]
    fn cg3_a_crlf_files() {
        let before = "//! é\r\n#[module(\r\n    providers = [\r\n        A,\r\n    ],\r\n)]\r\npub struct M;\r\n";
        let after = "//! é\r\n#[module(\r\n    providers = [\r\n        A,\r\n        X,\r\n    ],\r\n)]\r\npub struct M;\r\n";
        assert_eq!(providers(before, "X"), after);
        let before = "#[module(\r\n    imports = [I],\r\n)]\r\npub struct M;\r\n";
        let after =
            "#[module(\r\n    imports = [I],\r\n    providers = [X],\r\n)]\r\npub struct M;\r\n";
        assert_eq!(providers(before, "X"), after);
    }

    /// CG3-b: an entry that is listed already, also by a longer path, leaves the text as it is.
    #[test]
    fn cg3_b_listed_entry_is_unchanged() {
        for list in [
            "[X]",
            "[A, X]",
            "[crate::cats::X]",
            "[A, X<T>]",
            "[\n        A,\n        X,\n    ]",
        ] {
            let before = format!("#[module(\n    providers = {list},\n)]\npub struct M;\n");
            assert_eq!(providers(&before, "X"), before, "{list}");
        }
        let before = "#[module(providers = [{ provide: X, use_class: Y }])]\npub struct M;\n";
        assert_ne!(
            providers(before, "X"),
            before,
            "a `{{ .. }}` entry is not a plain `X`"
        );
    }

    /// CG4-a: what cannot be edited safely is refused with a reason, and nothing else happens.
    #[test]
    fn cg4_a_refuses_what_it_cannot_edit() {
        let hand_written = "pub struct M;\nimpl Module for M {}\n";
        assert!(
            add_to_module(hand_written, "providers", "X")
                .unwrap_err()
                .contains("hand-written")
        );
        let two = "#[module()]\nstruct A;\n#[module()]\nstruct B;\n";
        assert!(
            add_to_module(two, "providers", "X")
                .unwrap_err()
                .contains("no single")
        );
        assert!(
            add_to_module("struct A;\n", "providers", "X")
                .unwrap_err()
                .contains("no single")
        );
        assert!(
            add_to_module("#[module(]\nstruct A;\n", "providers", "X")
                .unwrap_err()
                .contains("does not parse")
        );
        assert!(
            add_to_module("\u{feff}#[module()]\nstruct A;\n", "providers", "X")
                .unwrap_err()
                .contains("byte order mark")
        );
        assert!(
            add_to_module(
                "#!/usr/bin/env x\n#[module()]\nstruct A;\n",
                "providers",
                "X"
            )
            .unwrap_err()
            .contains("`#!`")
        );
        assert!(
            add_to_module("#[module]\nstruct A;\n", "providers", "X")
                .unwrap_err()
                .contains("parentheses")
        );
        let not_a_list = "#[module(providers = (A))]\nstruct A;\n";
        assert!(
            add_to_module(not_a_list, "providers", "X")
                .unwrap_err()
                .contains("not a list")
        );
        assert!(
            add_to_module(
                "#![allow(dead_code)]\n#[module()]\nstruct A;\n",
                "providers",
                "X"
            )
            .is_ok()
        );
    }

    /// CG3-a: `add_item` puts a first line below the inner doc comment and attributes, else at the top.
    #[test]
    fn cg3_a_first_item_goes_below_inner_attributes() {
        let before = "//! Doc é\n#![allow(dead_code)]\n\nstruct A;\n";
        let after = "//! Doc é\n#![allow(dead_code)]\n\nuse a::B;\n\nstruct A;\n";
        assert_eq!(add_item(before, "use a::B;").unwrap(), after);
        assert_eq!(
            add_item("struct A;\n", "use a::B;").unwrap(),
            "use a::B;\n\nstruct A;\n"
        );
        assert_eq!(add_item("", "pub mod a;").unwrap(), "pub mod a;\n");
        assert_eq!(
            add_item("//! Doc\n", "pub mod a;").unwrap(),
            "//! Doc\n\npub mod a;\n"
        );
    }

    /// CG3-a: a line goes after the last item of its kind, in sorted place, and never merges with another.
    #[test]
    fn cg3_a_lines_go_next_to_their_kind() {
        let before = "//! Doc\n\nuse pravel::prelude::*;\n\nuse crate::{a::A, b::B};\n\n/// Doc\nstruct S;\n";
        let after = "//! Doc\n\nuse pravel::prelude::*;\n\nuse crate::c::C;\nuse crate::{a::A, b::B};\n\n/// Doc\nstruct S;\n";
        assert_eq!(add_item(before, "use crate::c::C;").unwrap(), after);
        let after = "//! Doc\n\nuse pravel::prelude::*;\n\nuse crate::z::{Z, Y};\nuse crate::{a::A, b::B};\n\n/// Doc\nstruct S;\n";
        assert_eq!(add_item(before, "use crate::z::{Z, Y};").unwrap(), after);
        let before = "pub mod a;\npub mod c;\n\npub use self::a::A;\npub use self::c::C;\n";
        let after =
            "pub mod a;\npub mod b;\npub mod c;\n\npub use self::a::A;\npub use self::c::C;\n";
        assert_eq!(add_item(before, "pub mod b;").unwrap(), after);
        let after = "pub mod a;\npub mod c;\n\npub use self::a::A;\npub use self::b::B;\npub use self::c::C;\n";
        assert_eq!(add_item(before, "pub use self::b::B;").unwrap(), after);
        let after =
            "pub mod a;\npub mod c;\npub mod d;\n\npub use self::a::A;\npub use self::c::C;\n";
        assert_eq!(add_item(before, "pub mod d;").unwrap(), after);
        let after = "pub mod 0a;\n";
        assert!(add_item(before, after).is_err());
    }

    /// CG3-a: a path of this crate starts a group of its own below an external one, and goes before the first line.
    #[test]
    fn cg3_a_groups_of_local_and_external_paths() {
        let before = "use pravel::prelude::*;\n\nstruct S;\n";
        let after = "use pravel::prelude::*;\n\nuse super::X;\n\nstruct S;\n";
        assert_eq!(add_item(before, "use super::X;").unwrap(), after);
        let before = "use super::Y;\n";
        assert_eq!(
            add_item(before, "use super::X;").unwrap(),
            "use super::X;\nuse super::Y;\n"
        );
        let before = "use super::Y;";
        assert_eq!(
            add_item(before, "use super::Z;").unwrap(),
            "use super::Y;\nuse super::Z;"
        );
    }

    /// CG3-a: a comment behind the last item stays on its line, a block comment is not split, CRLF is kept.
    #[test]
    fn cg3_a_comments_and_line_ends_around_items() {
        let before = "use a::A; // é note\nstruct S;\n";
        assert_eq!(
            add_item(before, "use a::B;").unwrap(),
            "use a::A; // é note\nuse a::B;\nstruct S;\n"
        );
        let before = "use a::A; /* start\n end */\nstruct S;\n";
        assert_eq!(
            add_item(before, "use a::B;").unwrap(),
            "use a::A;\nuse a::B; /* start\n end */\nstruct S;\n"
        );
        let before = "//! é\r\n\r\nuse a::A;\r\nstruct S;\r\n";
        assert_eq!(
            add_item(before, "use a::B;").unwrap(),
            "//! é\r\n\r\nuse a::A;\r\nuse a::B;\r\nstruct S;\r\n"
        );
    }

    /// CG3-b: a line that is there, alone or inside braces or under another path, is not added again.
    #[test]
    fn cg3_b_present_lines_are_unchanged() {
        let source = "use a::{B, c::C};\nuse d::{self, E as F};\npub mod m;\nmod n { }\n";
        for line in [
            "use a::B;",
            "use a::c::C;",
            "use d::E as F;",
            "use x::F;",
            "use d;",
            "pub mod m;",
            "mod m;",
        ] {
            assert_eq!(add_item(source, line).unwrap(), source, "{line}");
        }
        assert_ne!(add_item(source, "use a::E;").unwrap(), source);
        assert_eq!(
            add_item(source, "mod n;").unwrap(),
            source,
            "a module of that name exists, with a body"
        );
    }

    /// CG4-a: `add_item` refuses unparsable text, a byte order mark and lines that are not `use` or `mod`.
    #[test]
    fn cg4_a_add_item_refusals() {
        assert!(
            add_item("use a::;;\nstruct", "use a::B;")
                .unwrap_err()
                .contains("does not parse")
        );
        assert!(
            add_item("\u{feff}use a::A;\n", "use a::B;")
                .unwrap_err()
                .contains("byte order mark")
        );
        assert!(add_item("struct A;\n", "struct B;").is_err());
        assert!(add_item("struct A;\n", "use a::").is_err());
    }
}
