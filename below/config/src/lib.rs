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

use std::fmt;
use std::fs;
use std::path::Path;
use std::path::PathBuf;
use std::sync::OnceLock;

use anyhow::Result;
use anyhow::bail;
pub use procfs::ProcessStackTraceFilter;
use serde::Deserialize;
use serde::Deserializer;
use serde::Serialize;
use serde::de;

#[cfg(test)]
mod test;

pub const BELOW_DEFAULT_CONF: &str = "/etc/below/below.conf";
const BELOW_DEFAULT_STORE: &str = "/var/log/below/store";

/// Global below config
pub static BELOW_CONFIG: OnceLock<BelowConfig> = OnceLock::new();

#[derive(Serialize, Deserialize, Debug)]
// If value is missing during deserialization, use the Default::default()
#[serde(default)]
pub struct BelowConfig {
    pub log_dir: PathBuf,
    pub store_dir: PathBuf,
    pub cgroup_root: PathBuf,
    pub cgroup_filter_out: String,
    pub enable_gpu_stats: bool,
    pub use_rgpu_for_gpu_stats: bool,
    pub enable_btrfs_stats: bool,
    /// How many btrfs samples to estimate usage from. They are spread over
    /// the last 6 intervals: each interval takes a sixth of them, and usage is
    /// estimated from those of the last 6 intervals together.
    pub btrfs_samples: u64,
    /// If non-zero, take enough btrfs samples that each one stands for at
    /// most this many bytes of allocated space, with
    /// `btrfs_samples` as the minimum. Either a number of bytes or a size
    /// with a binary unit, e.g. "32MiB". The number of samples grows with the
    /// allocated space (1 TiB at "32MiB" takes 32768), and so does the number
    /// of paths stored per sample unless limited with `btrfs_min_pct`.
    #[serde(deserialize_with = "deserialize_size")]
    pub btrfs_samples_auto_resolution: u64,
    pub btrfs_min_pct: f64,
    pub btrfs_commit_root: btrfs::CommitRootMode,
    pub enable_ethtool_stats: bool,
    pub enable_ksm_stats: bool,
    pub enable_resctrl_stats: bool,
    pub enable_tc_stats: bool,
    /// Source cgroup cpu/memory stats from BPF (one flush at the cgroup root
    /// plus an in-kernel tree traversal) instead of reading each cgroupfs file.
    /// Requires a kernel with cgroup-iter support (>= 6.1) and CAP_BPF; falls
    /// back to file reads transparently when unavailable.
    pub enable_cgroup_bpf: bool,
    pub process_stack_trace_filter: ProcessStackTraceFilter,
    pub mlock_record: bool,
    /// Skip the eBPF exitstats program, for kernels that cannot load it.
    /// Processes that exit between samples are then not recorded. Same as
    /// `below record --disable-exitstats`, and also applies to `below live`.
    pub disable_exitstats: bool,
}

impl Default for BelowConfig {
    fn default() -> Self {
        BelowConfig {
            log_dir: std::env::var_os("LOGS_DIRECTORY").map_or(std::env::temp_dir(), PathBuf::from),
            store_dir: std::env::var_os("LOGS_DIRECTORY").map_or(BELOW_DEFAULT_STORE.into(), |d| {
                PathBuf::from(d).join("store")
            }),
            cgroup_root: cgroupfs::DEFAULT_CG_ROOT.into(),
            cgroup_filter_out: String::new(),
            enable_gpu_stats: false,
            use_rgpu_for_gpu_stats: true,
            enable_btrfs_stats: false,
            btrfs_samples: btrfs::DEFAULT_SAMPLES,
            btrfs_samples_auto_resolution: btrfs::DEFAULT_SAMPLES_AUTO_RESOLUTION,
            btrfs_min_pct: btrfs::DEFAULT_MIN_PCT,
            btrfs_commit_root: Default::default(),
            enable_ethtool_stats: false,
            enable_ksm_stats: false,
            enable_resctrl_stats: false,
            enable_tc_stats: false,
            enable_cgroup_bpf: false,
            process_stack_trace_filter: Default::default(),
            mlock_record: false,
            disable_exitstats: false,
        }
    }
}

impl BelowConfig {
    pub fn load(path: &Path) -> Result<Self> {
        match path.exists() {
            true if !path.is_file() => bail!("{} exists and is not a file", path.to_string_lossy()),
            true => BelowConfig::load_exists(path),
            false if path.to_string_lossy() == BELOW_DEFAULT_CONF => Ok(Default::default()),
            false => bail!("No such file or directory: {}", path.to_string_lossy()),
        }
    }

    fn load_exists(path: &Path) -> Result<Self> {
        let string_config = match fs::read_to_string(path) {
            Ok(sc) => sc,
            Err(e) => {
                bail!(
                    "Failed to read from config file {}: {}",
                    path.to_string_lossy(),
                    e
                );
            }
        };

        match toml::from_str(string_config.as_str()) {
            Ok(bc) => Ok(bc),
            Err(e) => {
                bail!(
                    "Failed to parse config file {}: {}",
                    path.to_string_lossy(),
                    e.message()
                );
            }
        }
    }
}

/// Deserializes a number of bytes given either as an integer or as a string
/// accepted by `parse_size`.
fn deserialize_size<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> std::result::Result<u64, D::Error> {
    struct SizeVisitor;

    impl de::Visitor<'_> for SizeVisitor {
        type Value = u64;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("a number of bytes or a size such as \"32MiB\"")
        }

        fn visit_u64<E: de::Error>(self, bytes: u64) -> std::result::Result<u64, E> {
            Ok(bytes)
        }

        fn visit_i64<E: de::Error>(self, bytes: i64) -> std::result::Result<u64, E> {
            u64::try_from(bytes).map_err(|_| E::invalid_value(de::Unexpected::Signed(bytes), &self))
        }

        fn visit_str<E: de::Error>(self, size: &str) -> std::result::Result<u64, E> {
            parse_size(size).ok_or_else(|| E::invalid_value(de::Unexpected::Str(size), &self))
        }
    }

    deserializer.deserialize_any(SizeVisitor)
}

/// Parses sizes such as "512", "32M" or "32MiB". All units are binary.
fn parse_size(size: &str) -> Option<u64> {
    let size = size.trim();
    let digits = size
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(size.len());
    let (number, unit) = size.split_at(digits);
    let shift = match unit.trim_start() {
        "" | "B" => 0,
        "K" | "KiB" => 10,
        "M" | "MiB" => 20,
        "G" | "GiB" => 30,
        "T" | "TiB" => 40,
        _ => return None,
    };
    number.parse::<u64>().ok()?.checked_mul(1u64 << shift)
}
