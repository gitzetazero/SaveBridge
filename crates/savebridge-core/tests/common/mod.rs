#![allow(dead_code)]

use std::{
    collections::BTreeMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU32, Ordering},
};

use savebridge_core::{Archive, Limits, MANIFEST_NAME};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub const TID: &str = "0100000000000000";
pub const TID2: &str = "0100000000000001";

/// A temporary folder removed on drop.
pub struct Temp(pub PathBuf);

impl Temp {
    pub fn new() -> Temp {
        static N: AtomicU32 = AtomicU32::new(0);
        let n = N.fetch_add(1, Ordering::Relaxed);
        let nanos = std::time::UNIX_EPOCH.elapsed().unwrap().as_nanos();
        let p = std::env::temp_dir().join(format!(
            "savebridge-test-{}-{nanos}-{n}",
            std::process::id()
        ));
        fs::create_dir(&p).unwrap();
        Temp(p)
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub type Tree = BTreeMap<String, Vec<u8>>;

pub fn tree(files: &[(&str, &[u8])]) -> Tree {
    files
        .iter()
        .map(|(k, v)| (k.to_string(), v.to_vec()))
        .collect()
}

pub fn write_tree(root: &Path, files: &Tree) {
    fs::create_dir_all(root).unwrap();
    for (k, v) in files {
        let p = root.join(k);
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        fs::write(p, v).unwrap();
    }
}

pub fn read_tree(root: &Path) -> Tree {
    fn visit(root: &Path, dir: &Path, out: &mut Tree) {
        for e in fs::read_dir(dir).unwrap() {
            let p = e.unwrap().path();
            if p.is_dir() {
                visit(root, &p, out);
            } else {
                let rel = p
                    .strip_prefix(root)
                    .unwrap()
                    .to_str()
                    .unwrap()
                    .replace('\\', "/");
                out.insert(rel, fs::read(&p).unwrap());
            }
        }
    }
    let mut out = Tree::new();
    if root.exists() {
        visit(root, root, &mut out);
    }
    out
}

pub fn sha(data: &[u8]) -> String {
    Sha256::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn crc32(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut c, &b| {
        c ^= b as u32;
        for _ in 0..8 {
            c = (c >> 1) ^ (0xEDB8_8320 & (c & 1).wrapping_neg());
        }
        c
    })
}

/// A raw ZIP entry, able to express archives a normal writer refuses.
#[derive(Clone)]
pub struct Raw {
    pub name: String,
    pub data: Vec<u8>,
    pub deflate: bool,
    pub flags: u16,
    pub mode: u32,
    pub claimed_size: Option<u32>,
}

pub fn raw(name: &str, data: &[u8]) -> Raw {
    Raw {
        name: name.into(),
        data: data.into(),
        deflate: false,
        flags: 0x800,
        mode: 0,
        claimed_size: None,
    }
}

pub fn zip_bytes(entries: &[Raw]) -> Vec<u8> {
    let (mut out, mut dir) = (Vec::new(), Vec::new());
    for e in entries {
        let body = if e.deflate {
            let mut w = flate2::write::DeflateEncoder::new(Vec::new(), flate2::Compression::best());
            w.write_all(&e.data).unwrap();
            w.finish().unwrap()
        } else {
            e.data.clone()
        };
        let mut common = Vec::new();
        common.extend(20u16.to_le_bytes());
        common.extend(e.flags.to_le_bytes());
        common.extend(if e.deflate { 8u16 } else { 0 }.to_le_bytes());
        common.extend([0, 0, 0x21, 0]);
        common.extend(crc32(&e.data).to_le_bytes());
        common.extend((body.len() as u32).to_le_bytes());
        common.extend(e.claimed_size.unwrap_or(e.data.len() as u32).to_le_bytes());
        common.extend((e.name.len() as u16).to_le_bytes());
        common.extend([0, 0]);
        let offset = out.len() as u32;
        out.extend(b"PK\x03\x04");
        out.extend(&common);
        out.extend(e.name.as_bytes());
        out.extend(&body);
        dir.extend(b"PK\x01\x02\x14\x03");
        dir.extend(&common);
        dir.extend([0; 6]);
        dir.extend((e.mode << 16).to_le_bytes());
        dir.extend(offset.to_le_bytes());
        dir.extend(e.name.as_bytes());
    }
    let offset = out.len() as u32;
    out.extend(&dir);
    out.extend(b"PK\x05\x06\0\0\0\0");
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((entries.len() as u16).to_le_bytes());
    out.extend((dir.len() as u32).to_le_bytes());
    out.extend(offset.to_le_bytes());
    out.extend([0, 0]);
    out
}

pub fn manifest(entries: &[Raw], titles: &[&str]) -> Value {
    let files: Vec<Value> = entries
        .iter()
        .filter(|e| !e.name.ends_with('/'))
        .map(|e| json!({"path": e.name, "size": e.data.len(), "sha256": sha(&e.data)}))
        .collect();
    let titles: Vec<Value> = titles
        .iter()
        .map(|t| {
            json!({"title_id": t, "root": format!("temp/{t}"),
                   "game": {"title_id": t, "name": "Test Game"}})
        })
        .collect();
    json!({"protocol_version": 1, "transfer_id": "a".repeat(32), "titles": titles, "files": files})
}

pub fn with_manifest(entries: &[Raw], manifest: &Value) -> Vec<u8> {
    let mut all = vec![raw(MANIFEST_NAME, manifest.to_string().as_bytes())];
    all.extend_from_slice(entries);
    zip_bytes(&all)
}

/// Entries for one title, including the Switch app's title name file.
pub fn title_entries(tid: &str, files: &[(&str, &[u8])]) -> Vec<Raw> {
    let mut v: Vec<Raw> = files
        .iter()
        .map(|(n, d)| raw(&format!("temp/{tid}/{n}"), d))
        .collect();
    v.push(raw(
        &format!("temp/{tid}/Title_Name/title.txt"),
        b"Test Game",
    ));
    v
}

pub fn simple_archive(files: &[(&str, &[u8])]) -> Vec<u8> {
    let e = title_entries(TID, files);
    with_manifest(&e, &manifest(&e, &[TID]))
}

pub fn open(root: &Path, bytes: &[u8]) -> savebridge_core::Result<Archive> {
    let p = root.join("in.zip");
    fs::write(&p, bytes).unwrap();
    Archive::open(&p, &Limits::default())
}
