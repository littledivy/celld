// Copyright 2026 Deno Land Inc. Apache-2.0 license.

// This module is the independent O3 planner and page-frame applier. It reads
// only an immutable SimStore cut and the published LTX byte format. It does not
// import celld-ltx restore planning, decoding, or image-building helpers.

use crate::conformance_sim_store::{SnapshotObject, StoreSnapshot};
use lz4_flex::frame::FrameDecoder;
use rusqlite::{Connection, OpenFlags};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read as _};

const HEADER_SIZE: usize = 100;
const PAGE_HEADER_SIZE: usize = 6;
const TRAILER_SIZE: usize = 16;
const CHECKSUM_FLAG: u64 = 1 << 63;
const HEADER_FLAG_NO_CHECKSUM: u32 = 1 << 1;
const PAGE_HEADER_FLAG_SIZE: u16 = 1;
const SNAPSHOT_LEVEL: u32 = 9;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OracleFile {
    pub key: String,
    pub epoch: u64,
    pub level: u32,
    pub min_txid: u64,
    pub max_txid: u64,
    pub created_at_ms: u64,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OraclePlan {
    pub epoch: u64,
    pub cap: u64,
    pub files: Vec<OracleFile>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DecodedLtx {
    pub page_size: u32,
    pub commit: u32,
    pub min_txid: u64,
    pub max_txid: u64,
    pub pre_apply_checksum: u64,
    pub post_apply_checksum: u64,
    pub no_checksum: bool,
    pub pages: Vec<(u32, Vec<u8>)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppliedImage {
    pub epoch: u64,
    pub txid: u64,
    pub bytes: Vec<u8>,
}

pub fn plan_snapshot(
    snapshot: &StoreSnapshot,
    cell: &str,
    requested_txid: Option<u64>,
) -> Result<OraclePlan, String> {
    plan_objects(&snapshot.observed_objects(), cell, requested_txid)
}

pub fn plan_objects(
    objects: &BTreeMap<String, SnapshotObject>,
    cell: &str,
    requested_txid: Option<u64>,
) -> Result<OraclePlan, String> {
    let mut files = objects
        .iter()
        .filter_map(|(key, object)| parse_file_key(key, cell, object))
        .collect::<Vec<_>>();
    let epoch = files
        .iter()
        .map(|file| file.epoch)
        .max()
        .ok_or_else(|| format!("no non-empty LTX epoch for {cell}"))?;
    files.retain(|file| file.epoch == epoch);
    let latest = files
        .iter()
        .map(|file| file.max_txid)
        .max()
        .ok_or_else(|| format!("epoch {epoch} is empty"))?;
    // Epoch seals are legacy objects. The shipping restore contract reads the
    // newest full contiguous chain because a recovered follower tail can
    // arrive after an earlier restore. A permanent seal could hide that ACKed
    // tail, so the independent planner must ignore legacy seal objects too.
    let cap = requested_txid.unwrap_or(latest);
    if cap == 0 {
        return Ok(OraclePlan {
            epoch,
            cap,
            files: Vec::new(),
        });
    }

    for file in &files {
        if file.min_txid == 0 || file.min_txid > file.max_txid {
            return Err(format!("invalid LTX range in {}", file.key));
        }
    }
    let mut selected = Vec::new();
    let anchor = files
        .iter()
        .filter(|file| file.level == SNAPSHOT_LEVEL && file.min_txid == 1 && file.max_txid <= cap)
        .max_by(|left, right| candidate_order(left, right))
        .cloned();
    let mut current = if let Some(anchor) = anchor {
        let current = anchor.max_txid;
        selected.push(anchor);
        current
    } else {
        0
    };

    while current < cap {
        let next = files
            .iter()
            .filter(|file| {
                file.level < SNAPSHOT_LEVEL
                    && file.min_txid <= current.saturating_add(1)
                    && file.max_txid > current
                    && file.max_txid <= cap
            })
            .max_by(|left, right| candidate_order(left, right))
            .cloned();
        let Some(next) = next else {
            let following = files
                .iter()
                .filter(|file| file.max_txid <= cap && file.min_txid > current.saturating_add(1))
                .map(|file| file.min_txid)
                .min();
            return Err(match following {
                Some(min) => format!(
                    "non-contiguous LTX chain for {cell} e{epoch}: have {current}, next starts {min}"
                ),
                None => format!(
                    "LTX target {cap} is unavailable for {cell} e{epoch}; reached {current}"
                ),
            });
        };
        current = next.max_txid;
        selected.push(next);
    }
    Ok(OraclePlan {
        epoch,
        cap,
        files: selected,
    })
}

fn candidate_order(left: &OracleFile, right: &OracleFile) -> std::cmp::Ordering {
    left.max_txid
        .cmp(&right.max_txid)
        .then_with(|| right.min_txid.cmp(&left.min_txid))
        .then_with(|| left.level.cmp(&right.level))
        .then_with(|| right.created_at_ms.cmp(&left.created_at_ms))
        .then_with(|| right.key.cmp(&left.key))
}

fn parse_file_key(key: &str, cell: &str, object: &SnapshotObject) -> Option<OracleFile> {
    let tail = key.strip_prefix(&format!("cells/{cell}/ltx/e"))?;
    let (epoch, tail) = tail.split_once('/')?;
    let (level, filename) = tail.split_once('/')?;
    if filename.contains('/') || !filename.ends_with(".ltx") {
        return None;
    }
    let stem = filename.strip_suffix(".ltx")?;
    let (min, max) = stem.split_once('-')?;
    Some(OracleFile {
        key: key.to_string(),
        epoch: epoch.parse().ok()?,
        level: u32::from_str_radix(level, 16).ok()?,
        min_txid: u64::from_str_radix(min, 16).ok()?,
        max_txid: u64::from_str_radix(max, 16).ok()?,
        created_at_ms: object.created_at_ms,
        body: object.body.clone(),
    })
}

pub fn apply_plan(plan: &OraclePlan) -> Result<AppliedImage, String> {
    if plan.cap == 0 {
        return Ok(AppliedImage {
            epoch: plan.epoch,
            txid: 0,
            bytes: Vec::new(),
        });
    }
    if plan.files.is_empty() {
        return Err("a non-empty target has no planned LTX files".to_string());
    }
    let mut page_size = None;
    let mut commit = 0;
    let mut current_txid = 0_u64;
    let mut pages = BTreeMap::<u32, Vec<u8>>::new();
    for file in &plan.files {
        if file.min_txid > current_txid.saturating_add(1) || file.max_txid <= current_txid {
            return Err(format!("inapplicable planned range in {}", file.key));
        }
        let decoded = decode_ltx(&file.body)?;
        if decoded.min_txid != file.min_txid || decoded.max_txid != file.max_txid {
            return Err(format!("the key and header ranges differ for {}", file.key));
        }
        match page_size {
            Some(expected) if expected != decoded.page_size => {
                return Err(format!(
                    "page size changed from {expected} to {} in {}",
                    decoded.page_size, file.key
                ));
            }
            None => page_size = Some(decoded.page_size),
            _ => {}
        }
        if current_txid == 0 && decoded.min_txid != 1 {
            return Err(format!(
                "restore plan begins without a snapshot: {}",
                file.key
            ));
        }
        if !decoded.no_checksum && current_txid != 0 {
            let before = database_checksum(&pages, decoded.page_size);
            if decoded.pre_apply_checksum != before {
                return Err(format!("pre-apply checksum mismatch in {}", file.key));
            }
        }
        for (page, body) in decoded.pages {
            pages.insert(page, body);
        }
        commit = decoded.commit;
        pages.retain(|page, _| *page <= commit);
        if !decoded.no_checksum {
            let after = database_checksum(&pages, decoded.page_size);
            if decoded.post_apply_checksum != after {
                return Err(format!("post-apply checksum mismatch in {}", file.key));
            }
        }
        current_txid = decoded.max_txid;
    }
    if current_txid != plan.cap {
        return Err(format!(
            "planned image ends at {current_txid}, expected {}",
            plan.cap
        ));
    }
    let page_size = page_size.ok_or_else(|| "restore plan has no page size".to_string())?;
    let mut image = Vec::with_capacity(commit as usize * page_size as usize);
    let lock = lock_page(page_size);
    for page in 1..=commit {
        if page == lock {
            image.resize(image.len() + page_size as usize, 0);
            continue;
        }
        let body = pages
            .get(&page)
            .ok_or_else(|| format!("restore image is missing page {page}"))?;
        image.extend_from_slice(body);
    }
    Ok(AppliedImage {
        epoch: plan.epoch,
        txid: current_txid,
        bytes: image,
    })
}

pub fn read_world_rows(image: &[u8]) -> Result<Vec<String>, String> {
    if image.is_empty() {
        return Ok(Vec::new());
    }
    let directory = tempfile::tempdir().map_err(|error| error.to_string())?;
    let path = directory.path().join("oracle.sqlite");
    std::fs::write(&path, image).map_err(|error| error.to_string())?;
    let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|error| format!("open oracle SQLite image: {error}"))?;
    let exists: bool = connection
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='__celld_world_rows')",
            [],
            |row| row.get(0),
        )
        .map_err(|error| error.to_string())?;
    if !exists {
        return Ok(Vec::new());
    }
    let mut statement = connection
        .prepare("SELECT tag FROM __celld_world_rows ORDER BY tag")
        .map_err(|error| error.to_string())?;
    let rows = statement
        .query_map([], |row| row.get(0))
        .map_err(|error| error.to_string())?
        .collect::<rusqlite::Result<Vec<String>>>()
        .map_err(|error| error.to_string())?;
    Ok(rows)
}

pub fn decode_ltx(bytes: &[u8]) -> Result<DecodedLtx, String> {
    if bytes.len() < HEADER_SIZE + PAGE_HEADER_SIZE + 8 + TRAILER_SIZE {
        return Err("truncated LTX file".to_string());
    }
    if &bytes[..4] != b"LTX1" {
        return Err("invalid LTX magic".to_string());
    }
    let flags = be_u32(bytes, 4)?;
    if flags & !HEADER_FLAG_NO_CHECKSUM != 0 {
        return Err("invalid LTX header flags".to_string());
    }
    let page_size = be_u32(bytes, 8)?;
    if !page_size.is_power_of_two() || !(512..=65_536).contains(&page_size) {
        return Err(format!("invalid LTX page size {page_size}"));
    }
    let commit = be_u32(bytes, 12)?;
    let min_txid = be_u64(bytes, 16)?;
    let max_txid = be_u64(bytes, 24)?;
    let pre_apply_checksum = be_u64(bytes, 40)?;
    if min_txid == 0 || max_txid < min_txid {
        return Err("invalid LTX transaction range".to_string());
    }
    let no_checksum = flags & HEADER_FLAG_NO_CHECKSUM != 0;
    if min_txid == 1 && pre_apply_checksum != 0 {
        return Err("a snapshot has a pre-apply checksum".to_string());
    }
    if no_checksum && pre_apply_checksum != 0 {
        return Err("a no-checksum file has a pre-apply checksum".to_string());
    }

    let mut hash = Crc64::default();
    hash.update(&bytes[..HEADER_SIZE]);
    let mut offset = HEADER_SIZE;
    let mut pages = Vec::new();
    let mut page_records = Vec::new();
    let mut previous_page = 0;
    loop {
        let start = offset;
        let page = be_u32(bytes, offset)?;
        let page_flags = be_u16(bytes, offset + 4)?;
        let header = bytes
            .get(offset..offset + PAGE_HEADER_SIZE)
            .ok_or_else(|| "truncated LTX page header".to_string())?;
        hash.update(header);
        offset += PAGE_HEADER_SIZE;
        if page == 0 && page_flags == 0 {
            break;
        }
        if page == 0 || page > commit || page_flags & !PAGE_HEADER_FLAG_SIZE != 0 {
            return Err(format!("invalid LTX page header for page {page}"));
        }
        if previous_page >= page {
            return Err("LTX pages are not strictly ordered".to_string());
        }
        if min_txid == 1 {
            let expected = if previous_page == 0 {
                1
            } else if previous_page == lock_page(page_size).saturating_sub(1) {
                previous_page.saturating_add(2)
            } else {
                previous_page.saturating_add(1)
            };
            if page != expected {
                return Err(format!("snapshot skips page {expected}"));
            }
        }
        let mut body = vec![0_u8; page_size as usize];
        if page_flags & PAGE_HEADER_FLAG_SIZE != 0 {
            let compressed_size = be_u32(bytes, offset)? as usize;
            let size_bytes = bytes
                .get(offset..offset + 4)
                .ok_or_else(|| "truncated LTX block size".to_string())?;
            hash.update(size_bytes);
            offset += 4;
            let compressed = bytes
                .get(offset..offset + compressed_size)
                .ok_or_else(|| "truncated LTX compressed page".to_string())?;
            let written = lz4_flex::block::decompress_into(compressed, &mut body)
                .map_err(|_| "invalid LTX compressed page".to_string())?;
            if written != body.len() {
                return Err("an LTX page decompressed to the wrong size".to_string());
            }
            offset += compressed_size;
        } else {
            let mut cursor = Cursor::new(
                bytes
                    .get(offset..)
                    .ok_or_else(|| "truncated legacy LTX frame".to_string())?,
            );
            let mut decoder = FrameDecoder::new(&mut cursor);
            decoder
                .read_exact(&mut body)
                .map_err(|_| "invalid legacy LTX frame".to_string())?;
            let mut extra = [0_u8; 1];
            if decoder
                .read(&mut extra)
                .map_err(|_| "invalid legacy LTX frame trailer".to_string())?
                != 0
            {
                return Err("legacy LTX frame contains excess data".to_string());
            }
            drop(decoder);
            let consumed = usize::try_from(cursor.position())
                .map_err(|_| "legacy LTX frame is too large".to_string())?;
            if consumed == 0 {
                return Err("empty legacy LTX frame".to_string());
            }
            offset = offset.saturating_add(consumed);
        }
        hash.update(&body);
        page_records.push((page, start as u64, (offset - start) as u64));
        pages.push((page, body));
        previous_page = page;
    }

    let trailer_offset = bytes
        .len()
        .checked_sub(TRAILER_SIZE)
        .ok_or_else(|| "truncated LTX trailer".to_string())?;
    let size_offset = trailer_offset
        .checked_sub(8)
        .ok_or_else(|| "truncated LTX page index size".to_string())?;
    if size_offset < offset {
        return Err("truncated LTX page index".to_string());
    }
    let index_size = be_u64(bytes, size_offset)? as usize;
    if index_size != size_offset - offset {
        return Err("LTX page index size mismatch".to_string());
    }
    let index = &bytes[offset..size_offset];
    verify_index(index, &page_records)?;
    hash.update(index);
    hash.update(&bytes[size_offset..trailer_offset]);
    let post_apply_checksum = be_u64(bytes, trailer_offset)?;
    let file_checksum = be_u64(bytes, trailer_offset + 8)?;
    if no_checksum {
        if post_apply_checksum != 0 {
            return Err("a no-checksum LTX has a post-apply checksum".to_string());
        }
    } else if post_apply_checksum & CHECKSUM_FLAG == 0 {
        return Err("invalid LTX post-apply checksum".to_string());
    }
    hash.update(&bytes[trailer_offset..trailer_offset + 8]);
    if CHECKSUM_FLAG | hash.value() != file_checksum {
        return Err("LTX file checksum mismatch".to_string());
    }
    if min_txid == 1 && !no_checksum {
        let map = pages.iter().cloned().collect::<BTreeMap<_, _>>();
        if database_checksum(&map, page_size) != post_apply_checksum {
            return Err("LTX snapshot checksum mismatch".to_string());
        }
    }
    Ok(DecodedLtx {
        page_size,
        commit,
        min_txid,
        max_txid,
        pre_apply_checksum,
        post_apply_checksum,
        no_checksum,
        pages,
    })
}

fn verify_index(index: &[u8], pages: &[(u32, u64, u64)]) -> Result<(), String> {
    let mut position = 0;
    let mut decoded = Vec::new();
    loop {
        let page = read_uvarint(index, &mut position)?;
        if page == 0 {
            break;
        }
        let offset = read_uvarint(index, &mut position)?;
        let size = read_uvarint(index, &mut position)?;
        let page = u32::try_from(page).map_err(|_| "page index number overflows".to_string())?;
        decoded.push((page, offset, size));
    }
    if position != index.len() || decoded != pages {
        return Err("LTX page index does not match its frames".to_string());
    }
    Ok(())
}

fn read_uvarint(bytes: &[u8], position: &mut usize) -> Result<u64, String> {
    let mut value = 0_u64;
    let mut shift = 0_u32;
    loop {
        let byte = *bytes
            .get(*position)
            .ok_or_else(|| "truncated LTX varint".to_string())?;
        *position += 1;
        if byte < 0x80 {
            if shift >= 64 || (shift == 63 && byte > 1) {
                return Err("overflowing LTX varint".to_string());
            }
            return Ok(value | (u64::from(byte) << shift));
        }
        value |= u64::from(byte & 0x7f) << shift;
        shift += 7;
        if shift >= 70 {
            return Err("overflowing LTX varint".to_string());
        }
    }
}

fn database_checksum(pages: &BTreeMap<u32, Vec<u8>>, page_size: u32) -> u64 {
    let lock = lock_page(page_size);
    pages
        .iter()
        .filter(|(page, _)| **page != lock)
        .fold(CHECKSUM_FLAG, |checksum, (page, body)| {
            CHECKSUM_FLAG | (checksum ^ checksum_page(*page, body))
        })
}

fn checksum_page(page: u32, body: &[u8]) -> u64 {
    let mut hash = Crc64::default();
    hash.update(&page.to_be_bytes());
    hash.update(body);
    CHECKSUM_FLAG | hash.value()
}

fn lock_page(page_size: u32) -> u32 {
    (0x4000_0000_u64 / u64::from(page_size)) as u32 + 1
}

fn be_u16(bytes: &[u8], offset: usize) -> Result<u16, String> {
    Ok(u16::from_be_bytes(
        bytes
            .get(offset..offset + 2)
            .ok_or_else(|| "truncated LTX u16".to_string())?
            .try_into()
            .map_err(|_| "invalid LTX u16".to_string())?,
    ))
}

fn be_u32(bytes: &[u8], offset: usize) -> Result<u32, String> {
    Ok(u32::from_be_bytes(
        bytes
            .get(offset..offset + 4)
            .ok_or_else(|| "truncated LTX u32".to_string())?
            .try_into()
            .map_err(|_| "invalid LTX u32".to_string())?,
    ))
}

fn be_u64(bytes: &[u8], offset: usize) -> Result<u64, String> {
    Ok(u64::from_be_bytes(
        bytes
            .get(offset..offset + 8)
            .ok_or_else(|| "truncated LTX u64".to_string())?
            .try_into()
            .map_err(|_| "invalid LTX u64".to_string())?,
    ))
}

#[derive(Clone, Default)]
struct Crc64(u64);

impl Crc64 {
    fn update(&mut self, bytes: &[u8]) {
        let mut crc = !self.0;
        for byte in bytes {
            let mut table = u64::from((crc as u8) ^ byte);
            for _ in 0..8 {
                table = if table & 1 == 1 {
                    (table >> 1) ^ 0xd800_0000_0000_0000
                } else {
                    table >> 1
                };
            }
            crc = table ^ (crc >> 8);
        }
        self.0 = !crc;
    }

    fn value(&self) -> u64 {
        self.0
    }
}

pub fn fold_rows(transformations: &[StateTransform], through: usize) -> BTreeSet<String> {
    let mut rows = BTreeSet::new();
    for transformation in transformations.iter().take(through) {
        match transformation {
            StateTransform::Insert(tags) => rows.extend(tags.iter().cloned()),
            StateTransform::DeleteAll => rows.clear(),
        }
    }
    rows
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateTransform {
    Insert(Vec<String>),
    DeleteAll,
}

#[cfg(test)]
mod qualification {
    use super::*;
    use celld_ltx::client::file::FileReplicaClient;
    use celld_ltx::{replica, TXID};
    use std::io::Write as _;
    use std::path::{Path, PathBuf};

    const CELL: &str = "Oracle:golden";

    fn golden_directory() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../ltx/tests/fixtures/golden/replica/ltx/0")
    }

    fn golden_objects() -> BTreeMap<String, SnapshotObject> {
        let mut paths = std::fs::read_dir(golden_directory())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect::<Vec<_>>();
        paths.sort();
        paths
            .into_iter()
            .enumerate()
            .map(|(index, path)| {
                let filename = path.file_name().unwrap().to_string_lossy();
                (
                    format!("cells/{CELL}/ltx/e1/0000/{filename}"),
                    SnapshotObject {
                        body: std::fs::read(path).unwrap(),
                        created_at_ms: index as u64 + 1,
                    },
                )
            })
            .collect()
    }

    fn query_kv(image: &[u8]) -> Vec<(String, String)> {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("image.sqlite");
        std::fs::write(&path, image).unwrap();
        let connection = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)
            .expect("stock SQLite opens the oracle image");
        let mut statement = connection
            .prepare("SELECT k, v FROM kv ORDER BY k")
            .unwrap();
        statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    }

    #[test]
    fn litestream_l0_anchors_and_every_target_cut_match_stock_sqlite() {
        let objects = golden_objects();
        for target in 1..=6 {
            let plan = plan_objects(&objects, CELL, Some(target)).unwrap();
            assert_eq!(plan.cap, target);
            assert_eq!(plan.files.last().unwrap().max_txid, target);
            let image = apply_plan(&plan).unwrap();
            let rows = query_kv(&image.bytes);
            assert_eq!(rows.len(), 3 + (target - 1) as usize);
            assert_eq!(rows.iter().find(|(key, _)| key == "b").unwrap().1, "2");
            assert_eq!(rows.iter().find(|(key, _)| key == "c").unwrap().1, "3");
            let a = &rows.iter().find(|(key, _)| key == "a").unwrap().1;
            if target == 1 {
                assert_eq!(a, "1");
            } else {
                assert!(a.starts_with("upd"), "unexpected value for a: {a}");
            }
        }
    }

    #[test]
    fn planner_applies_all_preference_tie_breakers_and_rejects_a_gap() {
        let file = |key: &str, level, min_txid, max_txid, created_at_ms| OracleFile {
            key: key.to_string(),
            epoch: 1,
            level,
            min_txid,
            max_txid,
            created_at_ms,
            body: Vec::new(),
        };
        assert_eq!(
            candidate_order(&file("a", 0, 1, 5, 9), &file("b", 8, 1, 4, 1)),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            candidate_order(&file("a", 0, 1, 5, 9), &file("b", 8, 2, 5, 1)),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            candidate_order(&file("a", 8, 1, 5, 9), &file("b", 0, 1, 5, 1)),
            std::cmp::Ordering::Greater
        );
        assert_eq!(
            candidate_order(&file("a", 8, 1, 5, 1), &file("b", 8, 1, 5, 9)),
            std::cmp::Ordering::Greater
        );

        let mut objects = BTreeMap::new();
        for txid in [1_u64, 3] {
            objects.insert(
                format!("cells/{CELL}/ltx/e1/0000/{txid:016x}-{txid:016x}.ltx"),
                SnapshotObject {
                    body: Vec::new(),
                    created_at_ms: txid,
                },
            );
        }
        let error = plan_objects(&objects, CELL, Some(3)).unwrap_err();
        assert!(error.contains("non-contiguous"), "{error}");
    }

    #[test]
    fn a_legacy_zero_seal_does_not_cap_the_latest_chain() {
        let mut objects = golden_objects();
        let expected = plan_objects(&objects, CELL, None).unwrap();
        objects.insert(
            format!("cells/{CELL}/ltx/e1.seal.json"),
            SnapshotObject {
                body: br#"{"max_txid":0,"sealed_by_epoch":2}"#.to_vec(),
                created_at_ms: 100,
            },
        );
        let plan = plan_objects(&objects, CELL, None).unwrap();
        assert_eq!(plan, expected);
        assert!(!apply_plan(&plan).unwrap().bytes.is_empty());
    }

    #[test]
    fn corrupt_truncated_and_range_mismatched_objects_fail_closed() {
        let objects = golden_objects();
        let plan = plan_objects(&objects, CELL, Some(1)).unwrap();
        let body = &plan.files[0].body;
        // Pin which rejection fires. An `is_err()` assertion passes for any
        // reason, including a reason that has nothing to do with the edit, so
        // it cannot tell a decoder that fails closed from one that fails for
        // the wrong cause.
        let truncated = decode_ltx(&body[..body.len() - 1]).unwrap_err();
        assert_eq!(
            truncated, "LTX page index size mismatch",
            "dropping the last byte shortens the page index, not the header"
        );
        let mut corrupt_bytes = body.clone();
        corrupt_bytes[HEADER_SIZE + PAGE_HEADER_SIZE + 8] ^= 0x80;
        let corrupt = decode_ltx(&corrupt_bytes).unwrap_err();
        assert_eq!(
            corrupt, "invalid legacy LTX frame",
            "flipping a bit inside the first compressed page breaks its frame"
        );
        let mut wrong = plan.clone();
        wrong.files[0].max_txid += 1;
        assert!(apply_plan(&wrong)
            .unwrap_err()
            .contains("key and header ranges"));
    }

    #[test]
    fn shipping_compactor_overlap_selects_one_equivalent_lineage() {
        let mut objects = golden_objects();
        let inputs = objects
            .values()
            .map(|object| Cursor::new(object.body.clone()))
            .collect::<Vec<_>>();
        let mut compactor = celld_ltx::compactor::Compactor::new(Vec::new(), inputs);
        compactor.header_flags = HEADER_FLAG_NO_CHECKSUM;
        compactor.compact().unwrap();
        let compacted = compactor.into_writer();
        objects.insert(
            format!("cells/{CELL}/ltx/e1/0001/{:016x}-{:016x}.ltx", 1, 6),
            SnapshotObject {
                body: compacted,
                created_at_ms: 100,
            },
        );
        let plan = plan_objects(&objects, CELL, None).unwrap();
        assert_eq!(plan.files.len(), 1);
        assert_eq!(plan.files[0].level, 1);
        let overlap_rows = query_kv(&apply_plan(&plan).unwrap().bytes);
        let l0_rows = query_kv(
            &apply_plan(&plan_objects(&golden_objects(), CELL, None).unwrap())
                .unwrap()
                .bytes,
        );
        assert_eq!(overlap_rows, l0_rows);
    }

    #[test]
    fn destructive_and_randomized_snapshot_images_match_stock_sqlite() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("destructive.sqlite");
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "CREATE TABLE __celld_world_rows(tag TEXT PRIMARY KEY NOT NULL);\
                 INSERT INTO __celld_world_rows VALUES ('old-a'), ('old-b');",
            )
            .unwrap();
        drop(connection);
        let first = std::fs::read(&path).unwrap();
        let connection = Connection::open(&path).unwrap();
        connection
            .execute_batch(
                "DROP TABLE __celld_world_rows;\
                 CREATE TABLE __celld_world_rows(tag TEXT PRIMARY KEY NOT NULL);\
                 CREATE TABLE ddl_survivor(id INTEGER PRIMARY KEY);\
                 INSERT INTO __celld_world_rows VALUES ('new');",
            )
            .unwrap();
        drop(connection);
        let second = std::fs::read(&path).unwrap();
        let mut objects = BTreeMap::new();
        for (txid, image) in [(1_u64, first), (2, second)] {
            objects.insert(
                format!("cells/{CELL}/ltx/e1/0000/{:016x}-{txid:016x}.ltx", 1),
                SnapshotObject {
                    body: encode_snapshot(&image, txid),
                    created_at_ms: txid,
                },
            );
        }
        let restored = apply_plan(&plan_objects(&objects, CELL, None).unwrap()).unwrap();
        assert_eq!(read_world_rows(&restored.bytes).unwrap(), vec!["new"]);
        assert_eq!(
            fold_rows(
                &[
                    StateTransform::Insert(vec!["old-a".into(), "old-b".into()]),
                    StateTransform::DeleteAll,
                    StateTransform::Insert(vec!["new".into()]),
                ],
                3,
            ),
            BTreeSet::from(["new".to_string()])
        );

        for seed in 0..32_u64 {
            let random_path = directory.path().join(format!("random-{seed}.sqlite"));
            let connection = Connection::open(&random_path).unwrap();
            connection
                .execute_batch("CREATE TABLE __celld_world_rows(tag TEXT PRIMARY KEY NOT NULL);")
                .unwrap();
            let mut state = seed ^ 0x9e37_79b9_7f4a_7c15;
            let count = (seed % 31 + 1) as usize;
            for index in 0..count {
                state = state
                    .wrapping_mul(6_364_136_223_846_793_005)
                    .wrapping_add(1_442_695_040_888_963_407);
                connection
                    .execute(
                        "INSERT INTO __celld_world_rows(tag) VALUES (?1)",
                        [format!("{index:04}-{state:016x}")],
                    )
                    .unwrap();
            }
            drop(connection);
            let image = std::fs::read(&random_path).unwrap();
            let file = OracleFile {
                key: format!("cells/{CELL}/ltx/e1/0000/{:016x}-{:016x}.ltx", 1, 1),
                epoch: 1,
                level: 0,
                min_txid: 1,
                max_txid: 1,
                created_at_ms: seed,
                body: encode_snapshot(&image, 1),
            };
            let restored = apply_plan(&OraclePlan {
                epoch: 1,
                cap: 1,
                files: vec![file],
            })
            .unwrap();
            assert_eq!(restored.bytes, image, "randomized image seed {seed}");
        }
    }

    #[tokio::test]
    async fn independent_planner_differential_matches_shipping_at_every_golden_cut() {
        let directory = tempfile::tempdir().unwrap();
        let level = directory.path().join("ltx/0");
        std::fs::create_dir_all(&level).unwrap();
        for entry in std::fs::read_dir(golden_directory()).unwrap() {
            let entry = entry.unwrap();
            std::fs::copy(entry.path(), level.join(entry.file_name())).unwrap();
        }
        let client = FileReplicaClient::new(directory.path().to_string_lossy().into_owned());
        let objects = golden_objects();
        for target in 1..=6_u64 {
            let expected = plan_objects(&objects, CELL, Some(target)).unwrap();
            let actual = replica::calc_restore_plan(&client, TXID(target))
                .await
                .unwrap();
            let expected_ranges = expected
                .files
                .iter()
                .map(|file| (file.level as i32, file.min_txid, file.max_txid))
                .collect::<Vec<_>>();
            let actual_ranges = actual
                .iter()
                .map(|file| (file.level, file.min_txid.0, file.max_txid.0))
                .collect::<Vec<_>>();
            assert_eq!(actual_ranges, expected_ranges, "target {target}");
        }
    }

    fn encode_snapshot(image: &[u8], txid: u64) -> Vec<u8> {
        assert!(image.len() >= 100);
        let raw_page_size = u16::from_be_bytes([image[16], image[17]]);
        let page_size = if raw_page_size == 1 {
            65_536_u32
        } else {
            u32::from(raw_page_size)
        };
        assert_eq!(image.len() % page_size as usize, 0);
        let commit = (image.len() / page_size as usize) as u32;
        let mut header = [0_u8; HEADER_SIZE];
        header[..4].copy_from_slice(b"LTX1");
        header[4..8].copy_from_slice(&HEADER_FLAG_NO_CHECKSUM.to_be_bytes());
        header[8..12].copy_from_slice(&page_size.to_be_bytes());
        header[12..16].copy_from_slice(&commit.to_be_bytes());
        header[16..24].copy_from_slice(&1_u64.to_be_bytes());
        header[24..32].copy_from_slice(&txid.to_be_bytes());

        let mut output = header.to_vec();
        let mut hash = Crc64::default();
        hash.update(&header);
        let mut index = Vec::new();
        for page in 1..=commit {
            if page == lock_page(page_size) {
                continue;
            }
            let start = output.len();
            let offset = (page - 1) as usize * page_size as usize;
            let body = &image[offset..offset + page_size as usize];
            let compressed = lz4_flex::block::compress(body);
            let mut page_header = [0_u8; PAGE_HEADER_SIZE];
            page_header[..4].copy_from_slice(&page.to_be_bytes());
            page_header[4..].copy_from_slice(&PAGE_HEADER_FLAG_SIZE.to_be_bytes());
            output.extend_from_slice(&page_header);
            output.extend_from_slice(&(compressed.len() as u32).to_be_bytes());
            output.extend_from_slice(&compressed);
            hash.update(&page_header);
            hash.update(&(compressed.len() as u32).to_be_bytes());
            hash.update(body);
            write_uvarint(&mut index, u64::from(page));
            write_uvarint(&mut index, start as u64);
            write_uvarint(&mut index, (output.len() - start) as u64);
        }
        let zero = [0_u8; PAGE_HEADER_SIZE];
        output.extend_from_slice(&zero);
        hash.update(&zero);
        write_uvarint(&mut index, 0);
        output.extend_from_slice(&index);
        hash.update(&index);
        output.extend_from_slice(&(index.len() as u64).to_be_bytes());
        hash.update(&(index.len() as u64).to_be_bytes());
        output.extend_from_slice(&0_u64.to_be_bytes());
        hash.update(&0_u64.to_be_bytes());
        output.extend_from_slice(&(CHECKSUM_FLAG | hash.value()).to_be_bytes());
        output
    }

    fn write_uvarint(output: &mut Vec<u8>, mut value: u64) {
        while value >= 0x80 {
            output.write_all(&[value as u8 | 0x80]).unwrap();
            value >>= 7;
        }
        output.write_all(&[value as u8]).unwrap();
    }
}
