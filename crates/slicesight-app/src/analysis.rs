//! S2 容量分析の画面(ツリー・treemap・大きなファイル)。
//! 走査は win::scan が別のスレッドで行い、ここは tick で進捗(250 ミリ秒)と木の並び(1秒)を取り直して描くだけ。
//! 削除・移動・名前変更の操作はどこにも作らない(FR-15)。demo では窓・エクスプローラー・クリップボードに触れない。

use crate::app::{ScanStatus, Shared};
use crate::theme;
use eframe::egui;
use egui::{Align2, Color32, CornerRadius, FontId, Pos2, Rect, RichText, Sense, Stroke, StrokeKind, Ui, pos2, vec2};
use slicesight_core::settings::SizeBasis;
use slicesight_core::tree::{Piece, Stop, TOP_FILES, TopFile, Tree, join, parse_exts, top_csv};
use slicesight_core::treemap::{self, MAX_TILES, Slot, Tile};
use slicesight_core::units::{self, MIB};
use slicesight_win::scan::{self, Options, Scan};
use slicesight_win::sys;
use std::collections::HashSet;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const ROW_H: f32 = 22.0;
const NOTICE_CHANGED: &str = "走査中に変化したため、実際と少し違う場合があります";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum View {
    #[default]
    Tree,
    Treemap,
    Big,
}

/// 選んでいる項目
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sel {
    Dir(u32),
    File(u32, u32),
    /// 大きなファイルの一覧の何番目か
    Top(usize),
}

/// 進捗(FR-7)
#[derive(Clone, Debug, Default)]
pub struct Progress {
    pub files: u64,
    pub dirs: u64,
    pub allocated: u64,
    pub logical: u64,
    pub current: String,
    pub elapsed_secs: u64,
}

pub struct Page {
    pub target: String,
    pub tree: Option<Arc<Mutex<Tree>>>,
    scan: Option<Scan>,
    /// 走査中(試験では手で立てる)
    pub running: bool,
    pub progress: Progress,
    started: Option<Instant>,
    last_progress: Option<Instant>,
    last_rows: Option<Instant>,
    /// 並びの作り直しに使う木の版(走査中は1秒ごとに進める)
    shown_version: u64,
    pub view: View,
    pub open: HashSet<u32>,
    open_gen: u64,
    pub sel: Option<Sel>,
    /// treemap で見ているフォルダ
    pub map_node: u32,
    /// 大きなファイルの最小サイズ(MiB)
    pub min_mib: f64,
    min_clamped: bool,
    pub exts: String,
    /// ボリューム全体の走査(未分類を出す。FR-16)
    pub whole_volume: Option<char>,
    pub denied_window: bool,
    /// 走査を始められなかった理由
    pub message: Option<String>,
    rows: Option<RowsCache>,
    tops: Option<TopsCache>,
    tiles: Option<TilesCache>,
    pending_action: Option<(Action, String)>,
}

// 作り直しの鍵と、作った物
/// 鍵(木の版, 基準, 開閉の版)と、(フォルダ, 深さ)の並び
type RowsCache = ((u64, SizeBasis, u64), Vec<(u32, u16)>);
/// 鍵(木の版, 基準, 最小サイズ, 拡張子)と上位の一覧
type TopsCache = ((u64, SizeBasis, u64, String), Vec<TopFile>);
/// 鍵(木の版, 基準, フォルダ, 幅, 高さ)と (中身, 矩形)。中身が None はまとめた「その他」
type TilesCache = ((u64, SizeBasis, u32, u32, u32), Vec<(Option<Piece>, Tile)>);

impl Default for Page {
    fn default() -> Self {
        Page {
            target: String::new(),
            tree: None,
            scan: None,
            running: false,
            progress: Progress::default(),
            started: None,
            last_progress: None,
            last_rows: None,
            shown_version: 0,
            view: View::Tree,
            open: HashSet::from([0]),
            open_gen: 0,
            sel: None,
            map_node: 0,
            min_mib: 1.0,
            min_clamped: false,
            exts: String::new(),
            whole_volume: None,
            denied_window: false,
            message: None,
            rows: None,
            tops: None,
            tiles: None,
            pending_action: None,
        }
    }
}

fn lock(t: &Mutex<Tree>) -> std::sync::MutexGuard<'_, Tree> {
    t.lock().unwrap_or_else(|e| e.into_inner())
}

/// `X:` か `X:\` ならその文字
fn volume_letter(target: &str) -> Option<char> {
    let t = target.trim().trim_end_matches('\\');
    let mut c = t.chars();
    match (c.next(), c.next(), c.next()) {
        (Some(l), Some(':'), None) if l.is_ascii_alphabetic() => Some(l.to_ascii_uppercase()),
        _ => None,
    }
}

/// 長いパスは中央を「…」で省く
pub fn ellipsize_middle(s: &str, max: usize) -> String {
    let n = s.chars().count();
    if n <= max || max < 3 {
        return s.to_string();
    }
    let head = (max - 1) / 2;
    let tail = max - 1 - head;
    let h: String = s.chars().take(head).collect();
    let t: String = s.chars().skip(n - tail).collect();
    format!("{h}…{t}")
}

impl Page {
    /// 毎フレーム(見えていなくても)呼ぶ
    pub fn tick(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        let Some(s) = &self.scan else { return };
        let now = Instant::now();
        let done = s.finished();
        if done || self.last_progress.is_none_or(|t| now - t >= Duration::from_millis(250)) {
            self.last_progress = Some(now);
            if let Some(tree) = &self.tree {
                let t = lock(tree);
                let tot = t.total();
                self.progress = Progress {
                    files: tot.files,
                    dirs: t.dirs,
                    allocated: tot.allocated,
                    logical: tot.logical,
                    current: s.current(),
                    elapsed_secs: self.started.map(|t| t.elapsed().as_secs()).unwrap_or(0),
                };
                if done || self.last_rows.is_none_or(|r| now - r >= Duration::from_secs(1)) {
                    self.last_rows = Some(now);
                    self.shown_version = t.version;
                }
                if done {
                    sh.scan_status = if t.stop.is_some() { ScanStatus::Partial } else { ScanStatus::Done };
                }
            }
        }
        if done {
            self.scan = None;
            self.running = false;
        } else {
            sh.scan_status = ScanStatus::Running;
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn start(&mut self, sh: &mut Shared) {
        self.message = None;
        let target = self.target.trim().to_string();
        if target.is_empty() {
            self.message = Some("対象を選んで、走査するを押してください".into());
            return;
        }
        let letter = volume_letter(&target);
        if let Some(l) = letter
            && sh.spaces.iter().any(|s| s.letter.eq_ignore_ascii_case(&l) && s.locked)
        {
            self.message = Some("走査できません(ボリュームがロックされています)".into());
            return;
        }
        if !scan::is_dir(&target) {
            self.message = Some("対象のフォルダが見つかりません".into());
            return;
        }
        let s = Scan::start(&target, Options::new(sh.settings.keep_min_bytes, sh.settings.scan_background));
        self.tree = Some(s.tree());
        self.scan = Some(s);
        self.running = true;
        self.whole_volume = letter;
        self.started = Some(Instant::now());
        self.last_progress = None;
        self.last_rows = None;
        self.shown_version = 0;
        self.open = HashSet::from([0]);
        self.open_gen += 1;
        self.sel = None;
        self.map_node = 0;
        self.rows = None;
        self.tops = None;
        self.tiles = None;
        sh.scan_status = ScanStatus::Running;
    }

    /// タブが見えている時に呼ぶ
    pub fn ui(&mut self, sh: &mut Shared, ui: &mut Ui) {
        self.controls(sh, ui);
        ui.add_space(theme::GAP);
        let Some(tree) = self.tree.clone() else {
            ui.add_space(theme::SECTION);
            ui.label("対象を選んで、走査するを押してください");
            return;
        };
        let t = lock(&tree);
        if !self.running {
            self.shown_version = t.version;
        }
        let p = theme::palette(ui);
        match t.stop {
            Some(Stop::Cancelled) => band(ui, p.band_warn, "途中まで(中止したため、ここまでの結果です)"),
            Some(Stop::VolumeGone) => band(ui, p.band_warn, "ボリュームが取り外されました。途中までの結果を残しています"),
            None => {}
        }
        // 本体の高さ: 見えている残りから足元の分を引く(外側が縦に流れるので available_height は使えない)
        let visible = (ui.clip_rect().bottom() - ui.cursor().top()).max(0.0);
        let body_h = (visible - 175.0).max(240.0);
        let basis = sh.settings.size_basis;
        match self.view {
            View::Tree => self.tree_view(&t, basis, ui, body_h),
            View::Treemap => self.map_view(&t, basis, ui, body_h),
            View::Big => self.big_view(sh, &t, basis, ui, body_h),
        }
        self.selection_bar(sh, &t, basis, ui);
        self.footer(sh, &t, ui);
        self.copy_key(sh, &t, ui);
        self.denied_list(&t, ui.ctx());
    }

    fn controls(&mut self, sh: &mut Shared, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let lbl = ui.label("対象:");
            ui.add_enabled(!self.running, egui::TextEdit::singleline(&mut self.target).desired_width(420.0)).labelled_by(lbl.id);
            if ui.add_enabled(!self.running, egui::Button::new("参照...")).clicked()
                && !sh.demo
                && let Some(p) = sys::pick_folder()
            {
                self.target = p;
            }
            ui.add_enabled_ui(!self.running, |ui| {
                let r = egui::ComboBox::from_id_salt("analysis_volume").selected_text("ボリュームから選ぶ").show_ui(ui, |ui| {
                    for s in &sh.spaces {
                        let v = format!("{}:\\", s.letter);
                        if ui.selectable_label(self.target == v, &v).clicked() {
                            self.target = v;
                        }
                    }
                });
                ui.ctx().accesskit_node_builder(r.response.id, |n| n.set_label("ボリュームから選ぶ"));
            });
        });
        ui.horizontal(|ui| {
            if ui.add_enabled(!self.running, egui::Button::new("走査する")).clicked() {
                self.start(sh);
            }
            if ui.add_enabled(self.running, egui::Button::new("中止")).clicked()
                && let Some(s) = &self.scan
            {
                s.cancel();
            }
            ui.add_space(theme::SECTION);
            ui.label("サイズの基準:");
            let mut b = sh.settings.size_basis;
            ui.radio_value(&mut b, SizeBasis::Allocated, "ディスク上の大きさ");
            ui.radio_value(&mut b, SizeBasis::Logical, "ファイルの大きさ");
            if b != sh.settings.size_basis {
                sh.settings.size_basis = b;
                sh.settings_dirty = true;
            }
        });
        if let Some(m) = &self.message {
            ui.colored_label(theme::palette(ui).warning, m);
        }
        if self.running || self.tree.is_some() {
            let state = match (self.running, sh.scan_status) {
                (true, _) => "走査中",
                (false, ScanStatus::Partial) => "途中まで",
                _ => "完了",
            };
            let pr = &self.progress;
            let total = if sh.settings.size_basis == SizeBasis::Allocated { pr.allocated } else { pr.logical };
            ui.label(format!(
                "状態: {state}  ファイル {}  フォルダ {}  合計 {}  経過 {}",
                units::count(pr.files),
                units::count(pr.dirs),
                units::size(total),
                units::hms(pr.elapsed_secs)
            ));
            if self.running {
                ui.label(format!("      今見ているフォルダ: {}", ellipsize_middle(&pr.current, 90)));
            }
        }
        ui.add_space(theme::GAP);
        ui.horizontal(|ui| {
            for (v, name) in [(View::Tree, "ツリー"), (View::Treemap, "treemap"), (View::Big, "大きなファイル")] {
                if ui.add(egui::Button::selectable(self.view == v, name)).clicked() {
                    self.view = v;
                    self.sel = None;
                }
            }
        });
        ui.separator();
    }

    // ---- ツリー(FR-12) ----

    fn tree_view(&mut self, t: &Tree, basis: SizeBasis, ui: &mut Ui, body_h: f32) {
        let key = (self.shown_version, basis, self.open_gen);
        if self.rows.as_ref().is_none_or(|(k, _)| *k != key) {
            let mut rows = Vec::new();
            let mut stack = vec![(0u32, 0u16)];
            while let Some((id, d)) = stack.pop() {
                rows.push((id, d));
                if self.open.contains(&id) {
                    for c in t.sorted_children(id, basis).into_iter().rev() {
                        stack.push((c, d + 1));
                    }
                }
            }
            self.rows = Some((key, rows));
        }
        let Some((_, rows)) = &self.rows else { return };
        let rows = rows.clone();
        let width = ui.available_width();
        let cols = [width - 360.0, width - 250.0, width - 130.0];
        let root_total = t.total().get(basis).max(1);
        // 見出し
        let (hr, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
        let painter = ui.painter();
        let strong = ui.visuals().strong_text_color();
        let font = FontId::proportional(theme::BODY);
        painter.text(pos2(hr.left() + 4.0, hr.center().y), Align2::LEFT_CENTER, "名前", font.clone(), strong);
        painter.text(pos2(cols[0], hr.center().y), Align2::RIGHT_CENTER, "サイズ", font.clone(), strong);
        painter.text(pos2(cols[1], hr.center().y), Align2::RIGHT_CENTER, "割合", font.clone(), strong);
        painter.text(pos2(cols[2], hr.center().y), Align2::RIGHT_CENTER, "ファイル数", font, strong);
        let mut toggle = None;
        let mut select = None;
        let mut action = None;
        egui::ScrollArea::vertical().id_salt("analysis_tree").max_height(body_h).auto_shrink([false, true]).show_rows(ui, ROW_H, rows.len(), |ui, range| {
            let p = theme::palette(ui);
            for &(id, depth) in &rows[range] {
                let n = &t.nodes[id as usize];
                let (r, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
                let painter = ui.painter_at(r);
                if self.sel == Some(Sel::Dir(id)) {
                    painter.rect_filled(r, CornerRadius::same(2), p.selected);
                } else if resp.hovered() {
                    painter.rect_filled(r, CornerRadius::same(2), ui.visuals().widgets.hovered.weak_bg_fill);
                }
                let text = ui.visuals().text_color();
                let x0 = r.left() + 4.0 + depth as f32 * 16.0;
                let arrow = Rect::from_min_size(pos2(x0, r.top()), vec2(16.0, ROW_H));
                if !n.children.is_empty() {
                    let open = self.open.contains(&id);
                    painter.text(arrow.center(), Align2::CENTER_CENTER, if open { "v" } else { ">" }, FontId::monospace(13.0), text);
                }
                let name = if id == 0 { t.root.as_str() } else { n.name.as_str() };
                let name_rect = Rect::from_min_max(pos2(x0 + 18.0, r.top()), pos2(cols[0] - 110.0, r.bottom()));
                ui.painter_at(name_rect).text(pos2(name_rect.left(), r.center().y), Align2::LEFT_CENTER, name, FontId::proportional(theme::BODY), text);
                let size = n.total.get(basis);
                let mono = FontId::monospace(13.0);
                painter.text(pos2(cols[0], r.center().y), Align2::RIGHT_CENTER, units::size(size), mono.clone(), text);
                painter.text(pos2(cols[1], r.center().y), Align2::RIGHT_CENTER, format!("{:.0}%", size as f64 * 100.0 / root_total as f64), mono.clone(), text);
                painter.text(pos2(cols[2], r.center().y), Align2::RIGHT_CENTER, units::count(n.total.files), mono, text);
                if n.error.is_some() {
                    painter.text(pos2(cols[2] + 12.0, r.center().y), Align2::LEFT_CENTER, "読めません", FontId::proportional(12.0), p.caution);
                }
                if resp.clicked() {
                    if resp.interact_pointer_pos().is_some_and(|q| arrow.contains(q)) && !n.children.is_empty() {
                        toggle = Some(id);
                    } else {
                        select = Some(Sel::Dir(id));
                    }
                }
                if resp.double_clicked() && !n.children.is_empty() {
                    toggle = Some(id);
                }
                resp.context_menu(|ui| {
                    if let Some(a) = item_menu(ui) {
                        action = Some((a, t.path(id)));
                    }
                });
            }
        });
        if let Some(id) = toggle {
            if !self.open.remove(&id) {
                self.open.insert(id);
            }
            self.open_gen += 1;
        }
        if let Some(s) = select {
            self.sel = Some(s);
        }
        if let Some((a, path)) = action {
            self.pending_action = Some((a, path));
        }
    }

    // ---- treemap(FR-13) ----

    fn map_view(&mut self, t: &Tree, basis: SizeBasis, ui: &mut Ui, body_h: f32) {
        if self.map_node as usize >= t.nodes.len() {
            self.map_node = 0;
        }
        ui.horizontal_wrapped(|ui| {
            ui.label("場所:");
            let chain = t.chain(self.map_node);
            for (k, id) in chain.iter().enumerate() {
                if k > 0 {
                    ui.label(">");
                }
                let name = if *id == 0 { t.root.clone() } else { t.nodes[*id as usize].name.clone() };
                if ui.add(egui::Button::new(name).frame(false)).clicked() {
                    self.map_node = *id;
                    self.sel = None;
                }
            }
            ui.add_space(theme::SECTION);
            let up = t.nodes[self.map_node as usize].parent();
            if ui.add_enabled(up.is_some(), egui::Button::new("一つ上へ")).clicked()
                && let Some(u) = up
            {
                self.map_node = u;
                self.sel = None;
            }
        });
        let w = ui.available_width();
        let (rect, resp) = ui.allocate_exact_size(vec2(w, body_h - 30.0), Sense::click());
        let key = (self.shown_version, basis, self.map_node, rect.width() as u32, rect.height() as u32);
        if self.tiles.as_ref().is_none_or(|(k, _)| *k != key) {
            let pieces = t.pieces(self.map_node, basis);
            let sizes: Vec<u64> = pieces.iter().map(|p| p.0).collect();
            let area = treemap::Rect { x: rect.left() as f64, y: rect.top() as f64, w: rect.width() as f64, h: rect.height() as f64 };
            let tiles = treemap::layout(&sizes, area, MAX_TILES)
                .into_iter()
                .map(|tile| {
                    let piece = match tile.slot {
                        Slot::Item(i) => Some(pieces[i].1),
                        Slot::Other(_) => None,
                    };
                    (piece, tile)
                })
                .collect();
            self.tiles = Some((key, tiles));
        }
        let Some((_, tiles)) = &self.tiles else { return };
        let p = theme::palette(ui);
        let painter = ui.painter_at(rect);
        let text = ui.visuals().strong_text_color();
        let mut hovered = None;
        let pointer = resp.hover_pos();
        for (k, (piece, tile)) in tiles.iter().enumerate() {
            let r = Rect::from_min_size(pos2(tile.rect.x as f32, tile.rect.y as f32), vec2(tile.rect.w as f32, tile.rect.h as f32));
            let (fill, label) = match (*piece, tile.slot) {
                (Some(Piece::Dir(id)), _) => (p.series[k % p.series.len()], t.nodes[id as usize].name.clone()),
                (Some(Piece::File(n, i)), _) => (p.series[(k + 3) % p.series.len()].gamma_multiply(0.8), t.nodes[n as usize].big[i as usize].name.clone()),
                (Some(Piece::Small(c)), _) => (p.free, format!("小さいファイル({} 件)", units::count(c))),
                (None, Slot::Other(n)) | (None, Slot::Item(n)) => (p.unknown.gamma_multiply(0.6), format!("その他({} 件)", units::count(n as u64))),
            };
            painter.rect_filled(r, CornerRadius::ZERO, fill);
            if matches!(piece, Some(Piece::Small(_))) {
                hatch(&painter.with_clip_rect(r), r, p.border);
            }
            let selected = matches!((piece, self.sel), (Some(Piece::File(a, b)), Some(Sel::File(c, d))) if *a == c && *b == d);
            painter.rect_stroke(r, CornerRadius::ZERO, if selected { Stroke::new(3.0, p.normal) } else { Stroke::new(1.0, p.surface) }, StrokeKind::Inside);
            let size_text = units::size(tile.size);
            let g1 = painter.layout_no_wrap(label.clone(), FontId::proportional(13.0), text);
            if g1.size().x + 8.0 <= r.width() && r.height() >= 20.0 {
                painter.galley(r.left_top() + vec2(4.0, 3.0), g1, text);
                let g2 = painter.layout_no_wrap(size_text.clone(), FontId::monospace(12.0), text);
                if g2.size().x + 8.0 <= r.width() && r.height() >= 38.0 {
                    painter.galley(r.left_top() + vec2(4.0, 20.0), g2, text);
                }
            }
            if pointer.is_some_and(|q| r.contains(q)) {
                hovered = Some((*piece, label, size_text));
            }
        }
        if let Some((piece, label, size)) = hovered {
            let resp = resp.on_hover_text(format!("{label}  {size}"));
            if resp.clicked() {
                match piece {
                    Some(Piece::Dir(id)) => {
                        self.map_node = id;
                        self.sel = None;
                    }
                    Some(Piece::File(n, i)) => self.sel = Some(Sel::File(n, i)),
                    _ => {}
                }
            }
            if let Some(Piece::File(n, i)) = piece {
                let path = join(&t.path(n), &t.nodes[n as usize].big[i as usize].name);
                resp.context_menu(|ui| {
                    if let Some(a) = item_menu(ui) {
                        self.pending_action = Some((a, path.clone()));
                    }
                });
            }
        }
    }

    // ---- 大きなファイル(FR-14・FR-17) ----

    fn big_view(&mut self, sh: &mut Shared, t: &Tree, basis: SizeBasis, ui: &mut Ui, body_h: f32) {
        let keep_mib = t.keep_min as f64 / MIB as f64;
        ui.horizontal(|ui| {
            let lbl = ui.label("最小サイズ");
            let r = ui.add(egui::DragValue::new(&mut self.min_mib).speed(1.0).range(0.0..=1_048_576.0).max_decimals(1)).labelled_by(lbl.id);
            ui.label("MiB");
            if r.changed() {
                self.min_clamped = false;
            }
            if self.min_mib < keep_mib && !r.has_focus() {
                self.min_mib = keep_mib;
                self.min_clamped = true;
            }
            ui.add_space(theme::SECTION);
            let lbl = ui.label("拡張子");
            ui.add(egui::TextEdit::singleline(&mut self.exts).desired_width(160.0).hint_text("iso,vhdx")).labelled_by(lbl.id);
            ui.add_space(theme::SECTION);
            if ui.button("CSVで書き出す").clicked() {
                self.export_csv(sh, ui.ctx());
            }
        });
        if self.min_clamped {
            theme_weak(ui, format!("{} 未満のファイルは個別に持っていないため、この値になります", units::size(t.keep_min)));
        }
        let min = ((self.min_mib.max(keep_mib)) * MIB as f64) as u64;
        let key = (self.shown_version, basis, min, self.exts.clone());
        if self.tops.as_ref().is_none_or(|(k, _)| *k != key) {
            self.tops = Some((key, t.top_files(basis, min, &parse_exts(&self.exts), TOP_FILES)));
        }
        let Some((_, tops)) = &self.tops else { return };
        let tops = tops.clone();
        let width = ui.available_width();
        let cols = [60.0, 190.0, 210.0, 520.0];
        let (hr, _) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::hover());
        let strong = ui.visuals().strong_text_color();
        let font = FontId::proportional(theme::BODY);
        let painter = ui.painter();
        painter.text(pos2(hr.left() + cols[0], hr.center().y), Align2::RIGHT_CENTER, "順位", font.clone(), strong);
        painter.text(pos2(hr.left() + cols[1], hr.center().y), Align2::RIGHT_CENTER, "サイズ", font.clone(), strong);
        painter.text(pos2(hr.left() + cols[2], hr.center().y), Align2::LEFT_CENTER, "ファイル名", font.clone(), strong);
        painter.text(pos2(hr.left() + cols[3], hr.center().y), Align2::LEFT_CENTER, "場所", font, strong);
        let mut select = None;
        egui::ScrollArea::vertical().id_salt("analysis_big").max_height(body_h - 55.0).auto_shrink([false, true]).show_rows(ui, ROW_H, tops.len(), |ui, range| {
            let p = theme::palette(ui);
            for i in range {
                let f = &tops[i];
                let (r, resp) = ui.allocate_exact_size(vec2(width, ROW_H), Sense::click());
                let painter = ui.painter_at(r);
                if self.sel == Some(Sel::Top(i)) {
                    painter.rect_filled(r, CornerRadius::same(2), p.selected);
                } else if resp.hovered() {
                    painter.rect_filled(r, CornerRadius::same(2), ui.visuals().widgets.hovered.weak_bg_fill);
                }
                let text = ui.visuals().text_color();
                let mono = FontId::monospace(13.0);
                let y = r.center().y;
                painter.text(pos2(r.left() + cols[0], y), Align2::RIGHT_CENTER, (i + 1).to_string(), mono.clone(), text);
                painter.text(pos2(r.left() + cols[1], y), Align2::RIGHT_CENTER, units::size(f.size), mono, text);
                let nr = Rect::from_min_max(pos2(r.left() + cols[2], r.top()), pos2(r.left() + cols[3] - 10.0, r.bottom()));
                ui.painter_at(nr).text(pos2(nr.left(), y), Align2::LEFT_CENTER, &f.name, FontId::proportional(theme::BODY), text);
                painter.text(pos2(r.left() + cols[3], y), Align2::LEFT_CENTER, &f.dir, FontId::proportional(theme::BODY), text);
                if resp.clicked() {
                    select = Some(Sel::Top(i));
                }
                resp.context_menu(|ui| {
                    if let Some(a) = item_menu(ui) {
                        self.pending_action = Some((a, f.path()));
                    }
                });
            }
        });
        if let Some(s) = select {
            self.sel = Some(s);
        }
    }

    fn export_csv(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        let Some((_, tops)) = &self.tops else { return };
        if sh.demo {
            return;
        }
        let Some(path) = sys::pick_save_csv("大きなファイル.csv") else { return };
        match std::fs::write(&path, top_csv(tops)) {
            Ok(()) => sh.toast(ctx, "CSV に書き出しました"),
            Err(e) => sh.toast(ctx, format!("CSV を書き出せませんでした(番号 {})", e.raw_os_error().unwrap_or(0))),
        }
    }

    // ---- 選んだ項目・足元 ----

    fn sel_info(&self, t: &Tree, basis: SizeBasis) -> Option<(String, u64)> {
        match self.sel? {
            Sel::Dir(id) => Some((t.path(id), t.nodes.get(id as usize)?.total.get(basis))),
            Sel::File(n, i) => {
                let f = t.nodes.get(n as usize)?.big.get(i as usize)?;
                Some((join(&t.path(n), &f.name), f.size(basis)))
            }
            Sel::Top(i) => self.tops.as_ref()?.1.get(i).map(|f| (f.path(), f.size)),
        }
    }

    fn selection_bar(&mut self, sh: &mut Shared, t: &Tree, basis: SizeBasis, ui: &mut Ui) {
        ui.add_space(4.0);
        let info = self.sel_info(t, basis);
        ui.horizontal(|ui| {
            let enabled = info.is_some();
            if ui.add_enabled(enabled, egui::Button::new("エクスプローラーで場所を開く")).clicked() {
                self.pending_action = info.as_ref().map(|(p, _)| (Action::Open, p.clone()));
            }
            if ui.add_enabled(enabled, egui::Button::new("パスをコピー")).on_hover_text("Ctrl+C").clicked() {
                self.pending_action = info.as_ref().map(|(p, _)| (Action::Copy, p.clone()));
            }
            if let Some((path, size)) = &info {
                ui.label(RichText::new(units::size(*size)).monospace());
                ui.label(ellipsize_middle(path, 100));
            }
        });
        if let Some((a, path)) = self.pending_action.take() {
            run_action(sh, ui.ctx(), a, &path);
        }
    }

    fn footer(&mut self, sh: &Shared, t: &Tree, ui: &mut Ui) {
        ui.separator();
        ui.label(NOTICE_CHANGED);
        ui.horizontal(|ui| {
            ui.label(format!("アクセスできなかったフォルダ: {} 件", units::count(t.denied)));
            if t.denied > 0 && ui.small_button("一覧").clicked() {
                self.denied_window = true;
            }
            if !sh.elevated && t.denied > 0 {
                ui.label("管理者として再起動すると、減る場合があります");
            }
            ui.add_space(theme::SECTION);
            ui.label(format!("リンク(未集計): {} 件", units::count(t.links)));
        });
        ui.horizontal(|ui| {
            ui.label(format!("クラウド上のみ: {} 件(ファイルの大きさ {})", units::count(t.cloud.files), units::size(t.cloud.logical)));
            if let Some(l) = self.whole_volume
                && !self.running
                && t.stop.is_none()
                && let Some(v) = sh.spaces.iter().find(|s| s.letter.eq_ignore_ascii_case(&l))
            {
                let used = v.total.saturating_sub(v.free);
                ui.add_space(theme::SECTION);
                ui.label(format!("未分類: {}", units::size(used.saturating_sub(t.total().allocated))));
            }
        });
    }

    fn denied_list(&mut self, t: &Tree, ctx: &egui::Context) {
        if !self.denied_window {
            return;
        }
        let mut open = true;
        egui::Window::new("アクセスできなかったフォルダ").open(&mut open).collapsible(false).resizable(true).default_width(560.0).pivot(Align2::CENTER_CENTER).default_pos(ctx.content_rect().center()).show(ctx, |ui| {
            ui.label(format!("{} 件のうち、浅い順に {} 件", units::count(t.denied), t.denied_top.len()));
            egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
                for (p, code) in &t.denied_top {
                    ui.label(format!("{p}(エラー {code})"));
                }
            });
        });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.denied_window = false;
        }
    }

    /// Ctrl+C で選んだ項目のパスをコピー(入力欄にいる時は奪わない)
    fn copy_key(&mut self, sh: &mut Shared, t: &Tree, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        if ctx.text_edit_focused() {
            return;
        }
        let pressed = ctx.input(|i| i.events.iter().any(|e| matches!(e, egui::Event::Copy)) || (i.modifiers.command && i.key_pressed(egui::Key::C)));
        if pressed && let Some((path, _)) = self.sel_info(t, sh.settings.size_basis) {
            run_action(sh, &ctx, Action::Copy, &path);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Action {
    Open,
    Copy,
}

/// 項目の右クリックのメニュー(場所を開く・パスをコピーだけ)
fn item_menu(ui: &mut Ui) -> Option<Action> {
    let mut a = None;
    if ui.button("エクスプローラーで場所を開く").clicked() {
        a = Some(Action::Open);
    }
    if ui.button("パスをコピー").clicked() {
        a = Some(Action::Copy);
    }
    if a.is_some() {
        ui.close();
    }
    a
}

fn run_action(sh: &mut Shared, ctx: &egui::Context, a: Action, path: &str) {
    match a {
        Action::Open => {
            if !sh.demo
                && let Err(c) = sys::open_location(path)
            {
                sh.toast(ctx, format!("エクスプローラーを開けませんでした(番号 {c})"));
            }
        }
        Action::Copy => {
            if sh.demo || sys::set_clipboard(&sys::display_path(path)) {
                sh.toast(ctx, "パスをコピーしました");
            } else {
                sh.toast(ctx, "パスをコピーできませんでした");
            }
        }
    }
}

fn band(ui: &mut Ui, fill: Color32, text: &str) {
    egui::Frame::new().fill(fill).inner_margin(6.0).show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.label(text);
    });
    ui.add_space(4.0);
}

fn theme_weak(ui: &mut Ui, text: String) {
    crate::widgets::weak(ui, text);
}

/// 斜線の模様(小さいファイルの塊)
fn hatch(painter: &egui::Painter, r: Rect, color: Color32) {
    let step = 8.0;
    let mut x = r.left() - r.height();
    while x < r.right() {
        painter.line_segment([Pos2::new(x, r.bottom()), Pos2::new(x + r.height(), r.top())], Stroke::new(1.0, color));
        x += step;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn middle_ellipsis_and_letters() {
        assert_eq!(ellipsize_middle("abc", 5), "abc");
        assert_eq!(ellipsize_middle("C:\\Users\\tako\\AppData\\Local\\Temp", 11), "C:\\Us…\\Temp");
        assert_eq!(ellipsize_middle("C:\\Users\\tako\\AppData\\Local\\Temp", 11).chars().count(), 11);
        assert_eq!(volume_letter("c:\\"), Some('C'));
        assert_eq!(volume_letter("D:"), Some('D'));
        assert_eq!(volume_letter("C:\\Users"), None);
    }
}
