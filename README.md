# DMM

A small Deadlock mod manager for Windows: one `.exe`, nothing to install.

## Use

Run `dmm.exe`. It finds Deadlock through Steam, or asks once.

- Drop `.vpk`, `.zip`, `.7z` or `.rar` files on the window, or install from Browse.
- Higher in the list wins when two mods change the same files.
- Close Deadlock before changing anything.

Windows may warn about an unknown publisher because the file isn't signed: choose "More info", then "Run anyway".

Your library lives in `%LOCALAPPDATA%\DMM`, including backups of `gameinfo.gi`.

## Build

```
cargo build --release
```

From Linux: `cargo build --release --target x86_64-pc-windows-gnu` (needs mingw-w64).
`cargo test` runs the core tests.

RAR support uses the UnRAR source, under its own license (free to use for extraction).

## Measure

On your own PC, this writes startup time and memory to a file and closes after two seconds:

```
set DMM_TIMING=%TEMP%\dmm-timing.txt && dmm.exe
```
