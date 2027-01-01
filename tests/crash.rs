//! Needs `--features crash-test`, which adds the crash in the middle.
#![cfg(feature = "crash-test")]
use dmm::core::{stage, Core};
use dmm::{steam, vpk};
use std::{fs, panic};

#[test]
fn a_crash_halfway_through_changes_is_repaired() {
    let root = std::env::temp_dir().join(format!("dmm-crash-{}", std::process::id()));
    let (data, game) = (root.join("data"), root.join("Deadlock"));
    let addons = game.join("game/citadel/addons");
    fs::create_dir_all(steam::gameinfo_path(&game).parent().unwrap()).unwrap();
    fs::write(steam::gameinfo_path(&game), "\"GameInfo\"\r\n{\r\n FileSystem\r\n {\r\n  SearchPaths\r\n  {\r\n   Game citadel\r\n   Game core\r\n  }\r\n }\r\n}\r\n").unwrap();
    let load = || Core::load(&data, || false).unwrap().0;
    let mut c = load();
    c.set_game(&game).unwrap();
    let ids: Vec<String> = ["a", "b", "c"].iter().map(|n| {
        let p = root.join(format!("{n}.vpk"));
        fs::write(&p, vpk::build(&[&format!("{n}/{n}.txt")])).unwrap();
        let staged = stage(&data, &p).unwrap();
        c.add(staged, None, None, None, false).unwrap()
    }).collect();
    // Three at once, so the crash comes after the first file.
    for e in &mut c.state.profiles[0].mods {
        e.on = true;
    }
    c.save().unwrap();
    std::env::set_var("DMM_CRASH", "apply");
    let crashed = std::thread::spawn(move || {
        let _ = panic::catch_unwind(panic::AssertUnwindSafe(|| c.apply())).expect("no crash");
    }).join();
    std::env::remove_var("DMM_CRASH");
    assert!(crashed.is_err());
    let files = || {
        let mut v: Vec<(String, Vec<String>)> = fs::read_dir(&addons).unwrap().flatten().map(|e| (e.file_name().to_string_lossy().into_owned(), vpk::list(&e.path()).unwrap())).collect();
        v.sort();
        v
    };
    assert_eq!(files().len(), 1, "stopped halfway");

    let mut c = load();
    assert!(c.state.dirty);
    c.check_game().unwrap();
    assert!(!c.state.dirty);
    let all: Vec<Vec<String>> = files().into_iter().map(|f| f.1).collect();
    assert_eq!(all, [["a/a.txt"], ["b/b.txt"], ["c/c.txt"]]);
    assert_eq!(files()[2].0, "pak03_dir.vpk");
    assert_eq!(ids.len(), c.state.mods.len());
    let _ = fs::remove_dir_all(&root);
}
