# NativeBoat

[![CI](https://github.com/XTSoftwareLabs/nativeboat/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/XTSoftwareLabs/nativeboat/actions/workflows/ci.yml)
[![Release](https://github.com/XTSoftwareLabs/nativeboat/actions/workflows/release.yml/badge.svg)](https://github.com/XTSoftwareLabs/nativeboat/actions/workflows/release.yml)
[![Latest release](https://img.shields.io/github/v/release/XTSoftwareLabs/nativeboat?include_prereleases&sort=semver)](https://github.com/XTSoftwareLabs/nativeboat/releases)
[![License: MIT](https://img.shields.io/badge/license-MIT-blue.svg)](LICENSE)
![Platform: Windows x64](https://img.shields.io/badge/platform-Windows%20x64-0078d4.svg)
![Rust 1.96](https://img.shields.io/badge/rust-1.96-orange.svg)

NativeBoat compiles an Electron application into a native Windows executable.
It takes your project as it is: its JavaScript or TypeScript, HTML, CSS and
installed dependencies. The executable it builds runs without Chromium,
WebView2, Node.js or a JavaScript engine.

You don't change your project, and you can keep building the Electron version
from the same repository.

> NativeBoat is in alpha. Check [Compatibility](docs/compatibility.md) for
> what works today, and run `nativeboat analyze` on your project before you
> build it.

## Download and install

1. Download `nativeboat-<version>-windows-x64.zip` from the
   [releases page](https://github.com/XTSoftwareLabs/nativeboat/releases).
2. Extract it into a folder such as `C:\Tools\nativeboat`.
3. Add that folder to your user `PATH` and open a new terminal.

Check the installation:

```powershell
nativeboat --version
```

### Requirements

- Windows 10 version 1607 or later, or Windows 11, on x64. Compiled
  applications have the same requirement.
- Node.js and your project's package manager, to install the project's
  dependencies.
- Any tools your project's own build scripts use.

You don't need Visual Studio, the Windows SDK or a Rust installation: the
download brings everything NativeBoat needs to build an application.

## Compile an application

From your Electron project's folder:

```powershell
npm install             # or pnpm install, yarn: as for an Electron build
nativeboat analyze      # report what the project uses and how well it is supported
nativeboat build        # writes dist\<productName>.exe
dist\<productName>.exe
```

## Build in GitHub Actions

The [NativeBoat Build action](https://github.com/XTSoftwareLabs/nativeboat-action)
downloads a NativeBoat release and builds your project on a Windows runner:

```yaml
jobs:
  build:
    runs-on: windows-latest
    steps:
      - uses: actions/checkout@v7
      - uses: actions/setup-node@v7
        with:
          node-version: '22'
      - uses: XTSoftwareLabs/nativeboat-action@v1
        id: nativeboat
        with:
          project-path: .        # the Electron project's folder
          analyze: 'true'        # print the support report first
      - uses: actions/upload-artifact@v7
        with:
          name: native-windows
          path: ${{ steps.nativeboat.outputs.output-path }}
```

If the project's dependencies aren't installed, NativeBoat installs them with
the project's package manager, so set that up too (for example
`pnpm/action-setup` for a pnpm project). Upload the whole output folder: the
executable needs the files next to it. The action's
[README](https://github.com/XTSoftwareLabs/nativeboat-action#readme) lists
its inputs, such as `version` to pin a NativeBoat release and `sign` to sign
the executable, and its outputs.

## Example

[MarkText Native for Windows](https://github.com/XTSoftwareLabs/marktext-native-win)
builds the [MarkText](https://github.com/marktext/marktext) Markdown editor
from its unchanged source with the action:

```yaml
      - uses: actions/checkout@v7
        with:
          repository: marktext/marktext
          ref: v0.20.0
          path: marktext
      - uses: pnpm/action-setup@v6
        with:
          package_json_file: marktext/package.json
      - uses: actions/setup-node@v7
        with:
          node-version: '22.21.1'
      - uses: XTSoftwareLabs/nativeboat-action@v1.0.1
        id: nativeboat
        with:
          project-path: marktext/packages/desktop
          output-path: ${{ github.workspace }}/native-dist
          analyze: 'true'
```

Its [build workflow](https://github.com/XTSoftwareLabs/marktext-native-win/blob/main/.github/workflows/build.yml)
then zips the output folder and uploads it, and compares the native
executable with the official Electron build: download size, startup time,
memory and processes. Its
[release workflow](https://github.com/XTSoftwareLabs/marktext-native-win/blob/main/.github/workflows/release.yml)
publishes that ZIP as a GitHub release.

## Documentation

- [Getting started](docs/getting-started.md): installing, building, signing,
  installers and automatic updates.
- [Compatibility](docs/compatibility.md): the Electron, Node.js and web
  features NativeBoat supports.
- [How NativeBoat works](docs/how-it-works.md): how an Electron app becomes
  a native program.
- [Diagnostics](docs/diagnostics.md): tracing and profiling a compiled
  application.
- [Changelog](CHANGELOG.md).

## Build from source

NativeBoat is written in Rust. See [CONTRIBUTING.md](CONTRIBUTING.md) to build
it, run its tests and make a release package.

## License

NativeBoat is open source under the [MIT license](LICENSE).

It includes and builds with third-party software that keeps its own licenses;
see [THIRD-PARTY-NOTICES.md](THIRD-PARTY-NOTICES.md). Every application
NativeBoat builds embeds the notices of the code it contains, and the build
writes them to `THIRD-PARTY-NOTICES.txt` next to the executable: include that
file when you distribute the application.
