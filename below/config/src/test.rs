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

use std::io::Write;

use tempfile::TempDir;

use super::*;

#[test]
fn test_config_default() {
    let below_config: BelowConfig = Default::default();
    assert_eq!(below_config.log_dir, std::env::temp_dir());
    assert_eq!(
        below_config.store_dir.to_string_lossy(),
        "/var/log/below/store"
    );
    assert_eq!(
        below_config.cgroup_root.to_string_lossy(),
        cgroupfs::DEFAULT_CG_ROOT
    );
    assert_eq!(below_config.cgroup_filter_out, String::new());
    assert!(!below_config.enable_gpu_stats);
    assert!(!below_config.enable_btrfs_stats);
    assert_eq!(below_config.btrfs_commit_root, btrfs::CommitRootMode::Auto);
}

#[test]
fn test_config_fs_failure() {
    let tempdir =
        TempDir::with_prefix("below_config_fs_failuer.").expect("Failed to create temp dir");
    let path = tempdir.path();
    match BelowConfig::load(path) {
        Ok(_) => panic!("Below should not load if the non existing path is not default path"),
        Err(e) => assert_eq!(
            format!("{}", e),
            format!("{} exists and is not a file", path.to_string_lossy())
        ),
    }

    let path = tempdir.path().join("below.config");
    match BelowConfig::load(&path) {
        Ok(_) => panic!("Below should not load if the non existing path is not default path"),
        Err(e) => assert_eq!(
            format!("{}", e),
            format!("No such file or directory: {}", path.to_string_lossy())
        ),
    }
}

#[test]
fn test_config_load_success() {
    let tempdir = TempDir::with_prefix("below_config_load.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        log_dir = '/var/log/below'
        store_dir = '/var/log/below'
        cgroup_root = '/sys/fs/cgroup'
        cgroup_filter_out = 'user.slice'
        # I'm a comment
        something_else = "demacia"
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Faild to write temp conf file during testing ignore");
    file.flush().expect("Failed to flush during testing ignore");

    let below_config = match BelowConfig::load(&path) {
        Ok(b) => b,
        Err(e) => panic!("{:#}", e),
    };
    assert_eq!(below_config.log_dir.to_string_lossy(), "/var/log/below");
    assert_eq!(below_config.store_dir.to_string_lossy(), "/var/log/below");
    assert_eq!(below_config.cgroup_root.to_string_lossy(), "/sys/fs/cgroup");
    assert_eq!(below_config.cgroup_filter_out, "user.slice");
}

#[test]
fn test_config_load_failed() {
    let tempdir =
        TempDir::with_prefix("below_config_load_failed.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");
    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        log_dir = '/var/log/below'
        store_dir = '/var/log/below'
        # I'm a comment
        something_else = "demacia"
        Some invalid string that is not a comment
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Faild to write temp conf file during testing ignore");
    file.flush()
        .expect("Failed to flush during testing failure");

    match BelowConfig::load(&path) {
        Ok(_) => panic!("Below should not load since it is an invalid configuration file"),
        Err(e) => {
            let err_msg = format!("{}", e);
            assert!(err_msg.starts_with("Failed to parse config file"));
            // Ensure raw file contents are not leaked in the error message
            assert!(
                !err_msg.contains("demacia"),
                "Error message should not contain raw file contents"
            );
        }
    }
}

#[test]
fn test_config_partial_load() {
    let tempdir = TempDir::with_prefix("below_config_load.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        log_dir = 'my magic string'
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Faild to write temp conf file during testing ignore");
    file.flush().expect("Failed to flush during testing ignore");

    let below_config = match BelowConfig::load(&path) {
        Ok(b) => b,
        Err(e) => panic!("{:#}", e),
    };
    assert_eq!(below_config.log_dir.to_string_lossy(), "my magic string");
    assert_eq!(
        below_config.store_dir.to_string_lossy(),
        "/var/log/below/store"
    );
}

#[test]
fn test_config_valid_stack_trace_filter_single() {
    let tempdir = TempDir::with_prefix("below_config_stack.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        process_stack_trace_filter = "Uninterruptible"
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Failed to write temp conf file");
    file.flush().expect("Failed to flush");

    let below_config = BelowConfig::load(&path).expect("Should load valid config");
    assert_eq!(
        below_config.process_stack_trace_filter,
        ProcessStackTraceFilter::Uninterruptible
    );
}

#[test]
fn test_config_valid_stack_trace_filter_multiple() {
    let tempdir = TempDir::with_prefix("below_config_stack.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        enable_process_stack_traces = true
        process_stack_trace_filter = "UninterruptibleAndRunning"
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Failed to write temp conf file");
    file.flush().expect("Failed to flush");

    let below_config = BelowConfig::load(&path).expect("Should load valid config");
    assert_eq!(
        below_config.process_stack_trace_filter,
        ProcessStackTraceFilter::UninterruptibleAndRunning
    );
}

#[test]
fn test_config_valid_stack_trace_filter_all() {
    let tempdir = TempDir::with_prefix("below_config_stack.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        process_stack_trace_filter = "All"
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Failed to write temp conf file");
    file.flush().expect("Failed to flush");

    let below_config = BelowConfig::load(&path).expect("Should load valid config");
    assert_eq!(
        below_config.process_stack_trace_filter,
        ProcessStackTraceFilter::All
    );
}

#[test]
fn test_config_valid_stack_trace_filter_none() {
    let tempdir = TempDir::with_prefix("below_config_stack.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        process_stack_trace_filter = "None"
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Failed to write temp conf file");
    file.flush().expect("Failed to flush");

    let below_config = BelowConfig::load(&path).expect("Should load valid config");
    assert_eq!(
        below_config.process_stack_trace_filter,
        ProcessStackTraceFilter::None
    );
}

#[test]
fn test_config_invalid_stack_trace_filter_typo() {
    let tempdir = TempDir::with_prefix("below_config_stack.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        process_stack_trace_filter = "Untiterruptible"
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Failed to write temp conf file");
    file.flush().expect("Failed to flush");

    match BelowConfig::load(&path) {
        Ok(_) => panic!("Should not load config with invalid filter value"),
        Err(e) => {
            let err_msg = format!("{}", e);
            assert!(err_msg.contains("unknown variant"));
            assert!(err_msg.contains("Untiterruptible"));
        }
    }
}

#[test]
fn test_config_invalid_stack_trace_filter_empty_value() {
    let tempdir = TempDir::with_prefix("below_config_stack.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        process_stack_trace_filter = ""
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Failed to write temp conf file");
    file.flush().expect("Failed to flush");

    match BelowConfig::load(&path) {
        Ok(_) => panic!("Should not load config with empty filter value"),
        Err(e) => {
            let err_msg = format!("{}", e);
            assert!(err_msg.contains("unknown variant"));
        }
    }
}

#[test]
fn test_config_btrfs_commit_root() {
    let tempdir = TempDir::with_prefix("below_config_btrfs.").expect("Failed to create temp dir");
    let path = tempdir.path().join("below.config");

    let mut file = std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .truncate(true)
        .create(true)
        .open(&path)
        .expect("Fail to open below.conf in tempdir");
    let config_str = r#"
        btrfs_commit_root = "Require"
    "#;
    file.write_all(config_str.as_bytes())
        .expect("Failed to write temp conf file");
    file.flush().expect("Failed to flush");

    let below_config = BelowConfig::load(&path).expect("Should load valid config");
    assert_eq!(
        below_config.btrfs_commit_root,
        btrfs::CommitRootMode::Require
    );
}

#[test]
fn test_config_btrfs_samples_auto_resolution() {
    let parse = |value: &str| {
        toml::from_str::<BelowConfig>(&format!("btrfs_samples_auto_resolution = {value}"))
            .map(|config| config.btrfs_samples_auto_resolution)
            .map_err(|e| e.to_string())
    };

    assert_eq!(BelowConfig::default().btrfs_samples_auto_resolution, 0);
    assert_eq!(parse("33554432"), Ok(32 << 20));
    assert_eq!(parse(r#""32MiB""#), Ok(32 << 20));
    assert_eq!(parse(r#""32M""#), Ok(32 << 20));
    assert_eq!(parse(r#""1 GiB""#), Ok(1 << 30));
    assert_eq!(parse(r#""4096""#), Ok(4096));

    // Decimal units are rejected rather than guessed at.
    for invalid in [
        r#""32MB""#,
        r#""MiB""#,
        r#""32 mib""#,
        "-1",
        r#""99999999T""#,
    ] {
        assert!(
            parse(invalid).is_err(),
            "{invalid} should not parse, got {:?}",
            parse(invalid)
        );
    }
}
