#![allow(dead_code)]
//! Cache persistente, acotado y sin estado en memoria de las capas procesadas.

use crate::config::IconGlass;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

const MAGIC: &[u8; 4] = b"GDIK";
const FORMAT_VERSION: u16 = 1;
const MAX_ENTRY_BYTES: u64 = 8 * 1024 * 1024;
const MAX_SOURCE_BYTES: usize = 1024 * 1024;
const MAX_LAYERS: u8 = 32;
const FNV_OFFSET: u64 = 0xcbf29ce484222325;
const FNV_PRIME: u64 = 0x100000001b3;

pub const DEFAULT_MAX_BYTES: u64 = 64 * 1024 * 1024;

/// Identidad completa de una imagen procesada. `version` permite invalidar el
/// resultado cuando cambia el algoritmo de las capas, independientemente del
/// formato interno del archivo.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Key {
    pub source: String,
    pub mtime: u64,
    pub len: u64,
    pub fx_hash: u64,
    pub size: u32,
    pub layers: u8,
    pub version: u32,
}

/// Cache en disco. No conserva un índice de entradas en RAM: búsquedas y
/// expulsiones recorren el directorio, cuyo tamaño está limitado por bytes.
pub struct IconCache {
    dir: PathBuf,
    max_bytes: u64,
}

impl IconCache {
    pub fn open(dir: impl AsRef<Path>, max_bytes: u64) -> io::Result<Self> {
        let dir = dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir)?;
        for item in fs::read_dir(&dir)? {
            let item = match item {
                Ok(item) => item,
                Err(_) => continue,
            };
            if item.path().extension().is_some_and(|ext| ext == "tmp") {
                let _ = fs::remove_file(item.path());
            }
        }
        let cache = Self { dir, max_bytes };
        // También aplica un límite más bajo si cambió la configuración desde
        // la última ejecución.
        cache.evict_to_limit(Path::new(""));
        Ok(cache)
    }

    /// Directorio compartido de usuario para la integración de producción.
    pub fn default_dir() -> Option<PathBuf> {
        std::env::var_os("LOCALAPPDATA")
            .map(|base| PathBuf::from(base).join("GlassDock").join("iconcache"))
    }

    pub fn get(&self, key: &Key) -> Option<Vec<Vec<u8>>> {
        for path in self.paths_for(key) {
            if !path.exists() {
                continue;
            }
            match read_entry(&path, key) {
                Ok(Some(layers)) => {
                    if let Ok(file) = OpenOptions::new().write(true).open(&path) {
                        let _ = file.set_modified(SystemTime::now());
                    }
                    return Some(layers);
                }
                Ok(None) => {}
                Err(()) => {
                    let _ = fs::remove_file(&path);
                }
            }
        }
        None
    }

    pub fn put(&self, key: &Key, layers: &[Vec<u8>]) -> io::Result<()> {
        validate_layers(key, layers)?;
        let key_bytes = encode_key(key)?;
        let fingerprint = fnv1a(&key_bytes);
        let Some(dest) = self.path_for_put(key, fingerprint) else {
            return Ok(());
        };

        let encoded_len = layers
            .iter()
            .try_fold(31usize + key_bytes.len(), |n, layer| {
                n.checked_add(8)?.checked_add(layer.len())
            });
        let Some(encoded_len) = encoded_len else {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "cache entry too large",
            ));
        };
        if encoded_len as u64 > self.max_bytes || encoded_len as u64 > MAX_ENTRY_BYTES {
            return Ok(());
        }

        let bytes = encode_entry(key, &key_bytes, fingerprint, layers)?;

        let temp = self.dir.join(format!(
            ".{:016x}.{}.{}.tmp",
            fingerprint,
            std::process::id(),
            TEMP_SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed),
        ));
        let write_result = (|| {
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temp)?;
            file.write_all(&bytes)?;
            file.sync_all()?;
            drop(file);
            replace_file(&temp, &dest)
        })();
        if write_result.is_err() {
            let _ = fs::remove_file(&temp);
            return write_result;
        }
        self.evict_to_limit(&dest);
        Ok(())
    }

    fn paths_for(&self, key: &Key) -> Vec<PathBuf> {
        let Ok(key_bytes) = encode_key(key) else {
            return Vec::new();
        };
        let fingerprint = fnv1a(&key_bytes);
        (0..MAX_COLLISION_SLOTS)
            .map(|slot| self.entry_path(fingerprint, slot))
            .take_while(|path| path.exists())
            .collect()
    }

    fn path_for_put(&self, key: &Key, fingerprint: u64) -> Option<PathBuf> {
        for slot in 0..MAX_COLLISION_SLOTS {
            let path = self.entry_path(fingerprint, slot);
            if !path.exists() || matches!(read_entry(&path, key), Ok(Some(_)) | Err(())) {
                return Some(path);
            }
        }
        None
    }

    fn entry_path(&self, fingerprint: u64, slot: u16) -> PathBuf {
        if slot == 0 {
            self.dir.join(format!("{fingerprint:016x}.gic"))
        } else {
            self.dir.join(format!("{fingerprint:016x}-{slot}.gic"))
        }
    }

    fn evict_to_limit(&self, just_written: &Path) {
        let Ok(entries) = fs::read_dir(&self.dir) else {
            return;
        };
        let mut files = Vec::new();
        let mut total = 0u64;
        for item in entries.flatten() {
            let path = item.path();
            if path.extension().is_none_or(|ext| ext != "gic") {
                continue;
            }
            let Ok(meta) = item.metadata() else { continue };
            total = total.saturating_add(meta.len());
            files.push((
                path,
                meta.len(),
                meta.modified().unwrap_or(SystemTime::UNIX_EPOCH),
            ));
        }
        files.sort_by_key(|(_, _, modified)| *modified);
        for (path, bytes, _) in files {
            if total <= self.max_bytes {
                break;
            }
            if path == just_written {
                continue;
            }
            if fs::remove_file(path).is_ok() {
                total = total.saturating_sub(bytes);
            }
        }
    }
}

const MAX_COLLISION_SLOTS: u16 = 64;
static TEMP_SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// Hash estable de todos los parámetros que cambian el resultado visual.
/// Se codifican flotantes por bits y `overrides` en orden BTreeMap.
pub fn icon_glass_hash(fx: &IconGlass) -> u64 {
    let mut bytes = Vec::with_capacity(128);
    bytes.push(match fx.style {
        crate::config::IconStyle::Glass => 0,
        crate::config::IconStyle::Native => 1,
    });
    for value in [
        fx.glass_body,
        fx.color_opacity,
        fx.saturation,
        fx.bevel,
        fx.bevel_width,
        fx.specular,
        fx.shininess,
        fx.gloss,
        fx.gloss_height,
        fx.light_angle,
        fx.shadow,
    ] {
        bytes.extend_from_slice(&value.to_bits().to_le_bytes());
    }
    for (key, value) in &fx.overrides {
        put_string(&mut bytes, key);
        put_string(&mut bytes, value);
    }
    fnv1a(&bytes)
}

fn validate_layers(key: &Key, layers: &[Vec<u8>]) -> io::Result<()> {
    if key.source.len() > MAX_SOURCE_BYTES || key.layers == 0 || key.layers > MAX_LAYERS {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "invalid cache key",
        ));
    }
    if usize::from(key.layers) != layers.len() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "layer count does not match key",
        ));
    }
    let expected = (key.size as usize)
        .checked_mul(key.size as usize)
        .and_then(|pixels| pixels.checked_mul(4))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "image dimensions overflow"))?;
    if expected == 0 || layers.iter().any(|layer| layer.len() != expected) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "layer dimensions do not match key",
        ));
    }
    Ok(())
}

fn encode_key(key: &Key) -> io::Result<Vec<u8>> {
    if key.source.len() > MAX_SOURCE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "source key is too long",
        ));
    }
    let mut out = Vec::with_capacity(key.source.len() + 37);
    put_string(&mut out, &key.source);
    out.extend_from_slice(&key.mtime.to_le_bytes());
    out.extend_from_slice(&key.len.to_le_bytes());
    out.extend_from_slice(&key.fx_hash.to_le_bytes());
    out.extend_from_slice(&key.size.to_le_bytes());
    out.push(key.layers);
    out.extend_from_slice(&key.version.to_le_bytes());
    Ok(out)
}

fn encode_entry(
    key: &Key,
    key_bytes: &[u8],
    fingerprint: u64,
    layers: &[Vec<u8>],
) -> io::Result<Vec<u8>> {
    let total = 23usize
        .checked_add(key_bytes.len())
        .and_then(|n| {
            layers
                .iter()
                .try_fold(n, |n, layer| n.checked_add(8)?.checked_add(layer.len()))
        })
        .and_then(|n| n.checked_add(8))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "cache entry too large"))?;
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(MAGIC);
    out.extend_from_slice(&FORMAT_VERSION.to_le_bytes());
    out.extend_from_slice(&key.size.to_le_bytes());
    out.push(key.layers);
    out.extend_from_slice(&fingerprint.to_le_bytes());
    out.extend_from_slice(&(key_bytes.len() as u32).to_le_bytes());
    out.extend_from_slice(key_bytes);
    for layer in layers {
        out.extend_from_slice(&(layer.len() as u64).to_le_bytes());
        out.extend_from_slice(layer);
    }
    let checksum = fnv1a(&out);
    out.extend_from_slice(&checksum.to_le_bytes());
    Ok(out)
}

/// `Ok(None)` means the file belongs to a different key; `Err(())` means it
/// is malformed and should be deleted by the caller.
fn read_entry(path: &Path, expected: &Key) -> Result<Option<Vec<Vec<u8>>>, ()> {
    let meta = fs::metadata(path).map_err(|_| ())?;
    let file_len = meta.len();
    if file_len < 31 || file_len > MAX_ENTRY_BYTES || file_len > usize::MAX as u64 {
        return Err(());
    }
    let bytes = fs::read(path).map_err(|_| ())?;
    if bytes.len() < 31 || &bytes[..4] != MAGIC || read_u16(&bytes, 4)? != FORMAT_VERSION {
        return Err(());
    }
    let size = read_u32(&bytes, 6)?;
    let count = *bytes.get(10).ok_or(())?;
    let fingerprint = read_u64(&bytes, 11)?;
    let key_len = read_u32(&bytes, 19)? as usize;
    if count == 0 || count > MAX_LAYERS || key_len > MAX_SOURCE_BYTES + 37 {
        return Err(());
    }
    let key_start = 23usize;
    let key_end = key_start.checked_add(key_len).ok_or(())?;
    let layers_end = bytes.len().checked_sub(8).ok_or(())?;
    if key_end > layers_end {
        return Err(());
    }
    let stored_key = &bytes[key_start..key_end];
    if fnv1a(stored_key) != fingerprint {
        return Err(());
    }
    let expected_bytes = encode_key(expected).map_err(|_| ())?;
    if stored_key != expected_bytes {
        return Ok(None);
    }
    if size != expected.size || count != expected.layers {
        return Err(());
    }
    let stored_checksum = read_u64(&bytes, layers_end)?;
    if fnv1a(&bytes[..layers_end]) != stored_checksum {
        return Err(());
    }

    let expected_len = (size as usize)
        .checked_mul(size as usize)
        .and_then(|n| n.checked_mul(4))
        .ok_or(())?;
    let mut offset = key_end;
    let mut layers = Vec::with_capacity(count as usize);
    for _ in 0..count {
        let len = read_u64(&bytes, offset)?;
        offset = offset.checked_add(8).ok_or(())?;
        if len != expected_len as u64 || len > MAX_ENTRY_BYTES {
            return Err(());
        }
        let end = offset.checked_add(len as usize).ok_or(())?;
        if end > layers_end {
            return Err(());
        }
        layers.push(bytes[offset..end].to_vec());
        offset = end;
    }
    if offset != layers_end {
        return Err(());
    }
    Ok(Some(layers))
}

fn replace_file(temp: &Path, dest: &Path) -> io::Result<()> {
    match fs::rename(temp, dest) {
        Ok(()) => Ok(()),
        Err(first) if dest.exists() => {
            fs::remove_file(dest)?;
            fs::rename(temp, dest).map_err(|_| first)
        }
        Err(error) => Err(error),
    }
}

fn put_string(out: &mut Vec<u8>, value: &str) {
    out.extend_from_slice(&(value.len() as u32).to_le_bytes());
    out.extend_from_slice(value.as_bytes());
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(FNV_OFFSET, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(FNV_PRIME)
    })
}

fn read_u16(bytes: &[u8], at: usize) -> Result<u16, ()> {
    Ok(u16::from_le_bytes(
        bytes
            .get(at..at.checked_add(2).ok_or(())?)
            .ok_or(())?
            .try_into()
            .map_err(|_| ())?,
    ))
}

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, ()> {
    Ok(u32::from_le_bytes(
        bytes
            .get(at..at.checked_add(4).ok_or(())?)
            .ok_or(())?
            .try_into()
            .map_err(|_| ())?,
    ))
}

fn read_u64(bytes: &[u8], at: usize) -> Result<u64, ()> {
    Ok(u64::from_le_bytes(
        bytes
            .get(at..at.checked_add(8).ok_or(())?)
            .ok_or(())?
            .try_into()
            .map_err(|_| ())?,
    ))
}
