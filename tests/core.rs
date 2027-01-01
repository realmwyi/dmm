use dmm::archive::{self, Want};
use dmm::core::{stage, Clash, Core};
use dmm::crosshair::{self, Look};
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
    fn vpk_with(&self, name: &str, paths: &[&str], seed: u32) -> PathBuf {
        let p = self.root.join("src").join(name);
        fs::write(&p, vpk::build_with(paths, seed)).unwrap();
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
    let out = s.root.join("mod.7z");
    let got = archive::extract(Path::new("tests/data/mod.7z"), &out, Want::Vpk).unwrap();
    assert_eq!(got.len(), 1);
    assert_eq!(paks(&out), ["pak01_dir.vpk"], "nothing but the vpk");
    assert_eq!(vpk::list(&got[0].file).unwrap(), ["models/heroes_staging/haze/haze.vmdl_c"]);
    let z = s.zip("m.zip", &[("x/y.vpk", vpk::build(&["a/b.txt"])), ("run.bat", b"del".to_vec())]);
    let out = s.root.join("z");
    assert_eq!(archive::extract(&z, &out, Want::Vpk).unwrap().len(), 1);
    assert_eq!(paks(&out), ["y.vpk"]);
}

#[test]
fn sevenz_files_that_need_too_much_memory_are_refused() {
    let s = Sandbox::new("hungry");
    for name in ["hungry_lzma.7z", "hungry_lzma2.7z", "hungry_ppmd.7z"] {
        let out = s.root.join(name);
        let e = archive::extract(&Path::new("tests/data").join(name), &out, Want::Vpk).err().unwrap();
        assert!(e.contains("more than 1 GB of memory"), "{name}: {e}");
        assert!(paks(&out).is_empty(), "{name}");
    }
    // Normal ones still open, and so do small ones that only claim to be huge.
    for name in ["ppmd64.7z", "claims_lzma.7z", "claims_lzma2.7z"] {
        assert_eq!(archive::extract(&Path::new("tests/data").join(name), &s.root.join(name), Want::Vpk).unwrap().len(), 1, "{name}");
    }
}

#[test]
fn crash_reports_say_what_happened_without_the_user_name() {
    use dmm::crash::{self, Report};
    let names = ["Jo Ann".to_string(), "bob".to_string()];
    for (from, to) in [
        ("open C:\\Users\\bob\\x.zip failed", "open C:\\Users\\<user>\\x.zip failed"),
        ("\"C:\\\\Users\\\\JO ANN\\\\a\"", "\"C:\\\\Users\\\\<user>\\\\a\""),
        ("D:\\home\\Bob\\a and c:/users/Zoë K/b", "D:\\home\\<user>\\a and c:/users/<user>/b"),
        ("C:\\Users\\bob not found (src/x.rs:1)", "C:\\Users\\<user> not found (src/x.rs:1)"),
        ("C:\\bobsled\\bob_2 users bob", "C:\\bobsled\\bob_2 users bob"),
        ("ünï\\Users\\IKNOWA~1\\é", "ünï\\Users\\<user>\\é"),
    ] {
        assert_eq!(crash::hide_user(from, &names), to);
    }

    assert_eq!(crash::current(), None);
    let r = {
        let _a = crash::doing("applying changes", None);
        let _b = crash::doing_file("unpacking", Path::new("dir/big.7z"));
        let (doing, file) = crash::current().unwrap();
        Report { version: "1.0".into(), windows: "11".into(), doing: Some(doing), file, error: "oops\nDoing: lies".into() }
    };
    assert_eq!(crash::current(), None);
    assert_eq!(r.explain(), "It was unpacking big.7z. The file may be damaged.");
    let read = Report::parse(&r.text());
    assert_eq!((read.file.as_deref(), read.error.as_str()), (Some("big.7z"), "oops Doing: lies"));
    assert_eq!(Report { doing: Some("applying changes".into()), file: None, ..r.clone() }.explain(), "It was applying changes. Your mods folder will be repaired when DMM opens again.");
    assert_eq!(Report { doing: Some("downloading".into()), ..r.clone() }.explain(), "It was downloading big.7z.");
    assert_eq!(Report { doing: None, ..r.clone() }.explain(), "Something went wrong.");

    // Only the last few logs stay, and only logs can be read.
    let s = Sandbox::new("crashlogs");
    let data = s.root.join("data");
    fs::create_dir_all(data.join("crashes")).unwrap();
    for n in 0..9 {
        fs::write(data.join(format!("crashes/crash-00000000000{n}-1.txt")), "x").unwrap();
    }
    fs::write(data.join("crashes/mine.txt"), "x").unwrap();
    fs::write(data.join("state.json"), "DMM x").unwrap();
    let name = crash::save(&data, &r.text()).unwrap();
    assert_eq!(paks(&data.join("crashes")).len(), 6, "five logs and the player's own file");
    assert_eq!(crash::read(&data, &name).unwrap(), read);
    assert!(crash::read(&data, "../state.json").is_none() && crash::read(&data, "mine.txt").is_none());
}

#[test]
fn a_bad_ending_is_noticed_but_a_restart_is_not() {
    use dmm::crash::{mark_closed, mark_running};
    let s = Sandbox::new("marker");
    let data = s.root.join("data");
    assert!(!mark_running(&data, 1000), "first start");
    assert!(mark_running(&data, 1003), "never closed");
    mark_closed(&data);
    assert!(!mark_running(&data, 1003), "closed normally");
    assert!(!mark_running(&data, 9000), "Windows restarted or lost power");
    fs::write(data.join("running"), "").unwrap();
    assert!(!mark_running(&data, 9000), "half-written by a power cut");
}

#[test]
fn rar_files_are_refused_whatever_they_are_called() {
    let s = Sandbox::new("rar");
    for name in ["mod.rar", "mod.zip", "mod.7z", "pak01_dir.vpk", "gameinfo.gi"] {
        let p = s.root.join("src").join(name);
        fs::copy("tests/data/mod.rar", &p).unwrap();
        let out = s.root.join("out");
        let e = archive::extract(&p, &out, Want::Vpk).err().unwrap();
        assert_eq!(e, "RAR files aren't supported. Extract it and add the .vpk inside.", "{name}");
        let e = archive::extract(&p, &out, Want::GameInfo).err().unwrap();
        assert!(e.contains("RAR files aren't supported") && e.contains("gameinfo.gi"), "{name}: {e}");
        assert!(stage(&s.root.join("data"), &p).is_err());
        assert!(paks(&out).is_empty(), "{name}: nothing written");
    }
    let file = |name: &str| gamebanana::File { name: name.into(), ..Default::default() };
    assert!(file("Skin.RAR").is_rar() && file("a.part1.rar").is_rar());
    assert!(!file("rar.zip").is_rar());
}

#[test]
fn hand_typed_names_only_save_a_name() {
    let s = Sandbox::new("names");
    fs::create_dir_all(s.addons()).unwrap();
    for (n, path) in [("pak03_dir.vpk", "sounds/a.vsnd_c"), ("pak04_dir.vpk", "sounds/b.vsnd_c")] {
        fs::write(s.addons().join(n), vpk::build(&[path])).unwrap();
    }
    fs::write(s.addons().join("pak05_dir.vpk"), "junk").unwrap();
    fs::write(s.addons().join("pak06_dir.vpk"), "other").unwrap();
    let mut c = s.core();
    c.check_game().unwrap();
    let game = || {
        let mut all = Vec::new();
        snapshot(&s.game(), &mut all);
        all
    };
    let before = game();
    let found = c.survey().unknown;
    c.name_unknown(&found[0].print, "  Loud bells ").unwrap();
    c.name_unknown(&found[1].print, "   ").unwrap();
    c.name_unknown(&found[2].print, "Broken").unwrap();
    c.settle().unwrap();
    assert!(before == game(), "the game files stay as they were");
    assert!(c.state.mods.is_empty() && !c.data.join("moved").exists());

    // After a restart.
    let mut c = s.core();
    assert!(c.state.asked);
    let names = |c: &mut Core| c.survey().unknown.iter().map(|u| u.known.as_ref().map(|k| (k.name.clone(), k.gb.is_some()))).collect::<Vec<_>>();
    assert_eq!(names(&mut c), [Some(("Loud bells".into(), false)), None, Some(("Broken".into(), false)), None]);
    // A lookup doesn't replace it, and renaming a found mod keeps its page.
    let gb = Some(dmm::model::Source { kind: "Mod".into(), id: 9, ..Default::default() });
    let other = dmm::model::Known { name: "Page".into(), about: String::new(), gb };
    c.learn(vec![(found[0].print.clone(), other.clone()), (found[1].print.clone(), other)]).unwrap();
    c.name_unknown(&found[1].print, "Mine").unwrap();
    assert_eq!(names(&mut c)[..2], [Some(("Loud bells".into(), false)), Some(("Mine".into(), true))]);
    assert!(before == game());

    // Added later, it keeps the name and gets no page.
    c.take_over().unwrap();
    let m = c.state.mods.values().find(|m| m.name == "Loud bells").unwrap();
    assert!(m.gb.is_none());
    assert_eq!(c.state.mods.values().find(|m| m.name == "Mine").unwrap().gb.as_ref().unwrap().id, 9);
}

#[test]
fn settings_from_older_versions_still_load() {
    let s = Sandbox::new("oldstate");
    let data = s.root.join("data");
    let load = |text: &str| {
        fs::create_dir_all(&data).unwrap();
        fs::write(data.join("state.json"), text).unwrap();
        let (c, warning) = Core::load(&data, || false).unwrap();
        assert_eq!(warning, None);
        c
    };
    // 1.2: every name had a page, and the lookup was done or not.
    let c = load(r#"{"lookups":3,"known":{"abc":{"name":"Bell","about":"Ding","gb":{"kind":"Mod","id":5,"file_id":6,"file_name":"a.zip","file_date":7}}}}"#);
    assert!(c.state.asked);
    assert_eq!(c.state.known["abc"].gb.as_ref().unwrap().file_id, 6);
    c.save().unwrap();
    assert!(Core::load(&data, || false).unwrap().0.state.asked);
    assert!(!load(r#"{"lookups":1}"#).state.asked, "an unfinished lookup isn't consent");
    // 1.1 and before knew nothing of it.
    assert!(!load("{}").state.asked);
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
    let a = s.add(&mut c, &s.vpk("Alpha_Mod.vpk", &["a/a.vmat_c"]), true);
    let b = s.add(&mut c, &s.vpk_with("Beta.vpk", &["b/b.vmat_c", "a/a.vmat_c"], 1), true);
    assert_eq!(c.state.mods[&a].name, "Alpha Mod");
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk", "pak02_dir.vpk"]);
    let line = fs::read_to_string(steam::gameinfo_path(&s.game())).unwrap();
    assert!(gameinfo::has_mods_line(&line));
    assert_eq!(c.conflicts()[&a], [Clash { id: b.clone(), hero: None, wins: false }]);
    assert!(c.conflicts()[&b][0].wins);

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
fn files_put_there_by_hand_move_into_the_library() {
    let s = Sandbox::new("foreign");
    fs::create_dir_all(s.addons()).unwrap();
    let theirs = vpk::build(&["their/file.txt"]);
    fs::write(s.addons().join("pak01_dir.vpk"), &theirs).unwrap();
    fs::write(s.addons().join("pak03_dir.vpk"), b"broken").unwrap();
    let mut c = s.core();
    let mine = s.add(&mut c, &s.vpk("mine.vpk", &["my/file.txt"]), true);
    assert_eq!(fs::read(s.addons().join("pak01_dir.vpk")).unwrap(), theirs, "never overwritten");
    assert!(s.addons().join("pak02_dir.vpk").exists());
    assert_eq!(c.foreign().len(), 2);
    let got = c.take_over().unwrap();
    assert_eq!((got.mods, got.skipped.len()), (1, 1), "a broken file doesn't stop the rest");
    assert!(s.addons().join("pak03_dir.vpk").exists());
    assert!(c.profile().mods.iter().all(|e| e.on));
    assert!(!c.state.own_folder);
    assert!(fs::read_dir(c.data.join("moved")).unwrap().count() > 0, "originals kept");
    // The same file again is the same mod, turned on.
    c.set_on(&mine, false).unwrap();
    fs::copy(s.root.join("src/mine.vpk"), s.addons().join("pak50_dir.vpk")).unwrap();
    assert_eq!(c.take_over().unwrap().mods, 0);
    assert!(c.is_on(&mine));
}

#[test]
fn another_managers_files_are_never_touched() {
    let s = Sandbox::new("managed");
    let theirs = s.addons().join("profile_1_ab");
    fs::create_dir_all(&theirs).unwrap();
    fs::write(theirs.join("pak01_dir.vpk"), vpk::build(&["prof/file.txt"])).unwrap();
    fs::write(theirs.join(".dmm.json"), "{}").unwrap();
    let text = STOCK.replace("\t\t\tGame\t\t\t\tcitadel\r\n", "\t\t\t// Deadlock Mod Manager - Start (SearchPaths v2)\r\n\t\t\tGame citadel/addons/profile_1_ab // dmm-search-path\r\n\t\t\t// Deadlock Mod Manager (SearchPaths v2) - End\r\n\t\t\tGame\t\t\t\tcitadel\r\n");
    fs::write(steam::gameinfo_path(&s.game()), &text).unwrap();
    let mut before = Vec::new();
    snapshot(&s.addons(), &mut before);
    let mut c = s.core();
    assert_eq!(c.foreign().len(), 1);
    assert_eq!(c.take_over().unwrap().mods, 1);
    let paths = || gameinfo::game_paths(&fs::read_to_string(steam::gameinfo_path(&s.game())).unwrap());
    assert_eq!(paths(), [gameinfo::OWN, "citadel", "core"]);
    assert!(c.foreign().is_empty());
    let own = s.game().join("game").join(gameinfo::OWN);
    assert_eq!(paks(&own), ["pak01_dir.vpk"]);
    fs::remove_dir_all(&own).unwrap();
    let mut after = Vec::new();
    snapshot(&s.addons(), &mut after);
    assert!(before == after);
    // The other manager is used again beside this one: stay out of its way.
    fs::write(steam::gameinfo_path(&s.game()), &text).unwrap();
    c.watch_game().unwrap();
    assert_eq!(fs::read_to_string(steam::gameinfo_path(&s.game())).unwrap(), text);
    assert_eq!(c.foreign().len(), 1);
    // Play here puts our mods back.
    c.check_game().unwrap();
    assert_eq!(paths()[0], gameinfo::OWN);
    assert_eq!(paks(&own), ["pak01_dir.vpk"]);
}

#[test]
fn missing_library_files_dont_block_anything() {
    let s = Sandbox::new("missing");
    let mut c = s.core();
    let a = s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), true);
    let b = s.add(&mut c, &s.vpk("b.vpk", &["b/b.txt"]), false);
    let store = c.data.join("store");
    // The game still has the only copy: bring it back.
    fs::remove_dir_all(store.join(&a)).unwrap();
    c.apply().unwrap();
    assert!(!c.missing(&a) && paks(&s.addons()) == ["pak01_dir.vpk"]);
    for id in [&a, &b] {
        fs::remove_dir_all(store.join(id)).unwrap();
    }
    fs::remove_file(s.addons().join("pak01_dir.vpk")).unwrap();
    c.apply().unwrap();
    assert!(c.survey().missing.contains(&a));
    assert!(c.set_on(&b, true).unwrap_err().contains("missing"));
    let d = s.add(&mut c, &s.vpk("d.vpk", &["d/d.txt"]), true);
    c.delete(&a).unwrap();
    c.delete(&b).unwrap();
    assert_eq!(c.state.mods.keys().collect::<Vec<_>>(), [&d]);
}

#[test]
fn failed_changes_leave_everything_as_it_was() {
    let s = Sandbox::new("failed");
    let mut c = s.core();
    let a = s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), true);
    let b = s.add(&mut c, &s.vpk("b.vpk", &["b/b.txt"]), true);
    // gameinfo.gi can't be edited, so nothing can be turned on or changed.
    let path = steam::gameinfo_path(&s.game());
    fs::write(&path, "broken {").unwrap();
    let before = serde_json::to_string(&c.state).unwrap();
    let new = stage(&c.data, &s.vpk("v2.vpk", &["v2/x.txt"])).unwrap();
    assert!(c.update(&a, new, Default::default()).is_err());
    assert!(c.delete(&a).is_err());
    assert!(c.set_on(&b, false).is_err());
    let st = stage(&c.data, &s.vpk("c.vpk", &["c/c.txt"])).unwrap();
    assert!(c.add(st, None, None, None, true).is_err());
    assert_eq!(serde_json::to_string(&c.state).unwrap(), before);
    assert_eq!(fs::read_dir(c.data.join("store")).unwrap().count(), 2);
    assert_eq!(paks(&c.data.join("store").join(&a)), ["1"]);
    assert_eq!(fs::read_to_string(&path).unwrap(), "broken {");
    fs::write(&path, STOCK).unwrap();
    c.delete(&a).unwrap();
}

#[test]
fn changing_or_moving_the_game_folder() {
    let s = Sandbox::new("move");
    let mut c = s.core();
    let a = s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), true);
    let second = s.root.join("Other/Deadlock");
    fs::create_dir_all(second.join("game/citadel")).unwrap();
    fs::write(steam::gameinfo_path(&second), STOCK).unwrap();
    c.set_game(&second).unwrap();
    c.check_game().unwrap();
    assert!(paks(&s.addons()).is_empty(), "nothing left behind");
    assert_eq!(paks(&second.join("game/citadel/addons")), ["pak01_dir.vpk"]);
    // Steam moves the game to another drive, mods and all.
    let third = s.root.join("Third/Deadlock");
    fs::create_dir_all(third.parent().unwrap()).unwrap();
    fs::rename(&second, &third).unwrap();
    c.set_game(&third).unwrap();
    c.check_game().unwrap();
    assert!(c.foreign().is_empty(), "still ours");
    c.set_on(&a, false).unwrap();
    assert!(paks(&third.join("game/citadel/addons")).is_empty());
}

#[test]
fn split_vpks_need_their_parts() {
    let s = Sandbox::new("split");
    let mut v = vpk::build(&["a/b.txt"]);
    let i = v.windows(2).position(|w| w == [0xff, 0x7f]).unwrap();
    v[i..i + 2].copy_from_slice(&[0, 0]);
    v[i + 6] = 5;
    let p = s.root.join("src/pak01_dir.vpk");
    fs::write(&p, &v).unwrap();
    let data = s.root.join("data");
    assert!(stage(&data, &p).err().unwrap().contains("part 000 is missing"));
    fs::write(s.root.join("src/pak01_000.vpk"), b"hello").unwrap();
    assert_eq!(stage(&data, &p).unwrap().units[0].parts.len(), 1, "found beside it");
    assert!(stage(&data, &s.root.join("src")).err().unwrap().contains("is a folder"));
}

#[test]
fn identical_files_are_no_conflict() {
    let s = Sandbox::new("same");
    let mut c = s.core();
    for (n, seed) in [("a", 1), ("b", 1), ("c", 2)] {
        let p = s.root.join(format!("src/{n}.vpk"));
        fs::write(&p, vpk::build_with(&["x/y.vmat_c"], seed)).unwrap();
        s.add(&mut c, &p, true);
    }
    let mut names: Vec<Vec<String>> = c.conflicts().into_values().map(|v| v.iter().map(|o| c.state.mods[&o.id].name.clone()).collect()).collect();
    names.sort();
    assert_eq!(names, [vec!["a".to_string(), "b".into()], vec!["c".into()], vec!["c".into()]]);
}

#[test]
fn write_protected_files_move_into_the_library_too() {
    let s = Sandbox::new("protected");
    fs::create_dir_all(s.addons()).unwrap();
    let p = s.addons().join("pak01_dir.vpk");
    fs::write(&p, vpk::build(&["sounds/a.vsnd_c"])).unwrap();
    let mut m = fs::metadata(&p).unwrap().permissions();
    m.set_readonly(true);
    fs::set_permissions(&p, m).unwrap();
    let mut c = s.core();
    c.check_game().unwrap();
    let t = c.take_over().unwrap();
    assert_eq!((t.mods, t.skipped.len()), (1, 0));
    assert_eq!(c.state.mods.len(), 1);
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk"]);
    assert!(!fs::metadata(&p).unwrap().permissions().readonly());
    assert!(c.survey().unknown.is_empty());
}

#[test]
fn only_skins_of_one_hero_and_versions_of_one_mod_conflict() {
    let s = Sandbox::new("clash");
    let mut c = s.core();
    let names: Vec<String> = (0..10).map(|i| format!("particles/p{i}.vpcf_c")).collect();
    let all: Vec<&str> = names.iter().map(String::as_str).chain(["deadlockforge/made_with_dlf.txt"]).collect();
    let main = s.add(&mut c, &s.vpk_with("main.vpk", &all, 1), true);
    // A small add-on, mods sharing a few files or only tool leftovers.
    s.add(&mut c, &s.vpk_with("addon.vpk", &all[..4], 2), true);
    s.add(&mut c, &s.vpk_with("other.vpk", &["particles/p0.vpcf_c", "sounds/a.vsnd_c", "sounds/b.vsnd_c", "sounds/c.vsnd_c", "sounds/d.vsnd_c", "sounds/e.vsnd_c"], 3), true);
    s.add(&mut c, &s.vpk_with("tool.vpk", &["deadlockforge/made_with_dlf.txt", "materials/default/default_tga_1.vtex_c"], 4), true);
    s.add(&mut c, &s.vpk_with("tool2.vpk", &["deadlockforge/made_with_dlf.txt", "materials/default/default_tga_1.vtex_c"], 5), true);
    assert!(c.conflicts().is_empty(), "{:?}", c.conflicts());
    // An older version of the same mod.
    let old = s.add(&mut c, &s.vpk_with("old.vpk", &all[..8], 6), true);
    let found = c.conflicts();
    assert_eq!(found[&main], [Clash { id: old.clone(), hero: None, wins: false }]);
    assert!(found[&old].contains(&Clash { id: main.clone(), hero: None, wins: true }));
    c.delete(&old).unwrap();
}

#[test]
fn two_skins_for_one_hero_conflict() {
    let s = Sandbox::new("skins");
    fs::create_dir_all(s.addons()).unwrap();
    // Already in the game folder, so both are on.
    for (n, f, seed) in [(1, "models/heroes_staging/haze/a.vmdl_c", 1), (2, "models/heroes_staging/haze/b.vmat_c", 2), (3, "models/heroes_staging/shiv/a.vmdl_c", 3)] {
        fs::write(s.addons().join(format!("pak{n:02}_dir.vpk")), vpk::build_with(&[f], seed)).unwrap();
    }
    let mut c = s.core();
    c.check_game().unwrap();
    assert_eq!(c.take_over().unwrap().mods, 3);
    let found = c.conflicts();
    assert_eq!(found.len(), 2);
    assert!(found.values().all(|v| v.len() == 1 && v[0].hero.as_deref() == Some("Haze")));
}

#[test]
fn odd_gameinfo_files() {
    let s = Sandbox::new("odd");
    let path = steam::gameinfo_path(&s.game());
    let mut bytes = b"\xef\xbb\xbf// caf\xe9\r\n".to_vec();
    bytes.extend_from_slice(STOCK.as_bytes());
    fs::write(&path, bytes).unwrap();
    let mut m = fs::metadata(&path).unwrap().permissions();
    m.set_readonly(true);
    fs::set_permissions(&path, m).unwrap();
    let mut c = s.core();
    s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), true);
    assert!(gameinfo::has_mods_line(&util::read_text(&path).unwrap()));
    assert!(fs::metadata(&path).unwrap().permissions().readonly());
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
    fs::rename(s.addons().join("pak01_dir.vpk"), s.addons().join("dmm-move-0.tmp")).unwrap();
    fs::write(s.addons().join("pak01_dir.vpk.dmm-part"), b"half").unwrap();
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
        ("Blue/pak01_dir.vpk", vpk::build_with(&skin, 1)),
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
    let evil = STOCK.replace("fps_max 400", "fps_max 120\r\n\t\tr_new 1\r\n\t\tsv_cheats 1").replace("Game\t\t\t\tcore", "Game\t\t\t\tsomewhere/else");
    let z = s.zip("cfg.zip", &[("Potato/gameinfo.gi", evil.into_bytes()), ("x.exe", b"MZ".to_vec())]);
    let id = c.add_config(&z, "Low", 0).unwrap();
    let path = steam::gameinfo_path(&s.game());
    let read = || fs::read_to_string(&path).unwrap();
    c.use_config(&id).unwrap();
    assert!(read().contains("fps_max 120") && read().contains("r_new 1") && !read().contains("sv_cheats"));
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
    let updated = STOCK.replace("fps_max 400", "fps_max 500\r\n\t\tpatch 9").replace("game \"citadel\"", "game \"citadel\"\r\n\tSceneSystem\r\n\t{\r\n\t\tNewThing 1\r\n\t}");
    fs::write(&path, &updated).unwrap();
    s.add(&mut c, &s.vpk("m.vpk", &["a/a.txt"]), false);
    assert!(c.check_game().unwrap().unwrap().contains("update"));
    assert!(c.state.config_on.is_none());
    assert_eq!(read(), updated);
    assert!(c.outdated(&c.state.configs[0].clone()), "missing a new setting");
    assert!(fs::read_dir(c.data.join("backups")).unwrap().count() >= 2);

    // An old config on a newer game keeps what the update brought.
    c.use_config(&id).unwrap();
    assert!(read().contains("fps_max 120") && read().contains("patch 9") && read().contains("NewThing 1"));
    // Someone edits the file by hand or adds a folder: the config is still on,
    // and the tuned file is never mistaken for the original.
    fs::write(&path, read().replace("patch 9", "patch 8").replace("\t\t\tGame\t\t\t\tcore", "\t\t\tGame other\r\n\t\t\tGame\t\t\t\tcore")).unwrap();
    assert!(c.check_game().unwrap().is_none());
    assert!(c.state.config_on.is_some());
    c.restore_config().unwrap();
    assert!(read().contains("fps_max 500") && read().contains("Game other"));
    // The game updates while a config is on, then the player restores.
    c.use_config(&id).unwrap();
    fs::write(&path, updated.replace("patch 9", "patch 10")).unwrap();
    c.restore_config().unwrap();
    assert!(read().contains("patch 10"));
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
    let m = |id: &str, name: &str| serde_json::json!({"remoteId": id, "name": name, "category": "Skins", "detectedHero": "Haze", "downloadedAt": "2026-01-02T03:04:05Z", "downloads": [{"name": "a.zip", "url": "https://gamebanana.com/dl/98765"}]});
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
    assert_eq!(c.state.profiles[0].mods.len(), 5);
    let skin_source = skin.gb.clone().unwrap();
    assert_eq!((skin_source.id, skin_source.file_id), (111, 98765));
    // A second import adds nothing and keeps changes made here.
    let id = c.state.mods.iter().find(|(_, m)| m.name == "Cool Skin").unwrap().0.clone();
    c.rename(&id, "Mine").unwrap();
    let r = c.import_dmm(&folders).unwrap();
    assert_eq!((r.mods, r.profiles, c.state.mods.len(), c.state.profiles.len()), (0, 0, 5, 2));
    assert_eq!(c.state.mods[&id].name, "Mine");
    c.switch_profile(0).unwrap();
    assert_eq!(c.mount(), gameinfo::OWN);
    c.delete(&id).unwrap();
    let own = s.game().join("game").join(gameinfo::OWN);
    assert!(paks(&own).is_empty());
    fs::remove_dir_all(&own).unwrap();
    let mut after = Vec::new();
    snapshot(&dmm, &mut after);
    snapshot(&moved, &mut after);
    snapshot(&addons, &mut after);
    assert!(before == after, "its files are only read");
}

#[test]
fn import_brings_over_everything_that_was_loading() {
    let s = Sandbox::new("bring");
    let dir = s.addons().join("profile_1_x");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("pak01_dir.vpk"), vpk::build(&["a/a.txt"])).unwrap();
    fs::write(dir.join("pak07_dir.vpk"), vpk::build(&["by/hand.txt"])).unwrap();
    fs::write(dir.join(".dmm.json"), r#"{"mods":{"1":{"enabled":true,"order":0,"currentVpks":["pak01_dir.vpk"]}}}"#).unwrap();
    let text = STOCK.replacen("\t\t\tGame\t", "\t\t\tGame citadel/addons/profile_1_x\r\n\t\t\tGame\t", 1);
    fs::write(steam::gameinfo_path(&s.game()), text).unwrap();
    let dmm = s.root.join(import::FOLDER);
    fs::create_dir_all(&dmm).unwrap();
    let local = serde_json::json!({"state": {"localMods": [{"remoteId": "1", "name": "One"}], "activeProfileId": "p", "profiles": {"p": {"name": "P", "folderName": "profile_1_x"}}}});
    fs::write(dmm.join("state.json"), serde_json::json!({"local-config": local.to_string()}).to_string()).unwrap();
    let mut c = s.core();
    let r = c.bring_over(&[dmm]).unwrap();
    assert_eq!((r.mods, r.profiles), (2, 1), "{:?}", r.skipped);
    assert!(c.profile().mods.iter().all(|e| e.on));
    assert_eq!(paks(&c.mods_dir().unwrap()), ["pak01_dir.vpk", "pak02_dir.vpk"]);
    assert!(c.foreign().is_empty() && dir.join("pak07_dir.vpk").exists());
}

#[test]
fn all_mods_off_and_back_on() {
    let s = Sandbox::new("alloff");
    let mut c = s.core();
    let skin = |n: &str, x| s.vpk_with(n, &["models/heroes_wip/inferno/x.vmdl_c"], x);
    let a = s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), true);
    let b = s.add(&mut c, &s.vpk("b.vpk", &["b/b.txt"]), false);
    let red = s.add(&mut c, &skin("red.vpk", 1), true);
    let blue = s.add(&mut c, &skin("blue.vpk", 2), false);
    let d = s.add(&mut c, &s.vpk("d.vpk", &["d/d.txt"]), true);
    let on = |c: &Core| [&a, &b, &red, &blue, &d].map(|i| c.is_on(i));
    assert!(!c.resting());
    c.all_off().unwrap();
    assert!(paks(&s.addons()).is_empty() && c.resting());
    // Survives a restart.
    let mut c = s.core();
    c.back_on().unwrap();
    assert_eq!(on(&c), [true, false, true, false, true]);
    assert!(!c.resting());
    // One at a time: `d` turns out to be the bad one, and a new skin is chosen.
    c.all_off().unwrap();
    c.set_on(&d, true).unwrap();
    c.set_on(&d, false).unwrap();
    c.set_on(&blue, true).unwrap();
    c.delete(&a).unwrap();
    c.back_on().unwrap();
    assert_eq!(on(&c), [false, false, false, true, false]);
    assert!(!c.resting());
}

#[test]
fn reinstalling_repairs_a_mod_with_missing_files() {
    let s = Sandbox::new("repair");
    let mut c = s.core();
    let a = s.add(&mut c, &s.vpk("a.vpk", &["a/a.txt"]), true);
    fs::remove_dir_all(c.data.join("store").join(&a)).unwrap();
    fs::remove_file(s.addons().join("pak01_dir.vpk")).unwrap();
    let again = stage(&c.data, &s.vpk("a.vpk", &["a/a.txt"])).unwrap();
    c.update(&a, again, Default::default()).unwrap();
    assert!(!c.missing(&a) && c.state.mods[&a].previous.is_none());
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk"]);
}

#[test]
fn installing_into_a_chosen_profile() {
    let s = Sandbox::new("place");
    let mut c = s.core();
    let skin = |c: &Core, n: &str, x| stage(&c.data, &s.vpk_with(n, &["models/heroes_wip/inferno/x.vmdl_c"], x)).unwrap();
    let red = c.add(skin(&c, "red.vpk", 1), None, None, None, true).unwrap();
    c.new_profile("Ranked").unwrap();
    c.switch_profile(0).unwrap();
    let place = |profile: Option<(usize, &str)>, on| dmm::model::Place { profile: profile.map(|p| (p.0, p.1.to_string())), on };
    let on = |c: &Core, p: usize, id: &str| c.state.profiles[p].mods.iter().any(|e| e.id == id && e.on);
    // Into the other profile: the game folder doesn't change, one skin per hero there.
    let before = fs::read(s.addons().join("pak01_dir.vpk")).unwrap();
    let blue = c.install(skin(&c, "blue.vpk", 2), None, None, None, " About it ", &place(Some((1, "Ranked")), true)).unwrap();
    assert_eq!(c.state.mods[&blue].about, "About it");
    assert!(on(&c, 1, &blue) && !on(&c, 1, &red) && on(&c, 0, &red) && !on(&c, 0, &blue));
    assert_eq!(fs::read(s.addons().join("pak01_dir.vpk")).unwrap(), before);
    assert_eq!(c.pak_numbers().get(&red), Some(&vec![1]));
    let off = c.install(skin(&c, "off.vpk", 3), None, None, None, "", &place(None, false)).unwrap();
    assert!(!c.is_on(&off) && c.is_on(&red));
    // That profile is gone by the time the download ends: use the current one.
    let late = c.install(skin(&c, "late.vpk", 4), None, None, None, "", &place(Some((5, "Gone")), true)).unwrap();
    assert!(c.is_on(&late) && !c.is_on(&red));
}

/// Everything the app does, then: what changed outside its own folder?
#[test]
fn only_addons_and_gameinfo_are_ever_changed() {
    let s = Sandbox::new("scope");
    for f in ["game/bin/win64/deadlock.exe", "game/citadel/pak01_dir.vpk", "game/citadel/cfg/user.cfg", "game/core/pak01_dir.vpk"] {
        let p = s.game().join(f);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, f).unwrap();
    }
    fs::write(s.root.join("Steam/steam.exe"), "steam").unwrap();
    let mod_zip = s.zip("m.zip", &[("a.vpk", vpk::build(&["a/a.txt"])), ("virus.exe", b"MZ".to_vec()), ("setup.bat", b"x".to_vec())]);
    let cfg = s.root.join("src/low.gi");
    fs::write(&cfg, STOCK.replace("400", "60")).unwrap();
    let outside = |s: &Sandbox| {
        let mut all = Vec::new();
        snapshot(&s.root, &mut all);
        all.retain(|(p, _)| !p.starts_with(s.root.join("data")) && !p.starts_with(s.addons()) && p != &steam::gameinfo_path(&s.game()));
        all
    };
    let before = outside(&s);
    let mut c = s.core();
    let a = s.add(&mut c, &mod_zip, true);
    let b = s.add(&mut c, &s.root.join("src/m.zip"), true);
    c.reorder(&b, 0).unwrap();
    let id = c.add_config(&cfg, "low", 0).unwrap();
    c.use_config(&id).unwrap();
    c.restore_config().unwrap();
    c.update(&a, stage(&c.data, &mod_zip).unwrap(), Default::default()).unwrap();
    c.rollback(&a).unwrap();
    c.all_off().unwrap();
    c.back_on().unwrap();
    c.check_game().unwrap();
    c.delete(&a).unwrap();
    assert!(outside(&s) == before);
    // And nothing runnable was unpacked anywhere.
    let mut all = Vec::new();
    snapshot(&c.data, &mut all);
    snapshot(&s.addons(), &mut all);
    assert!(all.iter().all(|(p, _)| p.extension().is_some_and(|e| ["vpk", "gi", "json", "bak"].contains(&e.to_str().unwrap()))));
}

#[test]
fn download_rules_ages_and_notes() {
    use gamebanana::*;
    for ok in ["https://gamebanana.com/dl/1", "https://filecache31.gamebanana.com/mods/a.zip"] {
        assert!(trusted(ok), "{ok}");
    }
    for bad in ["http://gamebanana.com/dl/1", "https://evil.com/gamebanana.com", "https://evilgamebanana.com/a", "https://gamebanana.com.evil.com/", "https://gamebanana.com@evil.com/", "https://evil.com\\@x.gamebanana.com/", "file:///c:/x"] {
        assert!(!trusted(bad), "{bad}");
    }
    let file = |url: &str, av: &str| serde_json::json!({"_idRow": 1, "_sFile": "a.zip", "_sDownloadUrl": url, "_sAvResult": av});
    let list = parse_files(&serde_json::json!({"_aFiles": [file("https://evil.com/a", "clean"), file("https://gamebanana.com/dl/1", "clean"), file("https://gamebanana.com/dl/2", "infected")]}));
    assert_eq!(list.iter().map(|f| f.flagged).collect::<Vec<_>>(), [false, true]);

    let now = 1_800_000_000;
    assert!(!is_old(now - 89 * 86400, now) && is_old(now - 90 * 86400, now) && !is_old(0, now));
    assert_eq!([age(now, now), age(now - 86400, now), age(now - 95 * 86400, now), age(now - 800 * 86400, now)], ["less than a day", "1 day", "3 months", "2 years"]);

    let v = serde_json::json!({"_aRecords": [
        {"_sName": "Portraits", "_sVersion": "4.1", "_tsDateAdded": 30, "_sText": "<p>Thanks &amp; enjoy</p>", "_aChangeLog": [{"text": "Fixed Sinclair", "cat": ""}]},
        {"_sName": "Old", "_tsDateAdded": 10, "_sText": "x", "_aChangeLog": null}]});
    let n = parse_notes(&v, 20);
    assert_eq!(n.len(), 1);
    assert_eq!((n[0].title.as_str(), n[0].text.as_str()), ("Portraits (4.1)", "• Fixed Sinclair\nThanks & enjoy"));
}

#[test]
fn first_run_with_mods_already_in_the_game() {
    let s = Sandbox::new("firstrun");
    fs::create_dir_all(s.addons()).unwrap();
    let put = |n: &str, paths: &[&str]| fs::write(s.addons().join(n), vpk::build(paths)).unwrap();
    put("pak01_dir.vpk", &["models/heroes_staging/haze/haze.vmdl_c"]);
    put("pak05_dir.vpk", &["sounds/a.vsnd_c", "sounds/b.vsnd_c", "materials/c.vmat_c"]);
    fs::write(s.addons().join("pak07_dir.vpk"), b"junk").unwrap();
    // A tuned gameinfo.gi that already loads addons.
    let tuned: String = (0..20).map(|n| format!("\t\tr_tweak_{n} {n}\r\n")).collect();
    let mine = gameinfo::add_mods_line(&STOCK.replace("\t\tfps_max 400\r\n", &tuned)).unwrap().unwrap().replace(" // DMM", "");
    let path = steam::gameinfo_path(&s.game());
    fs::write(&path, &mine).unwrap();
    let mut before = Vec::new();
    snapshot(&s.game(), &mut before);

    let mut c = s.core();
    c.check_game().unwrap();
    let v = c.survey();
    assert_eq!(v.unknown.iter().map(|u| (u.pak.as_str(), u.guess.as_str(), u.changes)).collect::<Vec<_>>(), [("pak01", "Haze skin", 1), ("pak05", "Sounds", 3), ("pak07", "Damaged file", 0)]);
    assert!(v.custom_base && !v.managed);
    let mut after = Vec::new();
    snapshot(&s.game(), &mut after);
    assert!(before == after, "looking changes nothing");

    // Name one; the other stays as it is.
    let one = v.unknown[0].files.clone();
    assert_eq!(c.adopt(one, false, Some("Ninja Haze")).unwrap().mods, 1);
    let m = c.state.mods.values().next().unwrap();
    assert_eq!((m.name.as_str(), m.hero.as_deref()), ("Ninja Haze", Some("Haze")));
    assert_eq!(paks(&s.addons()), ["pak01_dir.vpk", "pak05_dir.vpk", "pak07_dir.vpk"]);
    assert_eq!(c.survey().unknown.len(), 2);
    // The rest get names by themselves; the damaged one is left alone.
    let t = c.take_over().unwrap();
    assert_eq!((t.mods, t.skipped.len()), (1, 1));
    assert!(c.state.mods.values().any(|m| m.name == "Sounds (pak05)"));

    // Linked to a page without knowing the file, only newer files count.
    let ids: Vec<String> = ["Ninja Haze", "Sounds (pak05)"].iter().map(|n| c.state.mods.iter().find(|m| m.1.name == *n).unwrap().0.clone()).collect();
    let from = dmm::model::Source { kind: "Mod".into(), id: 7, file_date: 1000, ..Default::default() };
    for id in &ids {
        c.link(id, from.clone(), "Page name", "").unwrap();
    }
    assert_eq!(c.state.mods[&ids[0]].name, "Ninja Haze", "a typed name stays");
    assert_eq!(c.state.mods[&ids[1]].name, "Page name");
    let file = |id, date| gamebanana::File { id, name: "a.zip".into(), date, ..Default::default() };
    assert!(matches!(gamebanana::pick_update(&from, &[file(1, 900)]), gamebanana::Update::Current));
    assert!(matches!(gamebanana::pick_update(&from, &[file(1, 900), file(2, 1100)]), gamebanana::Update::Ask(f) if f[0].id == 2));

    // The config gets a name without changing a byte.
    c.adopt_config("Potato").unwrap();
    assert_eq!(fs::read_to_string(&path).unwrap(), mine);
    assert!(c.check_game().unwrap().is_none());
    assert_eq!(c.state.configs[0].name, "Potato");
    assert!(c.state.config_on.is_some() && c.survey().custom_base);
    // Steam's repair brings Valve's file back.
    fs::write(&path, STOCK).unwrap();
    assert!(c.check_game().unwrap().is_some());
    assert!(!c.survey().custom_base && c.state.config_on.is_none());
    let id = c.state.configs[0].id.clone();
    c.use_config(&id).unwrap();
    assert!(fs::read_to_string(&path).unwrap().contains("r_tweak_19 19"));
    c.restore_config().unwrap();
    assert!(!fs::read_to_string(&path).unwrap().contains("r_tweak"));
}

#[test]
fn identified_mods_are_added_with_their_page() {
    use dmm::{lookup, model};
    let s = Sandbox::new("lookup");
    fs::create_dir_all(s.addons()).unwrap();
    for (n, paths) in [("pak01_dir.vpk", ["sounds/a.vsnd_c"]), ("pak02_dir.vpk", ["sounds/b.vsnd_c"])] {
        fs::write(s.addons().join(n), vpk::build(&paths)).unwrap();
    }
    fs::write(s.root.join("abc"), "abc").unwrap();
    assert_eq!(lookup::sha256(&s.root.join("abc")).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");

    let read = |t: &str| lookup::answer(&serde_json::from_str(t).unwrap());
    let found = read(r#"[{"matchedVpk":{"submissionType":"sound","submissionId":"77","fileId":"5","mod":{"remoteId":"snd-77","name":"Bell"}},"match":{"certainty":100,"matchType":"sha256"}}]"#).unwrap().unwrap();
    assert_eq!(found, lookup::Found { kind: "Sound", id: 77, file: Some(5), name: "Bell".into() });
    let old = read(r#"[{"matchedVpk":{"submissionType":null,"submissionId":null,"fileId":null,"mod":{"remoteId":"12","name":"X"}},"match":{"matchType":"sha256"}}]"#).unwrap().unwrap();
    assert_eq!((old.kind, old.id, old.file), ("Mod", 12, None));
    assert_eq!(read(r#"[{"matchedVpk":{"submissionType":"mod","submissionId":"1"},"match":{"certainty":70,"matchType":"fastHashAndSize"}}]"#), Ok(None));
    assert_eq!(read("[]"), Ok(None));
    assert!(read(r#"{"error":1}"#).is_err());
    // Whatever the server sends, only two numbers and a text come out of it.
    for id in ["../../evil", "1/../2", "https://evil.example/a.exe", "-1", "0", "99999999999999999999999"] {
        let hostile = serde_json::json!([{"matchedVpk": {"submissionType": "mod", "submissionId": id, "fileId": id, "url": "https://evil.example/a.exe"}, "match": {"matchType": "sha256"}}]);
        assert_eq!(lookup::answer(&hostile), Ok(None), "{id}");
    }
    let hostile = read(r#"[{"matchedVpk":{"submissionType":"mod","submissionId":"5","fileId":"../a.exe","mod":{"name":"C:\\Windows\\evil.exe"}},"match":{"matchType":"sha256"}}]"#).unwrap().unwrap();
    assert_eq!((hostile.id, hostile.file), (5, None));
    assert!(read(r#""MZ""#).is_err());

    let mut c = s.core();
    c.check_game().unwrap();
    let print = c.survey().unknown[0].print.clone();
    let known = model::Known { name: "Bell".into(), about: "Ding".into(), gb: Some(model::Source { kind: "Sound".into(), id: 77, ..Default::default() }) };
    c.learn(vec![(print, known.clone())]).unwrap();
    let v = c.survey();
    assert_eq!((v.unknown[0].known.as_ref(), v.unknown[1].known.as_ref()), (Some(&known), None));
    c.take_over().unwrap();
    let m = c.state.mods.values().find(|m| m.name == "Bell").unwrap();
    assert_eq!((m.about.as_str(), m.gb.as_ref()), ("Ding", known.gb.as_ref()));
    assert!(c.state.mods.values().any(|m| m.name == "Sounds (pak02)" && m.gb.is_none()));
}

#[test]
fn sizes_read_well() {
    let shown = [0, 1, 16_298, 1_048_063, 1_048_064, 20_124_712].map(util::size);
    assert_eq!(shown, ["0 KB", "1 KB", "16 KB", "1023 KB", "1.0 MB", "19.2 MB"]);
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

/// Made by the game: VegasDL's thin cyan cross, and the default.
const CYAN: &str = "DL.AQDT4VzNAQK4NAL9AQIOAQWik5vGAgIFZmFsc2UCDQEFxvj3.gYCBHRydWUCCgEF7Z_qpgYCATECCgEFtMTW8wwCATUCCwEFy6TR6QcCAi0zAgoBBeXdmdIEAgExAgoBBfOHp7YDAgEwAgoBBffx1KAFAgEwAgwBBdbB3b4MAgMwLjcCCgEFksLJ8AkCATQCCQEE1eWHeQIBMAIKAQWduvr3DwIBMgIKAQXc4KbQDwIBMAIKAQXZsoWpCAIBMAIKAQWcwf2GAQIBMAIMAQWBiICZBwIDMjU1AgwBBbOa8uMEAgMyNTUCCgEFmajT9wcCATACCgEF29DgoQMCATACCgEF7M.L6AUCATA=";
const STANDARD: &str = "DL.AQDAdYkfAQK4NAKGAgIOAQWik5vGAgIFZmFsc2UCDgEFxvj3.gYCBWZhbHNlAgoBBe2f6qYGAgEyAgsBBbTE1vMMAgIxNgIKAQXLpNHpBwIBNAIMAQXl3ZnSBAIDMC41AgoBBfOHp7YDAgExAgoBBffx1KAFAgEwAgwBBdbB3b4MAgMwLjcCCgEFksLJ8AkCATQCCwEE1eWHeQIDMC43AgoBBZ26.vcPAgEyAgoBBdzgptAPAgEwAgwBBdmyhakIAgMwLjcCDAEFnMH9hgECAzI1NQIMAQWBiICZBwIDMjU1AgwBBbOa8uMEAgMyNTUCCgEFmajT9wcCATACCgEF29DgoQMCATACCgEF7M.L6AUCATA=";

#[test]
fn crosshair_codes_are_the_games_own() {
    // Byte for byte what the game writes.
    assert_eq!(Look::default().code(), STANDARD);
    let cyan = Look::from_code(CYAN).unwrap();
    assert_eq!(cyan.code(), CYAN);
    assert_eq!((cyan.v[crosshair::WIDTH], cyan.v[crosshair::HEIGHT], cyan.v[crosshair::GAP]), (1.0, 5.0, -3.0));
    assert_eq!(cyan.color(crosshair::COLOR), 0x00ffff);
    assert!(cyan.on(crosshair::STATIC));
    // Every setting survives, the newest included.
    let mut look = Look::default();
    look.set(crosshair::COLLAPSE, 1.0);
    look.set(crosshair::OPACITY, 0.337);
    look.set(crosshair::GAP, -99.0);
    look.set_color(crosshair::BORDER_COLOR, 0x12ab_ff & 0xffffff);
    let back = Look::from_code(&look.code()).unwrap();
    assert_eq!(back.v, look.v);
    assert_eq!((back.v[crosshair::OPACITY], back.v[crosshair::GAP]), (0.34, -40.0));
    assert_eq!(Look::from_code(&back.code()).unwrap(), back);
}

#[test]
fn a_new_crosshair_is_plain_and_still() {
    let look = Look::starter();
    assert!(look.on(crosshair::PLAIN) && look.on(crosshair::STATIC));
    // Only the four lines show, in one color, with a hole in the middle.
    let mut seen = 0;
    look.draw(1.0, 100, |x, y, color, part| {
        assert!(color == 0x00ff00 && part == 1.0 && x.abs().max(y.abs()) >= 4, "{x} {y} {part}");
        seen += 1;
    });
    assert_eq!(seen, 4 * 2 * 8);
    assert_eq!(Look::from_code(&look.code()).unwrap(), look);
}

#[test]
fn broken_crosshair_codes_are_refused() {
    for cut in 0..CYAN.len() - 4 {
        assert!(Look::from_code(&CYAN[..cut]).is_err(), "{cut}");
    }
    for at in (3..CYAN.len() - 2).step_by(3) {
        let mut b = CYAN.as_bytes().to_vec();
        b[at] = if b[at] == b'A' { b'B' } else { b'A' };
        let changed = String::from_utf8(b).unwrap();
        assert!(Look::from_code(&changed).is_err(), "{at}");
    }
    assert!(Look::find("hello").err().unwrap().contains("starts with DL."));
    assert_eq!(Look::find(&format!("mine: {CYAN}\nold `{STANDARD}`")).unwrap().len(), 2);
    // Old lists of console commands work as well.
    assert!(Look::find("citadel_crosshair_disable_hero_specific_crosshairs true").unwrap()[0].on(crosshair::PLAIN));
    let one = Look::find("citadel_crosshair_pip_gap -2; citadel_crosshair_color_r 999; citadel_crosshair_dot_size nan; quit").unwrap();
    assert_eq!((one[0].v[crosshair::GAP], one[0].v[crosshair::COLOR], one[0].v[crosshair::DOT]), (-2.0, 255.0, 4.0));
}

fn drawn(look: &Look) -> std::collections::BTreeMap<(i32, i32), f32> {
    let mut out = std::collections::BTreeMap::new();
    look.draw(1.0, 200, |x, y, _, part| *out.entry((x, y)).or_insert(0.0) += part);
    out
}

#[test]
fn crosshairs_are_drawn_to_the_pixel() {
    // Motion off: lines sit 11 px plus the gap from the centre, by their middle.
    let mut look = Look::default();
    look.set(crosshair::STATIC, 1.0);
    let p = drawn(&look);
    let up = |y: i32| p.get(&(0, -y)).copied().unwrap_or(0.0);
    assert_eq!(up(24), 0.7, "border");
    assert!((9..=23).all(|y| up(y) == 0.5), "line");
    assert_eq!((up(8), up(7), up(25)), (0.5, 0.7, 0.0));
    assert_eq!(p.get(&(1, -12)), Some(&0.7));
    assert_eq!(p.get(&(2, -12)), None);
    // The same on all four sides.
    for (&(x, y), part) in &p {
        for other in [(-1 - x, y), (x, -1 - y), (y, x)] {
            assert!((p[&other] - part).abs() < 0.001);
        }
    }
    // Odd sizes land between pixels and share them.
    look.set(crosshair::HEIGHT, 5.0);
    look.set(crosshair::BORDER_OPACITY, 0.0);
    look.set(crosshair::GAP, -3.0);
    let p = drawn(&look);
    assert_eq!((p[&(0, -11)], p[&(0, -10)], p[&(0, -6)]), (0.25, 0.5, 0.25));
    // Nothing leaves the area it was given, whatever the numbers.
    let wild = Look::find("citadel_crosshair_pip_gap 500; citadel_crosshair_pip_height 500; citadel_crosshair_dot_size 500; citadel_crosshair_dot_outline_gap 500").unwrap();
    wild[0].draw(4.0, 50, |x, y, _, part| assert!((-50..50).contains(&x) && (-50..50).contains(&y) && (0.0..=1.0).contains(&part)));
}

/// As the game writes it.
const SETTINGS: &str = "<!-- kv3 encoding:text:version{e21c7f3c-8a33-41c5-9977-a76d3a32aa0d} format:generic:version{7412167c-06e9-4698-aff2-e63eb59037e7} -->\n{\n\tbase = \n\t{\n\t\tcrosshair_themed = \"true\"\n\t\tcrosshair_pip_gap_static = \"false\"\n\t\tcrosshair_pip_width = \"18\"\n\t\tcrosshair_pip_height = \"27\"\n\t\tcrosshair_pip_gap = \"-9\"\n\t\tcrosshair_pip_opacity = \"0.5\"\n\t\tcancel_with_ability_key = \"false\"\n\t\tmouse_sensitivity = \"1.25\"\n\t}\n\theroes = \n\t{\n\t}\n}";

#[test]
fn applying_a_crosshair_changes_nothing_else() {
    let s = Sandbox::new("aim");
    let mut c = s.core();
    let copy = s.game().join("game/citadel/cfg/citadel_hero_settings.lst");
    let users = [s.root.join("Steam/userdata/11"), s.root.join("Steam/userdata/22")];
    let [other_user, path] = users.map(|u| u.join("1422450/remote/cfg/citadel_hero_settings.lst"));
    let look = Look::from_code(CYAN).unwrap();
    assert!(c.use_crosshair(&look).err().unwrap().contains("Couldn't find Deadlock's settings"));
    for p in [&copy, &other_user, &path] {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, SETTINGS).unwrap();
    }
    // Whoever is signed in; with Steam closed, whoever played last.
    let root = [s.root.join("Steam")];
    assert_eq!(steam::settings_file(&root, Some(11)).unwrap(), other_user);
    assert_eq!(steam::settings_file(&root, Some(33)), None);
    let earlier = std::time::SystemTime::now() - std::time::Duration::from_secs(60);
    fs::File::options().write(true).open(&other_user).unwrap().set_modified(earlier).unwrap();
    assert_eq!(steam::settings_file(&root, None).unwrap(), path);
    c.settings = Some(path.clone());
    let before = c.game_crosshair().unwrap();
    assert_eq!((before.v[crosshair::WIDTH], before.v[crosshair::GAP], before.on(crosshair::PLAIN)), (18.0, -9.0, true));
    assert!(!c.use_crosshair(&look).unwrap());
    assert_eq!(c.game_crosshair().unwrap().v, look.v);
    assert_eq!(fs::read_to_string(&copy).unwrap(), fs::read_to_string(&path).unwrap());
    assert_eq!(fs::read_to_string(&other_user).unwrap(), SETTINGS, "another account");
    // What the game had is kept in the list, once, and as a file.
    assert_eq!(c.state.crosshairs.len(), 1);
    assert_eq!(Look::from_code(&c.state.crosshairs[0].code).unwrap().v, before.v);
    assert!(fs::read_dir(c.data.join("backups-settings")).unwrap().flatten().any(|f| fs::read_to_string(f.path()).unwrap() == SETTINGS));
    let other = |t: &str| t.lines().filter(|l| !l.contains("crosshair_")).map(str::to_string).collect::<Vec<_>>();
    let now = fs::read_to_string(&path).unwrap();
    assert_eq!(other(&now), other(SETTINGS));
    assert!(now.contains("\t\tcrosshair_pip_width = \"1\"\n") && now.contains("\t\tcrosshair_pip_gap_collapse = \"false\"\n"));
    // Back again; only the lines the game hadn't written yet are new.
    c.use_crosshair(&before).unwrap();
    let back = fs::read_to_string(&path).unwrap();
    assert!(SETTINGS.lines().all(|l| back.lines().any(|b| b == l)));
    // A hero's own crosshair stays.
    let hero = SETTINGS.replace("\theroes = \n\t{\n", "\theroes = \n\t{\n\t\thero_haze = \n\t\t{\n\t\t\tcrosshair_pip_width = \"7\"\n\t\t}\n");
    fs::write(&path, &hero).unwrap();
    assert!(c.use_crosshair(&look).unwrap());
    assert!(fs::read_to_string(&path).unwrap().contains("\t\t\tcrosshair_pip_width = \"7\"\n"));
    // Anything unfamiliar is left alone.
    for odd in ["", "{}", &SETTINGS[..200], &SETTINGS.replace("base", "core"), &SETTINGS.replace("\"18\"", "18"), &SETTINGS.replace("\"18\"", "\"wide\""), &SETTINGS.replace("encoding:text", "encoding:binary")] {
        fs::write(&path, odd).unwrap();
        assert!(c.use_crosshair(&look).err().unwrap().contains("wasn't changed"), "{odd}");
        assert_eq!(fs::read_to_string(&path).unwrap(), odd);
    }
    // Not while the game runs; the list itself can change.
    fs::write(&path, SETTINGS).unwrap();
    let (mut busy, _) = Core::load(&c.data, || true).unwrap();
    busy.settings = Some(path.clone());
    assert_eq!(busy.use_crosshair(&look).err().unwrap(), "Close Deadlock first");
    busy.state.crosshairs.clear();
    let id = busy.add_crosshair(" ", &look).unwrap();
    busy.rename_crosshair(&id, "Cyan").unwrap();
    let (again, _) = Core::load(&c.data, || false).unwrap();
    assert_eq!((again.state.crosshairs[0].name.as_str(), again.state.crosshairs[0].code.as_str()), ("Cyan", CYAN));
}

#[test]
fn only_the_players_own_crosshair_is_kept_when_applying() {
    let s = Sandbox::new("aim-again");
    let mut c = s.core();
    let path = s.root.join("settings.lst");
    fs::write(&path, SETTINGS).unwrap();
    c.settings = Some(path);
    let mut look = Look::starter();
    for width in [3.0, 4.0, 5.0] {
        look.set(crosshair::WIDTH, width);
        c.use_crosshair(&look).unwrap();
        assert_eq!(c.game_crosshair().unwrap().v, look.v);
    }
    let names: Vec<_> = c.state.crosshairs.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["From game"], "the first one only, not every change");
}
