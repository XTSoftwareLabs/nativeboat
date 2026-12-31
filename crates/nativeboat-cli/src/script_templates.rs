//! Script templates: scripts a page builds as text while it runs, from a
//! template literal, and runs by inserting a `<script>` with that text, as
//! VS Code's webview host defines `acquireVsCodeApi` in the documents it
//! writes. No engine runs script text, so each template literal whose text
//! is a script compiles ahead of time to a function of its substitutions:
//! a substitution inside a string literal of the script is text of that
//! string, and one where the script has an expression is the text of an
//! expression, which the page evaluates as it runs the script (the Web API
//! prelude's `__nbTemplateHole`).
//!
//! A substitution that names a function, as in `(${run})(data)` or
//! `(${run.toString()})(data)`, which runs a function elsewhere from its
//! source text (VS Code's notebook webview preloads and release notes),
//! compiles as that function's own code.
//!
//! A template whose text is a document, as a webview's HTML is, holds its
//! inline scripts: each `<script>` element's text is a template of its own,
//! which the page runs as the document's host inserts the script.
//!
//! Templates are found in the sources the renderer graphs compile, and
//! every renderer graph compiles all of them, as one document may build a
//! script that another runs. A page runs the template whose fixed text an
//! inserted script's text matches, with the text between as substitutions.

use nativeboat_compiler::{ModuleKind, ModuleSource};
use oxc::allocator::Allocator;
use oxc::ast::ast::{
    Expression, Function, IdentifierReference, StringLiteral, TaggedTemplateExpression,
    TemplateLiteral, VariableDeclarator,
};
use oxc::ast_visit::{Visit, walk};
use oxc::parser::Parser;
use oxc::span::SourceType;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A template whose text is a script.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Template {
    /// The fixed text around its substitutions.
    quasis: Vec<String>,
    /// The script, with each substitution read from `__nbHoles`.
    body: String,
    /// The extension of its module: a TypeScript source's own when it holds
    /// that source's functions, whose syntax depends on it (`<T>() => {}`
    /// is reserved in `.mts` files).
    extension: &'static str,
}

thread_local! {
    static TEMPLATES: RefCell<Vec<Template>> = const { RefCell::new(Vec::new()) };
    static SCANNING: Cell<bool> = const { Cell::new(false) };
}

/// The marker standing for substitution `index` while a template is parsed.
fn marker(index: usize) -> String {
    format!("__nbHole{index}__")
}

/// Starts or stops finding templates in the sources compiled meanwhile.
pub(crate) fn scanning(on: bool) {
    SCANNING.with(|scanning| scanning.set(on));
}

/// How many templates were found.
pub(crate) fn count() -> usize {
    TEMPLATES.with_borrow(Vec::len)
}

/// Finds the script templates of a source the build compiles, while
/// [`scanning`]: in sources that make script elements, which run the
/// scripts pages build.
pub(crate) fn scan(path: &Path, text: &str) {
    let makes_scripts = ["'script'", "\"script\"", "`script`"]
        .iter()
        .any(|name| text.contains(&format!("createElement({name})")));
    // A source that runs a function elsewhere builds the script from the
    // function's text, and one that writes documents may give them scripts.
    let runs_functions = text.contains("(${");
    let writes_scripts = text.contains("<script");
    if !SCANNING.with(Cell::get)
        || !text.contains("${")
        || !(makes_scripts || runs_functions || writes_scripts)
    {
        return;
    }
    let Ok(source_type) = SourceType::from_path(path) else {
        return;
    };
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, text, source_type).parse();
    if parsed.diagnostics.has_errors() {
        return;
    }
    let mut functions = Functions {
        text,
        found: HashMap::new(),
    };
    functions.visit_program(&parsed.program);
    let mut finder = Finder {
        text,
        functions: functions.found,
        extension: typescript_extension(path),
        only_functions: !makes_scripts,
        found: Vec::new(),
    };
    finder.visit_program(&parsed.program);
    TEMPLATES.with_borrow_mut(|known| {
        for template in finder.found {
            if !known.iter().any(|other| other.quasis == template.quasis) {
                known.push(template);
            }
        }
    });
}

/// The source text of a source's named functions: declarations, and
/// variables a function initializes.
struct Functions<'s> {
    text: &'s str,
    found: HashMap<String, String>,
}

impl<'s> Functions<'s> {
    fn record(&mut self, name: &str, span: oxc::span::Span) {
        let source = &self.text[span.start as usize..span.end as usize];
        self.found
            .entry(name.to_owned())
            .or_insert_with(|| source.to_owned());
    }
}

impl<'a> Visit<'a> for Functions<'_> {
    fn visit_function(&mut self, function: &Function<'a>, flags: oxc::semantic::ScopeFlags) {
        if function.is_declaration()
            && let Some(name) = &function.id
        {
            self.record(name.name.as_str(), function.span);
        }
        walk::walk_function(self, function, flags);
    }

    fn visit_variable_declarator(&mut self, declaration: &VariableDeclarator<'a>) {
        let names = declaration.id.get_binding_identifiers();
        if let ([name], Some(init)) = (names.as_slice(), &declaration.init)
            && let Expression::FunctionExpression(_) | Expression::ArrowFunctionExpression(_) =
                init.without_parentheses()
        {
            let span = oxc::span::GetSpan::span(init.without_parentheses());
            self.record(name.name.as_str(), span);
        }
        walk::walk_variable_declarator(self, declaration);
    }
}

/// The module extension for functions from a TypeScript source, if it is
/// one.
fn typescript_extension(path: &Path) -> Option<&'static str> {
    match path.extension()?.to_str()? {
        "ts" | "cts" => Some("ts"),
        "mts" => Some("mts"),
        "tsx" => Some("tsx"),
        _ => None,
    }
}

struct Finder<'s> {
    text: &'s str,
    functions: HashMap<String, String>,
    /// [`typescript_extension`] of the source.
    extension: Option<&'static str>,
    /// Whether only templates that run functions count: the source makes
    /// no script elements.
    only_functions: bool,
    found: Vec<Template>,
}

impl Finder<'_> {
    /// The source of the function a substitution names or is, or whose
    /// `toString()` it calls.
    fn function_source(&self, expression: &Expression) -> Option<String> {
        match expression.without_parentheses() {
            Expression::CallExpression(call) if call.arguments.is_empty() => {
                match call.callee.without_parentheses() {
                    Expression::StaticMemberExpression(member)
                        if member.property.name == "toString" =>
                    {
                        self.function_source(&member.object)
                    }
                    _ => None,
                }
            }
            Expression::Identifier(name) => self.functions.get(name.name.as_str()).cloned(),
            function @ (Expression::FunctionExpression(_)
            | Expression::ArrowFunctionExpression(_)) => {
                let span = oxc::span::GetSpan::span(function);
                Some(self.text[span.start as usize..span.end as usize].to_owned())
            }
            _ => None,
        }
    }
}

impl<'a> Visit<'a> for Finder<'_> {
    fn visit_tagged_template_expression(&mut self, expression: &TaggedTemplateExpression<'a>) {
        // A tag decides what its template means.
        self.visit_expression(&expression.tag);
        for substitution in &expression.quasi.expressions {
            self.visit_expression(substitution);
        }
    }

    fn visit_template_literal(&mut self, literal: &TemplateLiteral<'a>) {
        let functions: Vec<Option<String>> = literal
            .expressions
            .iter()
            .map(|expression| self.function_source(expression))
            .collect();
        let runs = functions.iter().any(Option::is_some);
        if !literal.expressions.is_empty()
            && (runs || !self.only_functions)
            && let Some(quasis) = literal
                .quasis
                .iter()
                .map(|quasi| quasi.value.cooked.as_ref().map(|text| text.to_string()))
                .collect::<Option<Vec<_>>>()
            && let Some(body) = script_body_running(&quasis, &functions)
        {
            self.push(quasis, body, runs);
        } else if let Some(quasis) = literal
            .quasis
            .iter()
            .map(|quasi| quasi.value.cooked.as_ref().map(|text| text.to_string()))
            .collect::<Option<Vec<_>>>()
            && quasis.iter().any(|quasi| quasi.contains("<script"))
        {
            for (quasis, holes) in inline_scripts(&quasis) {
                // Text that looks like a marker names no substitution.
                let functions: Vec<Option<String>> = holes
                    .iter()
                    .map(|hole| functions.get(*hole).cloned().flatten())
                    .collect();
                if let Some(body) = script_body_running(&quasis, &functions) {
                    let runs = functions.iter().any(Option::is_some);
                    self.push(quasis, body, runs);
                }
            }
        }
        walk::walk_template_literal(self, literal);
    }
}

impl Finder<'_> {
    /// Records a template, in the source's own TypeScript when it holds the
    /// source's functions.
    fn push(&mut self, quasis: Vec<String>, body: String, runs: bool) {
        self.found.push(Template {
            quasis,
            body,
            extension: match self.extension {
                Some(extension) if runs => extension,
                _ => "mjs",
            },
        });
    }
}

/// The inline scripts of a template whose text is a document: for each
/// `<script>` element of JavaScript without a `src`, its text's fixed parts
/// and the indices of the template's substitutions between them.
fn inline_scripts(quasis: &[String]) -> Vec<(Vec<String>, Vec<usize>)> {
    let mut joined = String::new();
    for (index, quasi) in quasis.iter().enumerate() {
        if index > 0 {
            joined.push_str(&marker(index - 1));
        }
        joined.push_str(quasi);
    }
    // ASCII lowercase keeps every offset.
    let lower = joined.to_ascii_lowercase();
    let mut scripts = Vec::new();
    let mut at = 0;
    while let Some(found) = lower[at..].find("<script") {
        let tag = at + found;
        let after = tag + "<script".len();
        at = after;
        if !lower[after..].starts_with([' ', '\t', '\n', '\r', '/', '>']) {
            continue;
        }
        let Some(close) = lower[after..].find('>') else {
            break;
        };
        let attributes = &lower[after..after + close];
        let start = after + close + 1;
        let Some(length) = lower[start..].find("</script") else {
            break;
        };
        at = start + length;
        let scripted = attributes
            .split_once("type=")
            .is_none_or(|(_, kind)| kind.contains("javascript") || kind.contains("module"));
        let sourced = attributes
            .split(|c: char| c.is_ascii_whitespace())
            .any(|attribute| attribute.starts_with("src="));
        if scripted && !sourced {
            scripts.push(split_holes(&joined[start..at]));
        }
    }
    scripts
}

/// The fixed parts of text with substitution markers, and the markers'
/// indices.
fn split_holes(text: &str) -> (Vec<String>, Vec<usize>) {
    let mut parts = Vec::new();
    let mut holes = Vec::new();
    let mut part = String::new();
    let mut rest = text;
    while let Some(at) = rest.find("__nbHole") {
        let digits = &rest[at + "__nbHole".len()..];
        let count = digits.bytes().take_while(u8::is_ascii_digit).count();
        part.push_str(&rest[..at]);
        match digits[..count].parse() {
            Ok(index) if digits[count..].starts_with("__") => {
                parts.push(core::mem::take(&mut part));
                holes.push(index);
                rest = &digits[count + 2..];
            }
            // Text that only looks like a marker goes on.
            _ => {
                part.push_str("__nbHole");
                rest = digits;
            }
        }
    }
    part.push_str(rest);
    parts.push(part);
    (parts, holes)
}

/// The script of a template's fixed text, with its substitutions read from
/// `__nbHoles`, if the text is a script: it parses, does something (calls,
/// assigns or declares), and every substitution is in a string literal or
/// stands where an expression does.
#[cfg(test)]
fn script_body(quasis: &[String]) -> Option<String> {
    script_body_running(quasis, &vec![None; quasis.len().saturating_sub(1)])
}

/// [`script_body`], with the substitutions that are functions' sources
/// (`Some`) compiled as those functions where the script calls or uses
/// them.
fn script_body_running(quasis: &[String], functions: &[Option<String>]) -> Option<String> {
    let mut joined = String::new();
    for (index, quasi) in quasis.iter().enumerate() {
        if index > 0 {
            joined.push_str(&marker(index - 1));
        }
        joined.push_str(quasi);
    }
    // A short template counts when it runs a function: the function's
    // source is most of its script.
    let fixed: usize = quasis.iter().map(String::len).sum();
    let runs = functions.iter().any(Option::is_some);
    if (fixed < 40 && !runs) || !joined.contains('(') || !joined.contains([';', '\n']) {
        return None;
    }
    let allocator = Allocator::default();
    let parsed = Parser::new(&allocator, &joined, SourceType::cjs()).parse();
    if parsed.diagnostics.has_errors() || parsed.program.body.is_empty() {
        return None;
    }
    let mut holes = Holes {
        markers: (0..quasis.len() - 1).map(marker).collect(),
        found: vec![0; quasis.len() - 1],
        functions: functions.to_vec(),
        edits: Vec::new(),
        active: false,
    };
    holes.visit_program(&parsed.program);
    if !holes.active || holes.found.iter().any(|found| *found != 1) {
        return None;
    }
    // Every marker must be one the walk placed; others are in comments,
    // names or property keys.
    let total = holes
        .markers
        .iter()
        .map(|marker| joined.matches(marker.as_str()).count())
        .sum::<usize>();
    if total != holes.markers.len() {
        return None;
    }
    let mut edits = holes.edits;
    edits.sort_by_key(|(start, ..)| *start);
    let mut body = String::with_capacity(joined.len());
    let mut at = 0;
    for (start, end, text) in edits {
        body.push_str(&joined[at..start as usize]);
        body.push_str(&text);
        at = end as usize;
    }
    body.push_str(&joined[at..]);
    Some(body)
}

/// Where a template's substitution markers stand in its parsed script.
struct Holes {
    markers: Vec<String>,
    /// How many times each marker was placed.
    found: Vec<usize>,
    /// The source of each substitution that is a function.
    functions: Vec<Option<String>>,
    edits: Vec<(u32, u32, String)>,
    /// Whether the script calls, assigns or declares anything.
    active: bool,
}

impl<'a> Visit<'a> for Holes {
    fn visit_identifier_reference(&mut self, identifier: &IdentifierReference<'a>) {
        if let Some(index) = self
            .markers
            .iter()
            .position(|marker| identifier.name == marker.as_str())
        {
            self.found[index] += 1;
            let code = match &self.functions[index] {
                Some(function) => format!("({function})"),
                None => format!("__nbTemplateHole(__nbHoles[{index}])"),
            };
            self.edits
                .push((identifier.span.start, identifier.span.end, code));
        }
    }

    fn visit_string_literal(&mut self, literal: &StringLiteral<'a>) {
        let value = literal.value.as_str();
        if !self
            .markers
            .iter()
            .any(|marker| value.contains(marker.as_str()))
        {
            return;
        }
        // The literal becomes its text joined with the substitutions.
        let mut parts = Vec::new();
        let mut rest = value;
        loop {
            let next = self
                .markers
                .iter()
                .enumerate()
                .filter_map(|(index, marker)| rest.find(marker.as_str()).map(|at| (at, index)))
                .min();
            let Some((at, index)) = next else {
                break;
            };
            parts.push(serde_json::to_string(&rest[..at]).unwrap_or_default());
            parts.push(format!("String(__nbHoles[{index}])"));
            self.found[index] += 1;
            rest = &rest[at + self.markers[index].len()..];
        }
        parts.push(serde_json::to_string(rest).unwrap_or_default());
        self.edits.push((
            literal.span.start,
            literal.span.end,
            format!("({})", parts.join(" + ")),
        ));
    }

    fn visit_call_expression(&mut self, call: &oxc::ast::ast::CallExpression<'a>) {
        self.active = true;
        walk::walk_call_expression(self, call);
    }

    fn visit_assignment_expression(
        &mut self,
        assignment: &oxc::ast::ast::AssignmentExpression<'a>,
    ) {
        self.active = true;
        walk::walk_assignment_expression(self, assignment);
    }
}

/// The module a template compiles to: a function of its substitutions that
/// runs its script, with the script's top level made global.
fn module_text(template: &Template) -> String {
    format!(
        "export default function (__nbHoles) {{\n{}\n}}\n",
        crate::classic_script::globalize_as(
            &template.body,
            SourceType::cjs()
                .with_typescript(template.extension != "mjs")
                .with_jsx(template.extension == "tsx")
        )
    )
}

/// The virtual path of template `index` in a project: a TypeScript module
/// when it holds a TypeScript source's functions.
fn path(root: &Path, index: usize) -> PathBuf {
    let extension = TEMPLATES.with_borrow(|templates| {
        templates
            .get(index)
            .map_or("mjs", |template| template.extension)
    });
    root.join(format!(
        ".nativeboat/generated/script-template-{index}.{extension}"
    ))
}

/// The key a page finds template `index` by.
fn key(index: usize) -> String {
    format!("nativeboat-script-template-{index}.mjs")
}

/// The templates as scripts every renderer graph compiles: their keys and
/// virtual paths.
pub(crate) fn named_scripts(root: &Path) -> Vec<(String, PathBuf)> {
    (0..count())
        .map(|index| (key(index), path(root, index)))
        .collect()
}

/// The module source of a template's virtual path.
pub(crate) fn source(path: &Path) -> Option<ModuleSource> {
    let name = path.file_name()?.to_str()?;
    let (stem, extension) = name.strip_prefix("script-template-")?.split_once('.')?;
    if !["mjs", "ts", "mts", "tsx"].contains(&extension) {
        return None;
    }
    let index: usize = stem.parse().ok()?;
    if !path.parent()?.ends_with(".nativeboat/generated") {
        return None;
    }
    let text = TEMPLATES.with_borrow(|templates| templates.get(index).map(module_text))?;
    Some(ModuleSource {
        text,
        kind: ModuleKind::EsModule,
    })
}

/// Names the templates the build compiled, by the start of their text.
pub(crate) fn report() {
    TEMPLATES.with_borrow(|templates| {
        for template in templates {
            let start: String = template
                .quasis
                .first()
                .map(|quasi| quasi.trim_start().chars().take(60).collect())
                .unwrap_or_default();
            eprintln!("nativeboat: script template {start:?}");
        }
    });
}

/// The Rust that registers the templates with the runtime: each one's fixed
/// text and key.
pub(crate) fn registration() -> String {
    TEMPLATES.with_borrow(|templates| {
        if templates.is_empty() {
            return String::new();
        }
        let items: Vec<String> = templates
            .iter()
            .enumerate()
            .map(|(index, template)| format!("(&{:?}, {:?})", template.quasis, key(index)))
            .collect();
        format!(
            "{{ static TEMPLATES: ::nativeboat_native::web::ScriptTemplates = &[{}]; ::nativeboat_native::web::register_script_templates(TEMPLATES); }} ",
            items.join(", ")
        )
    })
}

#[cfg(test)]
mod tests;
