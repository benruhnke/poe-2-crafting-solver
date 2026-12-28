//! Solutions as files.

use super::{Header, PlanTable, Solution, Table};
use crate::tr;
use flate2::Compression;
use flate2::read::DeflateDecoder;
use flate2::write::DeflateEncoder;
use std::io::{Read, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"POECRFT1";

impl Solution {
    pub fn save(&self, path: &Path) -> Result<(), String> {
        let err = |e: std::io::Error| format!("{}: {e}", path.display());
        let header = serde_json::to_vec(&*self.header).map_err(|e| e.to_string())?;
        let mut out = MAGIC.to_vec();
        out.extend((header.len() as u64).to_le_bytes());
        out.extend(header);
        let t = &*self.table;
        out.extend((t.width as u64).to_le_bytes());
        let mut z = DeflateEncoder::new(out, Compression::fast());
        let floats = |v: &[f32]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };
        let actions = |v: &[u16]| -> Vec<u8> { v.iter().flat_map(|c| c.to_le_bytes()).collect() };
        z.write_all(&t.keys).map_err(err)?;
        z.write_all(&floats(&t.costs)).map_err(err)?;
        z.write_all(&actions(&t.best)).map_err(err)?;
        z.write_all(&floats(&t.finish)).map_err(err)?;
        for p in &t.plans {
            z.write_all(&floats(&p.x)).map_err(err)?;
            z.write_all(&floats(&p.y)).map_err(err)?;
            z.write_all(&actions(&p.best)).map_err(err)?;
        }
        let out = z.finish().map_err(err)?;
        // Write next to it first: an interrupted save must not leave half a file.
        let part = path.with_extension("part");
        std::fs::write(&part, out).map_err(err)?;
        std::fs::rename(&part, path).map_err(err)
    }

    pub fn load(path: &Path) -> Result<Solution, String> {
        let broken = || tr!("error.solution_file", file = path.display());
        let bytes = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let (header, at) = parse_header(&bytes).ok_or_else(broken)?;
        let width = u64::from_le_bytes(
            bytes
                .get(at..at + 8)
                .ok_or_else(broken)?
                .try_into()
                .unwrap(),
        ) as usize;
        let mut body = Vec::new();
        DeflateDecoder::new(&bytes[at + 8..])
            .read_to_end(&mut body)
            .map_err(|_| broken())?;
        let (n, plans) = (header.states, header.plans.len());
        let finish = if header.finish { 4 } else { 0 };
        if width > 1024
            || plans > 1024
            || body.len()
                != n.checked_mul(width + 6 + finish + 10 * plans)
                    .ok_or_else(broken)?
        {
            return Err(broken());
        }
        let mut rest = &body[..];
        let mut take = |bytes: usize| {
            let part;
            (part, rest) = rest.split_at(n * bytes);
            part
        };
        let floats = |b: &[u8]| -> Vec<f32> {
            let all = b.as_chunks::<4>().0.iter();
            all.map(|&c| f32::from_le_bytes(c)).collect()
        };
        let actions = |b: &[u8]| -> Vec<u16> {
            let all = b.as_chunks::<2>().0.iter();
            all.map(|&c| u16::from_le_bytes(c)).collect()
        };
        let table = Table {
            width,
            keys: take(width).to_vec(),
            costs: floats(take(4)),
            best: actions(take(2)),
            finish: floats(take(finish)),
            plans: (0..plans)
                .map(|_| PlanTable {
                    x: floats(take(4)),
                    y: floats(take(4)),
                    best: actions(take(2)),
                })
                .collect(),
        };
        Ok(Solution::with_table(header, table))
    }
}

/// The header and where the rest starts.
fn parse_header(bytes: &[u8]) -> Option<(Header, usize)> {
    let len = u64::from_le_bytes(bytes.strip_prefix(MAGIC)?.get(..8)?.try_into().ok()?) as usize;
    let end = len.checked_add(16)?;
    Some((serde_json::from_slice(bytes.get(16..end)?).ok()?, end))
}

pub(super) fn load_header(path: &Path) -> Option<Header> {
    let mut f = std::fs::File::open(path).ok()?;
    let mut start = [0; 16];
    f.read_exact(&mut start).ok()?;
    let len = u64::from_le_bytes(start[8..].try_into().ok()?);
    let mut json = Vec::new();
    f.take(len).read_to_end(&mut json).ok()?;
    (start.starts_with(MAGIC)).then(|| serde_json::from_slice(&json).ok())?
}
