// Copyright (c) Facebook, Inc. and its affiliates.
//
// Licensed under the Apache License, Version 2.0 (the "License");
// you may not use this file except in compliance with the License.
// You may obtain a copy of the License at
//
//     http://www.apache.org/licenses/LICENSE-2.0
//
// Unless required by applicable law or agreed to in writing, software
// distributed under the License is distributed on an "AS IS" BASIS,
// WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied.
// See the License for the specific language governing permissions and
// limitations under the License.

#![deny(clippy::all)]

use std::collections::HashMap;
use std::collections::VecDeque;
use std::fs::File;
use std::os::unix::io::AsRawFd;
use std::path::Path;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;
use std::time::Instant;

use rand_distr::Distribution;
use rand_distr::Uniform;
use slog::warn;

pub mod btrfs_api;

#[cfg(not(fbcode_build))]
pub use btrfs_api::open_source::btrfs_sys::*;
#[cfg(fbcode_build)]
pub use btrfs_sys::*;

mod types;
pub use types::*;

#[cfg(test)]
mod test;
use thiserror::Error;

#[derive(Error, Debug)]
pub enum Error {
    #[error("Invalid file format: {0:?}")]
    InvalidFileFormat(PathBuf),
    #[error("{1:?}: {0:?}")]
    IoError(PathBuf, #[source] std::io::Error),
    #[error("Failed call to btrfs")]
    SysError(btrfs_api::Error),
}

impl From<btrfs_api::Error> for Error {
    fn from(item: btrfs_api::Error) -> Self {
        Error::SysError(item)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

pub const DEFAULT_ROOT: &str = "/";
pub const DEFAULT_SAMPLES: u64 = 100;
pub const DEFAULT_MIN_PCT: f64 = 0.0;
/// Disabled: take a fixed number of samples.
pub const DEFAULT_SAMPLES_AUTO_RESOLUTION: u64 = 0;

/// Whether LOGICAL_INO_V2 resolves samples against the commit roots
/// (BTRFS_LOGICAL_INO_ARGS_COMMIT_ROOT) or the current trees. Resolving against
/// the current trees enables the filesystem wide tree modification log while
/// the walk runs; the commit roots avoid that at the cost of results being up
/// to one commit interval stale.
#[derive(
    Clone,
    Copy,
    Debug,
    PartialEq,
    Eq,
    serde::Serialize,
    serde::Deserialize,
    Default
)]
pub enum CommitRootMode {
    /// Use the commit roots if the kernel supports it, else the current trees
    #[default]
    Auto,
    /// Use the commit roots, and disable btrfs stats if the kernel does not
    /// support it
    Require,
    /// Always use the current trees
    Never,
}

// Every sample is counted under the type of the chunk it falls in, and samples
// in DATA chunks further under the path that references them or under a node
// saying why there is none. These nodes are named in angle brackets, as in btdu,
// to tell them apart from file names.
const DATA: &str = "<DATA>";
const METADATA: &str = "<METADATA>";
const SYSTEM: &str = "<SYSTEM>";
/// No extent covers the sample: space allocated to DATA chunks but unused,
/// which a balance can return to unallocated space.
const UNUSED: &str = "<UNUSED>";
/// An extent covers the sample, but no inode references this part of it, e.g.
/// the overwritten part of an extent whose other parts are still in use.
const NO_INODE: &str = "<NO_INODE>";
/// Only inodes without a path reference the sample, e.g. deleted files that are
/// still open, or subvolumes that are deleted but not yet cleaned up.
const NO_PATH: &str = "<NO_PATH>";
/// Resolving the sample failed with an error other than the above, which is
/// logged.
const ERROR: &str = "<ERROR>";

// The SampleTree structure stores a hierarchical structure
// of path names that we have some size estimations for. This
// is supposed to follow the structure of files in the subvolume
struct SampleTree {
    // total number of samples under this tree.
    total: usize,
    children: HashMap<String, SampleTree>,
}

impl Default for SampleTree {
    fn default() -> Self {
        Self::new()
    }
}

impl SampleTree {
    fn new() -> Self {
        Self {
            total: 0,
            children: HashMap::new(),
        }
    }

    // path implements an iterator trait. This method is recursive and completes because path.next()
    // consumes one path instance from the iterator at a time.
    fn add<'a>(&mut self, mut path: impl Iterator<Item = &'a str>) {
        self.total += 1;
        if let Some(p) = path.next() {
            self.children.entry(p.to_string()).or_default().add(path);
        }
    }
}

/// How many intervals each estimate is made from. Each interval takes this
/// fraction of the samples.
const SAMPLE_WINDOW: usize = 6;

/// The samples of the last `SAMPLE_WINDOW` intervals. Samples are drawn
/// independently, so for usage that did not change meanwhile, the samples of
/// several intervals together are as accurate as as many taken at once. Usage
/// that changed shows up gradually as the window moves.
#[derive(Default)]
struct SampleWindow {
    trees: VecDeque<SampleTree>,
}

impl SampleWindow {
    /// Adds the samples of an interval, dropping those of the oldest one once
    /// the window is full.
    fn push(&mut self, tree: SampleTree) {
        if self.trees.len() == SAMPLE_WINDOW {
            self.trees.pop_front();
        }
        self.trees.push_back(tree);
    }

    fn samples(&self) -> usize {
        self.trees.iter().map(|tree| tree.total).sum()
    }

    /// The paths that hold at least `min_disk_fraction` of the samples in the
    /// window, with their share of `total_length` bytes.
    fn convert(&self, total_length: u64, min_disk_fraction: Option<f64>) -> BtrfsMap {
        let trees: Vec<&SampleTree> = self.trees.iter().collect();
        let mut btrfs_map = BtrfsMap::new();
        convert_trees(
            &trees,
            self.samples(),
            total_length,
            min_disk_fraction,
            "",
            &mut btrfs_map,
        );
        btrfs_map
    }
}

/// Adds to `btrfs_map` the children of `trees`, which are the nodes at
/// `base_path` in the trees of different intervals, that together hold at
/// least `min_disk_fraction` of `total_samples`, and then their children.
fn convert_trees(
    trees: &[&SampleTree],
    total_samples: usize,
    total_length: u64,
    min_disk_fraction: Option<f64>,
    base_path: &str,
    btrfs_map: &mut BtrfsMap,
) {
    let mut by_name: HashMap<&str, Vec<&SampleTree>> = HashMap::new();
    for &tree in trees {
        for (name, child) in &tree.children {
            by_name.entry(name.as_str()).or_default().push(child);
        }
    }

    for (name, nodes) in by_name {
        let samples: usize = nodes.iter().map(|node| node.total).sum();
        let dfraction = samples as f64 / total_samples as f64;
        if min_disk_fraction.is_some_and(|min_disk_fraction| dfraction < min_disk_fraction) {
            continue;
        }

        let path = if base_path.is_empty() {
            name.to_owned()
        } else {
            format!("{base_path}/{name}")
        };
        btrfs_map.insert(
            path.clone(),
            BtrfsStat {
                name: Some(path.clone()),
                disk_fraction: Some(dfraction * 100.0),
                disk_bytes: Some((total_length as f64 * dfraction) as u64),
            },
        );
        convert_trees(
            &nodes,
            total_samples,
            total_length,
            min_disk_fraction,
            &path,
            btrfs_map,
        );
    }
}

/// The distinct inodes among the `inodes` that reference a sample, however
/// many offsets each references it at, most representative first: by
/// subvolume id, then inode number. The sample is attributed to the first that
/// has a path, so that it is counted once however many inodes share its extent
/// (reflinks, snapshots, dedupe), and to the same path in every interval. Both
/// numbers are allocated in increasing order, so a snapshot, which keeps the
/// inode numbers of its source, never comes before the source, and neither
/// does a copy within a subvolume, however short its path. A copy does come
/// first if it is in an older subvolume, e.g. the top level one, or was cloned
/// into a file older than the source.
fn representative_order(inodes: &[btrfs_api::LogicalInoItem]) -> Vec<(u64, u64)> {
    let mut ids: Vec<(u64, u64)> = inodes
        .iter()
        .map(|inode| (inode.root, inode.inum))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// `min_samples`, or more if needed for each sample to stand for at most
/// `resolution` of the `total` allocated bytes. A `resolution` of 0 disables
/// the latter.
fn sample_count(min_samples: u64, total: u64, resolution: u64) -> u64 {
    match resolution {
        0 => min_samples,
        resolution => min_samples.max(total.div_ceil(resolution)),
    }
}

/// How long the path of an inode is reused once looked up. Inodes sampled
/// again meanwhile (large files, extents shared by several files) are not
/// looked up again, and a file renamed meanwhile shows under its old path.
const INODE_PATH_TTL: Duration = Duration::from_secs(60);

struct CachedPath {
    looked_up: Instant,
    /// The path joined by '/', or `None` if the inode has none.
    path: Option<Box<str>>,
}

/// Paths of inodes by subvolume and inode number, kept for `INODE_PATH_TTL`.
#[derive(Default)]
struct InodePathCache {
    entries: HashMap<(u64, u64), CachedPath>,
}

impl InodePathCache {
    /// Drops the paths looked up `INODE_PATH_TTL` or longer before `now`.
    fn expire(&mut self, now: Instant) {
        self.entries
            .retain(|_, entry| now.duration_since(entry.looked_up) < INODE_PATH_TTL);
    }

    /// The path of inode `inum` of subvolume `root`, or `None` if it has none,
    /// from the cache or else from `lookup`. What `lookup` returns is cached as
    /// of `now`, unless it fails with an error other than ENOENT.
    fn get(
        &mut self,
        root: u64,
        inum: u64,
        now: Instant,
        lookup: impl FnOnce() -> Result<Vec<String>>,
    ) -> Result<Option<Vec<String>>> {
        if let Some(entry) = self.entries.get(&(root, inum)) {
            return Ok(entry.path.as_deref().map(|path| {
                path.split('/')
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            }));
        }
        let path = match lookup() {
            Ok(path) => Some(path),
            Err(Error::SysError(btrfs_api::Error::SysError(nix::errno::Errno::ENOENT))) => None,
            Err(e) => return Err(e),
        };
        self.entries.insert(
            (root, inum),
            CachedPath {
                looked_up: now,
                path: path.as_ref().map(|path| path.join("/").into_boxed_str()),
            },
        );
        Ok(path)
    }
}

// This structure contains for each btrfs instance a hashmap of the subvolume ids and
// their respective paths.
struct Roots {
    fd: i32,
    // hashmap key is subvolume id and value is vector with the path of that subvolume
    m: HashMap<u64, Rc<Vec<String>>>,
}

impl Roots {
    fn new(fd: i32) -> Self {
        Self {
            fd,
            m: HashMap::from([(BTRFS_FS_TREE_OBJECTID as u64, Rc::new(Vec::new()))]),
        }
    }

    fn get_root(&mut self, root_id: u64) -> Result<Rc<Vec<String>>> {
        if let Some(path) = self.m.get(&root_id) {
            return Ok(Rc::clone(path));
        }
        let Some(backref) = btrfs_api::find_root_backref(self.fd, root_id)? else {
            return Err(Error::SysError(btrfs_api::Error::SysError(
                nix::errno::Errno::ENOENT,
            )));
        };

        let mut path = self.get_root(backref.parent_root)?.to_vec();
        let mut dir_res = Ok(());
        // INO_LOOKUP yields the directory's path relative to the parent
        // subvolume's root, with a trailing '/' ("" for the root itself).
        btrfs_api::ino_lookup(
            self.fd,
            backref.parent_root,
            backref.dirid,
            |res| match res {
                Ok(dir) => path.extend(
                    dir.to_string_lossy()
                        .split('/')
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                ),
                Err(e) => dir_res = Err(e),
            },
        );
        dir_res?;
        path.push(backref.name);

        let path = Rc::new(path);
        self.m.insert(root_id, Rc::clone(&path));
        Ok(path)
    }

    /// The path of inode `inum` of subvolume `root_id`, relative to the top
    /// level subvolume.
    fn inode_path(&mut self, root_id: u64, inum: u64) -> Result<Vec<String>> {
        let mut res = Ok(Vec::new());
        btrfs_api::ino_lookup(self.fd, root_id, inum, |path| {
            res = path.map_err(Error::from).and_then(|path| {
                let mut inode_path = self.get_root(root_id)?.to_vec();
                inode_path.extend(
                    path.to_str()
                        .expect("Could not convert path to string")
                        .split('/')
                        .filter(|s| !s.is_empty())
                        .map(str::to_owned),
                );
                Ok(inode_path)
            });
        });
        res
    }
}

/// Returns whether LOGICAL_INO_V2 on the filesystem at `path` accepts
/// BTRFS_LOGICAL_INO_ARGS_COMMIT_ROOT. Flags are validated before the lookup,
/// so probing address 0 yields ENOENT if the flag is supported and EINVAL if it
/// is not. Any other failure (not btrfs, no LOGICAL_INO_V2, no CAP_SYS_ADMIN)
/// is also reported as unsupported.
pub fn commit_root_supported(path: &Path) -> bool {
    let f = match File::open(path) {
        Ok(f) => f,
        Err(_) => return false,
    };
    let mut supported = false;
    btrfs_api::logical_ino(
        f.as_raw_fd(),
        0,
        btrfs_api::BTRFS_LOGICAL_INO_ARGS_COMMIT_ROOT,
        |res| {
            supported = matches!(
                res,
                Ok(_) | Err(btrfs_api::Error::SysError(nix::errno::Errno::ENOENT))
            );
        },
    );
    supported
}

pub struct BtrfsReader {
    samples: u64,
    min_pct: f64,
    path: PathBuf,
    logger: slog::Logger,
    commit_root: bool,
    samples_auto_resolution: u64,
    inode_paths: InodePathCache,
    window: SampleWindow,
}

impl BtrfsReader {
    pub fn new(samples: u64, min_pct: f64, logger: slog::Logger) -> BtrfsReader {
        BtrfsReader::new_with_path(DEFAULT_ROOT.to_string(), samples, min_pct, logger)
    }

    pub fn new_with_path(
        p: String,
        samples: u64,
        min_pct: f64,
        logger: slog::Logger,
    ) -> BtrfsReader {
        BtrfsReader {
            samples,
            min_pct,
            path: p.into(),
            logger,
            commit_root: false,
            samples_auto_resolution: DEFAULT_SAMPLES_AUTO_RESOLUTION,
            inode_paths: InodePathCache::default(),
            window: SampleWindow::default(),
        }
    }

    /// Resolve samples against the commit roots. Only set this if
    /// `commit_root_supported` returned true for the same filesystem.
    pub fn with_commit_root(mut self, commit_root: bool) -> BtrfsReader {
        self.commit_root = commit_root;
        self
    }

    /// Take enough samples that each one stands for at most this many bytes
    /// of allocated space, but at least `samples`, spread over intervals as
    /// described at `sample`. 0 disables this.
    pub fn with_samples_auto_resolution(mut self, bytes: u64) -> BtrfsReader {
        self.samples_auto_resolution = bytes;
        self
    }

    /// Takes the samples of an interval, and estimates usage from those of
    /// the last `SAMPLE_WINDOW` intervals together. Each interval takes
    /// 1/`SAMPLE_WINDOW` of the samples asked for with `samples` and
    /// `with_samples_auto_resolution`, so that once the window is full,
    /// estimates are made from all of them, and reflect usage over the window.
    pub fn sample(&mut self) -> Result<BtrfsMap> {
        let now = Instant::now();
        self.inode_paths.expire(now);
        let f = File::open(&self.path).map_err(|e| self.io_error(&self.path, e))?;

        let fd = f.as_raw_fd();

        #[derive(Debug)]
        struct ChunkInfo {
            pos: u64,
            chunk_offset: u64,
            chunk_length: u64,
            chunk_type: u64,
        }

        let mut chunks = Vec::<ChunkInfo>::new();
        let mut total_chunk_length = 0;
        let mut chunks_size = 0;
        btrfs_api::tree_search_cb(
            fd,
            btrfs_api::BTRFS_CHUNK_TREE_OBJECTID as u64,
            btrfs_api::SearchKey::ALL,
            |sh, data| {
                if sh.type_ == btrfs_api::BTRFS_CHUNK_ITEM_KEY {
                    let chunk = unsafe { &*(data.as_ptr() as *const btrfs_api::btrfs_chunk) };
                    chunks.push(ChunkInfo {
                        pos: total_chunk_length,
                        chunk_offset: sh.offset,
                        chunk_length: chunk.length,
                        chunk_type: chunk.type_,
                    });
                    chunks_size += 1;
                    total_chunk_length += chunk.length;
                };
            },
        )
        .map_err(Error::SysError)?;

        let mut roots = Roots::new(fd);
        let uniform = Uniform::new(0, total_chunk_length).unwrap();
        let mut rng = rand::rng();

        let mut sample_tree = SampleTree::new();

        let mut random_positions = Vec::new();
        let samples = sample_count(
            self.samples,
            total_chunk_length,
            self.samples_auto_resolution,
        )
        .div_ceil(SAMPLE_WINDOW as u64);
        for _ in 0..samples {
            random_positions.push(uniform.sample(&mut rng));
        }
        random_positions.sort_unstable();

        let flags = if self.commit_root {
            btrfs_api::BTRFS_LOGICAL_INO_ARGS_COMMIT_ROOT
        } else {
            0
        };
        let mut chunk_idx = 0;
        for random_position in &random_positions {
            while random_position > &(chunks[chunk_idx].pos + chunks[chunk_idx].chunk_length) {
                chunk_idx += 1;
            }

            let random_chunk = &chunks[chunk_idx];
            match (random_chunk.chunk_type as u32) & btrfs_api::BTRFS_BLOCK_GROUP_TYPE_MASK {
                btrfs_api::BTRFS_BLOCK_GROUP_METADATA => sample_tree.add(std::iter::once(METADATA)),
                btrfs_api::BTRFS_BLOCK_GROUP_SYSTEM => sample_tree.add(std::iter::once(SYSTEM)),
                // DATA, also when mixed with METADATA in one block group (small
                // filesystems), whose tree blocks then count as <ERROR> since
                // LOGICAL_INO fails on them with EINVAL.
                _ => {
                    let random_offset =
                        random_chunk.chunk_offset + (random_position - random_chunk.pos);
                    let path = self.resolve(fd, random_offset, flags, &mut roots, now);
                    sample_tree.add(std::iter::once(DATA).chain(path.iter().map(String::as_str)));
                }
            };
        }

        self.window.push(sample_tree);
        Ok(self
            .window
            .convert(total_chunk_length, Some(self.min_pct / 100.0)))
    }

    /// The path under `<DATA>` that the sample at logical address `offset` is
    /// counted under.
    fn resolve(
        &mut self,
        fd: i32,
        offset: u64,
        flags: u64,
        roots: &mut Roots,
        now: Instant,
    ) -> Vec<String> {
        let mut path = Vec::new();
        btrfs_api::logical_ino(fd, offset, flags, |res| {
            path = match res {
                Ok([]) => vec![NO_INODE.to_owned()],
                Ok(inodes) => self.inodes_path(inodes, roots, now),
                Err(btrfs_api::Error::SysError(nix::errno::Errno::ENOENT)) => {
                    vec![UNUSED.to_owned()]
                }
                Err(e) => {
                    warn!(
                        self.logger,
                        "LOGICAL_INO returned error {} for random offset {} ", e, offset
                    );
                    vec![ERROR.to_owned()]
                }
            };
        });
        path
    }

    /// The most representative path of the `inodes` that reference a sample.
    /// If none has a path: `<ERROR>` if looking up any of them failed, else
    /// `<NO_PATH>`.
    fn inodes_path(
        &mut self,
        inodes: &[btrfs_api::LogicalInoItem],
        roots: &mut Roots,
        now: Instant,
    ) -> Vec<String> {
        let mut failed = false;
        for (root, inum) in representative_order(inodes) {
            let lookup = || roots.inode_path(root, inum);
            match self.inode_paths.get(root, inum, now, lookup) {
                Ok(Some(path)) => return path,
                Ok(None) => {}
                Err(e) => {
                    warn!(
                        self.logger,
                        "Resolving inode.root {} and inode.inum {} returned error {:?}",
                        root,
                        inum,
                        e
                    );
                    failed = true;
                }
            }
        }
        if failed {
            vec![ERROR.to_owned()]
        } else {
            vec![NO_PATH.to_owned()]
        }
    }

    fn io_error<P: AsRef<Path>>(&self, file_name: P, e: std::io::Error) -> Error {
        let mut p = self.path.clone();
        p.push(file_name);
        Error::IoError(p, e)
    }
}
