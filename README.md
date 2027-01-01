# DMM

A small Deadlock mod manager for Windows: one `.exe`, nothing to install.

## Use

Download `dmm.exe` from [Releases](https://github.com/realmwyi/dmm/releases/latest) and run it. It finds Deadlock through Steam, or asks once.

- Drop `.vpk`, `.zip`, `.7z` or `.rar` files on the window, or install from Browse.
- Higher in the list wins when two mods change the same files.
- Close Deadlock before changing anything.

Windows may warn about an unknown publisher because the file isn't signed: choose "More info", then "Run anyway".

Your library lives in `%LOCALAPPDATA%\DMM`, including backups of `gameinfo.gi`.

Mods and a custom `gameinfo.gi` that were there before are identified if possible, or show up as "Unknown". They keep working untouched until you add them.

## What it touches

- Writes: `%LOCALAPPDATA%\DMM`, and in the Deadlock folder only `game\citadel\addons` and `game\citadel\gameinfo.gi`. "Save to file" writes where you choose.
- Reads besides that: Steam's location and library list, the names of running programs (to see if Deadlock is open), files you add, and Deadlock Mod Manager's library if you import it.
- Internet: `gamebanana.com`, when you browse, install or check for updates. On the first run only, if mods are already in the game, their SHA-256 checksums are sent to `api.deadlockmods.app` to find out which mods they are. No files or names are sent.
- Downloads are matched against GameBanana's checksum and virus scan result. Only `.vpk` files, or `gameinfo.gi` for configs, are unpacked. Nothing downloaded is ever run.

## Build

```
cargo build --release
```

From Linux: `cargo build --release --target x86_64-pc-windows-gnu` (needs mingw-w64).
`cargo test` runs the core tests.

To release, raise the version in `Cargo.toml` and describe it in `CHANGES.md`. Once that is on `main` and the tests pass, GitHub publishes it.

`src/stock.bin` lists the settings Valve has shipped, used to spot custom `gameinfo.gi` files. `examples/stock.rs` rebuilds it.

RAR support uses the UnRAR source, under its own license (free to use for extraction).

## Measure

On your own PC, this writes startup time and memory to a file and closes after two seconds:

```
set DMM_TIMING=%TEMP%\dmm-timing.txt && dmm.exe
```
