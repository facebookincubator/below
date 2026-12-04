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

use std::collections::BTreeMap;
use std::collections::HashMap;
use std::collections::HashSet;

use base_render::RenderConfigBuilder as Rc;
use base_render::get_fixed_width;
use common::util::get_prefix;
use cursive::utils::markup::StyledString;
use model::BtrfsModel;
use model::Queriable;
use model::ResctrlL3MonModel;
use model::ResctrlL3MonModelFieldId;
use model::SingleSlabModel;
use model::system::BtrfsModelFieldId;
use model::system::KsmModelFieldId;
use model::system::MemoryModelFieldId;
use model::system::SingleCpuModelFieldId;
use model::system::SingleDiskModelFieldId;
use model::system::SingleSlabModelFieldId;
use model::system::VmModelFieldId;

use crate::render::ViewItem;
use crate::stats_view::ColumnTitles;
use crate::stats_view::StateCommon;
use crate::system_view::SystemState;
use crate::system_view::SystemStateFieldId;

const FIELD_NAME_WIDTH: usize = 20;
const FIELD_WIDTH: usize = 20;

pub trait SystemTab {
    fn get_titles(&self) -> ColumnTitles {
        ColumnTitles {
            titles: vec![
                get_fixed_width("Field", FIELD_NAME_WIDTH),
                get_fixed_width("Value", FIELD_WIDTH),
            ],
            pinned_titles: 1,
        }
    }

    fn get_rows(&self, state: &SystemState, offset: Option<usize>) -> Vec<(StyledString, String)>;
}

#[derive(Default, Clone)]
pub struct SystemCpu;

impl SystemTab for SystemCpu {
    fn get_titles(&self) -> ColumnTitles {
        ColumnTitles {
            titles: enum_iterator::all::<SingleCpuModelFieldId>()
                .map(|field_id| ViewItem::from_default(field_id).config.render_title())
                .collect(),
            pinned_titles: 1,
        }
    }

    fn get_rows(&self, state: &SystemState, offset: Option<usize>) -> Vec<(StyledString, String)> {
        let model = state.get_model();
        model
            .cpus
            .values()
            .filter(|scm| {
                if let Some((SystemStateFieldId::Cpu(field), filter)) = &state.filter_info {
                    match scm.query(field) {
                        None => true,
                        Some(value) => value.to_string().starts_with(filter),
                    }
                } else {
                    true
                }
            })
            .chain(std::iter::once(&model.total_cpu))
            .map(|scm| {
                (
                    std::iter::once(SingleCpuModelFieldId::Idx)
                        .chain(
                            enum_iterator::all::<SingleCpuModelFieldId>()
                                .skip(offset.unwrap_or(0) + 1),
                        )
                        .fold(StyledString::new(), |mut line, field_id| {
                            let view_item = ViewItem::from_default(field_id.clone());
                            let rendered =
                                if field_id == SingleCpuModelFieldId::Idx && scm.idx == -1 {
                                    view_item.config.render(Some("total".to_owned().into()))
                                } else {
                                    view_item.render(scm)
                                };
                            line.append(rendered);
                            line.append_plain(" ");
                            line
                        }),
                    "".to_owned(),
                )
            })
            .collect()
    }
}

#[derive(Default, Clone)]
pub struct SystemMem;

impl SystemTab for SystemMem {
    fn get_rows(&self, state: &SystemState, _offset: Option<usize>) -> Vec<(StyledString, String)> {
        let model = state.get_model();

        enum_iterator::all::<MemoryModelFieldId>()
            .map(|field_id| {
                let mut line = StyledString::new();
                let item =
                    ViewItem::from_default(field_id).update(Rc::new().width(FIELD_NAME_WIDTH));
                line.append_plain(item.config.render_title());
                line.append_plain(" ");
                line.append(item.update(Rc::new().width(FIELD_WIDTH)).render(&model.mem));
                line
            })
            .filter(|s| {
                if let Some((_, filter)) = &state.filter_info {
                    s.source().contains(filter)
                } else {
                    true
                }
            })
            .map(|s| (s.clone(), "".into()))
            .collect()
    }
}

#[derive(Default, Clone)]
pub struct SystemVm;

impl SystemTab for SystemVm {
    fn get_rows(&self, state: &SystemState, _offset: Option<usize>) -> Vec<(StyledString, String)> {
        let model = state.get_model();

        enum_iterator::all::<VmModelFieldId>()
            .map(|field_id| {
                let mut line = StyledString::new();
                let item =
                    ViewItem::from_default(field_id).update(Rc::new().width(FIELD_NAME_WIDTH));
                line.append_plain(item.config.render_title());
                line.append_plain(" ");
                line.append(item.update(Rc::new().width(FIELD_WIDTH)).render(&model.vm));
                line
            })
            .filter(|s| {
                if let Some((_, filter)) = &state.filter_info {
                    s.source().contains(filter)
                } else {
                    true
                }
            })
            .map(|s| (s.clone(), "".into()))
            .collect()
    }
}

#[derive(Default, Clone)]
pub struct SystemSlab;

impl SystemTab for SystemSlab {
    fn get_titles(&self) -> ColumnTitles {
        ColumnTitles {
            titles: enum_iterator::all::<SingleSlabModelFieldId>()
                .map(|field_id| ViewItem::from_default(field_id).config.render_title())
                .collect(),
            pinned_titles: 1,
        }
    }

    fn get_rows(&self, state: &SystemState, _offset: Option<usize>) -> Vec<(StyledString, String)> {
        let model = state.get_model();
        let mut slab: Vec<&SingleSlabModel> = model.slab.iter().collect();

        if let Some(SystemStateFieldId::Slab(sort_order)) = state.sort_order.as_ref() {
            model::sort_queriables(&mut slab, sort_order, state.reverse);
        }

        slab.into_iter()
            .map(|ssm| {
                enum_iterator::all::<SingleSlabModelFieldId>().fold(
                    StyledString::new(),
                    |mut line, field_id| {
                        let view_item = ViewItem::from_default(field_id.clone());
                        line.append(view_item.render(ssm));
                        line.append_plain(" ");
                        line
                    },
                )
            })
            .filter(|s| {
                if let Some((_, filter)) = &state.filter_info {
                    s.source().contains(filter)
                } else {
                    true
                }
            })
            .map(|s| (s.clone(), "".into()))
            .collect()
    }
}

#[derive(Default, Clone)]
pub struct SystemKsm;

impl SystemTab for SystemKsm {
    fn get_rows(&self, state: &SystemState, _offset: Option<usize>) -> Vec<(StyledString, String)> {
        if let Some(ksm_model) = state.get_model().ksm.as_ref() {
            enum_iterator::all::<KsmModelFieldId>()
                .map(|field_id| {
                    let mut line = StyledString::new();
                    let item =
                        ViewItem::from_default(field_id).update(Rc::new().width(FIELD_NAME_WIDTH));
                    line.append_plain(item.config.render_title());
                    line.append_plain(" ");
                    line.append(item.update(Rc::new().width(FIELD_WIDTH)).render(ksm_model));
                    line
                })
                .filter(|s| {
                    if let Some((_, filter)) = &state.filter_info {
                        s.source().contains(filter)
                    } else {
                        true
                    }
                })
                .map(|s| (s.clone(), "".into()))
                .collect()
        } else {
            Vec::new()
        }
    }
}

#[derive(Default, Clone)]
pub struct SystemDisk;

impl SystemTab for SystemDisk {
    fn get_titles(&self) -> ColumnTitles {
        ColumnTitles {
            titles: enum_iterator::all::<SingleDiskModelFieldId>()
                .map(|field_id| ViewItem::from_default(field_id).config.render_title())
                .collect(),
            pinned_titles: 1,
        }
    }

    fn get_rows(&self, state: &SystemState, offset: Option<usize>) -> Vec<(StyledString, String)> {
        state
            .get_model()
            .disks
            .iter()
            .filter_map(|(dn, sdm)| {
                // Use _partition suffix to tell apart partitions from disks
                let idx = if sdm.is_partition == Some(true) {
                    format!("{}_partition", sdm.name.as_ref().map_or("", |v| v))
                } else {
                    sdm.name.clone().unwrap_or("".to_string())
                };
                // Only hide partitions whose parent is collapsed
                // Partitions always starts with their parent disk name with p?[0-9]+ suffix
                let collapse = sdm.is_partition == Some(true)
                    && state
                        .collapsed_disk
                        .iter()
                        .any(|d| sdm.name.as_ref().is_some_and(|v| v.starts_with(d)));
                if state
                    .filter_info
                    .as_ref()
                    .map_or(!collapse, |(_, f)| dn.starts_with(f))
                {
                    Some((
                        std::iter::once(SingleDiskModelFieldId::Name)
                            .chain(
                                enum_iterator::all::<SingleDiskModelFieldId>()
                                    .skip(offset.unwrap_or(0) + 1),
                            )
                            .fold(StyledString::new(), |mut line, field_id| {
                                let view_item = ViewItem::from_default(field_id.clone());
                                let rendered = if field_id == SingleDiskModelFieldId::Name {
                                    view_item
                                        .update(Rc::new().indented_prefix(get_prefix(collapse)))
                                        .render_indented(sdm)
                                } else {
                                    view_item.render(sdm)
                                };
                                line.append(rendered);
                                line.append_plain(" ");
                                line
                            }),
                        idx,
                    ))
                } else {
                    None
                }
            })
            .collect()
    }
}

/// Renders corresponding Fields From BtrfsModel.
type BtrfsViewItem = ViewItem<model::BtrfsModelFieldId>;

#[derive(Default, Clone)]
pub struct SystemBtrfs {
    pub view_items: Vec<BtrfsViewItem>,
}

impl SystemBtrfs {
    fn new(view_items: Vec<BtrfsViewItem>) -> Self {
        Self { view_items }
    }
}

impl SystemTab for SystemBtrfs {
    fn get_titles(&self) -> ColumnTitles {
        ColumnTitles {
            titles: enum_iterator::all::<BtrfsModelFieldId>()
                .map(|field_id| ViewItem::from_default(field_id).config.render_title())
                .collect(),
            pinned_titles: 0,
        }
    }

    /// Rows form a tree of the sampled paths. Each row shows its path relative
    /// to its parent row. Siblings are sorted largest first unless a sort
    /// column is selected. Only the top level is expanded until toggled, and a
    /// filter shows the matching paths and their ancestors, all expanded.
    fn get_rows(&self, state: &SystemState, _offset: Option<usize>) -> Vec<(StyledString, String)> {
        let model = state.get_model();
        let Some(btrfs_model) = model.btrfs.as_ref() else {
            return Vec::new();
        };

        let mut children: HashMap<&str, Vec<&BtrfsModel>> = HashMap::new();
        for (path, bmodel) in btrfs_model {
            children
                .entry(btrfs_parent(btrfs_model, path))
                .or_default()
                .push(bmodel);
        }
        let (sort_field, reverse) = match state.sort_order.as_ref() {
            Some(SystemStateFieldId::Btrfs(field)) => (field.clone(), state.reverse),
            _ => (BtrfsModelFieldId::DiskBytes, true),
        };
        for siblings in children.values_mut() {
            model::sort_queriables(siblings, &sort_field, reverse);
        }

        let filtered: Option<HashSet<&str>> = match &state.filter_info {
            Some((SystemStateFieldId::Btrfs(field), filter)) => Some(
                btrfs_model
                    .iter()
                    .filter(|(_, bmodel)| {
                        bmodel
                            .query(field)
                            .is_none_or(|value| value.to_string().contains(filter))
                    })
                    .flat_map(|(path, _)| {
                        path.match_indices('/')
                            .map(|(idx, _)| &path[..idx])
                            .chain(std::iter::once(path.as_str()))
                    })
                    .collect(),
            ),
            _ => None,
        };

        let mut rows = Vec::new();
        let mut stack: Vec<(&BtrfsModel, &str, usize)> =
            children.get("").map_or_else(Vec::new, |top| {
                top.iter().rev().map(|bmodel| (*bmodel, "", 1)).collect()
            });
        while let Some((bmodel, parent, depth)) = stack.pop() {
            // An empty path would be its own parent and loop forever.
            let Some(path) = bmodel.name.as_deref().filter(|path| !path.is_empty()) else {
                continue;
            };
            if filtered.as_ref().is_some_and(|f| !f.contains(path)) {
                continue;
            }
            let collapsed = filtered.is_none()
                && children.contains_key(path)
                && (depth > BTRFS_EXPANDED_DEPTH) != state.toggled_btrfs_paths.contains(path);

            let name = path
                .strip_prefix(parent)
                .unwrap_or(path)
                .trim_start_matches('/');
            let line = enum_iterator::all::<BtrfsModelFieldId>().fold(
                StyledString::new(),
                |mut line, field_id| {
                    let view_item = ViewItem::from_default(field_id.clone());
                    line.append(if field_id == BtrfsModelFieldId::Name {
                        view_item
                            .update(Rc::new().indented_prefix(get_prefix(collapsed)))
                            .config
                            .render_indented(Some(name.to_owned().into()), depth)
                    } else {
                        view_item.render(bmodel)
                    });
                    line.append_plain(" ");
                    line
                },
            );
            rows.push((line, path.to_owned()));

            if !collapsed && let Some(siblings) = children.get(path) {
                stack.extend(siblings.iter().rev().map(|child| (*child, path, depth + 1)));
            }
        }
        rows
    }
}

/// Tree depth (1 for top level paths) up to which btrfs paths are expanded
/// unless toggled.
const BTRFS_EXPANDED_DEPTH: usize = 1;

/// The nearest ancestor of `path` that has its own row, or "" if there is none.
fn btrfs_parent<'a>(btrfs_model: &BTreeMap<String, BtrfsModel>, path: &'a str) -> &'a str {
    let mut parent = path;
    while let Some(idx) = parent.rfind('/') {
        parent = &parent[..idx];
        if btrfs_model.contains_key(parent) {
            return parent;
        }
    }
    ""
}

// Wide enough for an indented mon group name like
// "  MON_409e00b71d974765888774189e179920" (a "MON_" prefix + 32 hex chars,
// plus indentation) without clipping.
const RESCTRL_GROUP_WIDTH: usize = 42;
const RESCTRL_MODE_WIDTH: usize = 15;

/// The L3 monitoring fields rendered (as the per-group total) by the Resctrl tab.
const RESCTRL_L3_FIELDS: [ResctrlL3MonModelFieldId; 3] = [
    ResctrlL3MonModelFieldId::LlcOccupancyBytes,
    ResctrlL3MonModelFieldId::MbmTotalBytesPerSec,
    ResctrlL3MonModelFieldId::MbmLocalBytesPerSec,
];

/// Renders a single resctrl group as a row: group name (indented by `depth`),
/// mode, the L3 total monitoring stats, and finally the cpuset. The cpuset is
/// last because it is variable length and can be wide.
fn render_resctrl_row(
    name: &str,
    depth: usize,
    mode: &str,
    cpuset: &str,
    l3: Option<&ResctrlL3MonModel>,
) -> StyledString {
    let mut line = StyledString::new();
    let indented_name = format!("{:indent$}{}", "", name, indent = depth * 2);
    line.append_plain(get_fixed_width(&indented_name, RESCTRL_GROUP_WIDTH));
    line.append_plain(get_fixed_width(mode, RESCTRL_MODE_WIDTH));

    let default_l3 = ResctrlL3MonModel::default();
    let l3 = l3.unwrap_or(&default_l3);
    for field_id in RESCTRL_L3_FIELDS.iter() {
        line.append(ViewItem::from_default(field_id.clone()).render(l3));
        line.append_plain(" ");
    }

    // Cpuset is the final column, so render it in full rather than truncating.
    line.append_plain(cpuset);
    line
}

#[derive(Default, Clone)]
pub struct SystemResctrl;

impl SystemTab for SystemResctrl {
    fn get_titles(&self) -> ColumnTitles {
        let mut titles = vec![
            get_fixed_width("Group", RESCTRL_GROUP_WIDTH),
            get_fixed_width("Mode", RESCTRL_MODE_WIDTH),
        ];
        titles.extend(RESCTRL_L3_FIELDS.iter().map(|field_id| {
            ViewItem::from_default(field_id.clone())
                .config
                .render_title()
        }));
        titles.push("Cpuset".to_owned());
        ColumnTitles {
            titles,
            pinned_titles: 1,
        }
    }

    fn get_rows(&self, state: &SystemState, _offset: Option<usize>) -> Vec<(StyledString, String)> {
        let resctrl = state.resctrl.lock().unwrap();
        let model = match resctrl.as_ref() {
            Some(model) => model,
            None => return Vec::new(),
        };

        // Root group, followed by its directly-nested MON groups.
        let root_mode = model
            .mode
            .as_ref()
            .map_or_else(|| "-".to_owned(), |mode| format!("{:?}", mode));
        let root_cpuset = model
            .cpuset
            .as_ref()
            .map_or_else(|| "-".to_owned(), |cpuset| cpuset.to_string());
        let root_row = std::iter::once((
            render_resctrl_row(
                "<root>",
                0,
                &root_mode,
                &root_cpuset,
                model.mon.as_ref().map(|mon| &mon.total),
            ),
            "<root>".to_owned(),
        ));
        let root_mon_groups = model.mon_groups.iter().map(|(name, mon_group)| {
            (
                render_resctrl_row(name, 1, "-", "-", Some(&mon_group.mon.total)),
                mon_group.full_path.clone(),
            )
        });

        // Each CTRL_MON group, followed by its nested MON groups.
        let ctrl_mon_groups = model.ctrl_mon_groups.iter().flat_map(|(name, ctrl)| {
            let mode = ctrl
                .mode
                .as_ref()
                .map_or_else(|| "-".to_owned(), |mode| format!("{:?}", mode));
            let cpuset = ctrl
                .cpuset
                .as_ref()
                .map_or_else(|| "-".to_owned(), |cpuset| cpuset.to_string());
            std::iter::once((
                render_resctrl_row(name, 0, &mode, &cpuset, Some(&ctrl.mon.total)),
                ctrl.full_path.clone(),
            ))
            .chain(ctrl.mon_groups.iter().map(|(name, mon_group)| {
                (
                    render_resctrl_row(name, 1, "-", "-", Some(&mon_group.mon.total)),
                    mon_group.full_path.clone(),
                )
            }))
            .collect::<Vec<_>>()
        });

        root_row
            .chain(root_mon_groups)
            .chain(ctrl_mon_groups)
            .filter(|(line, _)| {
                if let Some((_, filter)) = &state.filter_info {
                    line.source().contains(filter)
                } else {
                    true
                }
            })
            .collect()
    }
}

pub mod default_tabs {
    use std::sync::LazyLock;

    use model::BtrfsModelFieldId::DiskBytes;
    use model::BtrfsModelFieldId::DiskFraction;
    use model::BtrfsModelFieldId::Name;
    use model::BtrfsModelFieldId::ReferencedBytes;

    use super::*;

    pub static SYSTEM_BTRFS_TAB: LazyLock<SystemBtrfs> = LazyLock::new(|| {
        SystemBtrfs::new(vec![
            ViewItem::from_default(Name),
            ViewItem::from_default(DiskFraction),
            ViewItem::from_default(DiskBytes),
            ViewItem::from_default(ReferencedBytes),
        ])
    });
    pub enum SystemTabs {
        Btrfs(&'static SystemBtrfs),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::Arc;
    use std::sync::Mutex;

    use model::ResctrlCtrlMonGroupModel;
    use model::ResctrlL3MonModel;
    use model::ResctrlModel;
    use model::ResctrlMonModel;
    use model::system::SystemModel;

    use super::*;

    fn l3(llc_occupancy_bytes: u64) -> ResctrlL3MonModel {
        ResctrlL3MonModel {
            llc_occupancy_bytes: Some(llc_occupancy_bytes),
            mbm_total_bytes_per_sec: Some(llc_occupancy_bytes * 2),
            mbm_local_bytes_per_sec: Some(llc_occupancy_bytes),
        }
    }

    fn mon(total: ResctrlL3MonModel) -> ResctrlMonModel {
        ResctrlMonModel {
            total,
            ..Default::default()
        }
    }

    fn model_with_one_ctrl_mon_group() -> ResctrlModel {
        let mut ctrl_mon_groups = BTreeMap::new();
        ctrl_mon_groups.insert(
            "group1".to_owned(),
            ResctrlCtrlMonGroupModel {
                name: "group1".to_owned(),
                full_path: "group1".to_owned(),
                mon: mon(l3(512 * 1024)),
                ..Default::default()
            },
        );
        ResctrlModel {
            mon: Some(mon(l3(1024 * 1024))),
            ctrl_mon_groups,
            ..Default::default()
        }
    }

    fn state_with(model: Option<ResctrlModel>) -> SystemState {
        SystemState {
            resctrl: Arc::new(Mutex::new(model)),
            ..Default::default()
        }
    }

    #[test]
    fn test_resctrl_get_rows() {
        let state = state_with(Some(model_with_one_ctrl_mon_group()));
        let rows = SystemResctrl.get_rows(&state, None);

        // One row for the <root> group plus one for the single CTRL_MON group.
        assert_eq!(rows.len(), 2, "expected root + one ctrl_mon group row");
        assert_eq!(rows[0].1, "<root>");
        assert_eq!(rows[1].1, "group1");
        assert!(
            rows[0].0.source().contains("<root>"),
            "root row should render the group name"
        );
        // The root group's 1 MiB LLC occupancy should render as a readable size.
        assert!(
            rows[0].0.source().contains("MB") || rows[0].0.source().contains("MiB"),
            "root row should render LLC occupancy as a human-readable size, got: {}",
            rows[0].0.source()
        );
    }

    #[test]
    fn test_resctrl_get_rows_filter() {
        let mut state = state_with(Some(model_with_one_ctrl_mon_group()));
        state.filter_info = Some((
            SystemStateFieldId::Resctrl(ResctrlL3MonModelFieldId::LlcOccupancyBytes),
            "group1".to_owned(),
        ));

        let rows = SystemResctrl.get_rows(&state, None);
        assert_eq!(rows.len(), 1, "filter should keep only the matching group");
        assert_eq!(rows[0].1, "group1");
    }

    #[test]
    fn test_resctrl_get_rows_no_data() {
        let state = state_with(None);
        assert!(
            SystemResctrl.get_rows(&state, None).is_empty(),
            "absent resctrl data should yield no rows"
        );
    }

    const BTRFS_PATHS: [(&str, f64); 5] = [
        ("/a", 30.0),
        ("/a/x", 10.0),
        ("/a/y", 20.0),
        ("/a/y/f", 20.0),
        ("/b", 60.0),
    ];

    fn btrfs_state(paths: &[(&str, f64)]) -> SystemState {
        let btrfs = paths
            .iter()
            .map(|(path, pct)| {
                let bmodel = BtrfsModel {
                    name: Some(path.to_string()),
                    disk_fraction: Some(*pct),
                    disk_bytes: Some((*pct * 1024.0) as u64),
                    ..Default::default()
                };
                (path.to_string(), bmodel)
            })
            .collect();
        SystemState {
            model: Arc::new(Mutex::new(SystemModel {
                btrfs: Some(btrfs),
                ..Default::default()
            })),
            ..Default::default()
        }
    }

    /// (rendered row, row key) pairs.
    fn btrfs_rows(state: &SystemState) -> Vec<(String, String)> {
        SystemBtrfs::default()
            .get_rows(state, None)
            .into_iter()
            .map(|(line, path)| (line.source().to_owned(), path))
            .collect()
    }

    fn btrfs_keys(state: &SystemState) -> Vec<String> {
        btrfs_rows(state)
            .into_iter()
            .map(|(_, path)| path)
            .collect()
    }

    #[test]
    fn test_btrfs_tree_default() {
        let rows = btrfs_rows(&btrfs_state(&BTRFS_PATHS));
        let keys: Vec<_> = rows.iter().map(|(_, path)| path.as_str()).collect();
        // Largest sibling first; /a/y starts collapsed, so /a/y/f is hidden.
        assert_eq!(keys, ["/b", "/a", "/a/y", "/a/x"]);
        assert!(rows[1].0.starts_with("└─ a "), "got {:?}", rows[1].0);
        assert!(rows[2].0.starts_with("   └+ y "), "got {:?}", rows[2].0);
        assert!(rows[3].0.starts_with("   └─ x "), "got {:?}", rows[3].0);
    }

    #[test]
    fn test_btrfs_tree_toggle() {
        let mut state = btrfs_state(&BTRFS_PATHS);
        state.toggled_btrfs_paths.insert("/a/y".to_owned());
        assert_eq!(btrfs_keys(&state), ["/b", "/a", "/a/y", "/a/y/f", "/a/x"]);
        state.toggled_btrfs_paths.insert("/a".to_owned());
        assert_eq!(
            btrfs_keys(&state),
            ["/b", "/a"],
            "collapsing /a should hide its subtree"
        );
    }

    #[test]
    fn test_btrfs_tree_sort_by_name() {
        let mut state = btrfs_state(&BTRFS_PATHS);
        state.sort_order = Some(SystemStateFieldId::Btrfs(BtrfsModelFieldId::Name));
        assert_eq!(btrfs_keys(&state), ["/a", "/a/x", "/a/y", "/b"]);
    }

    #[test]
    fn test_btrfs_tree_filter() {
        let mut state = btrfs_state(&BTRFS_PATHS);
        state.filter_info = Some((
            SystemStateFieldId::Btrfs(BtrfsModelFieldId::Name),
            "/y/".to_owned(),
        ));
        // Only /a/y/f matches; its ancestors are shown expanded, the rest hidden.
        assert_eq!(btrfs_keys(&state), ["/a", "/a/y", "/a/y/f"]);
    }

    #[test]
    fn test_btrfs_tree_missing_parent() {
        let rows = btrfs_rows(&btrfs_state(&[("/a", 30.0), ("/a/b/c", 10.0)]));
        // /a/b has no row, so /a/b/c is shown under /a as "b/c".
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].1, "/a/b/c");
        assert!(rows[1].0.starts_with("   └─ b/c "), "got {:?}", rows[1].0);
    }

    #[test]
    fn test_btrfs_tree_block_groups() {
        let rows = btrfs_rows(&btrfs_state(&[
            ("<DATA>", 90.0),
            ("<DATA>/<UNUSED>", 30.0),
            ("<DATA>/a", 60.0),
            ("<DATA>/a/b", 60.0),
            ("<METADATA>", 10.0),
        ]));
        let keys: Vec<_> = rows.iter().map(|(_, path)| path.as_str()).collect();
        // Paths are nested under the block group they were sampled from.
        assert_eq!(
            keys,
            ["<DATA>", "<DATA>/a", "<DATA>/<UNUSED>", "<METADATA>"]
        );
        assert!(rows[0].0.starts_with("└─ <DATA> "), "got {:?}", rows[0].0);
        assert!(rows[1].0.starts_with("   └+ a "), "got {:?}", rows[1].0);
        assert!(
            rows[2].0.starts_with("   └─ <UNUSED> "),
            "got {:?}",
            rows[2].0
        );
    }

    #[test]
    fn test_btrfs_tree_empty_path() {
        let state = btrfs_state(&[("", 10.0), ("/a", 30.0)]);
        assert_eq!(
            btrfs_keys(&state),
            ["/a"],
            "an empty path should be skipped"
        );
    }
}
