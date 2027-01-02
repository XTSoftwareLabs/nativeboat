// Times the TypeScript compiler and language service on a React component,
// as VS Code's TypeScript server runs them: creating a program (parsing the
// component, React's types and the DOM library), checking it, and answering
// completions, quick info and references. Runs under Node, or built by
// nativeboat as an Electron application without a window; prints the time
// of each round and the diagnostics, which both runs must agree on.
'use strict';

const fs = require('fs');
const path = require('path');
const ts = require('typescript');

const root = process.env.BENCH_ROOT || __dirname;
const rounds = Number(process.env.BENCH_ROUNDS || 3);
const lib = path.join(root, 'node_modules', 'typescript', 'lib');
const file = path.join(root, 'src', 'App.tsx');

const options = {
  target: ts.ScriptTarget.ES2022,
  module: ts.ModuleKind.ESNext,
  moduleResolution: ts.ModuleResolutionKind.Bundler,
  jsx: ts.JsxEmit.ReactJSX,
  strict: true,
  noEmit: true,
  lib: ['lib.es2022.d.ts', 'lib.dom.d.ts', 'lib.dom.iterable.d.ts'],
  types: [],
};

const now = () => Number(process.hrtime.bigint()) / 1e6;

function compilerHost() {
  const host = ts.createCompilerHost(options, true);
  host.getDefaultLibLocation = () => lib;
  host.getDefaultLibFileName = (settings) => path.join(lib, ts.getDefaultLibFileName(settings));
  return host;
}

function languageService() {
  const text = fs.readFileSync(file, 'utf8');
  const host = {
    getCompilationSettings: () => options,
    getScriptFileNames: () => [file],
    getScriptVersion: () => '1',
    getScriptSnapshot: (name) => {
      if (name === file) return ts.ScriptSnapshot.fromString(text);
      return fs.existsSync(name) ? ts.ScriptSnapshot.fromString(fs.readFileSync(name, 'utf8')) : undefined;
    },
    getCurrentDirectory: () => root,
    getDefaultLibFileName: (settings) => path.join(lib, ts.getDefaultLibFileName(settings)),
    fileExists: ts.sys.fileExists,
    readFile: ts.sys.readFile,
    readDirectory: ts.sys.readDirectory,
    directoryExists: ts.sys.directoryExists,
    getDirectories: ts.sys.getDirectories,
  };
  return { service: ts.createLanguageService(host, ts.createDocumentRegistry()), text };
}

function describe(diagnostic) {
  const message = ts.flattenDiagnosticMessageText(diagnostic.messageText, ' ');
  if (!diagnostic.file) return `TS${diagnostic.code}: ${message}`;
  const { line, character } = diagnostic.file.getLineAndCharacterOfPosition(diagnostic.start);
  return `${path.basename(diagnostic.file.fileName)}:${line + 1}:${character + 1} TS${diagnostic.code}: ${message}`;
}

function round(index) {
  const started = now();
  const program = ts.createProgram([file], options, compilerHost());
  const created = now();
  const diagnostics = ts.getPreEmitDiagnostics(program);
  const checked = now();
  const { service, text } = languageService();
  service.getSemanticDiagnostics(file);
  const served = now();
  const answers = [];
  for (const marker of ['setCount(', 'items.map(', 'dispatch({', 'useContext(', 'total.toFixed(']) {
    const position = text.indexOf(marker) + marker.length - 1;
    const completions = service.getCompletionsAtPosition(file, position, {});
    const info = service.getQuickInfoAtPosition(file, position - 1);
    const references = service.getReferencesAtPosition(file, position - 1);
    answers.push(`${marker} ${completions ? completions.entries.length : 0} ${info ? ts.displayPartsToString(info.displayParts).length : 0} ${references ? references.length : 0}`);
  }
  const answered = now();
  console.log(
    `round ${index}: program ${(created - started).toFixed(0)} ms, check ${(checked - created).toFixed(0)} ms, ` +
      `service ${(served - checked).toFixed(0)} ms, queries ${(answered - served).toFixed(0)} ms, ` +
      `total ${(answered - started).toFixed(0)} ms`,
  );
  return { diagnostics, answers, files: program.getSourceFiles().length };
}

function run() {
  console.log(`typescript ${ts.version}, ${rounds} rounds`);
  let last;
  for (let index = 1; index <= rounds; index++) last = round(index);
  console.log(`files ${last.files}, diagnostics ${last.diagnostics.length}`);
  for (const diagnostic of last.diagnostics) console.log(describe(diagnostic));
  for (const answer of last.answers) console.log(`answer ${answer}`);
  if (typeof process.cpuUsage === 'function') {
    const usage = process.cpuUsage();
    console.log(`cpu user ${(usage.user / 1000).toFixed(0)} ms, system ${(usage.system / 1000).toFixed(0)} ms`);
  }
  // The peak resident set (maxRSS is in kilobytes) and what stays resident
  // at the end.
  if (typeof process.resourceUsage === 'function' && typeof process.memoryUsage === 'function') {
    const peak = process.resourceUsage().maxRSS / 1024;
    const now = process.memoryUsage().rss / 1024 / 1024;
    console.log(`memory peak ${peak.toFixed(0)} MB, at the end ${now.toFixed(0)} MB`);
  }
}

let electron = null;
if (process.versions.electron) electron = require('electron');
const start = () => {
  try {
    run();
  } finally {
    if (electron && electron.app) electron.app.quit();
  }
};
if (electron && electron.app) electron.app.whenReady().then(start);
else start();
