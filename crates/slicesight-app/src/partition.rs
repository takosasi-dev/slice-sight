//! S6 パーティションの画面(ディスクの選択・配置図・詳細・5つのボタンとできない理由)と、
//! 入力の窓 → D1 変更の確認 → 実行中 → 結果の窓(画面設計書 §9)。WMI は全部 worker で呼び、画面を止めない。
//! ops.log は実行の仕事の中で書き(start は呼ぶ前)、E-18 のバナーを出す。demo では読み書きしない。

use crate::app::{Banner, BannerKind, Shared};
use crate::worker::Pending;
use crate::{store, theme, widgets};
use eframe::egui::{self, RichText, Ui};
use slicesight_core::guard::{self, Env, Ng, OpKind, Sel};
use slicesight_core::layout::{self, Segment};
use slicesight_core::model::{Disk, Partition, Snapshot, bus, bus_name, gpt, style_name};
use slicesight_core::ops::{self, Action, ExecEnv, Outcome, Plan, Status};
use slicesight_core::sizing::{self, MIB, Range};
use slicesight_core::storage::{OpFail, SupportedSize};
use slicesight_core::{texts, units};

const BANNER: &str = "ops_unfinished";
const LABEL_MAX: usize = 32;

#[derive(Default)]
pub struct Page {
    /// E-18 の確かめを済ませた(起動の最初の1回)
    checked_log: bool,
    /// E-18 のバナーを出している(「確認した」で消えたら、確認の行を足す)
    banner_up: bool,
    disk: Option<u32>,
    sel: Sel,
    /// GetSupportedSize(キーはパーティションの object_path とサイズ)
    sup: Option<(String, Sup)>,
    dialog: Option<Dialog>,
}

enum Sup {
    Waiting(Pending<Result<SupportedSize, OpFail>>),
    Got(Result<SupportedSize, OpFail>),
}

/// 入力の窓の値
struct Input {
    op: OpKind,
    label: String,
    letter: Option<char>,
    mib: u64,
    range: Option<Range>,
    ntfs: bool,
    /// 窓を開いた時のディスクの UniqueId(番号が入れ替わっても別のディスクを対象にしない)
    disk_id: String,
}

enum Dialog {
    Input(Input),
    Confirm { input: Input, plan: Box<Plan>, backup: bool, first: bool },
    Running(Box<Plan>, Pending<Outcome>),
    Result(Box<Plan>, Box<Outcome>),
    /// 文だけの窓(入力の後にディスクが入れ替わっていた時)
    Notice(String),
}

fn fail_text(e: &OpFail) -> String {
    match e {
        OpFail::Code(c) => texts::code(*c),
        OpFail::Call(s) => texts::call_failed(s),
        OpFail::Refused(s) => s.clone(),
    }
}

fn seg_sel(seg: &Segment) -> Sel {
    match seg {
        Segment::Partition { offset, .. } => Sel::Part(*offset),
        Segment::Free { offset, .. } => Sel::Free(*offset),
    }
}

fn part_at(snap: &Snapshot, disk: u32, off: u64) -> Option<&Partition> {
    snap.partitions.iter().find(|p| p.disk_number == disk && p.offset == off)
}

fn disk_label(d: &Disk) -> String {
    let b = if d.bus == bus::FILE_BACKED_VIRTUAL { "VHDX" } else { bus_name(d.bus) };
    format!("ディスク {}  {}  {}  {}", d.number, b, units::size(d.size), style_name(d.partition_style))
}

fn letter_text(l: Option<char>) -> String {
    l.map(|c| format!("{c}:")).unwrap_or_else(|| "なし".into())
}

fn mib_text(bytes: u64) -> String {
    format!("{} MiB", units::count(bytes / MIB))
}

/// 種類の名前(詳細の欄)
fn type_name(p: &Partition) -> String {
    if let Some(g) = &p.gpt_type {
        let n = match g.as_str() {
            gpt::EFI => "EFI システム",
            gpt::MSR => "Microsoft 予約(MSR)",
            gpt::BASIC_DATA => "データ用 (Basic data)",
            gpt::RECOVERY => "回復",
            gpt::LDM_METADATA => "LDM メタデータ",
            gpt::LDM_DATA => "LDM データ",
            other => return other.to_string(),
        };
        return n.into();
    }
    match p.mbr_type {
        Some(m) => {
            let n = match m {
                1 => "FAT12",
                4 => "FAT16",
                5 => "拡張",
                6 => "Huge",
                7 => "IFS",
                12 => "FAT32",
                _ => "その他",
            };
            format!("MBR {n}({m})")
        }
        None => "不明".into(),
    }
}

/// 操作のボタンにマウスを乗せた時の説明(初めての人向け)
fn op_help(op: OpKind) -> &'static str {
    match op {
        OpKind::Label => "ボリュームの名前を変えます。中のファイルには影響しません。",
        OpKind::Letter => "C: や D: などの文字を変えます。その文字を覚えているショートカットやアプリが、ファイルを見つけられなくなることがあります。",
        OpKind::Shrink => "パーティションを小さくして、後ろに未割り当てを作ります。中のファイルは残ります。",
        OpKind::Extend => "すぐ後ろの未割り当てを取り込んで、パーティションを大きくします。中のファイルは残ります。",
        OpKind::Create => "未割り当てに、新しい空のパーティションを作ります。",
    }
}

/// 状態の印(真の物の名前)
fn flags(p: &Partition) -> String {
    let v: Vec<&str> = [
        (p.is_boot, "起動"),
        (p.is_system, "システム"),
        (p.is_hidden, "隠し"),
        (p.is_offline, "オフライン"),
        (p.is_read_only, "読み取り専用"),
        (p.is_shadow_copy, "シャドウコピー"),
    ]
    .into_iter()
    .filter_map(|(on, n)| on.then_some(n))
    .collect();
    if v.is_empty() { "なし".into() } else { v.join("・") }
}

/// 配置図を1本(D1 の前後。押しても何もしない)
fn bar(ui: &mut Ui, snap: &Snapshot, disk: u32, dashed: bool) {
    if let Ok(lay) = layout::disk_layout(snap, disk) {
        let items = widgets::bar_items(snap, &lay);
        widgets::layout_bar(ui, &items, 44.0, dashed);
    }
}

impl Page {
    /// 毎フレーム(見えていなくても)呼ぶ
    pub fn tick(&mut self, sh: &mut Shared, ctx: &egui::Context) {
        if !self.checked_log {
            self.checked_log = true;
            if !sh.demo
                && let Ok(text) = std::fs::read_to_string(store::ops_log_path())
                && let Some((op, t)) = ops::last_unfinished(&text)
            {
                let when = t.map(units::jst_minute).unwrap_or_else(|| "不明".into());
                sh.push_banner(Banner { key: BANNER, kind: BannerKind::Warn, text: texts::unfinished_banner(texts::op_name(op), &when), closable: true });
                self.banner_up = true;
                sh.refresh_requested = true;
            }
        }
        if self.banner_up && !sh.banners.iter().any(|b| b.key == BANNER) {
            self.banner_up = false;
            if !sh.demo {
                let _ = store::append_line(&store::ops_log_path(), &ops::ack_line(store::now_unix()));
            }
        }
        if let Some((d, off)) = sh.open_partition.take() {
            self.disk = Some(d);
            // 開始位置がパーティションでなければ、未割り当て領域の開始として選ぶ
            self.sel = match off {
                Some(o) if sh.snapshot.as_ref().is_some_and(|s| part_at(s, d, o).is_some()) => Sel::Part(o),
                Some(o) => Sel::Free(o),
                None => Sel::Nothing,
            };
        }
        if let Some((_, Sup::Waiting(p))) = &mut self.sup {
            if let Some(r) = p.take() {
                let key = self.sup.take().map(|s| s.0).unwrap_or_default();
                self.sup = Some((key, Sup::Got(r)));
            } else if p.lost() {
                self.sup = None;
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if let Some(Dialog::Running(_, p)) = &mut self.dialog {
            let got = p.take();
            let lost = got.is_none() && p.lost();
            if got.is_some() || lost {
                let o = got.unwrap_or_else(|| Outcome {
                    status: Status::Failed { code: None, text: texts::call_failed("WMI のスレッドが止まりました") },
                    note: None,
                    reverted: None,
                    after: None,
                    current: String::new(),
                    log: Vec::new(),
                });
                sh.op_running = false;
                sh.refresh_requested = true;
                if let Some(a) = &o.after {
                    sh.snapshot = Some(a.clone());
                }
                if let Some(Dialog::Running(plan, _)) = self.dialog.take() {
                    self.dialog = Some(Dialog::Result(plan, Box::new(o)));
                }
            } else {
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
    }

    /// タブが見えている時に呼ぶ
    pub fn ui(&mut self, sh: &mut Shared, ui: &mut Ui) {
        let Some(snap) = sh.snapshot.clone() else {
            widgets::weak(ui, if sh.storage_error.is_some() { texts::ng(Ng::Wmi, OpKind::Label) } else { "ストレージ情報を取得しています。" });
            return;
        };
        let mut disks: Vec<&Disk> = snap.disks.iter().collect();
        disks.sort_by_key(|d| d.number);
        if self.disk.is_none_or(|n| snap.disk(n).is_none()) {
            self.disk = disks.first().map(|d| d.number);
            self.sel = Sel::Nothing;
        }
        let Some(dn) = self.disk else {
            widgets::weak(ui, "ディスクがありません。");
            return;
        };
        let disk = snap.disk(dn).cloned().unwrap_or_default();

        ui.horizontal(|ui| {
            let name = ui.label("ディスク");
            let mut pick = None;
            let combo = egui::ComboBox::from_id_salt("b_disk").selected_text(disk_label(&disk)).width(360.0).show_ui(ui, |ui| {
                for d in &disks {
                    if ui.selectable_label(d.number == dn, disk_label(d)).clicked() {
                        pick = Some(d.number);
                    }
                }
            });
            combo.response.labelled_by(name.id);
            if let Some(n) = pick.filter(|&n| n != dn) {
                self.disk = Some(n);
                self.sel = Sel::Nothing;
            }
        });
        ui.add_space(theme::GAP);
        let dn = self.disk.unwrap_or(dn);
        match layout::disk_layout(&snap, dn) {
            Ok(lay) => {
                let mut items = widgets::bar_items(&snap, &lay);
                for (it, seg) in items.iter_mut().zip(&lay.segments) {
                    it.selected = seg_sel(seg) == self.sel;
                }
                if let Some(i) = widgets::layout_bar(ui, &items, 52.0, false) {
                    self.sel = seg_sel(&lay.segments[i]);
                }
            }
            Err(_) => widgets::weak(ui, texts::ng(Ng::Layout, OpKind::Label)),
        }
        ui.add_space(theme::SECTION);

        let env = Env { elevated: sh.elevated, busy: sh.op_running, wmi_ok: sh.wmi_ok(), vhd_only: guard::vhd_only() };
        let part = match self.sel {
            Sel::Part(off) => part_at(&snap, dn, off).cloned(),
            _ => None,
        };
        self.fetch_supported(sh, &snap, dn, part.as_ref(), &env);
        let sup_key = part.as_ref().map(|p| format!("{}#{}", p.object_path, p.size));
        let sup = match (&self.sup, &sup_key) {
            (Some((k, Sup::Got(Ok(s)))), Some(key)) if k == key => Some(*s),
            _ => None,
        };

        self.detail(ui, &snap, dn, part.as_ref());
        ui.add_space(theme::SECTION);

        // 操作ごとの理由
        let mut reasons: Vec<(OpKind, Vec<String>)> = Vec::new();
        for op in OpKind::ALL {
            let mut r: Vec<String> = guard::reasons(op, &snap, dn, self.sel, sup, &env).into_iter().map(|n| texts::ng(n, op).to_string()).collect();
            if r.is_empty() && matches!(op, OpKind::Shrink | OpKind::Extend) && sup.is_none() {
                r.push(match &self.sup {
                    Some((k, Sup::Got(Err(e)))) if Some(k) == sup_key.as_ref() => fail_text(e),
                    _ => "サイズの範囲を取得しています。".into(),
                });
            }
            reasons.push((op, r));
        }
        let mut open = None;
        ui.horizontal(|ui| {
            for (op, r) in &reasons {
                if ui.add_enabled(r.is_empty() && self.dialog.is_none(), egui::Button::new(texts::op_name(*op))).on_hover_text(op_help(*op)).on_disabled_hover_text(op_help(*op)).clicked() {
                    open = Some(*op);
                }
            }
        });
        // 理由: 文ごとにまとめ、当てはまるボタンの名前を前に付ける(重複なし)
        let mut groups: Vec<(String, Vec<OpKind>)> = Vec::new();
        for (op, r) in &reasons {
            for t in r {
                match groups.iter_mut().find(|g| &g.0 == t) {
                    Some(g) => g.1.push(*op),
                    None => groups.push((t.clone(), vec![*op])),
                }
            }
        }
        if !groups.is_empty() {
            ui.add_space(theme::GAP);
            ui.label("できない操作の理由:");
            for (t, ops) in &groups {
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(12.0);
                    let names: String = ops.iter().map(|o| format!("[{}]", texts::op_name(*o))).collect();
                    ui.label(RichText::new(names).strong());
                    ui.label(t);
                });
            }
        }
        if let Some(op) = open {
            self.dialog = self.open_input(op, &snap, dn, part.as_ref(), sup).map(Dialog::Input);
        }
        self.dialogs(sh, ui.ctx(), &snap, dn);
    }

    /// 縮小・拡張ができそうなパーティションを選んだら、GetSupportedSize を worker で呼ぶ
    fn fetch_supported(&mut self, sh: &Shared, snap: &Snapshot, dn: u32, part: Option<&Partition>, env: &Env) {
        let Some(p) = part else {
            self.sup = None;
            return;
        };
        let key = format!("{}#{}", p.object_path, p.size);
        if self.sup.as_ref().is_some_and(|s| s.0 == key) || sh.op_running {
            return;
        }
        let eligible = [OpKind::Shrink, OpKind::Extend].iter().any(|&op| guard::reasons(op, snap, dn, Sel::Part(p.offset), None, env).is_empty());
        if !eligible {
            self.sup = None;
            return;
        }
        let p = p.clone();
        self.sup = Some((key, Sup::Waiting(sh.worker.call(move |s| s.supported_size(&p)))));
    }

    fn detail(&self, ui: &mut Ui, snap: &Snapshot, dn: u32, part: Option<&Partition>) {
        let free = match self.sel {
            Sel::Free(off) => layout::disk_layout(snap, dn).ok().and_then(|l| l.segments.into_iter().find(|s| matches!(s, Segment::Free { .. }) && s.offset() == off)),
            _ => None,
        };
        let rows: Vec<(&str, String)> = if let Some(p) = part {
            let vol = snap.volume_of(p);
            ui.label(RichText::new(format!("選択: {}", p.kind_name().map(str::to_string).unwrap_or_else(|| letter_text(p.drive_letter)))).strong());
            vec![
                ("種類", type_name(p)),
                ("開始位置", format!("{} B", units::count(p.offset))),
                ("サイズ", mib_text(p.size)),
                ("ファイルシステム", vol.map(|v| v.file_system.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "なし".into())),
                ("文字", letter_text(p.drive_letter)),
                ("ラベル", vol.map(|v| v.label.clone()).filter(|s| !s.is_empty()).unwrap_or_else(|| "なし".into())),
                ("状態", flags(p)),
            ]
        } else if let Some(f) = free {
            ui.label(RichText::new("選択: 未割り当て領域").strong());
            vec![("開始位置", format!("{} B", units::count(f.offset()))), ("サイズ", mib_text(f.size()))]
        } else {
            widgets::weak(ui, "配置図のパーティションか未割り当て領域を選んでください。");
            return;
        };
        egui::Grid::new("b_detail").num_columns(4).spacing([16.0, 4.0]).show(ui, |ui| {
            for (i, (k, v)) in rows.iter().enumerate() {
                let w = match *k {
                    "文字" => "ドライブ文字",
                    "サイズ" => "GiB・MiB",
                    other => other,
                };
                widgets::term(ui, RichText::new(*k).color(theme::palette(ui).unknown), w);
                ui.monospace(v);
                if i % 2 == 1 {
                    ui.end_row();
                }
            }
        });
    }

    fn open_input(&self, op: OpKind, snap: &Snapshot, dn: u32, part: Option<&Partition>, sup: Option<SupportedSize>) -> Option<Input> {
        let letters = guard::free_letters(snap);
        let disk_id = snap.disk(dn)?.unique_id.clone();
        let mut inp = Input { op, label: String::new(), letter: letters.first().copied(), mib: 0, range: None, ntfs: true, disk_id };
        match op {
            OpKind::Label => inp.label = part.and_then(|p| snap.volume_of(p)).map(|v| v.label.clone()).unwrap_or_default(),
            OpKind::Letter => {}
            OpKind::Shrink | OpKind::Extend => {
                let (p, s) = (part?, sup?);
                let r = if op == OpKind::Shrink { sizing::shrink(p.size, s) } else { sizing::extend(p.size, s) };
                inp.range = Some(r);
                inp.mib = r.hi;
            }
            OpKind::Create => {
                let Sel::Free(off) = self.sel else { return None };
                let lay = layout::disk_layout(snap, dn).ok()?;
                let seg = lay.segments.iter().find(|s| matches!(s, Segment::Free { .. }) && s.offset() == off)?;
                let r = sizing::create(seg.offset(), seg.size(), snap.disk(dn)?.largest_free_extent).range;
                inp.range = Some(r);
                inp.mib = r.hi;
            }
        }
        Some(inp)
    }

    fn make_plan(&self, snap: &Snapshot, dn: u32, inp: &Input) -> Option<Plan> {
        let action = match inp.op {
            OpKind::Label => Action::Label(inp.label.clone()),
            OpKind::Letter => Action::Letter(inp.letter?),
            OpKind::Shrink => Action::Shrink(inp.mib * MIB),
            OpKind::Extend => Action::Extend(inp.mib * MIB),
            OpKind::Create => Action::Create { size: inp.mib * MIB, fs: if inp.ntfs { "NTFS" } else { "exFAT" }.into(), label: inp.label.clone(), letter: inp.letter? },
        };
        ops::plan(snap, dn, self.sel, action)
    }

    fn dialogs(&mut self, sh: &mut Shared, ctx: &egui::Context, snap: &Snapshot, dn: u32) {
        let Some(dialog) = self.dialog.take() else { return };
        self.dialog = match dialog {
            Dialog::Input(mut inp) => {
                let part = match self.sel {
                    Sel::Part(off) => part_at(snap, dn, off),
                    _ => None,
                };
                let cur_label = part.and_then(|p| snap.volume_of(p)).map(|v| v.label.clone()).unwrap_or_default();
                let cur_letter = part.and_then(|p| p.drive_letter);
                let letters = guard::free_letters(snap);
                let (mut next, mut cancel) = (false, false);
                let resp = egui::Modal::new(egui::Id::unique("b_input")).show(ctx, |ui| {
                    ui.set_width(520.0);
                    widgets::heading(ui, texts::op_name(inp.op));
                    ui.add_space(theme::GAP);
                    let valid = input_body(ui, &mut inp, &cur_label, cur_letter, &letters);
                    ui.add_space(theme::SECTION);
                    ui.horizontal(|ui| {
                        if ui.add_enabled(valid, egui::Button::new("次へ(プレビュー)")).clicked() || (valid && ui.input(|i| i.key_pressed(egui::Key::Enter))) {
                            next = true;
                        }
                        if ui.button("やめる").clicked() {
                            cancel = true;
                        }
                    });
                });
                if cancel || resp.should_close() {
                    None
                } else if next && snap.disk(dn).map(|d| d.unique_id.as_str()) != Some(inp.disk_id.as_str()) {
                    sh.refresh_requested = true;
                    Some(Dialog::Notice(texts::CHANGED.into()))
                } else if next {
                    match self.make_plan(snap, dn, &inp) {
                        Some(plan) => Some(Dialog::Confirm { input: inp, plan: Box::new(plan), backup: false, first: true }),
                        None => Some(Dialog::Input(inp)),
                    }
                } else {
                    Some(Dialog::Input(inp))
                }
            }
            Dialog::Confirm { input, plan, mut backup, first } => {
                let kind = plan.action.kind();
                let needs_backup = matches!(kind, OpKind::Shrink | OpKind::Extend | OpKind::Create);
                let (mut back, mut cancel, mut run) = (false, false, false);
                let resp = egui::Modal::new(egui::Id::unique("b_confirm")).show(ctx, |ui| {
                    ui.set_width(660.0);
                    ui.horizontal(|ui| {
                        widgets::heading(ui, "変更の確認");
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label("[ステップ 2 / 2]"));
                    });
                    ui.add_space(theme::GAP);
                    ui.label(format!("対象: ディスク {} / {} / ID 末尾 {}", plan.disk_number, plan.disk_name, plan.disk_id_tail));
                    ui.label(format!("操作: {}({})", texts::op_name(kind), plan.target));
                    match &plan.action {
                        Action::Label(new) => ui.label(format!("ラベル: {} -> {}", show_label(&plan.label_before), show_label(new))),
                        Action::Letter(new) => ui.label(format!("ドライブ文字: {} -> {new}:", letter_text(plan.before.letter))),
                        Action::Create { .. } => ui.label(format!("サイズ: 未割り当て領域 {} -> 新しいパーティション {}", mib_text(plan.before.span.1), mib_text(plan.size_after))),
                        _ => ui.label(format!("サイズ: {} -> {}", mib_text(plan.size_before), mib_text(plan.size_after))),
                    };
                    if needs_backup {
                        ui.add_space(theme::GAP);
                        ui.label("実行前:");
                        ui.push_id("b_before", |ui| bar(ui, &plan.snap_before, plan.disk_number, false));
                        ui.label("実行後(予測):");
                        ui.push_id("b_after", |ui| bar(ui, &plan.snap_after, plan.disk_number, true));
                    }
                    ui.add_space(theme::GAP);
                    ui.label(format!("実行する内容: {}", plan.api));
                    if needs_backup {
                        ui.add_space(theme::GAP);
                        ui.checkbox(&mut backup, texts::BACKUP);
                    }
                    ui.add_space(theme::SECTION);
                    ui.horizontal(|ui| {
                        if ui.button("戻る").clicked() {
                            back = true;
                        }
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            let exec = ui.add_enabled(!needs_backup || backup, egui::Button::new("実行"));
                            let stop = ui.button("やめる");
                            if first {
                                stop.request_focus();
                            }
                            if stop.clicked() {
                                cancel = true;
                            }
                            // マウスで押した時だけ(Enter・Space では実行しない。INV-8・画面設計書 §12)
                            if exec.clicked_by(egui::PointerButton::Primary) {
                                run = true;
                            }
                        });
                    });
                });
                if cancel || resp.should_close() {
                    None
                } else if back {
                    Some(Dialog::Input(input))
                } else if run {
                    let job = (*plan).clone();
                    let env = ExecEnv { elevated: sh.elevated, vhd_only: guard::vhd_only() };
                    let demo = sh.demo;
                    let path = store::ops_log_path();
                    let pending = sh.worker.call(move |s| {
                        ops::execute_logged(s, &job, &env, &mut |line: &str| {
                            if demo {
                                return true;
                            }
                            match store::append_line(&path, line) {
                                Ok(()) => true,
                                Err(e) => {
                                    store::warn("ops", &format!("ops.log write failed kind={:?}", e.kind()));
                                    false
                                }
                            }
                        })
                    });
                    sh.op_running = true;
                    Some(Dialog::Running(plan, pending))
                } else {
                    Some(Dialog::Confirm { input, plan, backup, first: false })
                }
            }
            Dialog::Running(plan, pending) => {
                // 閉じるボタン・Esc は無い(should_close を見ない)
                egui::Modal::new(egui::Id::unique("b_running")).show(ctx, |ui| {
                    ui.set_width(440.0);
                    ui.horizontal(|ui| {
                        ui.add(egui::Spinner::new());
                        ui.label(texts::RUNNING);
                    });
                });
                Some(Dialog::Running(plan, pending))
            }
            Dialog::Notice(text) => {
                let mut close = false;
                let resp = egui::Modal::new(egui::Id::unique("b_notice")).show(ctx, |ui| {
                    ui.set_width(560.0);
                    ui.label(RichText::new(&text).size(theme::HEADING).strong().color(theme::palette(ui).caution));
                    ui.add_space(theme::SECTION);
                    if ui.button("閉じる").clicked() {
                        close = true;
                    }
                });
                if close || resp.should_close() { None } else { Some(Dialog::Notice(text)) }
            }
            Dialog::Result(plan, o) => {
                let mut close = false;
                let resp = egui::Modal::new(egui::Id::unique("b_result")).show(ctx, |ui| {
                    ui.set_width(560.0);
                    result_body(ui, &plan, &o);
                    ui.add_space(theme::SECTION);
                    if ui.button("閉じる").clicked() {
                        close = true;
                    }
                });
                if close || resp.should_close() {
                    if matches!(plan.action, Action::Create { .. }) && o.status == Status::Done {
                        self.sel = Sel::Part(plan.offset);
                    }
                    self.sup = None;
                    None
                } else {
                    Some(Dialog::Result(plan, o))
                }
            }
        };
    }
}

fn show_label(s: &str) -> String {
    if s.is_empty() { "(なし)".into() } else { format!("「{s}」") }
}

/// 入力の窓の中身。「次へ」を押せるか
fn input_body(ui: &mut Ui, inp: &mut Input, cur_label: &str, cur_letter: Option<char>, letters: &[char]) -> bool {
    let warn = theme::palette(ui).warning;
    let size_row = |ui: &mut Ui, inp: &mut Input, title: &str| -> bool {
        let Some(r) = inp.range else { return false };
        let name = ui.label(title);
        ui.horizontal(|ui| {
            ui.add(egui::Slider::new(&mut inp.mib, r.lo..=r.hi).show_value(false).clamping(egui::SliderClamping::Never)).labelled_by(name.id);
            ui.add(egui::DragValue::new(&mut inp.mib).speed(1.0)).labelled_by(name.id);
            ui.label("MiB");
        });
        let ok = r.contains(inp.mib);
        if !ok {
            ui.colored_label(warn, r.message());
        }
        ok
    };
    let letter_combo = |ui: &mut Ui, letter: &mut Option<char>, name: egui::Id| {
        let combo = egui::ComboBox::from_id_salt("b_letter").selected_text(letter.map(|c| format!("{c}:")).unwrap_or_default()).show_ui(ui, |ui| {
            for &c in letters {
                ui.selectable_value(letter, Some(c), format!("{c}:"));
            }
        });
        combo.response.labelled_by(name);
    };
    match inp.op {
        OpKind::Label => {
            let name = ui.label(format!("ラベル({LABEL_MAX} 文字まで)"));
            ui.add(egui::TextEdit::singleline(&mut inp.label).char_limit(LABEL_MAX).desired_width(320.0)).labelled_by(name.id);
            inp.label != cur_label
        }
        OpKind::Letter => {
            ui.label(format!("今の文字: {}", letter_text(cur_letter)));
            ui.horizontal(|ui| {
                let name = ui.label("新しいドライブ文字");
                letter_combo(ui, &mut inp.letter, name.id);
            });
            inp.letter.is_some()
        }
        OpKind::Shrink => {
            let ok = size_row(ui, inp, "縮小後のサイズ(MiB)");
            widgets::weak(ui, texts::RECHECK_NOTE);
            ok
        }
        OpKind::Extend => size_row(ui, inp, "拡張後のサイズ(MiB)"),
        OpKind::Create => {
            let ok = size_row(ui, inp, "サイズ(MiB)");
            ui.add_space(theme::GAP);
            ui.horizontal(|ui| {
                ui.label("ファイルシステム");
                ui.radio_value(&mut inp.ntfs, true, "NTFS");
                ui.radio_value(&mut inp.ntfs, false, "exFAT");
            });
            ui.horizontal(|ui| {
                let name = ui.label(format!("ラベル({LABEL_MAX} 文字まで)"));
                ui.add(egui::TextEdit::singleline(&mut inp.label).char_limit(LABEL_MAX).desired_width(240.0)).labelled_by(name.id);
            });
            ui.horizontal(|ui| {
                let name = ui.label("ドライブ文字");
                letter_combo(ui, &mut inp.letter, name.id);
            });
            ui.add_space(theme::GAP);
            ui.label(RichText::new(texts::CREATE_NOTE).strong());
            ok && inp.letter.is_some()
        }
    }
}

/// 結果の窓の中身(画面設計書 §9 の表)
fn result_body(ui: &mut Ui, plan: &Plan, o: &Outcome) {
    let p = theme::palette(ui);
    let head = |ui: &mut Ui, t: &str, c| {
        ui.label(RichText::new(t).size(theme::HEADING).strong().color(c));
    };
    match &o.status {
        Status::Done if o.note.is_none() => head(ui, texts::DONE, p.ok),
        Status::Done => head(ui, texts::DONE_NOTE, p.caution),
        Status::Mismatch => head(ui, texts::MISMATCH, p.caution),
        Status::Changed => head(ui, texts::CHANGED, p.caution),
        Status::Failed { .. } | Status::Refused(_) => head(ui, texts::FAILED, p.warning),
    }
    ui.add_space(theme::GAP);
    if let Some(n) = &o.note {
        ui.label(n);
    }
    match &o.status {
        Status::Failed { code, text } => {
            ui.label(text);
            if let Some(c) = code {
                ui.label(format!("戻り値: {c}"));
            }
            match o.reverted {
                Some(true) => {
                    ui.label(texts::REVERTED);
                }
                Some(false) => {
                    ui.label(texts::NOT_REVERTED);
                }
                None => {}
            }
        }
        Status::Refused(n) => {
            ui.label(texts::ng(*n, plan.action.kind()));
        }
        _ => {}
    }
    if o.status != Status::Changed && !o.current.is_empty() {
        ui.add_space(theme::GAP);
        ui.label(format!("現在の状態: {}", o.current));
    }
}
