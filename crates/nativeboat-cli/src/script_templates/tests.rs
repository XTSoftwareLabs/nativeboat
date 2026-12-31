use super::*;

fn quasis(parts: &[&str]) -> Vec<String> {
    parts.iter().map(|part| (*part).to_owned()).collect()
}

/// A template that builds a script, as VS Code's webview host builds the one
/// that defines `acquireVsCodeApi`: substitutions in strings become string
/// parts, and those standing for expressions are evaluated.
#[test]
fn scripts_compile_with_their_substitutions() {
    let body = script_body(&quasis(&[
        "\n globalThis.acquireApi = (function() {\n  const post = window.parent['",
        "'].bind(window.parent);\n  let state = ",
        ";\n  return () => ({ post, multiple: !",
        ", state });\n })();\n",
    ]))
    .unwrap();
    assert!(
        body.contains("window.parent[(\"\" + String(__nbHoles[0]) + \"\")]"),
        "{body}"
    );
    assert!(
        body.contains("let state = __nbTemplateHole(__nbHoles[1]);"),
        "{body}"
    );
    assert!(
        body.contains("multiple: !__nbTemplateHole(__nbHoles[2])"),
        "{body}"
    );
}

/// Templates of other text, short ones, and scripts whose substitutions are
/// names or keys are not script templates.
#[test]
fn other_templates_are_not_scripts() {
    for parts in [
        &[
            "<div class=\"",
            "\">hello world, how are things going today</div>",
        ][..],
        &["", "px"],
        &["const ", " = call(1);\nconsole.log('a value long enough');"],
        &[
            "const value = object.",
            ";\nconsole.log('a value long enough to count');",
        ],
        &[
            "// a comment about ",
            "\nconsole.log('a value long enough to count');",
        ],
    ] {
        assert_eq!(script_body(&quasis(parts)), None, "{parts:?}");
    }
}

/// Sources are scanned while the renderer graphs compile, and each
/// template becomes a module that every graph can load by its key.
#[test]
fn scanned_templates_become_modules() {
    let root = Path::new("C:/app");
    scanning(true);
    let before = count();
    // Only sources that make script elements are scanned.
    scan(
        Path::new("C:/app/style.js"),
        "export const make = (name) => `\\n window[\"${name}\"] = function () { return 0; };\\n console.log('styled');\\n`;",
    );
    assert_eq!(count(), before);
    scan(
        Path::new("C:/app/page.js"),
        "export const make = (name) => `\\n window[\"${name}\"] = function () { return 1; };\\n console.log('defined');\\n`;\nexport const element = () => document.createElement('script');",
    );
    scanning(false);
    assert_eq!(count(), before + 1);
    let (key, path) = named_scripts(root).pop().unwrap();
    assert!(key.starts_with("nativeboat-script-template-"));
    let module = source(&path).unwrap();
    assert!(
        module
            .text
            .starts_with("export default function (__nbHoles) {")
    );
    assert!(registration().contains("register_script_templates"));
    // Without scanning, sources are not read for templates.
    scan(
        Path::new("C:/app/other.js"),
        "export const other = (n) => `\\n window[\"${n}\"] = function () { return 2; };\\n console.log('other');\\n`;",
    );
    assert_eq!(count(), before + 1);
}

/// A document's inline scripts are templates of their own, as VS Code's
/// release notes write them into their webview's HTML: a script element's
/// text with the substitutions inside it, whether or not the source makes
/// script elements, and a function substitution may be the function's
/// `toString()`. Scripts with a source or of another type are not.
#[test]
fn inline_scripts_of_documents_are_templates() {
    let root = Path::new("C:/app");
    scanning(true);
    let before = count();
    scan(
        Path::new("C:/app/notes.ts"),
        "function paint(target: Document) {\n  target.title = 'painted';\n}\nexport const page = (nonce: string, on: boolean, extra: string) => `<!DOCTYPE html>\n<html><head><script src=\"${nonce}.js\"></script><script type=\"text/template\">${nonce} (x);</script></head>\n<body><h1>Notes</h1>\n<SCRIPT nonce=\"${nonce}\">\n  const box = document.createElement('input');\n  box.checked = ${on};\n  (${paint.toString()})(document);\n</SCRIPT>\n<script>${extra}</script><scripted></scripted></body></html>`;\nexport const short = (id: string) => `(${paint.toString()})(document, ${id});`;\n",
    );
    scanning(false);
    assert_eq!(count(), before + 2);
    let texts: Vec<String> = named_scripts(root)
        .iter()
        .skip(before)
        .map(|(_, path)| source(path).unwrap().text)
        .collect();
    // Its top level is global, TypeScript and all.
    assert!(
        texts[0].contains("globalThis.box.checked = __nbTemplateHole(__nbHoles[0]);"),
        "{}",
        texts[0]
    );
    assert!(
        texts[0].contains("((function paint(target: Document) {"),
        "{}",
        texts[0]
    );
    assert!(texts[1].contains("((function paint("), "{}", texts[1]);
    // Text that looks like a marker but is none stays text.
    assert_eq!(
        split_holes("a __nbHole1__ b __nbHolex c __nbHole2"),
        (
            vec!["a ".to_owned(), " b __nbHolex c __nbHole2".to_owned()],
            vec![1]
        )
    );
    // A document whose script never ends, or whose tag never closes.
    assert!(inline_scripts(&quasis(&["<script>const a = 1;"])).is_empty());
    assert!(inline_scripts(&quasis(&["<script"])).is_empty());
    assert!(inline_scripts(&quasis(&["<script async"])).is_empty());
}

/// A template that runs a function from its source, as VS Code's notebook
/// webview preloads: the substitution compiles as the function itself, in
/// a TypeScript module when the source is TypeScript, and sources that make
/// no script elements count only for such templates.
#[test]
fn functions_run_from_their_source_compile_as_themselves() {
    let root = Path::new("C:/app");
    scanning(true);
    let before = count();
    scan(
        Path::new("C:/app/preloads.ts"),
        "async function preloads(context: { a: number }) {\n  console.log(context.a);\n}\nexport const label = (name: string) => `${name} (${name.length})`;\nexport const script = (data: string) => `\n  const __import = (x) => import(x);\n  (${preloads})(JSON.parse(decodeURIComponent(\"${data}\")))\n`;\n",
    );
    scanning(false);
    assert_eq!(count(), before + 1);
    let (_, path) = named_scripts(root).pop().unwrap();
    // As the source's own extension: `.ts` allows `<T>() => {}`.
    assert_eq!(path.extension().unwrap(), "ts");
    let module = source(&path).unwrap();
    assert!(
        module
            .text
            .contains("(async function preloads(context: { a: number }) {"),
        "{}",
        module.text
    );
    assert!(
        module.text.contains("String(__nbHoles[1])"),
        "{}",
        module.text
    );
    // Function expressions and arrows count too; other names do not.
    let functions = [Some("(x) => x + 1".to_owned()), None];
    let body = script_body_running(
        &quasis(&["\n  const run = (", ");\n  console.log(run(", "));\n"]),
        &functions,
    )
    .unwrap();
    assert!(body.contains("const run = (((x) => x + 1));"), "{body}");
    assert!(body.contains("__nbTemplateHole(__nbHoles[1])"), "{body}");
}
