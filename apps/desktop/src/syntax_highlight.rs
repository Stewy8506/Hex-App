//! Syntax highlighting for the workbench file viewer.
//!
//! Files are parsed with `syntect` grammars (bat's extended set via
//! `two-face`) and every span is reduced to a small [`TokenKind`], which the
//! UI maps onto theme colors. Highlighting runs off the UI thread; the plain
//! text shows first and the colors arrive when parsing finishes.

use std::collections::HashMap;
use std::ops::Range;
use std::sync::OnceLock;

use syntect::parsing::{ParseState, Scope, ScopeStack, SyntaxReference, SyntaxSet};

/// Files longer than this stay plain: parsing them would take seconds.
pub const MAX_HIGHLIGHT_LINES: usize = 30_000;
/// Longer lines (minified code) stay plain and don't feed the parser.
const MAX_LINE_BYTES: usize = 4_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    Comment,
    String,
    Number,
    Constant,
    Keyword,
    Function,
    Type,
    Tag,
    Attribute,
}

/// Colored spans of one line, as byte ranges into the line.
pub type LineTokens = Vec<(Range<usize>, TokenKind)>;

fn syntaxes() -> &'static SyntaxSet {
    static SET: OnceLock<SyntaxSet> = OnceLock::new();
    SET.get_or_init(two_face::syntax::extra_newlines)
}

fn syntax_for<'a>(
    set: &'a SyntaxSet,
    path: &str,
    first_line: Option<&str>,
) -> Option<&'a SyntaxReference> {
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name.rsplit_once('.').map(|(_, ext)| ext);
    set.find_syntax_by_extension(name)
        .or_else(|| extension.and_then(|ext| set.find_syntax_by_extension(ext)))
        .or_else(|| extension.and_then(|ext| set.find_syntax_by_extension(&ext.to_lowercase())))
        .or_else(|| first_line.and_then(|line| set.find_syntax_by_first_line(line)))
        .filter(|syntax| syntax.name != "Plain Text")
}

/// The grammar's name for a file, such as "Rust" or "TypeScript".
pub fn language_name(path: &str, first_line: Option<&str>) -> Option<String> {
    syntax_for(syntaxes(), path, first_line).map(|syntax| syntax.name.clone())
}

/// Highlights `lines` of the file at `path`. `None` when no grammar fits or
/// the file is too long.
pub fn highlight(path: &str, lines: &[String]) -> Option<Vec<LineTokens>> {
    if lines.len() > MAX_HIGHLIGHT_LINES {
        return None;
    }
    let set = syntaxes();
    let syntax = syntax_for(set, path, lines.first().map(String::as_str))?;
    let mut state = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut kinds: HashMap<Scope, Option<TokenKind>> = HashMap::new();
    let mut highlighted = Vec::with_capacity(lines.len());
    let mut text = String::new();
    for line in lines {
        if line.len() > MAX_LINE_BYTES {
            highlighted.push(Vec::new());
            continue;
        }
        text.clear();
        text.push_str(line);
        text.push('\n');
        let ops = state.parse_line(&text, set).ok()?;
        let mut tokens: LineTokens = Vec::new();
        let mut start = 0;
        for (offset, op) in ops {
            let end = offset.min(line.len());
            push_span(&mut tokens, start..end, kind_of(&stack, &mut kinds));
            stack.apply(&op).ok()?;
            start = end;
        }
        push_span(&mut tokens, start..line.len(), kind_of(&stack, &mut kinds));
        highlighted.push(tokens);
    }
    Some(highlighted)
}

fn push_span(tokens: &mut LineTokens, range: Range<usize>, kind: Option<TokenKind>) {
    let Some(kind) = kind else {
        return;
    };
    if range.is_empty() {
        return;
    }
    match tokens.last_mut() {
        Some((last, last_kind)) if *last_kind == kind && last.end == range.start => {
            last.end = range.end;
        }
        _ => tokens.push((range, kind)),
    }
}

/// The innermost scope that has a color decides the span's kind.
fn kind_of(stack: &ScopeStack, cache: &mut HashMap<Scope, Option<TokenKind>>) -> Option<TokenKind> {
    stack.as_slice().iter().rev().find_map(|scope| {
        *cache
            .entry(*scope)
            .or_insert_with(|| classify(&scope.build_string()))
    })
}

fn classify(scope: &str) -> Option<TokenKind> {
    let is = |prefix: &str| scope == prefix || scope.starts_with(&format!("{prefix}."));
    if is("comment") {
        Some(TokenKind::Comment)
    } else if is("string") || is("markup.raw") {
        Some(TokenKind::String)
    } else if is("constant.numeric") {
        Some(TokenKind::Number)
    } else if is("constant") || is("variable.language") || is("support.constant") {
        Some(TokenKind::Constant)
    } else if is("entity.name.function")
        || is("support.function")
        || is("variable.function")
        || is("markup.underline.link")
    {
        Some(TokenKind::Function)
    } else if is("entity.name.type")
        || is("entity.name.class")
        || is("entity.name.struct")
        || is("entity.name.enum")
        || is("entity.name.trait")
        || is("entity.name.interface")
        || is("entity.other.inherited-class")
        || is("support.type")
        || is("support.class")
    {
        Some(TokenKind::Type)
    } else if is("keyword") || is("storage") || is("markup.heading") {
        Some(TokenKind::Keyword)
    } else if is("entity.name.tag") {
        Some(TokenKind::Tag)
    } else if is("entity.other.attribute-name") || is("support.type.property-name") {
        Some(TokenKind::Attribute)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds_in(line: &str, tokens: &LineTokens) -> Vec<(String, TokenKind)> {
        tokens
            .iter()
            .map(|(range, kind)| (line[range.clone()].to_string(), *kind))
            .collect()
    }

    #[test]
    fn rust_keywords_strings_and_comments_are_colored() {
        let lines = vec![
            "fn main() {".to_string(),
            "    let name = \"hex\"; // greet".to_string(),
            "    let count = 42;".to_string(),
            "}".to_string(),
        ];
        let highlighted = highlight("src/main.rs", &lines).expect("rust grammar");
        assert_eq!(highlighted.len(), 4);
        let first = kinds_in(&lines[0], &highlighted[0]);
        assert!(
            first.contains(&("fn".to_string(), TokenKind::Keyword)),
            "{first:?}"
        );
        assert!(
            first.contains(&("main".to_string(), TokenKind::Function)),
            "{first:?}"
        );
        let second = kinds_in(&lines[1], &highlighted[1]);
        assert!(
            second
                .iter()
                .any(|(text, kind)| text.contains("hex") && *kind == TokenKind::String),
            "{second:?}"
        );
        assert!(
            second
                .iter()
                .any(|(text, kind)| text.contains("greet") && *kind == TokenKind::Comment),
            "{second:?}"
        );
        let third = kinds_in(&lines[2], &highlighted[2]);
        assert!(
            third.contains(&("42".to_string(), TokenKind::Number)),
            "{third:?}"
        );
    }

    #[test]
    fn grammars_come_from_names_extensions_and_shebangs() {
        assert_eq!(
            language_name("web/app.tsx", None).as_deref(),
            Some("TypeScriptReact")
        );
        assert_eq!(language_name("Cargo.toml", None).as_deref(), Some("TOML"));
        assert_eq!(language_name("Makefile", None).as_deref(), Some("Makefile"));
        assert_eq!(
            language_name("bin/run", Some("#!/usr/bin/env python3")).as_deref(),
            Some("Python")
        );
        assert_eq!(language_name("notes.unknownext", None), None);
        assert!(highlight("notes.unknownext", &["plain".to_string()]).is_none());
    }
}
