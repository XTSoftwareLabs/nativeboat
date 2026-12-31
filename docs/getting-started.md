# Getting started

## Install

Download `nativeboat-<version>-windows-x64.zip` from the
[releases page](https://github.com/XTSoftwareLabs/nativeboat/releases),
extract it into a folder, for example `C:\Tools\nativeboat`, and add the
folder to your user `PATH`. Then check it in a new terminal:

```powershell
nativeboat --version
```

## Prepare your project

Install the project's dependencies as you would for an Electron build:

```powershell
cd C:\src\my-app
npm install          # or pnpm install, yarn
```

## Check your project

```powershell
nativeboat analyze
```

Reports which Electron, Node.js and web features the project uses and how
well each is supported, with where each is used. Add `--json` for a JSON
report. [Compatibility](compatibility.md) lists the features and their support levels.

## Build

```powershell
nativeboat build
```

Writes `<productName>.exe` into the project's output folder (`dist` unless
the project's electron-builder configuration names another). Run it like any
Windows program.

| Option | Meaning |
| --- | --- |
| `--out <DIR>` | the output folder; a relative path is read from the project folder |
| `--sign <COMMAND>` | signs the executable; see [Signing](#signing) |
| `--installer <DIR>` | where the installer and its update metadata go; see [Installers and updates](#installers-and-updates) |
| `--config <FILE>` | a settings file for the native build, such as where its updates are published; see [Installers and updates](#installers-and-updates) |
| `--work-dir <DIR>` | where build copies of projects are kept |

Both commands take the project folder as an argument and default to the
current folder:

```powershell
nativeboat build C:\src\my-app --out C:\builds\my-app
```

If the project's packaging script builds something before packaging, such as
a helper program, `nativeboat build` runs those steps too, so install the
tools they need.

### Signing

`{file}` in the command stands for the executable:

```powershell
nativeboat build --sign "signtool sign /a /fd SHA256 /tr http://timestamp.digicert.com /td SHA256 {file}"
```

## Debug

Start the application from a terminal to see its console output and errors:

```powershell
Start-Process dist\MyApp.exe -NoNewWindow -Wait
```

[Diagnostics](diagnostics.md) lists the environment variables that make a
compiled application trace what it does, such as exceptions, IPC messages,
input, layout and painting.

## Distribute your application

Ship the contents of the output folder. No runtime installer is needed.
Keep the `THIRD-PARTY-NOTICES.txt` file the build writes next to the
executable: it holds the copyright notices and licenses of the code that
NativeBoat compiles into your application. NativeBoat itself is under the
[MIT license](../LICENSE) and places no other conditions on your
application.

## Installers and updates

Applications that update themselves with electron-updater keep working:
the build writes `resources\app-update.yml` beside the executable from
electron-builder's `publish` settings, as electron-builder does, and makes a
Windows installer with the update metadata electron-updater reads
(`latest.yml`, or the channel's file) in `<out>-setup`, or in the folder
`--installer` names. Publish both files where the feed points, and
electron-updater downloads and installs the new version. No `.blockmap` is
written, so each update downloads the whole installer.

Native builds are usually published apart from Electron builds, so give
them their own feed. It takes the same settings as electron-builder's
`publish`. To leave the project unchanged, put it in a settings file and
name the file with `--config`:

```json
{
  "publish": { "provider": "github", "owner": "me", "repo": "my-app-native" }
}
```

```powershell
nativeboat build path\to\electron-app --config nativeboat.json
```

Or put it in package.json:

```json
"nativeboat": {
  "publish": { "provider": "github", "owner": "me", "repo": "my-app-native" }
}
```

The settings file comes first. Without either, the native build checks the
Electron builds' feed, and the build warns about it. `"publish": null` turns
updates off.

The installer installs for the current user into
`%LOCALAPPDATA%\Programs\<name>`, or into the folder `/D=` names, with Start
menu and desktop shortcuts, an uninstaller and an entry in Installed apps.
It takes `/S` to install silently. An update installs into the folder the
running application is in, after it exits. The installer installs in one
click: the NSIS settings for the license page, the installation folder page
and all-users installs are not used.

## Plugin packages

Some applications ship packages that they load by path while they run, such
as an editor's built-in extensions, so the build cannot find them by
following imports. Name their folders with globs in the `plugins` setting,
in the settings file `--config` names or in package.json's `nativeboat` key.
A `!` before a glob leaves folders out:

```json
{
  "plugins": ["extensions/*", "!extensions/*-test"]
}
```

The `main` module of each package in those folders, and of packages nested
in them, is compiled with the application and loads when the application
requires or imports its path. A package with its own `package.json` and
lockfile gets its dependencies installed first. A package whose own build
has not run is compiled from the TypeScript sources its `tsconfig.json`
names.

## Frame documents and forked modules

Three more settings name files the build cannot find by following imports,
in the same places as `plugins`:

```json
{
  "documents": ["src/webview/pre/*.html"],
  "forks": ["extensions/markdown/node_modules/md-server/dist/node/main"]
}
```

`documents` takes file globs of HTML documents that the application shows
in `<iframe>` elements by URLs it builds while it runs. Those documents are
compiled like pages.

`scripts` names scripts that pages load by URLs they build while they run,
such as the `<script src>` of HTML the application generates. Give a path,
or a `path` that the URLs end with and the `source` it is compiled from
when the application's own build makes the file:

```json
{
  "scripts": [
    { "path": "extensions/markdown/media/index.js", "source": "extensions/markdown/preview-src/index.ts" }
  ]
}
```

Every page can load a named script, so each script is compiled with the
scripts of every page. Add `pages`, file globs of the HTML pages and
documents that load it, and it is compiled only with theirs. This keeps a
large library that only one document loads out of the other pages:

```json
{ "path": "extensions/markdown/media/index.js", "source": "extensions/markdown/preview-src/index.ts", "pages": ["src/webview/pre/*.html"] }
```

`forks` takes the paths of modules that the application starts with
`fork()` by paths it builds while it runs, such as a plugin's language
server. A path may leave out `.js` and may name a file that a
`tsconfig.json` emits from a TypeScript source. Plugin packages' `main`
modules need no entry: they can already be forked.

## A child executable

Windows starts no executable of 2 GB or more. An application with very much
code, such as an editor with many built-in extensions, can give the code
that only its child processes run an executable of its own:

```json
{ "childExecutable": true }
```

The build then makes `<productName>-node.exe` beside the application's
executable. Forked modules and plugins run in it, with everything they
reach; the application's own executable leaves out what only they reach.

## The application icon

The executable and its windows take electron-builder's `win.icon` (or
`icon`). An application whose packaging sets its icon elsewhere, such as a
gulp build, names it with `icon`, an `.ico` file or a PNG image of at most
256x256 pixels:

```json
{ "icon": "resources/win32/code.ico" }
```

`"nativeboat": {"icon": ...}` in package.json does the same.

## WebAssembly

The program runs the WebAssembly modules it loads with an interpreter. A
module whose code runs often, such as a syntax highlighter's regular
expression engine, can be compiled ahead of time instead: `webAssembly`
takes the paths of the `.wasm` files the application ships.

```json
{ "webAssembly": ["node_modules/vscode-oniguruma/release/onig.wasm"] }
```

The program still loads and instantiates the module itself; instances of a
listed module run its compiled functions. Functions that use references
(`ref.func`, `table.get`, `externref` values and the like) stay
interpreted, and the two kinds call each other. A module the program loads
whose bytes differ from the file the build compiled runs interpreted.

## Build steps

The build runs what the packaging script runs before it packages, such as
generating resources. When part of that pipeline is not a package script,
`steps` names shell commands to run first, in the project, in order. A
failing command fails the build. An editor whose packaging downloads some
of its built-in extensions might take:

```json
{
  "steps": ["npm run download-builtin-extensions", "node scripts/place-extensions.js"]
}
```
