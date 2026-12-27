//! Saves an unchanged copy of every real test file, to be checked in other programs:
//! `cargo run -p pdf-core --example resave -- FOLDER` writes the copies and `list.tsv`.
#[path = "../tests/common/mod.rs"]
mod common;

use std::{fmt::Write, fs, path::PathBuf, time::Instant};

fn main() {
    let folder = PathBuf::from(std::env::args().nth(1).expect("give a folder"));
    fs::create_dir_all(&folder).unwrap();
    let (mut list, mut slowest) = (String::new(), 0.0f64);
    for (i, (name, bytes)) in common::real_files().into_iter().enumerate() {
        let before = bytes.len();
        let document = common::open(bytes);
        let started = Instant::now();
        let out = pdf_core::to_bytes(&document).unwrap();
        slowest = slowest.max(started.elapsed().as_secs_f64() * 1e3);
        let copy = folder.join(format!("{i:03}.pdf"));
        writeln!(list, "{name}\t{}\t{before}\t{}", copy.display(), out.len()).unwrap();
        fs::write(copy, out).unwrap();
    }
    fs::write(folder.join("list.tsv"), list).unwrap();
    println!("slowest save: {slowest:.0} ms");
}
