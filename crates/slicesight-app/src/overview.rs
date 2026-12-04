//! S1 概要の画面: ディスクごとの見出し・配置図・ボリュームの表(画面設計書 §4)。
//! 容量は GetDiskFreeSpaceExW(sh.spaces)を先に使い、無ければ MSFT_Volume の値。WMI が無い時は sh.spaces だけで表を出す(E-7)。
//! 配置図の区画か表の行を押すと選ばれ、「パーティションの画面で開く」でその位置を S6 へ渡す。

use crate::app::{Shared, Tab};
use crate::theme;
use crate::widgets;
use eframe::egui;
use egui::{RichText, Ui};
use slicesight_core::layout::disk_layout;
use slicesight_core::model::{Disk, Snapshot, VolumeSpace, bus_name, style_name};
use slicesight_core::units;

#[derive(Default)]
pub struct Page {
    /// 選んだ物(ディスク番号, 区画の開始位置)
    selected: Option<(u32, u64)>,
}

/// 表の1行
struct Row {
    letter: char,
    label: String,
    fs: String,
    /// (総容量, 空き)。None はロック中
    space: Option<(u64, u64)>,
    kind: &'static str,
    bitlocker: &'static str,
    /// 配置図の区画の開始位置(WMI がある時)
    offset: Option<u64>,
}

fn kind_name(drive_type: u32) -> &'static str {
    match drive_type {
        2 => "リムーバブル",
        3 => "固定",
        _ => "不明",
    }
}

/// WMI が無い時の行(FS・種類・BitLocker は「不明」。E-7)
fn row_from_space(s: &VolumeSpace) -> Row {
    Row { letter: s.letter, label: s.label.clone(), fs: "不明".into(), space: (!s.locked).then_some((s.total, s.free)), kind: "不明", bitlocker: "不明", offset: None }
}

/// ディスクの文字を持つパーティションの行(位置の順)。容量は sh.spaces を先に使う
fn disk_rows(snap: &Snapshot, spaces: &[VolumeSpace], disk: u32) -> Vec<Row> {
    snap.partitions_of(disk)
        .into_iter()
        .filter_map(|p| {
            let letter = p.drive_letter?;
            let vol = snap.volume_of(p);
            let sp = spaces.iter().find(|s| s.letter == letter);
            let pick = |a: Option<&str>, b: Option<&str>| a.filter(|x| !x.is_empty()).or(b).unwrap_or("").to_string();
            let locked = sp.is_some_and(|s| s.locked) || vol.is_some_and(|v| v.bitlocker == slicesight_core::model::BitLocker::Locked);
            let space = match (sp, vol) {
                _ if locked => None,
                (Some(s), _) => Some((s.total, s.free)),
                (None, Some(v)) => Some((v.size, v.size_remaining)),
                (None, None) => Some((p.size, 0)),
            };
            let fs = pick(vol.map(|v| v.file_system.as_str()), sp.map(|s| s.file_system.as_str()));
            Some(Row {
                letter,
                label: pick(sp.map(|s| s.label.as_str()), vol.map(|v| v.label.as_str())),
                fs: if fs.is_empty() { "不明".into() } else { fs },
                space,
                kind: kind_name(sp.map(|s| s.drive_type).or(vol.map(|v| v.drive_type)).unwrap_or(0)),
                bitlocker: vol.map_or("不明", |v| v.bitlocker.label()),
                offset: Some(p.offset),
            })
        })
        .collect()
}

impl Page {
    /// 毎フレーム(見えていなくても)呼ぶ
    pub fn tick(&mut self, _sh: &mut Shared, _ctx: &egui::Context) {}

    /// タブが見えている時に呼ぶ
    pub fn ui(&mut self, sh: &mut Shared, ui: &mut Ui) {
        let snap = if sh.storage_error.is_none() { sh.snapshot.clone() } else { None };
        let Some(snap) = snap else {
            if sh.storage_error.is_none() {
                ui.vertical_centered(|ui| {
                    ui.add_space(theme::SECTION);
                    ui.label("読み込み中…");
                });
                ui.add_space(theme::SECTION);
            }
            // WMI が無い・まだ取れていない: 容量だけの表(E-7)
            let rows: Vec<Row> = sh.spaces.iter().map(row_from_space).collect();
            self.table(ui, "spaces", None, &rows);
            return;
        };
        let mut disks: Vec<&Disk> = snap.disks.iter().collect();
        disks.sort_by_key(|d| d.number);
        for d in disks {
            // 配置図の区画の ID がディスクどうしでぶつからないように
            ui.push_id(d.number, |ui| self.disk(sh, ui, &snap, d));
            ui.add_space(theme::SECTION);
        }
    }

    fn disk(&mut self, sh: &mut Shared, ui: &mut Ui, snap: &Snapshot, d: &Disk) {
        ui.horizontal(|ui| {
            widgets::term(ui, RichText::new(format!("ディスク {}", d.number)).size(theme::HEADING).strong(), "ディスク");
            ui.add_space(theme::GAP);
            ui.label(&d.friendly_name);
            ui.add_space(theme::GAP);
            ui.label(bus_name(d.bus));
            ui.add_space(theme::GAP);
            widgets::term(ui, RichText::new(style_name(d.partition_style)), "GPT と MBR");
            ui.add_space(theme::GAP);
            ui.monospace(units::size(d.size));
        });
        match disk_layout(snap, d.number) {
            Ok(layout) => {
                let mut items = widgets::bar_items(snap, &layout);
                for (it, seg) in items.iter_mut().zip(&layout.segments) {
                    it.selected = self.selected == Some((d.number, seg.offset()));
                }
                if let Some(i) = widgets::layout_bar(ui, &items, 44.0, false) {
                    self.selected = Some((d.number, layout.segments[i].offset()));
                }
            }
            Err(_) => widgets::weak(ui, "配置を取得できません"),
        }
        ui.add_space(theme::GAP);
        let rows = disk_rows(snap, &sh.spaces, d.number);
        if !rows.is_empty() {
            self.table(ui, ("disk", d.number), Some(d.number), &rows);
        }
        if ui.button("パーティションの画面で開く").clicked() {
            let offset = self.selected.filter(|(n, _)| *n == d.number).map(|(_, o)| o);
            sh.open_partition = Some((d.number, offset));
            sh.goto = Some(Tab::Partition);
        }
    }

    fn table(&mut self, ui: &mut Ui, id: impl std::hash::Hash + std::fmt::Debug, disk: Option<u32>, rows: &[Row]) {
        egui::Grid::new(id).num_columns(9).striped(true).spacing([16.0, 6.0]).min_col_width(64.0).show(ui, |ui| {
            // 見出しと、用語集で引く言葉(初めての人向けに、略さずに書く)
            for (h, w) in [
                ("文字", "ドライブ文字"),
                ("ラベル", "ラベル"),
                ("形式", "ファイルシステム"),
                ("総容量", "GiB・MiB"),
                ("使用量", ""),
                ("空き", ""),
                ("使用率", "使用率"),
                ("種類", ""),
                ("暗号化", "BitLocker"),
            ] {
                widgets::term(ui, RichText::new(h).strong(), w);
            }
            ui.end_row();
            for r in rows {
                let key = disk.zip(r.offset);
                if ui.selectable_label(key.is_some() && self.selected == key, format!("{}:", r.letter)).clicked()
                    && let Some(k) = key
                {
                    self.selected = Some(k);
                }
                ui.label(&r.label);
                ui.label(&r.fs);
                match r.space {
                    Some((total, free)) => {
                        let used = total.saturating_sub(free);
                        ui.monospace(units::size(total));
                        ui.monospace(units::size(used));
                        ui.monospace(units::size(free));
                        widgets::usage_bar(ui, if total > 0 { used as f32 / total as f32 } else { 0.0 }, 100.0);
                    }
                    None => {
                        for _ in 0..3 {
                            ui.label("ロック中");
                        }
                        ui.label("");
                    }
                }
                ui.label(r.kind);
                ui.label(r.bitlocker);
                ui.end_row();
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slicesight_core::fake::demo_snapshot;

    fn space(letter: char, locked: bool) -> VolumeSpace {
        VolumeSpace { letter, total: 100, free: 40, drive_type: 2, label: "S".into(), file_system: "NTFS".into(), locked, ..Default::default() }
    }

    #[test]
    fn rows_prefer_spaces_and_follow_offsets() {
        let s = demo_snapshot();
        let rows = disk_rows(&s, &[space('C', false)], 0);
        assert_eq!(rows.len(), 1);
        let c = &rows[0];
        assert_eq!((c.letter, c.space, c.kind, c.fs.as_str(), c.bitlocker), ('C', Some((100, 40)), "リムーバブル", "NTFS", "なし"));
        // sh.spaces に無ければ MSFT_Volume の値
        let rows = disk_rows(&s, &[], 3);
        assert_eq!(rows.iter().map(|r| r.letter).collect::<Vec<_>>(), vec!['R', 'S']);
        assert_eq!(rows[0].space, Some((s.volumes[5].size, s.volumes[5].size_remaining)));
        assert_eq!(rows[0].kind, "固定");
    }

    #[test]
    fn locked_and_no_wmi() {
        let s = demo_snapshot();
        assert_eq!(disk_rows(&s, &[space('C', true)], 0)[0].space, None);
        let r = row_from_space(&space('X', false));
        assert_eq!((r.fs.as_str(), r.kind, r.bitlocker, r.space), ("不明", "不明", "不明", Some((100, 40))));
        assert_eq!(row_from_space(&space('X', true)).space, None);
    }
}
