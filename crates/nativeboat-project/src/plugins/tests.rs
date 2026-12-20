use super::*;
use crate::tests::fixture::Fixture;

const TSCONFIG: &str = r#"{
  // The extension's own build emits src/ into out/.
  "extends": "../tsconfig.base.json",
  "compilerOptions": { "rootDir": "./src", "outDir": "./out" },
  "include": ["src/**/*"]
}"#;

fn sources(entries: &[Entry], root: &Path) -> Vec<(String, Vec<String>)> {
    entries
        .iter()
        .map(|entry| {
            (
                crate::relative(root, &entry.source),
                entry.runtime_paths.clone(),
            )
        })
        .collect()
}

#[test]
fn plugin_mains_compile_from_the_sources_their_tsconfig_emits() {
    let fixture = Fixture::new(&[
        (
            "plugins/tsconfig.base.json",
            r#"{"compilerOptions": {"strict": true}}"#,
        ),
        // Emitted by its own build: `./out/main` is src/main.ts.
        (
            "plugins/git/package.json",
            r#"{"name": "git", "main": "./out/main"}"#,
        ),
        ("plugins/git/tsconfig.json", TSCONFIG),
        ("plugins/git/src/main.ts", "export function activate() {}"),
        // A client and a server package, each with its own configuration;
        // the server's root comes from its include pattern.
        (
            "plugins/json/package.json",
            r#"{"name": "json", "main": "./client/out/node/client"}"#,
        ),
        (
            "plugins/json/client/tsconfig.json",
            r#"{"compilerOptions": {"rootDir": "./src", "outDir": "./out"}}"#,
        ),
        ("plugins/json/client/src/node/client.ts", "export {}"),
        (
            "plugins/json/server/package.json",
            r#"{"name": "server", "main": "./out/node/server"}"#,
        ),
        (
            "plugins/json/server/tsconfig.json",
            r#"{"compilerOptions": {"outDir": "./out"}, "include": ["src/**/*.ts"]}"#,
        ),
        ("plugins/json/server/src/node/server.ts", "export {}"),
        // Shipped JavaScript is its own source; a folder main is its index.
        ("plugins/plain/package.json", r#"{"main": "lib"}"#),
        ("plugins/plain/lib/index.js", "module.exports = 1;"),
        // No main: declarative packages have no code.
        ("plugins/theme/package.json", r#"{"name": "theme"}"#),
        // Left out by an exclusion, and dependencies are never plugins.
        ("plugins/tests-a/package.json", r#"{"main": "./out/a"}"#),
        (
            "plugins/git/node_modules/dep/package.json",
            r#"{"main": "index.js"}"#,
        ),
        ("plugins/git/node_modules/dep/index.js", ""),
        // A main with nothing to compile from.
        ("plugins/broken/package.json", r#"{"main": "./out/gone"}"#),
    ]);
    let root = fixture.root();
    let (entries, warnings) = entries(
        root,
        &["plugins/*".to_owned(), "!plugins/tests-*".to_owned()],
    );
    assert_eq!(
        sources(&entries, root),
        [
            (
                "plugins/git/src/main.ts".to_owned(),
                vec![
                    "plugins/git/out/main.js".to_owned(),
                    "plugins/git/out/main".to_owned()
                ]
            ),
            (
                "plugins/json/client/src/node/client.ts".to_owned(),
                vec![
                    "plugins/json/client/out/node/client.js".to_owned(),
                    "plugins/json/client/out/node/client".to_owned()
                ]
            ),
            (
                "plugins/json/server/src/node/server.ts".to_owned(),
                vec![
                    "plugins/json/server/out/node/server.js".to_owned(),
                    "plugins/json/server/out/node/server".to_owned()
                ]
            ),
            (
                "plugins/plain/lib/index.js".to_owned(),
                vec![
                    "plugins/plain/lib/index.js".to_owned(),
                    "plugins/plain/lib/index".to_owned()
                ]
            ),
        ]
    );
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("plugins/broken"), "{warnings:?}");
    // Without patterns nothing is a plugin.
    assert!(super::entries(root, &[]).0.is_empty());
}

#[test]
fn plugin_sources_compile_to_commonjs_as_their_tsconfig_module_says() {
    let fixture = Fixture::new(&[
        (
            "base.json",
            r#"{"compilerOptions": {"module": "commonjs"}}"#,
        ),
        ("a/tsconfig.json", r#"{"extends": "../base.json"}"#),
        ("a/src/main.ts", ""),
        ("b/package.json", r#"{"type": "module"}"#),
        (
            "b/tsconfig.json",
            r#"{"compilerOptions": {"module": "nodenext"}}"#,
        ),
        ("b/src/main.ts", ""),
        ("c/package.json", r#"{"name": "c"}"#),
        (
            "c/tsconfig.json",
            r#"{"compilerOptions": {"module": "NodeNext"}}"#,
        ),
        ("c/src/main.ts", ""),
        (
            "d/tsconfig.json",
            r#"{"compilerOptions": {"module": "es2020"}}"#,
        ),
        ("d/src/main.ts", ""),
        ("e/src/main.ts", ""),
    ]);
    let root = fixture.root();
    let emits = |name: &str| emits_commonjs(root, &root.join(name).join("src/main.ts"));
    assert!(emits("a"));
    assert!(!emits("b"));
    assert!(emits("c"));
    assert!(!emits("d"));
    assert!(!emits("e"));
}

#[test]
fn plugin_settings_are_lists_of_globs() {
    assert_eq!(
        patterns(&serde_json::json!(["a/*", "!a/b"])),
        Some(vec!["a/*".to_owned(), "!a/b".to_owned()])
    );
    assert_eq!(patterns(&serde_json::json!("a/*")), None);
    assert_eq!(patterns(&serde_json::json!(["a", 1])), None);
}

/// The packages an excluding pattern leaves out are neither plugins nor,
/// as `excluded` gives them, files the application ships.
#[test]
fn excluded_plugin_folders_are_left_out() {
    let fixture = Fixture::new(&[
        ("plugins/git/package.json", r#"{"name": "git"}"#),
        ("plugins/chat/package.json", r#"{"name": "chat"}"#),
        ("plugins/tests/package.json", r#"{"name": "tests"}"#),
        ("other/package.json", r#"{"name": "other"}"#),
    ]);
    let root = fixture.root();
    let patterns = [
        "plugins/*".to_owned(),
        "!plugins/chat".to_owned(),
        "!plugins/t*".to_owned(),
    ];
    let named = |folders: Vec<PathBuf>| -> Vec<String> {
        folders
            .iter()
            .map(|folder| crate::relative(root, folder))
            .collect()
    };
    assert_eq!(named(packages(root, &patterns)), ["plugins/git"]);
    assert_eq!(
        named(excluded(root, &patterns)),
        ["plugins/chat", "plugins/tests"]
    );
    assert!(excluded(root, &["plugins/*".to_owned()]).is_empty());
}

#[test]
fn forked_modules_are_found_by_the_paths_programs_start_them_by() {
    let fixture = Fixture::new(&[
        (
            "ext/node_modules/server/dist/node/workerMain.js",
            "process.send('ready');",
        ),
        ("ext/tsconfig.base.json", "{}"),
        ("ext/lsp/tsconfig.json", TSCONFIG),
        ("ext/lsp/src/main.ts", "process.send('ready');"),
    ]);
    let root = fixture.root();
    let entries: Vec<Entry> = [
        "ext/node_modules/server/dist/node/workerMain",
        "ext/lsp/out/main.js",
    ]
    .iter()
    .filter_map(|path| module_entry(root, path))
    .collect();
    assert_eq!(
        sources(&entries, root),
        [
            (
                "ext/node_modules/server/dist/node/workerMain.js".to_owned(),
                vec![
                    "ext/node_modules/server/dist/node/workerMain.js".to_owned(),
                    "ext/node_modules/server/dist/node/workerMain".to_owned()
                ]
            ),
            (
                "ext/lsp/src/main.ts".to_owned(),
                vec![
                    "ext/lsp/out/main.js".to_owned(),
                    "ext/lsp/out/main".to_owned()
                ]
            ),
        ]
    );
    assert!(module_entry(root, "ext/missing").is_none());
}

#[test]
fn named_scripts_are_found_from_their_sources() {
    let fixture = Fixture::new(&[
        ("ext/media/plain.js", "export const plain = 1;"),
        ("ext/preview-src/index.ts", "export const preview = 1;"),
    ]);
    let root = fixture.root();
    let items = serde_json::json!([
        "ext/media/plain.js",
        {"path": "ext/media/index.js", "source": "ext/preview-src/index.ts"},
        "ext/media/missing.js"
    ]);
    let mut warnings = Vec::new();
    let (scripts, _) = crate::named_scripts(root, items.as_array().unwrap(), &mut warnings);
    let named: Vec<(String, String)> = scripts
        .iter()
        .map(|(path, source)| (path.clone(), crate::relative(root, source)))
        .collect();
    assert_eq!(
        named,
        [
            (
                "ext/media/plain.js".to_owned(),
                "ext/media/plain.js".to_owned()
            ),
            (
                "ext/media/index.js".to_owned(),
                "ext/preview-src/index.ts".to_owned()
            ),
        ]
    );
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

/// Files a manifest contributes by relative path that are missing are the
/// ones its own build makes; existing files, globs, absolute paths and
/// scripts emitted from TypeScript sources are not.
#[test]
fn missing_contributions_are_files_the_package_build_makes() {
    let fixture = Fixture::new(&[
        (
            "plugins/math/package.json",
            r#"{"name": "math", "contributes": {
                "markdown.previewStyles": ["./notebook-out/katex.min.css", "./preview-styles/index.css"],
                "notebookRenderer": [{"entrypoint": {"path": "./notebook-out/katex.js"}}],
                "grammars": [{"path": "./syntaxes/*.json"}],
                "renderer": "./out/renderer.js",
                "icon": "https://example.com/icon.png"
            }}"#,
        ),
        ("plugins/math/preview-styles/index.css", "p {}"),
        (
            "plugins/math/tsconfig.json",
            r#"{"compilerOptions": {"rootDir": "./src", "outDir": "./out"}}"#,
        ),
        ("plugins/math/src/renderer.ts", "export {};"),
    ]);
    let root = fixture.root();
    let packages = packages(root, &["plugins/*".to_owned()]);
    assert_eq!(packages, [root.join("plugins").join("math")]);
    assert_eq!(
        missing_contributions(&packages[0]),
        ["./notebook-out/katex.js", "./notebook-out/katex.min.css"]
    );
}
