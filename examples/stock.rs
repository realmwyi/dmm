//! Rebuilds src/stock.bin from every gameinfo.gi Valve has shipped:
//! cargo run --example stock -- oldest.gi ... newest.gi
//! Also prints how many settings each version had that no earlier one did.
use std::collections::BTreeSet;

fn main() {
    let mut seen = BTreeSet::new();
    for path in std::env::args().skip(1) {
        let marks = dmm::gameinfo::marks(&dmm::util::read_text(path.as_ref()).unwrap());
        println!("{} new of {}", marks.iter().filter(|m| !seen.contains(*m)).count(), marks.len());
        seen.extend(marks);
    }
    let bytes: Vec<u8> = seen.iter().flat_map(|m| m.to_le_bytes()).collect();
    std::fs::write("src/stock.bin", bytes).unwrap();
    println!("{} settings", seen.len());
}
