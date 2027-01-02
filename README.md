# DMM

Deadlock Mod Manager built to use the lowest resources possible. (Currently 5-10 MB ram, 2 MB on disk, 0%-0.1% CPU, launch time 40-60ms)
- Fully vibecoded, but security and functionality is a big priority in every prompt ^_^
- Download instantly in releases page, pre-releases are less tested but work
- Has most important features other mod managers have
- Rest of bio written by Claude

## Use

Download `dmm.exe` from [Releases](https://github.com/realmwyi/dmm/releases/latest) and run it. It finds Deadlock through Steam, or asks once.

- Drop `.vpk`, `.zip` or `.7z` files on the window, or install from Browse.
- Higher in the list wins when two mods change the same files.
- Crosshair makes, loads and copies the game's own `DL.` codes.
- RAR files aren't supported. Extract them and add the `.vpk` inside.
- Close Deadlock before changing anything.

Windows may warn about an unknown publisher because the file isn't signed: choose "More info", then "Run anyway".

Your library lives in `%LOCALAPPDATA%\DMM`, including backups of `gameinfo.gi` and Deadlock's crosshair settings.

Mods and a custom `gameinfo.gi` that were there before keep working untouched until you add them. On the first run you can look up the names of those mods, or name them yourself. Naming one only saves the name.

## What it touches

- Writes: `%LOCALAPPDATA%\DMM`, and in the Deadlock folder only `game\citadel\addons` and `game\citadel\gameinfo.gi`. Applying a crosshair changes only the crosshair lines in Deadlock's `citadel_hero_settings.lst`, in your Steam account's `userdata` folder and in `game\citadel\cfg`. "Save to file" writes where you choose.
- Reads besides that: Steam's location and library list, the names of running programs (to see if Deadlock is open), files you add, and Deadlock Mod Manager's library if you import it.
- Internet: `gamebanana.com`, when you browse, install or check for updates. Only if you choose "Look up names" on the first run, the SHA-256 checksums of mods that were already in the game are sent to `api.deadlockmods.app`, and the pages of the mods it recognizes are read from GameBanana. Your files, their names and the names you type are never sent.
- Downloads are matched against GameBanana's checksum and virus scan result. Only `.vpk` files, or `gameinfo.gi` for configs, are unpacked. Nothing downloaded is ever run.
- Crashes: the last five logs are kept in `%LOCALAPPDATA%\DMM\crashes`, without your Windows user name. They are never sent; "Copy details" only copies one.

## Build

```
cargo build --release
```

From Linux: `cargo build --release --target x86_64-pc-windows-gnu` (needs mingw-w64).
`cargo test` runs the core tests. `cargo test --features crash-test` adds the crash tests; `ci/crash.ps1` runs the rest on Windows.

Every push, and every Monday, GitHub runs `cargo audit`. A dependency with a known vulnerability fails it and blocks the release.

To release, raise the version in `Cargo.toml` and describe it in `CHANGES.md`. Once that is on `main` and the tests pass, GitHub publishes it. `x.y.0` is stable and replaces every older release. Other versions are pre-releases and only replace older pre-releases; write `## x.y.z (stable)` in `CHANGES.md` to make one stable.

`src/stock.bin` lists the settings Valve has shipped, used to spot custom `gameinfo.gi` files. `examples/stock.rs` rebuilds it.

## Measure

On your own PC, this writes startup time and memory to a file and closes after two seconds:

```
set DMM_TIMING=%TEMP%\dmm-timing.txt && dmm.exe
```
