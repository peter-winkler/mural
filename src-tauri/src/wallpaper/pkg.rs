//! PKGV binary archive reader used by Wallpaper Engine.
//!
//! Format:
//! ```text
//! [version_len: u32 LE] [version: version_len bytes, e.g. "PKGV0013\0"]
//! [file_count: u32 LE]
//! For each file:
//!   [name_len: u32 LE] [name: name_len bytes UTF-8]
//!   [offset: u32 LE]   <- relative to base_offset
//!   [length: u32 LE]
//! [base_offset = current position after TOC]
//! [raw data blob]
//! ```

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use anyhow::{bail, Context, Result};

// ── Public types ──────────────────────────────────────────────────────────────

/// A single entry in a PKGV archive.
#[derive(Debug, Clone)]
pub struct PkgEntry {
    pub name: String,
    /// Byte offset relative to the data blob start.
    pub offset: u32,
    pub length: u32,
}

/// An open PKGV archive.
pub struct PkgArchive {
    entries: Vec<PkgEntry>,
    base_offset: u64,
    reader: File,
}

impl PkgArchive {
    /// Open and parse the table-of-contents of a `.pkg` file.
    pub fn open(path: &Path) -> Result<Self> {
        let mut f = File::open(path)
            .with_context(|| format!("Cannot open pkg archive: {}", path.display()))?;

        // Version string
        let version_len = read_u32(&mut f)?;
        if version_len > 64 {
            bail!("Implausible version_len {} in PKGV header", version_len);
        }
        let mut version_buf = vec![0u8; version_len as usize];
        f.read_exact(&mut version_buf)
            .context("Failed to read PKGV version string")?;
        let version = String::from_utf8_lossy(&version_buf)
            .trim_end_matches('\0')
            .to_string();
        if !version.starts_with("PKGV") {
            bail!("Not a PKGV archive (version = {:?})", version);
        }

        // File count
        let file_count = read_u32(&mut f)?;
        if file_count > 100_000 {
            bail!("Implausible file_count {} in PKGV TOC", file_count);
        }

        // TOC entries
        let mut entries = Vec::with_capacity(file_count as usize);
        for _ in 0..file_count {
            let name_len = read_u32(&mut f)?;
            if name_len > 4096 {
                bail!("Implausible name_len {} in PKGV TOC entry", name_len);
            }
            let mut name_buf = vec![0u8; name_len as usize];
            f.read_exact(&mut name_buf)
                .context("Failed to read PKGV entry name")?;
            let name = String::from_utf8_lossy(&name_buf)
                .trim_end_matches('\0')
                .to_string();

            let offset = read_u32(&mut f)?;
            let length = read_u32(&mut f)?;
            entries.push(PkgEntry {
                name,
                offset,
                length,
            });
        }

        // The current position is the data blob start
        let base_offset = f
            .stream_position()
            .context("Failed to get PKGV base offset")?;

        Ok(PkgArchive {
            entries,
            base_offset,
            reader: f,
        })
    }

    /// List all entries in the archive.
    pub fn entries(&self) -> &[PkgEntry] {
        &self.entries
    }

    /// Read the full content of a named file from the archive.
    ///
    /// Returns `None` if no entry with that name exists.
    pub fn read_file(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        let entry = match self.entries.iter().find(|e| e.name == name) {
            Some(e) => e.clone(),
            None => return Ok(None),
        };

        let abs_offset = self.base_offset + entry.offset as u64;
        self.reader
            .seek(SeekFrom::Start(abs_offset))
            .with_context(|| format!("Seek to entry '{}' failed", name))?;

        let mut buf = vec![0u8; entry.length as usize];
        self.reader
            .read_exact(&mut buf)
            .with_context(|| format!("Read entry '{}' failed", name))?;

        Ok(Some(buf))
    }

    /// Read a file by exact name or by file-stem match (any path, any extension).
    ///
    /// WE material files often reference textures by stem only (e.g. `"beach"`
    /// while the archive contains `"materials/beach.tex"`). This method tries
    /// the exact name first, then falls back to finding any entry whose
    /// `file_stem()` matches the `file_name()` of `name`.
    ///
    /// Returns `None` if no matching entry exists.
    pub fn read_file_by_name_or_stem(&mut self, name: &str) -> Result<Option<Vec<u8>>> {
        // 1. Exact match
        if let Some(data) = self.read_file(name)? {
            return Ok(Some(data));
        }

        // 2. Stem match: find an entry whose file_stem equals the file_name of `name`.
        //    When the requested name has no extension, prefer .tex over other types
        //    (multiple PKG entries often share a stem: model.json and texture.tex).
        let want_stem = std::path::Path::new(name)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned());

        let Some(want) = want_stem else {
            return Ok(None);
        };

        let stem_matches: Vec<_> = self
            .entries
            .iter()
            .filter(|e| {
                std::path::Path::new(&e.name)
                    .file_stem()
                    .map(|s| s.to_string_lossy() == want.as_str())
                    .unwrap_or(false)
            })
            .collect();

        // Prefer .tex, then anything
        let entry = stem_matches
            .iter()
            .find(|e| e.name.ends_with(".tex"))
            .or_else(|| stem_matches.first())
            .map(|e| (*e).clone());

        let Some(entry) = entry else { return Ok(None) };

        let abs_offset = self.base_offset + entry.offset as u64;
        self.reader
            .seek(SeekFrom::Start(abs_offset))
            .with_context(|| format!("Seek to entry '{}' failed", entry.name))?;

        let mut buf = vec![0u8; entry.length as usize];
        self.reader
            .read_exact(&mut buf)
            .with_context(|| format!("Read entry '{}' failed", entry.name))?;

        Ok(Some(buf))
    }

    /// Extract a named file to `dest` on disk.
    ///
    /// Returns `false` if the entry was not found (no file is written).
    pub fn extract_file(&mut self, name: &str, dest: &Path) -> Result<bool> {
        match self.read_file(name)? {
            Some(data) => {
                std::fs::write(dest, &data).with_context(|| {
                    format!("Write extracted '{}' to '{}' failed", name, dest.display())
                })?;
                Ok(true)
            }
            None => Ok(false),
        }
    }
}

// ── Helpers ───────────────────────────────────────────────────────────────────

fn read_u32(f: &mut File) -> Result<u32> {
    let mut buf = [0u8; 4];
    f.read_exact(&mut buf)
        .context("Unexpected EOF reading u32")?;
    Ok(u32::from_le_bytes(buf))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::io::Write;
    use std::path::PathBuf;

    /// Build a synthetic PKGV archive in memory and return the bytes.
    pub(crate) fn build_pkg(files: &[(&str, &[u8])]) -> Vec<u8> {
        let mut buf = Vec::new();

        // Version: "PKGV0013\0" (9 bytes)
        let version = b"PKGV0013\0";
        buf.extend_from_slice(&(version.len() as u32).to_le_bytes());
        buf.extend_from_slice(version);

        // File count
        buf.extend_from_slice(&(files.len() as u32).to_le_bytes());

        // TOC: calculate offsets based on cumulative data sizes
        let mut data_parts: Vec<Vec<u8>> = Vec::new();
        let mut cumulative_offset: u32 = 0;
        for (name, data) in files {
            let name_bytes = name.as_bytes();
            buf.extend_from_slice(&(name_bytes.len() as u32).to_le_bytes());
            buf.extend_from_slice(name_bytes);
            buf.extend_from_slice(&cumulative_offset.to_le_bytes());
            buf.extend_from_slice(&(data.len() as u32).to_le_bytes());
            cumulative_offset += data.len() as u32;
            data_parts.push(data.to_vec());
        }

        // Data blob
        for part in data_parts {
            buf.extend_from_slice(&part);
        }

        buf
    }

    fn write_temp_pkg(tag: &str, files: &[(&str, &[u8])]) -> PathBuf {
        let bytes = build_pkg(files);
        let path = std::env::temp_dir().join(format!("mural_test_pkg_{}.pkg", tag));
        std::fs::write(&path, &bytes).unwrap();
        path
    }

    #[test]
    fn test_open_and_list_entries() {
        let path = write_temp_pkg(
            "list",
            &[("scene.json", b"{}"), ("images/bg.png", &[0u8; 8])],
        );
        let pkg = PkgArchive::open(&path).unwrap();
        let names: Vec<&str> = pkg.entries().iter().map(|e| e.name.as_str()).collect();
        assert_eq!(names, vec!["scene.json", "images/bg.png"]);
    }

    #[test]
    fn test_read_file_round_trip() {
        let content = b"{ \"key\": \"value\" }";
        let path = write_temp_pkg("round_trip", &[("data.json", content)]);
        let mut pkg = PkgArchive::open(&path).unwrap();
        let read = pkg.read_file("data.json").unwrap().expect("file missing");
        assert_eq!(read, content);
    }

    #[test]
    fn test_multiple_files_correct_offsets() {
        let path = write_temp_pkg(
            "multi",
            &[("a.txt", b"hello"), ("b.txt", b"world!"), ("c.txt", b"123")],
        );
        let mut pkg = PkgArchive::open(&path).unwrap();
        assert_eq!(pkg.read_file("a.txt").unwrap().unwrap(), b"hello");
        assert_eq!(pkg.read_file("b.txt").unwrap().unwrap(), b"world!");
        assert_eq!(pkg.read_file("c.txt").unwrap().unwrap(), b"123");
    }

    #[test]
    fn test_missing_file_returns_none() {
        let path = write_temp_pkg("missing", &[("present.txt", b"yes")]);
        let mut pkg = PkgArchive::open(&path).unwrap();
        assert!(pkg.read_file("absent.txt").unwrap().is_none());
    }

    #[test]
    fn test_extract_file() {
        let content = b"shader source code";
        let path = write_temp_pkg("extract", &[("effects/blur.frag", content)]);
        let mut pkg = PkgArchive::open(&path).unwrap();

        let dest_path = std::env::temp_dir().join("mural_test_pkg_extract_out.frag");
        let found = pkg.extract_file("effects/blur.frag", &dest_path).unwrap();
        assert!(found);
        assert_eq!(std::fs::read(&dest_path).unwrap(), content);
    }

    #[test]
    fn test_invalid_magic_rejected() {
        // Build a file with wrong magic
        let mut bytes = Vec::new();
        let version = b"NOTPKG000\0";
        bytes.extend_from_slice(&(version.len() as u32).to_le_bytes());
        bytes.extend_from_slice(version);
        bytes.extend_from_slice(&0u32.to_le_bytes()); // file_count = 0

        let path = std::env::temp_dir().join("mural_test_pkg_invalid.pkg");
        let mut f = std::fs::File::create(&path).unwrap();
        f.write_all(&bytes).unwrap();

        let result = PkgArchive::open(&path);
        assert!(result.is_err());
    }

    #[test]
    #[ignore = "requires real scene.pkg from Wallpaper Engine installation"]
    fn test_real_scene_pkg() {
        let pkg_path = std::path::Path::new(
            "/home/peter/.local/share/Steam/steamapps/workshop/content/431960/3139665355/scene.pkg",
        );
        if !pkg_path.exists() {
            return;
        }
        let mut pkg = PkgArchive::open(pkg_path).unwrap();
        let entries = pkg.entries();
        println!("Found {} entries:", entries.len());
        for e in entries.iter().take(10) {
            println!("  {} ({} bytes)", e.name, e.length);
        }
        let scene = pkg.read_file("scene.json").unwrap();
        assert!(scene.is_some(), "scene.json missing from pkg");
    }
}
