# Release packaging

This directory contains the local packaging scripts for SlipSurface2D. They create a
self-contained folder and archive under `release/artifacts/`; binaries and archives are **not**
committed to Git.

## Windows

From the repository root:

```powershell
./release/build.ps1
```

## Linux / macOS

From the repository root:

```sh
sh ./release/build.sh
```

Both scripts:

1. read the workspace version from `Cargo.toml`,
2. build the GUI binary `slipsurface2d` and the headless console binary `slipsurface2d-cli`,
3. stage them under `release/artifacts/v<version>/<platform>/`,
4. write `SHA256SUMS.txt` and create a `.zip` (Windows) or `.tar.gz` (Linux/macOS) archive.

The GitHub Actions release workflow uses the same `release/artifacts/<tag>/<platform>/`
layout when it attaches files to a GitHub release.

## Notes

- The console binary is built from the `ss2d-cli` crate and does not link eframe/egui.
- Linux binaries need the usual X11/Wayland/GL runtime libraries; the README lists the
  development packages needed to build them.
- There is no installer. Users download the archive/executables and run them directly.
