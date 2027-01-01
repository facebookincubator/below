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

use std::cell::Cell;
use std::time::Duration;
use std::time::Instant;

use nix::errno::Errno;

use crate::BtrfsMap;
use crate::BtrfsReader;
use crate::DATA;
use crate::ERROR;
use crate::Error;
use crate::INODE_PATH_TTL;
use crate::InodePathCache;
use crate::METADATA;
use crate::NO_PATH;
use crate::Result;
use crate::Roots;
use crate::SAMPLE_WINDOW;
use crate::SampleTree;
use crate::SampleWindow;
use crate::UNUSED;
use crate::btrfs_api;
use crate::btrfs_api::LogicalInoItem;
use crate::representative_order;
use crate::sample_count;

#[test]
fn sample_tree_create_test() {
    let st = SampleTree::new();
    assert_eq!(st.total, 0);
}

#[test]
fn sample_tree_add_empty_test() {
    let mut st = SampleTree::new();
    st.add(vec![Vec::new()]);
    assert_eq!(st.total, 1);
    assert_eq!(st.referenced, 1);
    assert!(st.children.is_empty());
}

#[test]
fn sample_tree_add_path_test() {
    let mut st = SampleTree::new();
    st.add(vec![path("path/to/split")]);
    st.add(vec![path("another/path/to/split")]);
    assert_eq!(st.total, 2);
    assert_eq!(st.children["path"].total, 1);
    assert_eq!(st.children["another"].total, 1);
}

#[test]
fn sample_tree_counts_leaf_test() {
    let mut st = SampleTree::new();
    st.add(vec![path("path/to/split")]);
    assert_eq!(
        st.children["path"].children["to"].children["split"].total, 1,
        "the last path component (the file) should be counted"
    );
}

#[test]
fn sample_tree_convert_test() {
    let mut st = SampleTree::new();
    st.add(vec![path(&format!("{DATA}/dir/file"))]);
    st.add(vec![path(&format!("{DATA}/dir/file"))]);
    st.add(vec![path(&format!("{DATA}/{UNUSED}"))]);
    st.add(vec![path(METADATA)]);
    let mut window = SampleWindow::default();
    window.push(st);
    // 4 samples over 400 bytes, so 1 sample is 25% and 100 bytes. A path is
    // keyed by the node it is under followed by the path itself.
    let map = window.convert(400, None);
    assert_eq!(
        fractions(&map),
        [
            ("<DATA>", Some(75.0)),
            ("<DATA>/<UNUSED>", Some(25.0)),
            ("<DATA>/dir", Some(50.0)),
            ("<DATA>/dir/file", Some(50.0)),
            ("<METADATA>", Some(25.0)),
        ]
    );
    assert_eq!(map["<DATA>/dir/file"].disk_bytes, Some(200));
    assert_eq!(
        map["<DATA>/dir/file"].name.as_deref(),
        Some("<DATA>/dir/file")
    );
}

fn fractions(map: &BtrfsMap) -> Vec<(&str, Option<f64>)> {
    map.iter()
        .map(|(key, stat)| (key.as_str(), stat.disk_fraction))
        .collect()
}

fn tree(paths: &[&str]) -> SampleTree {
    let mut tree = SampleTree::new();
    for p in paths {
        tree.add(vec![path(p)]);
    }
    tree
}

#[test]
fn sample_tree_referenced_test() {
    // A sample referenced by three inodes, attributed to the first.
    let mut st = SampleTree::new();
    st.add(vec![path("A/file1"), path("A/file2"), path("B/file3")]);
    let mut window = SampleWindow::default();
    window.push(st);
    // 1 sample over 100 bytes. It counts as referenced in full by every
    // inode, so A references it twice.
    let map = window.convert(100, None);
    let sizes: Vec<(&str, Option<u64>, Option<u64>)> = map
        .iter()
        .map(|(key, stat)| (key.as_str(), stat.disk_bytes, stat.referenced_bytes))
        .collect();
    assert_eq!(
        sizes,
        [
            ("A", Some(100), Some(200)),
            ("A/file1", Some(100), Some(100)),
            ("A/file2", Some(0), Some(100)),
            ("B", Some(0), Some(100)),
            ("B/file3", Some(0), Some(100)),
        ]
    );

    // Paths are kept by the samples they reference, also if none is
    // attributed to them.
    assert!(window.convert(100, Some(0.5)).contains_key("B/file3"));
}

#[test]
fn inodes_paths_test() {
    let logger = slog::Logger::root(slog::Discard, slog::o!());
    let mut reader = BtrfsReader::new_with_path("/".to_owned(), 0, 0.0, logger);
    let now = Instant::now();
    // A file in the top level subvolume, a copy made later in the same
    // subvolume, a snapshot of the top level subvolume, and a copy in a
    // subvolume created after that.
    for (root, inum, p) in [
        (5, 300, "var/cache/casd/blob"),
        (5, 301, "tmp/blob"),
        (256, 300, "snapshot/var/cache/casd/blob"),
        (257, 257, "container/blob"),
    ] {
        reader
            .inode_paths
            .get(root, inum, now, || Ok(path(p)))
            .unwrap();
    }
    reader
        .inode_paths
        .get(5, 259, now, || Err(sys_error(Errno::ENOENT)))
        .unwrap();
    // Anything not cached is looked up on an invalid fd and fails.
    let mut roots = Roots::new(-1);
    let item = |root, inum, offset| LogicalInoItem { inum, offset, root };

    // An inode counts once whatever offsets it references, and paths come by
    // subvolume id and then inode number, whatever the input order. So the
    // source comes first, before its copy despite the shorter path, and
    // before its snapshot despite the same inode number. An inode without a
    // path counts as <NO_PATH>, after those with one.
    let refs = [
        item(257, 257, 0),
        item(5, 301, 0),
        item(256, 300, 0),
        item(5, 259, 0),
        item(5, 300, 0),
        item(5, 301, 4096),
    ];
    assert_eq!(
        reader.inodes_paths(&refs, &mut roots, now),
        [
            path("var/cache/casd/blob"),
            path("tmp/blob"),
            path("snapshot/var/cache/casd/blob"),
            path("container/blob"),
            path(NO_PATH),
        ]
    );

    // With no path at all, an inode whose lookup failed comes first.
    let refs = [item(5, 259, 0), item(5, 260, 0)];
    assert_eq!(
        reader.inodes_paths(&refs, &mut roots, now),
        [path(ERROR), path(NO_PATH)]
    );
}

#[test]
fn sample_window_test() {
    let mut window = SampleWindow::default();
    window.push(tree(&["d/x", "d/y"]));
    window.push(tree(&["d/x", "e"]));
    // 4 samples over 400 bytes, counted together whichever interval they are
    // from.
    let map = window.convert(400, None);
    assert_eq!(
        fractions(&map),
        [
            ("d", Some(75.0)),
            ("d/x", Some(50.0)),
            ("d/y", Some(25.0)),
            ("e", Some(25.0)),
        ]
    );
    assert_eq!(map["d/x"].disk_bytes, Some(200));

    // The minimum applies to the samples of all intervals together: d/y has
    // half of the first interval's samples, but a quarter of all.
    assert_eq!(
        fractions(&window.convert(400, Some(0.3))),
        [("d", Some(75.0)), ("d/x", Some(50.0))]
    );

    // Only the last SAMPLE_WINDOW intervals count, so once the first one is
    // dropped, d/y is gone. That leaves the 2 samples of the second interval
    // and 6 in each of the 5 after it.
    for _ in 1..SAMPLE_WINDOW {
        window.push(tree(&["e"; 6]));
    }
    assert_eq!(window.samples(), 32);
    assert_eq!(
        fractions(&window.convert(3200, None)),
        [
            ("d", Some(3.125)),
            ("d/x", Some(3.125)),
            ("e", Some(96.875))
        ]
    );
}

#[test]
fn representative_order_test() {
    assert!(representative_order(&[]).is_empty());

    // A file in the top level subvolume, a copy made later in the same
    // subvolume, a snapshot of the top level subvolume, and a copy in a
    // subvolume created after that, which references the sample at two
    // offsets.
    let item = |root, inum, offset| LogicalInoItem { inum, offset, root };
    let source = item(5, 300, 0);
    let copy = item(5, 301, 0);
    let snapshot = item(256, 300, 0);
    let newer_subvolume = item(257, 257, 0);
    let newer_subvolume_again = item(257, 257, 4096);

    // Each inode comes once, and the source first: before its copy, which has
    // a larger inode number, and before its snapshot, which has the same inode
    // number but a larger subvolume id. Subvolume ids are compared first, since
    // inode numbers of different subvolumes are unrelated. The input order
    // doesn't matter.
    let mut refs = [
        newer_subvolume_again,
        snapshot,
        copy,
        newer_subvolume,
        source,
    ];
    let expected = [(5, 300), (5, 301), (256, 300), (257, 257)];
    assert_eq!(representative_order(&refs), expected);
    refs.reverse();
    assert_eq!(representative_order(&refs), expected);
}

#[test]
fn sample_count_test() {
    const MIB: u64 = 1 << 20;
    // A resolution of 0 keeps the fixed number of samples.
    assert_eq!(sample_count(100, 1 << 40, 0), 100);
    // 1 TiB at 32 MiB per sample needs 32768 samples.
    assert_eq!(sample_count(100, 1 << 40, 32 * MIB), 32768);
    // The fixed number of samples is the minimum.
    assert_eq!(sample_count(100, 1 << 30, 32 * MIB), 100);
    // Rounds up so that no sample stands for more than the resolution.
    assert_eq!(sample_count(1, 33 * MIB, 32 * MIB), 2);
}

fn path(s: &str) -> Vec<String> {
    s.split('/').map(str::to_owned).collect()
}

fn sys_error(errno: Errno) -> Error {
    Error::SysError(btrfs_api::Error::SysError(errno))
}

#[test]
fn inode_path_cache_test() {
    let t0 = Instant::now();
    let mut cache = InodePathCache::default();
    let lookups = &Cell::new(0);
    let lookup = |res: fn() -> Result<Vec<String>>| {
        move || {
            lookups.set(lookups.get() + 1);
            res()
        }
    };
    let found = lookup(|| Ok(path("vol/dir/file")));

    assert_eq!(
        cache.get(5, 257, t0, found).unwrap(),
        Some(path("vol/dir/file"))
    );
    assert_eq!(
        cache.get(5, 257, t0, found).unwrap(),
        Some(path("vol/dir/file"))
    );
    assert_eq!(lookups.get(), 1, "the second get should hit the cache");

    // Inode numbers are per subvolume.
    cache.get(6, 257, t0, found).unwrap();
    assert_eq!(lookups.get(), 2, "another subvolume should miss the cache");

    // An inode without a path is cached as such.
    let no_path = lookup(|| Err(sys_error(Errno::ENOENT)));
    assert_eq!(cache.get(5, 258, t0, no_path).unwrap(), None);
    assert_eq!(cache.get(5, 258, t0, no_path).unwrap(), None);
    assert_eq!(lookups.get(), 3, "ENOENT should be cached");

    // Other errors are not cached.
    let failing = lookup(|| Err(sys_error(Errno::EIO)));
    assert!(cache.get(5, 259, t0, failing).is_err());
    assert!(cache.get(5, 259, t0, failing).is_err());
    assert_eq!(lookups.get(), 5, "EIO should not be cached");

    // Paths are kept for INODE_PATH_TTL after being looked up.
    cache.expire(t0 + INODE_PATH_TTL - Duration::from_millis(1));
    cache.get(5, 257, t0, found).unwrap();
    assert_eq!(lookups.get(), 5, "the path should not have expired yet");
    let t1 = t0 + INODE_PATH_TTL;
    cache.expire(t1);
    cache.get(5, 257, t1, found).unwrap();
    assert_eq!(
        lookups.get(),
        6,
        "the expired path should be looked up again"
    );
    cache.get(5, 258, t1, no_path).unwrap();
    assert_eq!(
        lookups.get(),
        7,
        "the expired ENOENT should be looked up again"
    );
}

#[test]
fn picks_the_first_btrfs_mount_when_root_is_not_btrfs() {
    let mounts = "\
/dev/sda1 / ext4 rw 0 0
/dev/sdb1 /mnt/data btrfs rw 0 0
";
    assert_eq!(
        crate::btrfs_path_from_mounts(mounts).as_deref(),
        Some(std::path::Path::new("/mnt/data"))
    );
}
