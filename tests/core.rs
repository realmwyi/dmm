use dmm::archive::{self, Want};
use dmm::core::{stage, Core};
use dmm::{gamebanana, gameinfo, import, share, steam, util, vpk};
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const STOCK: &str = "\"GameInfo\"\r\n{\r\n\tgame \"citadel\"\r\n\tFileSystem\r\n\t{\r\n\t\tSearchPaths\r\n\t\t{\r\n\t\t\tGame_Language\t\tcitadel_*LANGUAGE*\r\n\t\t\tGame\t\t\t\tcitadel\r\n\t\t\tGame\t\t\t\tcore\r\n\t\t}\r\n\t}\r\n\tConVars\r\n\t{\r\n\t\tfps_max 400\r\n\t}\r\n}\r\n";

struct Sandbox {
    root: PathBuf,
}
impl Sandbox {
    fn new(name: &str) -> Sandbox {
        let root = std::env::temp_dir().join(format!("dmm-test-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("src")).unwrap();
        let s = Sandbox { root };
        fs::create_dir_all(s.game().join("game/citadel")).unwrap();
        fs::write(steam::gameinfo_path(&s.game()), STOCK).unwrap();
        s
    }
    fn game(&self) -> PathBuf {
        self.root.join("Steam/steamapps/common/Deadlock")
    }
    fn addons(&self) -> PathBuf {
        self.game().join("game/citadel/addons")
    }
    fn core(&self) -> Core {
        let (mut c, _) = Core::load(&self.root.join("data"), || false).unwrap();
        c.set_game(&self.game()).unwrap();
        c
    }
    fn vpk(&self, name: &str, paths: &[&str]) -> PathBuf {
        let p = self.root.join("src").join(name);
        fs::write(&p, vpk::build(paths)).unwrap();
        p
    }
    fn zip(&self, name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
        let p = self.root.join("src").join(name);
        let mut z = zip::ZipWriter::new(fs::File::create(&p).unwrap());
        for (n, data) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(data).unwrap();
        }
        z.finish().unwrap();
        p
    }
    fn add(&self, c: &mut Core, path: &Path, on: bool) -> String {
        let s = stage(&c.data, path).unwrap();
        c.add(s, None, None, None, on).unwrap()
    }
}
impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn paks(dir: &Path) -> Vec<String> {
    let mut v: Vec<String> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
    v.sort();
    v
}

#[test]
fn all_formats_extract_only_vpk() {
    let s = Sandbox::new("formats");
    for f in ["mod.7z", "mod.rar"] {
        let out = s.root.join(f);
        let got = archive::extract(&Path::new("tests/data").join(f), &out, Want::Vpk).unwrap();
        assert_eq!(got.len(), 1, "{f}");
        assert_eq!(paks(&out), ["pak01_dir.vpk"], "{f}: nothing but the vpk");
        assert_eq!(vpk::list(&got[0].file).unwrap(), ["models/heroes_staging/haze/haze.vmdl_c"]);
    }
    let z = s.zip("m.zip", &[("x/y.vpk", vpk::build(&["a/b.txt"])), ("run.bat", b"del".to_vec())]);
    let out = s.root.join("z");
    assert_eq!(archive::extract(&z, &out, Want::Vpk).unwrap().len(), 1);
    assert_eq!(paks(&out), ["y.vpk"]);
}

#[test]
fn unsafe_and_bad_files_are_rejected() {
    let s = Sandbox::new("unsafe");
    let e = archive::extract(Path::new("tests/data/slip.zip"), &s.root.join("o"), Want::Vpk).err().unwrap();
    assert!(e.contains("Unsafe"), "{e}");
    assert!(!s.root.join("evil.vpk").exists());
    for p in ["/abs.vpk", "C:\\x.vpk", "a/../b.vpk"] {
        assert!(util::check_entry_path(p).is_err(), "{p}");
    }
    let fake = s.zip("fake.zip", &[("a.vpk", b"not a vpk at all".to_vec())]);
    assert!(stage(&s.root.join("data"), &fake).err().unwrap().contains("isn't a valid VPK"));
    let none = s.zip("none.zip", &[("a.txt", b"x".to_vec())]);
    assert!(stage(&s.root.join("data"), &none).err().unwrap().contains("No .vpk"));
    assert_eq!(util::safe_name("CON.vpk"), "_CON.vpk");
}

#[test]
fn install_toggle_reorder_delete() {
    let s = Sandbox::new("toggle");
    let mut c = s.core();
    let a = s.add(&mut c, &s.vpk("Alpha_Mod.vpk", &["a/a.txt"]), true);
    let b = s.add(&mut c, &s.vpk("Beta.vpk", &["b/b.txt", "a/a.txt"]), true);
    assert_eq!(c.state.mods[&a].name, "Alpha Mod");
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk", "pak02_dir.vpk"]);
    let line = fs::read_to_string(steam::gameinfo_path(&s.game())).unwrap();
    assert!(gameinfo::has_mods_line(&line));
    assert_eq!(c.conflicts()[&a], ["Beta"]);

    let first = |s: &Sandbox| fs::read(s.addons().join("pak01_dir.vpk")).unwrap();
    let a_bytes = first(&s);
    c.reorder(&b, 0).unwrap();
    assert_ne!(first(&s), a_bytes, "load order changes file numbers");
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk", "pak02_dir.vpk"]);
    c.set_on(&b, false).unwrap();
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk"]);
    assert_eq!(first(&s), a_bytes);
    assert!(c.conflicts().is_empty());
    c.delete(&a).unwrap();
    assert!(paks(&s.addons()).is_empty());
    assert!(!c.data.join("store").join(&a).exists());
    // Survives a restart.
    let c2 = s.core();
    assert_eq!(c2.state.mods.len(), 1);
}

#[test]
fn nothing_changes_while_the_game_runs() {
    let s = Sandbox::new("running");
    let mut c = s.core();
    let a = s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), false);
    let (mut c, _) = Core::load(&c.data, || true).unwrap();
    let before = fs::read(steam::gameinfo_path(&s.game())).unwrap();
    for r in [c.set_on(&a, true), c.delete(&a), c.rename(&a, "x"), c.new_profile("p"), c.apply()] {
        assert_eq!(r.unwrap_err(), "Close Deadlock first");
    }
    assert!(c.check_game().unwrap().is_none());
    assert_eq!(fs::read(steam::gameinfo_path(&s.game())).unwrap(), before);
    assert!(!s.addons().exists());
}

#[test]
fn other_files_are_never_overwritten_and_can_be_taken_over() {
    let s = Sandbox::new("foreign");
    fs::create_dir_all(s.addons().join("profile_1_ab")).unwrap();
    let theirs = vpk::build(&["their/file.txt"]);
    fs::write(s.addons().join("pak01_dir.vpk"), &theirs).unwrap();
    fs::write(s.addons().join("profile_1_ab/pak01_dir.vpk"), vpk::build(&["prof/file.txt"])).unwrap();
    let text = STOCK.replace("\t\t\tGame\t\t\t\tcitadel\r\n", "\t\t\tGame citadel/addons/profile_1_ab\r\n\t\t\tGame\t\t\t\tcitadel\r\n");
    fs::write(steam::gameinfo_path(&s.game()), &text).unwrap();
    let mut c = s.core();
    s.add(&mut c, &s.vpk("mine.vpk", &["my/file.txt"]), true);
    assert_eq!(fs::read(s.addons().join("pak01_dir.vpk")).unwrap(), theirs);
    assert!(s.addons().join("pak02_dir.vpk").exists());
    assert_eq!(c.foreign().len(), 2);
    assert_eq!(c.take_over().unwrap(), 2);
    assert!(c.foreign().is_empty());
    assert_eq!(c.state.mods.len(), 3);
    assert!(c.profile().mods.iter().all(|e| e.on));
    assert!(!fs::read_to_string(steam::gameinfo_path(&s.game())).unwrap().contains("profile_1_ab"));
    assert!(fs::read_dir(c.data.join("moved")).unwrap().count() > 0, "originals kept");
}

#[test]
fn crash_during_apply_is_repaired() {
    let s = Sandbox::new("crash");
    let mut c = s.core();
    let a = s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), true);
    s.add(&mut c, &s.vpk("b.vpk", &["b/b.txt"]), true);
    // As if the power went mid-change.
    c.state.dirty = true;
    c.save().unwrap();
    fs::write(s.addons().join("pak01_dir.vpk"), b"half").unwrap();
    fs::write(s.addons().join("dmm-move-0.tmp"), b"junk").unwrap();
    let mut c = s.core();
    c.check_game().unwrap();
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk", "pak02_dir.vpk"]);
    assert_eq!(vpk::list(&s.addons().join("pak01_dir.vpk")).unwrap(), ["a/a.txt"]);
    assert!(c.is_on(&a) && !c.state.dirty);
    // A damaged state file falls back to the previous one.
    fs::write(c.data.join("state.json"), b"{ trunc").unwrap();
    let (c, warn) = Core::load(&c.data, || false).unwrap();
    assert!(warn.is_some());
    assert_eq!(c.state.mods.len(), 2);
}

#[test]
fn multi_part_variants_skins_and_rollback() {
    let s = Sandbox::new("variants");
    let mut c = s.core();
    let skin = ["models/heroes_wip/inferno/x.vmdl_c"];
    let z = s.zip("Pack.zip", &[
        ("Red/pak01_dir.vpk", vpk::build(&skin)),
        ("Red/pak01_000.vpk", b"chunk".to_vec()),
        ("Blue/pak01_dir.vpk", vpk::build(&skin)),
    ]);
    let a = s.add(&mut c, &z, true);
    assert_eq!(c.state.mods[&a].hero.as_deref(), Some("Infernus"));
    assert_eq!(c.state.mods[&a].units.iter().map(|u| u.on).collect::<Vec<_>>(), [true, false]);
    c.set_unit(&a, 0, false).unwrap();
    c.set_unit(&a, 1, true).unwrap();
    assert_eq!(paks(&s.addons()), ["pak01_000.vpk", "pak01_dir.vpk"]);

    let b = s.add(&mut c, &s.vpk("other.vpk", &skin), true);
    assert!(c.is_on(&b) && !c.is_on(&a), "one skin per hero");

    let new = stage(&c.data, &s.vpk("v2.vpk", &["v2/x.txt"])).unwrap();
    c.update(&b, new, Default::default()).unwrap();
    let active = || vpk::list(&s.addons().join("pak01_dir.vpk")).unwrap();
    assert_eq!(active(), ["v2/x.txt"]);
    c.rollback(&b).unwrap();
    assert_eq!(active(), skin);
    c.rollback(&b).unwrap();
    assert_eq!(active(), ["v2/x.txt"]);
}

#[test]
fn profiles_and_share_codes() {
    let s = Sandbox::new("share");
    let mut c = s.core();
    let st = stage(&c.data, &s.vpk("gb.vpk", &["a/a.txt"])).unwrap();
    let source = dmm::model::Source { kind: "Mod".into(), id: 55, file_id: 7, ..Default::default() };
    let a = c.add(st, None, None, Some(source), true).unwrap();
    s.add(&mut c, &s.vpk("local.vpk", &["b/b.txt"]), true);
    let (code, left_out) = c.share_code();
    assert_eq!(left_out, ["local"]);
    let shared = share::decode(&format!("  {code}\n")).unwrap();
    assert_eq!(shared.mods.len(), 1);
    assert_eq!(c.find_shared(&shared.mods[0]).as_deref(), Some(a.as_str()));
    assert!(share::decode("DMM1.nonsense").is_err());

    c.new_profile("Second").unwrap();
    c.set_on(&a, false).unwrap();
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk"]);
    c.switch_profile(0).unwrap();
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk", "pak02_dir.vpk"]);
    c.add_shared_profile(&shared.name, &[(a, true)]).unwrap();
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk"]);
    c.delete_profile().unwrap();
    assert_eq!(c.state.profiles.len(), 2);
}

#[test]
fn gameinfo_line() {
    let new = gameinfo::add_mods_line(STOCK).unwrap().unwrap();
    assert!(new.contains("\t\t\tGame citadel/addons // DMM\r\n\t\t\tMod citadel // DMM\r\n\t\t\tWrite citadel // DMM\r\n\t\t\tGame\t"));
    assert!(gameinfo::add_mods_line(&new).unwrap().is_none());
    assert_eq!(gameinfo::strip_ours(&new), STOCK);
    // A commented-out line doesn't count; a one-line file still works.
    assert!(!gameinfo::has_mods_line("GameInfo{FileSystem{SearchPaths{ // Game citadel/addons\n Game citadel\n}}}"));
    let one = gameinfo::add_mods_line("GameInfo { FileSystem { SearchPaths { Game citadel } } }").unwrap().unwrap();
    assert!(gameinfo::has_mods_line(&one), "{one}");
    assert!(gameinfo::add_mods_line("garbage {").is_err());
    assert!(gameinfo::add_mods_line("Other { }").is_err());
}

#[test]
fn performance_configs() {
    let s = Sandbox::new("perf");
    let mut c = s.core();
    let evil = STOCK.replace("fps_max 400", "fps_max 120").replace("Game\t\t\t\tcore", "Game\t\t\t\tsomewhere/else");
    let z = s.zip("cfg.zip", &[("Potato/gameinfo.gi", evil.into_bytes()), ("x.exe", b"MZ".to_vec())]);
    let id = c.add_config(&z, "Low", 0).unwrap();
    let path = steam::gameinfo_path(&s.game());
    let read = || fs::read_to_string(&path).unwrap();
    c.use_config(&id).unwrap();
    assert!(read().contains("fps_max 120"));
    assert!(!read().contains("somewhere/else"), "search paths stay the game's own");
    assert!(gameinfo::has_mods_line(&read()));
    assert!(!c.outdated(&c.state.configs[0].clone()));
    assert!(c.check_game().unwrap().is_none());
    c.restore_config().unwrap();
    assert_eq!(read(), STOCK);

    let renamed = s.root.join("src/lowspec.gi");
    fs::write(&renamed, STOCK).unwrap();
    c.add_config(&renamed, "lowspec", 0).unwrap();
    c.use_config(&id).unwrap();
    // A game update replaces the file.
    let updated = STOCK.replace("fps_max 400", "fps_max 500").replace("game \"citadel\"", "game \"citadel\"\r\n\tNewThing 1");
    fs::write(&path, &updated).unwrap();
    s.add(&mut c, &s.vpk("m.vpk", &["a/a.txt"]), false);
    assert!(c.check_game().unwrap().unwrap().contains("update"));
    assert!(c.state.config_on.is_none());
    assert_eq!(read(), updated);
    assert!(c.outdated(&c.state.configs[0].clone()), "missing a new setting");
    assert!(fs::read_dir(c.data.join("backups")).unwrap().count() >= 2);
}

#[test]
fn mods_line_returns_after_a_game_update() {
    let s = Sandbox::new("update");
    let mut c = s.core();
    s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), true);
    let path = steam::gameinfo_path(&s.game());
    fs::write(&path, STOCK).unwrap();
    c.check_game().unwrap();
    assert!(gameinfo::has_mods_line(&fs::read_to_string(path).unwrap()));
}

#[test]
fn finds_the_game_in_another_steam_library() {
    let s = Sandbox::new("steam");
    let main = s.root.join("Main");
    fs::create_dir_all(main.join("steamapps")).unwrap();
    let lib = s.root.join("Steam").to_string_lossy().replace('\\', "\\\\");
    fs::write(main.join("steamapps/libraryfolders.vdf"), format!("\"libraryfolders\"\n{{\n \"1\"\n {{\n  \"path\"  \"{lib}\"\n }}\n}}\n")).unwrap();
    assert_eq!(steam::find_game(&main).unwrap(), s.game());
    assert_eq!(steam::resolve_game_dir(&s.game().join("game/citadel")).unwrap(), s.game());
    assert!(steam::resolve_game_dir(&main).is_none());
}

fn snapshot(dir: &Path, out: &mut Vec<(PathBuf, Vec<u8>)>) {
    for e in fs::read_dir(dir).unwrap().flatten() {
        if e.path().is_dir() {
            snapshot(&e.path(), out);
        } else {
            out.push((e.path(), fs::read(e.path()).unwrap()));
        }
    }
    out.sort();
}

#[test]
fn imports_from_deadlock_mod_manager_without_touching_it() {
    let s = Sandbox::new("import");
    let dmm = s.root.join("appdata").join(import::FOLDER);
    let moved = s.root.join("elsewhere/DeadlockModManager");
    fs::create_dir_all(&dmm).unwrap();
    fs::create_dir_all(moved.join("333/files")).unwrap();
    fs::write(moved.join("333/files/never.vpk"), vpk::build(&["c/c.txt"])).unwrap();
    let addons = s.addons();
    fs::create_dir_all(addons.join("profile_2_x")).unwrap();
    fs::write(addons.join("pak04_dir.vpk"), vpk::build(&["a/a.txt"])).unwrap();
    fs::write(addons.join("222_off.vpk"), vpk::build(&["b/b.txt"])).unwrap();
    fs::write(addons.join(".dmm.json"), r#"{"version":3,"mods":{
      "111":{"enabled":true,"order":0,"shard":1,"currentVpks":["pak04_dir.vpk"],"originalVpkNames":["cool_skin_dir.vpk"]},
      "222":{"enabled":false,"disabledVpks":["222_off.vpk"],"originalVpkNames":["off.vpk"]}}}"#).unwrap();
    fs::write(addons.join("profile_2_x/snd-9_voice.vpk"), vpk::build(&["d/d.txt"])).unwrap();
    let m = |id: &str, name: &str| serde_json::json!({"remoteId": id, "name": name, "category": "Skins", "detectedHero": "Haze", "downloadedAt": "2026-01-02T03:04:05Z"});
    let local = serde_json::json!({"state": {
        "localMods": [m("111", "Cool Skin"), m("222", "Off Mod"), m("333", "Downloaded Only")],
        "activeProfileId": "default",
        "profiles": {
            "default": {"name": "Default Profile", "folderName": null, "mods": []},
            "p2": {"name": "Ranked", "folderName": "profile_2_x", "mods": [m("snd-9", "Voice")]}
        }
    }, "version": 1});
    fs::write(dmm.join("state.json"), serde_json::json!({"local-config": local.to_string(), "mods_store_location": moved}).to_string()).unwrap();
    let mut before = Vec::new();
    snapshot(&dmm, &mut before);
    snapshot(&moved, &mut before);
    snapshot(&addons, &mut before);

    // Settings in one app data folder, downloaded mods in another.
    let local_dmm = s.root.join("local").join(import::FOLDER);
    fs::create_dir_all(local_dmm.join("mods/444/files")).unwrap();
    fs::write(local_dmm.join("mods/444/files/split.vpk"), vpk::build(&["e/e.txt"])).unwrap();
    let state = fs::read_to_string(dmm.join("state.json")).unwrap();
    let extra = state.replace("\\\"remoteId\\\":\\\"333\\\"", "\\\"remoteId\\\":\\\"333\\\"},{\\\"remoteId\\\":\\\"444\\\",\\\"name\\\":\\\"Split\\\"");
    assert_ne!(state, extra);
    fs::write(dmm.join("state.json"), extra).unwrap();
    before.clear();
    snapshot(&dmm, &mut before);
    snapshot(&moved, &mut before);
    snapshot(&addons, &mut before);
    let folders = import::find(&[s.root.join("local"), s.root.join("appdata")]);
    assert_eq!(folders, [dmm.clone(), local_dmm]);
    let mut c = s.core();
    let r = c.import_dmm(&folders).unwrap();
    assert_eq!((r.mods, r.profiles), (5, 2), "{:?}", r.skipped);
    let mut names: Vec<&str> = c.state.mods.values().map(|m| m.name.as_str()).collect();
    names.sort();
    assert_eq!(names, ["Cool Skin", "Downloaded Only", "Off Mod", "Split", "Voice"]);
    let skin = c.state.mods.values().find(|m| m.name == "Cool Skin").unwrap();
    assert_eq!((skin.units[0].label.as_str(), skin.hero.as_deref()), ("cool_skin_dir.vpk", Some("Haze")));
    let p = &c.state.profiles[0];
    assert_eq!(p.name, "DMM Default");
    let on: Vec<&str> = p.mods.iter().filter(|e| e.on).map(|e| c.state.mods[&e.id].name.as_str()).collect();
    assert_eq!(on, ["Cool Skin"]);
    let mut after = Vec::new();
    snapshot(&dmm, &mut after);
    snapshot(&moved, &mut after);
    snapshot(&addons, &mut after);
    assert!(before == after, "import only reads");
}

#[test]
fn reads_gamebanana_answers() {
    let v = serde_json::json!({"_aMetadata": {"_bIsComplete": false}, "_aRecords": [
        {"_idRow": 1, "_sModelName": "Mod", "_sName": "Skin", "_aSubmitter": {"_sName": "me"},
         "_aPreviewMedia": {"_aImages": [{"_sBaseUrl": "https://images.gamebanana.com/img/ss/mods", "_sFile": "a.jpg", "_sFile100": "100-90_a.jpg"}]}},
        {"_idRow": 2, "_sModelName": "Question", "_sName": "?"}]});
    let (items, more) = gamebanana::parse_list(&v).unwrap();
    assert!(more && items.len() == 1);
    assert_eq!(items[0].thumb.as_deref(), Some("https://images.gamebanana.com/img/ss/mods/100-90_a.jpg"));
    assert!(gamebanana::parse_list(&serde_json::json!({"_sErrorCode": "NOPE"})).unwrap_err().contains("NOPE"));
    assert_eq!(gamebanana::plain("<p>A &amp; B<br>c</p><ul><li>d</li></ul>"), "A & B\nc\n\n• d");
    assert_eq!(gamebanana::parse_link("https://gamebanana.com/mods/123?x=1"), Some(("Mod", 123)));

    let f = |id, name: &str, date| gamebanana::File { id, name: name.into(), date, ..Default::default() };
    let have = dmm::model::Source { file_id: 1, file_name: "a.zip".into(), file_date: 10, ..Default::default() };
    use gamebanana::Update::*;
    assert!(matches!(gamebanana::pick_update(&have, &[f(1, "a.zip", 10)]), Current));
    assert!(matches!(gamebanana::pick_update(&have, &[f(2, "a.zip", 20), f(3, "b.zip", 20)]), Newer(x) if x.id == 2));
    assert!(matches!(gamebanana::pick_update(&have, &[f(4, "x.zip", 20), f(5, "y.zip", 20)]), Ask(l) if l.len() == 2));
}
