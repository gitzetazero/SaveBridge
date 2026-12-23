//! The small, strict subset of ZIP that SaveBridge exchanges: stored and
//! deflated entries, UTF-8 names, no ZIP64, encryption, gaps or overlaps.

use std::{
    collections::HashMap,
    fs::File,
    io::{self, BufReader, Read, Seek, SeekFrom, Write},
    path::Path,
};

use flate2::{Compression, CrcReader, read::DeflateDecoder, write::DeflateEncoder};

use crate::{Error, Limits, MANIFEST_NAME, Result, error::Context, fsutil, paths};

const STORED: u16 = 0;
const DEFLATED: u16 = 8;
/// Deflate cannot expand data by more than this factor.
const MAX_DEFLATE_RATIO: u64 = 1032;
const EOCD: usize = 22;
const CENTRAL: usize = 46;
const LOCAL: usize = 30;

#[derive(Debug, Clone)]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    compressed: u64,
    crc: u32,
    method: u16,
    offset: u64,
}

fn bad<T>(message: impl Into<String>) -> Result<T> {
    Err(Error::Archive(message.into()))
}

fn u16_at(b: &[u8], i: usize) -> u16 {
    u16::from_le_bytes([b[i], b[i + 1]])
}

fn u32_at(b: &[u8], i: usize) -> u32 {
    u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]])
}

fn read_at(file: &mut File, offset: u64, len: u64) -> Result<Vec<u8>> {
    file.seek(SeekFrom::Start(offset)).archive("read")?;
    let mut out = Vec::new();
    file.take(len).read_to_end(&mut out).archive("read")?;
    if out.len() as u64 == len {
        Ok(out)
    } else {
        bad("the file is cut short")
    }
}

/// Reads and validates every entry header, in order.
pub fn read_entries(file: &mut File, limits: &Limits) -> Result<Vec<Entry>> {
    let len = file.seek(SeekFrom::End(0)).archive("read")?;
    let tail_start = len.saturating_sub((EOCD + 0xFFFF) as u64);
    let tail = read_at(file, tail_start, len - tail_start)?;
    let Some(pos) = (0..(tail.len() + 1).saturating_sub(EOCD)).rev().find(|&i| {
        tail[i..].starts_with(b"PK\x05\x06")
            && i + EOCD + u16_at(&tail, i + 20) as usize == tail.len()
    }) else {
        return bad("not a complete ZIP file");
    };
    let end = &tail[pos..];
    let count = u16_at(end, 10);
    let (dir_size, dir_offset) = (u32_at(end, 12), u32_at(end, 16));
    if u16_at(end, 4) != 0 || u16_at(end, 6) != 0 || u16_at(end, 8) != count {
        return bad("multi-disk ZIP files are not supported");
    }
    if count == u16::MAX || dir_size == u32::MAX || dir_offset == u32::MAX {
        return bad("ZIP64 is not supported");
    }
    if count as usize > limits.files.saturating_mul(2).saturating_add(1) {
        return bad("too many entries");
    }
    if dir_offset as u64 + dir_size as u64 != tail_start + pos as u64 || dir_size > 64 << 20 {
        return bad("inconsistent central directory");
    }
    let dir = read_at(file, dir_offset as u64, dir_size as u64)?;

    let mut entries = Vec::with_capacity(count as usize);
    let mut rest = &dir[..];
    for _ in 0..count {
        let (entry, used) = parse_central(rest, limits)?;
        entries.push(entry);
        rest = &rest[used..];
    }
    if !rest.is_empty() {
        return bad("damaged central directory");
    }
    check_totals(&entries, limits)?;
    check_names(&entries)?;
    check_layout(&entries, dir_offset as u64)?;
    Ok(entries)
}

fn parse_central(b: &[u8], limits: &Limits) -> Result<(Entry, usize)> {
    if b.len() < CENTRAL || !b.starts_with(b"PK\x01\x02") {
        return bad("damaged central directory");
    }
    let name_end = CENTRAL + u16_at(b, 28) as usize;
    let used = name_end + u16_at(b, 30) as usize + u16_at(b, 32) as usize;
    if b.len() < used {
        return bad("damaged central directory");
    }
    let Ok(full_name) = std::str::from_utf8(&b[CENTRAL..name_end]) else {
        return bad("entry name is not UTF-8");
    };
    let is_dir = full_name.ends_with('/');
    let name = full_name.strip_suffix('/').unwrap_or(full_name);
    if !paths::is_safe(name, limits) {
        return bad(format!("unsafe path {name:?}"));
    }
    if u16_at(b, 8) & 0x2041 != 0 {
        return bad("encrypted entries are not supported");
    }
    let file_type = (u32_at(b, 38) >> 16) & 0o170000;
    if file_type != 0 && file_type != if is_dir { 0o040000 } else { 0o100000 } {
        return bad(format!("{name:?} is a link or special file"));
    }
    let method = u16_at(b, 10);
    let (compressed, size) = (u32_at(b, 20) as u64, u32_at(b, 24) as u64);
    let possible = match method {
        STORED => size == compressed,
        DEFLATED => size <= compressed.saturating_mul(MAX_DEFLATE_RATIO),
        _ => return bad("unsupported compression method"),
    };
    if !possible || (is_dir && size != 0) {
        return bad(format!("impossible size for {name:?}"));
    }
    let cap = if name == MANIFEST_NAME {
        limits.manifest_bytes
    } else {
        limits.per_file
    };
    if size > cap {
        return bad(format!("{name:?} is too large"));
    }
    let entry = Entry {
        name: name.to_owned(),
        is_dir,
        size,
        compressed,
        crc: u32_at(b, 16),
        method,
        offset: u32_at(b, 42) as u64,
    };
    Ok((entry, used))
}

fn check_totals(entries: &[Entry], limits: &Limits) -> Result<()> {
    if entries.iter().map(|e| e.size).sum::<u64>()
        > limits.total.saturating_add(limits.manifest_bytes)
    {
        return bad("total size limit exceeded");
    }
    if entries.iter().filter(|e| !e.is_dir).count() > limits.files.saturating_add(1) {
        return bad("too many files");
    }
    Ok(())
}

fn check_names(entries: &[Entry]) -> Result<()> {
    let mut keys = HashMap::new();
    for e in entries {
        if keys.insert(paths::key(&e.name), e.is_dir).is_some() {
            return bad(format!("duplicate or colliding entry {:?}", e.name));
        }
    }
    for k in keys.keys() {
        if k.match_indices('/')
            .any(|(i, _)| keys.get(&k[..i]) == Some(&false))
        {
            return bad(format!("a parent of {k:?} is also a file"));
        }
    }
    Ok(())
}

/// Overlapping entries would let a small file expand many times.
fn check_layout(entries: &[Entry], dir_offset: u64) -> Result<()> {
    let mut spans: Vec<(u64, u64)> = entries
        .iter()
        .map(|e| {
            (
                e.offset,
                e.offset + (LOCAL + e.name.len()) as u64 + e.compressed,
            )
        })
        .collect();
    spans.sort_unstable();
    spans.push((dir_offset, dir_offset));
    if spans.windows(2).any(|w| w[0].1 > w[1].0) {
        return bad("overlapping entries");
    }
    Ok(())
}

/// Writes one entry's contents to `out` and returns their SHA-256.
pub fn extract(file: &mut File, e: &Entry, out: &mut impl Write) -> Result<String> {
    let header = read_at(file, e.offset, LOCAL as u64)?;
    let name_len = u16_at(&header, 26) as u64;
    if !header.starts_with(b"PK\x03\x04") || u16_at(&header, 8) != e.method {
        return bad(format!("inconsistent header for {:?}", e.name));
    }
    let name = read_at(file, e.offset + LOCAL as u64, name_len)?;
    if name != e.name.as_bytes() {
        return bad(format!("inconsistent name for {:?}", e.name));
    }
    let start = e.offset + LOCAL as u64 + name_len + u16_at(&header, 28) as u64;
    file.seek(SeekFrom::Start(start)).archive("read")?;
    let raw = BufReader::with_capacity(64 * 1024, file).take(e.compressed);
    let body: Box<dyn Read + '_> = if e.method == DEFLATED {
        Box::new(DeflateDecoder::new(raw))
    } else {
        Box::new(raw)
    };
    let mut body = CrcReader::new(body);
    let (size, hash) =
        fsutil::copy_hashed(&mut body, out, e.size).archive(&format!("extract {:?}", e.name))?;
    if size != e.size || body.crc().sum() != e.crc {
        return bad(format!("{:?} is damaged", e.name));
    }
    Ok(hash)
}

/// Streams entries into a new ZIP file.
pub struct Writer {
    file: File,
    directory: Vec<u8>,
    count: u16,
}

impl Writer {
    pub fn create(path: &Path) -> io::Result<Writer> {
        Ok(Writer {
            file: File::create(path)?,
            directory: Vec::new(),
            count: 0,
        })
    }

    pub fn add_dir(&mut self, name: &str) -> io::Result<()> {
        self.add(&format!("{name}/"), 0o040755, &mut io::empty(), 0)
            .map(|_| ())
    }

    /// Adds a file of at most `limit` bytes; returns its size and SHA-256.
    pub fn add_file(
        &mut self,
        name: &str,
        data: &mut impl Read,
        limit: u64,
    ) -> io::Result<(u64, String)> {
        self.add(name, 0o100644, data, limit)
    }

    fn add(
        &mut self,
        name: &str,
        mode: u32,
        data: &mut impl Read,
        limit: u64,
    ) -> io::Result<(u64, String)> {
        let too_big = |_| io::Error::other("the archive is too large");
        let offset = u32::try_from(self.file.stream_position()?).map_err(too_big)?;
        self.count = self
            .count
            .checked_add(1)
            .filter(|&c| c < u16::MAX)
            .ok_or_else(|| io::Error::other("too many files"))?;
        let is_dir = name.ends_with('/');
        let header = |crc: u32, compressed: u32, size: u32| {
            let mut h = Vec::with_capacity(26);
            h.extend(20u16.to_le_bytes()); // version needed
            h.extend(0x0800u16.to_le_bytes()); // UTF-8 names
            h.extend(if is_dir { STORED } else { DEFLATED }.to_le_bytes());
            h.extend([0, 0, 0x21, 0]); // 1980-01-01: file times are not shared
            h.extend(crc.to_le_bytes());
            h.extend(compressed.to_le_bytes());
            h.extend(size.to_le_bytes());
            h.extend((name.len() as u16).to_le_bytes());
            h.extend([0, 0]); // no extra field
            h
        };
        self.file.write_all(b"PK\x03\x04")?;
        self.file.write_all(&header(0, 0, 0))?;
        self.file.write_all(name.as_bytes())?;

        let mut crc = 0;
        let mut compressed = 0;
        let mut result = (0, String::new());
        if !is_dir {
            let mut data = CrcReader::new(data);
            let mut z = DeflateEncoder::new(&mut self.file, Compression::default());
            result = fsutil::copy_hashed(&mut data, &mut z, limit)?;
            z.try_finish()?;
            compressed = u32::try_from(z.total_out()).map_err(too_big)?;
            crc = data.crc().sum();
        }
        let size = u32::try_from(result.0).map_err(too_big)?;
        let header = header(crc, compressed, size);
        self.file.seek(SeekFrom::Start(offset as u64 + 4))?;
        self.file.write_all(&header)?;
        self.file.seek(SeekFrom::End(0))?;

        let d = &mut self.directory;
        d.extend(b"PK\x01\x02\x14\x03"); // made by: Unix, for the mode below
        d.extend(header);
        d.extend([0; 6]); // comment, disk, internal attributes
        d.extend((mode << 16).to_le_bytes());
        d.extend(offset.to_le_bytes());
        d.extend(name.as_bytes());
        Ok(result)
    }

    pub fn finish(mut self) -> io::Result<()> {
        let too_big = |_| io::Error::other("the archive is too large");
        let offset = u32::try_from(self.file.stream_position()?).map_err(too_big)?;
        let size = u32::try_from(self.directory.len()).map_err(too_big)?;
        self.file.write_all(&self.directory)?;
        let mut end = b"PK\x05\x06\0\0\0\0".to_vec();
        end.extend(self.count.to_le_bytes());
        end.extend(self.count.to_le_bytes());
        end.extend(size.to_le_bytes());
        end.extend(offset.to_le_bytes());
        end.extend([0, 0]);
        self.file.write_all(&end)?;
        self.file.sync_all()
    }
}
