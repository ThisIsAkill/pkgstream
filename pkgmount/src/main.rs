//! pkgmount — expose a PS5 .pkg as a read-only virtual game folder for SMB streaming.
//!
//! The package inner PFS is decoded lazily (NAPS/Kraken) on read, with an LRU
//! decoded-block cache (size set by PKGMOUNT_CACHE_BLOCKS).
//! No full extraction is written to disk.

use std::collections::{BTreeMap, HashMap};
use std::ffi::OsStr;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use anyhow::{Context, Result, bail};
use fuser::{
    FileAttr, FileType, Filesystem, KernelConfig, MountOption, ReplyAttr, ReplyData,
    ReplyDirectory, ReplyEmpty, ReplyEntry, ReplyOpen, Request,
};
use ps5pkgtool::build::source::Source;
use ps5pkgtool::build::tree::from_pkg;
use ps5pkgtool::inner::{Decoded, decode_block_into};

// The mounted package is immutable and the mount is read-only, so attributes
// and directory entries never change for the life of the mount. A long TTL lets
// the kernel (and Samba above it) cache metadata instead of re-stat'ing on every
// open, which cuts a round-trip per file the game touches.
const TTL: Duration = Duration::from_secs(86_400);
// How many decoded NAPS blocks to keep in RAM (blocks are ~64 KiB uncompressed,
// so 256 ≈ 16 MiB per mounted game). The kernel page cache already serves warm
// re-reads of the same offset (FOPEN_KEEP_CACHE), so this cache mainly cuts the
// cost of *re-decoding* a block on the cold and random-seek paths (gameplay
// seeks, sub-block reads, kernel cache evicted under memory pressure). Override
// with PKGMOUNT_CACHE_BLOCKS.
const DEFAULT_CACHE_BLOCKS: usize = 256;
const BLKSIZE: u32 = 128 * 1024;

enum FileBytes {
    Mem(Arc<Vec<u8>>),
    Pkg { dec: Arc<Decoded>, offset: i64 },
}

struct Node {
    parent: u64,
    name: String,
    is_dir: bool,
    size: u64,
    children: BTreeMap<String, u64>,
    file: Option<usize>,
}

struct PkgFs {
    nodes: Vec<Node>,
    files: Vec<FileBytes>,
    /// File length by file index, parallel to `files`. Lets `read_file` get a
    /// file's size without scanning every node on each read.
    file_sizes: Vec<u64>,
    /// Decoded-block LRU keyed by block index: value is (last-access tick, data).
    /// Lookups are O(1); eviction scans for the oldest tick, which only happens
    /// on a cold miss once the cache is full (rare next to a Kraken decode).
    cache: HashMap<usize, (u64, Arc<Vec<u8>>)>,
    cache_cap: usize,
    tick: u64,
    scratch: Vec<u8>,
    uid: u32,
    gid: u32,
}

/// True if `path` is one of the `hide` entries or lies below one. Case-insensitive.
fn is_hidden(path: &str, hide: &[String]) -> bool {
    let path = path.trim_matches('/').to_ascii_lowercase();
    hide.iter().any(|h| {
        let h = h.trim_matches('/').to_ascii_lowercase();
        !h.is_empty() && path.strip_prefix(&h).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    })
}

impl PkgFs {
    fn new(pkg_path: &Path, hide: &[String]) -> Result<Self> {
        let mut srcs = from_pkg(pkg_path, None).with_context(|| format!("opening {}", pkg_path.display()))?;
        srcs.retain(|s| {
            let hidden = is_hidden(&s.path, hide);
            if hidden {
                eprintln!("pkgmount: hiding {}", s.path);
            }
            !hidden
        });
        let mut files = Vec::with_capacity(srcs.len());
        let mut fs = PkgFs {
            nodes: vec![
                Node {
                    parent: 0,
                    name: String::new(),
                    is_dir: true,
                    size: 0,
                    children: BTreeMap::new(),
                    file: None,
                },
                Node {
                    parent: 1,
                    name: String::new(),
                    is_dir: true,
                    size: 0,
                    children: BTreeMap::new(),
                    file: None,
                },
            ],
            files: Vec::new(),
            file_sizes: Vec::new(),
            cache: HashMap::new(),
            cache_cap: std::env::var("PKGMOUNT_CACHE_BLOCKS")
                .ok()
                .and_then(|v| v.parse::<usize>().ok())
                .filter(|&n| n > 0)
                .unwrap_or(DEFAULT_CACHE_BLOCKS),
            tick: 0,
            scratch: Vec::new(),
            uid: unsafe { libc::getuid() } as u32,
            gid: unsafe { libc::getgid() } as u32,
        };
        for s in srcs {
            // Silksong's eboot loads "Il2CppUserAssemblies.prx" (capital C), while the
            // package stores "Il2cppUserAssemblies.prx". PS5 internal storage is
            // case-sensitive, so normalize the virtual tree to the name the game asks for.
            let mut path = s.path.clone();
            if path == "Media/Modules/Il2cppUserAssemblies.prx" {
                path = "Media/Modules/Il2CppUserAssemblies.prx".to_string();
            }
            let data = match s.src {
                Source::Mem(d) => FileBytes::Mem(d),
                Source::Pkg(dec, offset) => FileBytes::Pkg { dec, offset },
                _ => bail!("unexpected source for {}", s.path),
            };
            files.push((path, s.len, data));
        }
        fs.files = files.iter().map(|(_, _, d)| match d {
            FileBytes::Mem(m) => FileBytes::Mem(m.clone()),
            FileBytes::Pkg { dec, offset } => FileBytes::Pkg { dec: dec.clone(), offset: *offset },
        }).collect();
        fs.file_sizes = files.iter().map(|(_, len, _)| *len).collect();
        for (idx, (path, len, _)) in files.iter().enumerate() {
            let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
            if parts.is_empty() {
                continue;
            }
            let mut parent = 1u64;
            for (i, part) in parts.iter().enumerate() {
                let last = i + 1 == parts.len();
                if let Some(&ino) = fs.nodes[parent as usize].children.get(*part) {
                    if last {
                        bail!("duplicate path in package: {path}");
                    }
                    parent = ino;
                    continue;
                }
                let ino = fs.nodes.len() as u64;
                fs.nodes.push(Node {
                    parent,
                    name: (*part).to_string(),
                    is_dir: !last,
                    size: if last { *len } else { 0 },
                    children: BTreeMap::new(),
                    file: if last { Some(idx) } else { None },
                });
                fs.nodes[parent as usize].children.insert((*part).to_string(), ino);
                parent = ino;
            }
        }
        Ok(fs)
    }

    fn attr(&self, ino: u64) -> Option<FileAttr> {
        let n = self.nodes.get(ino as usize)?;
        let kind = if n.is_dir { FileType::Directory } else { FileType::RegularFile };
        let mtime = SystemTime::UNIX_EPOCH + Duration::from_secs(1_800_000_000);
        Some(FileAttr {
            ino,
            size: if n.is_dir { 0 } else { n.size },
            blocks: if n.is_dir { 0 } else { n.size.div_ceil(512) },
            atime: mtime,
            mtime,
            ctime: mtime,
            crtime: mtime,
            kind,
            perm: if n.is_dir { 0o555 } else { 0o444 },
            nlink: if n.is_dir { 2 } else { 1 },
            uid: self.uid,
            gid: self.gid,
            rdev: 0,
            blksize: BLKSIZE,
            flags: 0,
        })
    }

    fn path_of(&self, ino: u64) -> String {
        let mut parts = Vec::new();
        let mut cur = ino;
        while cur > 1 && (cur as usize) < self.nodes.len() {
            let n = &self.nodes[cur as usize];
            parts.push(n.name.clone());
            cur = n.parent;
        }
        parts.reverse();
        format!("/{}", parts.join("/"))
    }

    fn get_block(&mut self, dec: &Decoded, idx: usize) -> Result<Arc<Vec<u8>>> {
        self.tick += 1;
        if let Some(entry) = self.cache.get_mut(&idx) {
            entry.0 = self.tick;
            return Ok(entry.1.clone());
        }
        let blocks = dec.blocks();
        let b = blocks.get(idx).with_context(|| format!("invalid NAPS block {idx}"))?;
        let mut data = vec![0u8; b.uncompressed_length as usize];
        decode_block_into(blocks, idx, dec.outer.as_ref(), dec.inner_len, &mut data, &mut self.scratch)
            .with_context(|| format!("decoding NAPS block {idx}"))?;
        let data = Arc::new(data);
        if self.cache.len() >= self.cache_cap {
            if let Some((&oldest, _)) = self.cache.iter().min_by_key(|(_, (t, _))| *t) {
                self.cache.remove(&oldest);
            }
        }
        self.cache.insert(idx, (self.tick, data.clone()));
        Ok(data)
    }

    fn read_file(&mut self, file_idx: usize, offset: u64, out: &mut [u8]) -> Result<usize> {
        let size = *self.file_sizes.get(file_idx).context("file size missing")?;
        if offset >= size || out.is_empty() {
            return Ok(0);
        }
        let want = out.len().min((size - offset) as usize);
        let out = &mut out[..want];
        let file = match self.files.get(file_idx).context("file missing")? {
            FileBytes::Mem(d) => FileBytes::Mem(d.clone()),
            FileBytes::Pkg { dec, offset } => FileBytes::Pkg { dec: dec.clone(), offset: *offset },
        };
        match file {
            FileBytes::Mem(d) => out.copy_from_slice(&d[offset as usize..offset as usize + want]),
            FileBytes::Pkg { dec, offset: base } => {
                let mut pos = base + offset as i64;
                let blocks = dec.blocks();
                let end = pos + out.len() as i64;
                if pos < 0 || end > dec.mount_len {
                    bail!("read beyond inner mount");
                }
                let mut done = 0usize;
                while done < out.len() {
                    let idx = blocks.partition_point(|b| b.end() <= pos);
                    if idx >= blocks.len() || blocks[idx].uncompressed_offset > pos {
                        bail!("inner mount offset 0x{pos:X} is not covered by a NAPS block");
                    }
                    let b = blocks[idx];
                    let inb = (pos - b.uncompressed_offset) as usize;
                    let n = (b.uncompressed_length as usize - inb).min(out.len() - done);
                    let data = self.get_block(&dec, idx)?;
                    out[done..done + n].copy_from_slice(&data[inb..inb + n]);
                    done += n;
                    pos += n as i64;
                }
            }
        }
        Ok(want)
    }
}

impl Filesystem for PkgFs {
    fn init(&mut self, _req: &Request<'_>, config: &mut KernelConfig) -> Result<(), libc::c_int> {
        // Deepen the kernel's read pipeline for streaming. Samba reads this mount
        // on behalf of the console; a large read-ahead lets the kernel prefetch
        // and decode whole chunks ahead of each network send instead of stalling
        // one ~128 KiB read at a time (measured: ~2x the console's throughput).
        // set_* clamp to what the kernel allows, so ask big and accept the cap.
        let want_readahead = 8 * 1024 * 1024;
        if let Err(max) = config.set_max_readahead(want_readahead) {
            let _ = config.set_max_readahead(max);
        }
        Ok(())
    }

    fn lookup(&mut self, _req: &Request<'_>, parent: u64, name: &OsStr, reply: ReplyEntry) {
        let Some(p) = self.nodes.get(parent as usize) else {
            reply.error(libc::ENOENT);
            return;
        };
        if !p.is_dir {
            reply.error(libc::ENOTDIR);
            return;
        }
        let key = match std::str::from_utf8(name.as_bytes()) {
            Ok(s) => s,
            Err(_) => {
                reply.error(libc::ENOENT);
                return;
            }
        };
        let Some(&ino) = p.children.get(key) else {
            reply.error(libc::ENOENT);
            return;
        };
        match self.attr(ino) {
            Some(a) => reply.entry(&TTL, &a, 0),
            None => reply.error(libc::ENOENT),
        }
    }

    fn getattr(&mut self, _req: &Request<'_>, ino: u64, _fh: Option<u64>, reply: ReplyAttr) {
        match self.attr(ino) {
            Some(a) => reply.attr(&TTL, &a),
            None => reply.error(libc::ENOENT),
        }
    }

    fn open(&mut self, _req: &Request<'_>, ino: u64, _flags: i32, reply: ReplyOpen) {
        match self.nodes.get(ino as usize) {
            Some(n) if !n.is_dir => {
                eprintln!("OPEN {}", self.path_of(ino));
                // Immutable content: let the kernel keep the page cache across
                // opens so re-reads are served from RAM and readahead works,
                // instead of re-decoding every block on each open.
                reply.opened(0, fuser::consts::FOPEN_KEEP_CACHE)
            }
            Some(_) => reply.error(libc::EISDIR),
            None => reply.error(libc::ENOENT),
        }
    }

    fn read(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        size: u32,
        _flags: i32,
        _lock_owner: Option<u64>,
        reply: ReplyData,
    ) {
        if offset < 0 {
            reply.error(libc::EINVAL);
            return;
        }
        let Some(n) = self.nodes.get(ino as usize) else {
            reply.error(libc::ENOENT);
            return;
        };
        let Some(file_idx) = n.file else {
            reply.error(libc::EISDIR);
            return;
        };
        let mut buf = vec![0u8; size as usize];
        match self.read_file(file_idx, offset as u64, &mut buf) {
            Ok(n) => reply.data(&buf[..n]),
            Err(e) => {
                eprintln!("pkgmount: read error ino={ino} off={offset} size={size}: {e:#}");
                reply.error(libc::EIO);
            }
        }
    }

    fn readdir(
        &mut self,
        _req: &Request<'_>,
        ino: u64,
        _fh: u64,
        offset: i64,
        mut reply: ReplyDirectory,
    ) {
        let Some(n) = self.nodes.get(ino as usize) else {
            reply.error(libc::ENOENT);
            return;
        };
        if !n.is_dir {
            reply.error(libc::ENOTDIR);
            return;
        }
        let mut entries: Vec<(u64, FileType, String)> = Vec::with_capacity(n.children.len() + 2);
        entries.push((ino, FileType::Directory, ".".to_string()));
        entries.push((n.parent, FileType::Directory, "..".to_string()));
        for (name, &child) in &n.children {
            let kind = if self.nodes[child as usize].is_dir {
                FileType::Directory
            } else {
                FileType::RegularFile
            };
            entries.push((child, kind, name.clone()));
        }
        for (i, (ino, kind, name)) in entries.into_iter().enumerate().skip(offset as usize) {
            if reply.add(ino, (i + 1) as i64, kind, name) {
                break;
            }
        }
        reply.ok();
    }

    fn access(&mut self, _req: &Request<'_>, ino: u64, _mask: i32, reply: ReplyEmpty) {
        if (ino as usize) < self.nodes.len() {
            reply.ok();
        } else {
            reply.error(libc::ENOENT);
        }
    }

    fn statfs(&mut self, _req: &Request<'_>, _ino: u64, reply: fuser::ReplyStatfs) {
        let total: u64 = self.files.iter().map(|f| match f {
            FileBytes::Mem(d) => d.len() as u64,
            FileBytes::Pkg { dec, .. } => dec.mount_len.max(0) as u64,
        }).sum();
        reply.statfs(total.div_ceil(BLKSIZE as u64), 0, 0, 0, 0, BLKSIZE, 255, BLKSIZE);
    }
}

fn main() -> Result<()> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut allow_other = false;
    let mut positional: Vec<String> = Vec::new();
    let mut hide: Vec<String> = Vec::new();
    let mut args = args.into_iter();
    while let Some(a) = args.next() {
        if a == "--allow-other" {
            allow_other = true;
        } else if a == "--hide" {
            hide.push(args.next().context("--hide needs a path inside the package")?);
        } else if a == "--help" || a == "-h" {
            eprintln!("usage: pkgmount [--allow-other] [--hide <path>]... <game.pkg> <mountpoint>");
            return Ok(());
        } else {
            positional.push(a);
        }
    }
    if positional.len() != 2 {
        bail!("usage: pkgmount [--allow-other] [--hide <path>]... <game.pkg> <mountpoint>");
    }
    let pkg = PathBuf::from(&positional[0]);
    let mountpoint = PathBuf::from(&positional[1]);
    std::fs::create_dir_all(&mountpoint)
        .with_context(|| format!("creating mountpoint {}", mountpoint.display()))?;

    let t0 = std::time::Instant::now();
    let fs = PkgFs::new(&pkg, &hide)?;
    eprintln!(
        "pkgmount: parsed {} ({} nodes, {} files) in {:.2}s",
        pkg.display(),
        fs.nodes.len(),
        fs.files.len(),
        t0.elapsed().as_secs_f64()
    );
    let mut options = vec![
        MountOption::RO,
        MountOption::FSName("pkgmount".to_string()),
        MountOption::Subtype("pkgmount".to_string()),
        MountOption::NoDev,
        MountOption::NoSuid,
    ];
    if allow_other {
        options.push(MountOption::AllowOther);
    }
    fuser::mount2(fs, &mountpoint, &options)
        .with_context(|| format!("mounting {}", mountpoint.display()))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::is_hidden;

    #[test]
    fn hide_matches_whole_components_only() {
        let hide = vec!["fakelib".to_string(), "/Media/a.bin".to_string()];
        assert!(is_hidden("fakelib/libSceAgc.sprx", &hide));
        assert!(is_hidden("FakeLib/libSceAgc.sprx", &hide));
        assert!(is_hidden("Media/a.bin", &hide));
        assert!(!is_hidden("fakelib2/libSceAmpr.sprx", &hide));
        assert!(!is_hidden("Media/a.bin2", &hide));
        assert!(!is_hidden("eboot.bin", &["".to_string(), "/".to_string()]));
    }
}
