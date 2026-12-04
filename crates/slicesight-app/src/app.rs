//! 窓の共通の枠(権限・管理者として再起動・更新・タブ・バナー・状態行)と、全部のタブが共有する状態(Shared)。
//! タブの中身は各モジュールの Page。Page は ui(見えている時)と tick(毎フレーム)を持つ。
//! ストレージ情報の取得(更新)は WMI のスレッド(worker)に頼み、画面は止めない(画面設計書 §3)。

use crate::{theme, widgets};
use crate::worker::{Pending, Worker};
use crate::{analysis, cleanup_view, guide, health, history_view, overview, partition, settings_view, store};
use eframe::egui;
use egui::{RichText, Ui};
use slicesight_core::fake::FakeStorage;
use slicesight_core::model::{Snapshot, VolumeSpace};
use slicesight_core::settings::Settings;
use slicesight_core::storage::StorageError;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tab {
    Overview,
    Analysis,
    History,
    Health,
    Cleanup,
    Partition,
    Settings,
}

impl Tab {
    pub const ALL: [Tab; 7] = [Tab::Overview, Tab::Analysis, Tab::History, Tab::Health, Tab::Cleanup, Tab::Partition, Tab::Settings];
    pub fn label(self) -> &'static str {
        match self {
            Tab::Overview => "概要",
            Tab::Analysis => "容量分析",
            Tab::History => "推移",
            Tab::Health => "健康",
            Tab::Cleanup => "掃除",
            Tab::Partition => "パーティション",
            Tab::Settings => "設定",
        }
    }
}

/// 走査の状態(状態行)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScanStatus {
    #[default]
    None,
    Running,
    Done,
    Partial,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum BannerKind {
    Info,
    Warn,
}

/// 共通の枠のバナー(画面設計書 §3)。key が同じ物は1つだけ
#[derive(Clone, Debug)]
pub struct Banner {
    pub key: &'static str,
    pub kind: BannerKind,
    pub text: String,
    /// 「確認した」で閉じられる
    pub closable: bool,
}

/// 全部のタブが共有する状態
pub struct Shared {
    pub settings: Settings,
    /// 設定を変えたら true にする(殻が保存する)
    pub settings_dirty: bool,
    pub elevated: bool,
    /// 動かしているアカウント名(画面だけ。E-31)
    pub user_name: String,
    pub worker: Worker,
    /// 最後に取れたストレージ情報。None はまだ取れていない
    pub snapshot: Option<Snapshot>,
    /// 最後の取得の誤り(E-7。Some の間は「接続できません」)
    pub storage_error: Option<StorageError>,
    /// GetDiskFreeSpaceExW の容量(WMI が無くても出す)
    pub spaces: Vec<VolumeSpace>,
    /// 最後に取り直した時刻(UNIX 秒)
    pub refreshed_at: Option<i64>,
    /// true にすると、殻が次のフレームで全部を取り直す(FR-5)
    pub refresh_requested: bool,
    pub scan_status: ScanStatus,
    /// 変更系の操作を実行中(FR-45。パーティションの画面が立てる)
    pub op_running: bool,
    pub banners: Vec<Banner>,
    /// 状態行に一時的に出す文(文, 消す時刻 = ctx の時刻)
    pub toast: Option<(String, f64)>,
    /// 別のタブへ移る(概要→パーティション。FR-36)
    pub goto: Option<Tab>,
    /// 概要で選んだ物をパーティションの画面へ渡す(ディスク番号, パーティションの開始位置)
    pub open_partition: Option<(u32, Option<u64>)>,
    /// 試験と見本: true の時は外へ何も書かず、窓・エクスプローラーを開かない
    pub demo: bool,
    /// 起動の時刻(UNIX 秒)。試験では固定する
    pub now_unix: i64,
    /// true にすると、次のフレームで使い方の案内を開く(上の『使い方』・設定・初回の起動)
    pub open_guide: bool,
}

impl Shared {
    pub fn toast(&mut self, ctx: &egui::Context, text: impl Into<String>) {
        self.toast = Some((text.into(), ctx.input(|i| i.time) + 5.0));
    }

    pub fn push_banner(&mut self, b: Banner) {
        self.banners.retain(|x| x.key != b.key);
        self.banners.push(b);
    }

    pub fn remove_banner(&mut self, key: &str) {
        self.banners.retain(|x| x.key != key);
    }

    pub fn wmi_ok(&self) -> bool {
        self.storage_error.is_none() && self.snapshot.is_some()
    }
}

/// 窓の中身全部
pub struct State {
    pub sh: Shared,
    pub tab: Tab,
    pub overview: overview::Page,
    pub analysis: analysis::Page,
    pub history: history_view::Page,
    pub health: health::Page,
    pub cleanup: cleanup_view::Page,
    pub partition: partition::Page,
    pub settings: settings_view::Page,
    loading: Option<Pending<Result<Snapshot, StorageError>>>,
    /// 取得を始めた時刻(ctx の時刻。10 秒の上限に使う)
    loading_since: Option<f64>,
    /// 管理者として再起動の確認(走査中・操作中。D3)
    confirm_restart: bool,
    /// 閉じる確認(操作中。D3)
    pub confirm_close: bool,
    /// 閉じてよい(殻が窓を閉じる)
    pub close_now: bool,
    /// 日本語フォントが無い(E-26)
    pub font_missing: bool,
    /// 使い方の案内(開いている間だけ Some)
    pub guide: Option<guide::Guide>,
}

impl State {
    pub fn new(sh: Shared) -> State {
        State {
            sh,
            tab: Tab::Overview,
            overview: Default::default(),
            analysis: Default::default(),
            history: Default::default(),
            health: Default::default(),
            cleanup: Default::default(),
            partition: Default::default(),
            settings: Default::default(),
            loading: None,
            loading_since: None,
            confirm_restart: false,
            confirm_close: false,
            close_now: false,
            font_missing: false,
            guide: None,
        }
    }

    /// 偽のストレージで作る(試験・画面の見本)。容量は偽の Snapshot のボリュームから作る
    pub fn demo() -> State {
        let fake = FakeStorage::demo();
        let snap = fake.snap.clone();
        let spaces = snap
            .volumes
            .iter()
            .filter_map(|v| {
                Some(VolumeSpace {
                    letter: v.drive_letter?,
                    guid_path: v.path.clone(),
                    label: v.label.clone(),
                    file_system: v.file_system.clone(),
                    drive_type: if v.drive_letter == Some('L') { 2 } else { 3 },
                    total: v.size,
                    free: v.size_remaining,
                    locked: false,
                })
            })
            .collect();
        let sh = Shared {
            settings: Settings::default(),
            settings_dirty: false,
            elevated: false,
            user_name: "user".into(),
            worker: Worker::start(move || Box::new(fake), || {}),
            snapshot: Some(snap),
            storage_error: None,
            spaces,
            refreshed_at: Some(1_796_186_702),
            refresh_requested: false,
            scan_status: ScanStatus::None,
            op_running: false,
            banners: Vec::new(),
            toast: None,
            goto: None,
            open_partition: None,
            demo: true,
            now_unix: 1_796_186_702,
            open_guide: false,
        };
        State::new(sh)
    }

    /// 全部を取り直す(FR-5)。容量はすぐ、WMI は worker で
    pub fn start_refresh(&mut self) {
        if self.loading.is_some() {
            return;
        }
        if !self.sh.demo {
            self.sh.spaces = slicesight_win::volumes::read_all();
        }
        self.loading = Some(self.sh.worker.call(|s| s.snapshot()));
    }

    pub fn is_loading(&self) -> bool {
        self.loading.is_some()
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if self.sh.refresh_requested {
            self.sh.refresh_requested = false;
            self.start_refresh();
        }
        if let Some(p) = self.loading.as_mut() {
            if let Some(r) = p.take() {
                self.loading = None;
                self.sh.refreshed_at = Some(if self.sh.demo { self.sh.now_unix } else { store::now_unix() });
                match r {
                    Ok(s) => {
                        self.sh.snapshot = Some(s);
                        self.sh.storage_error = None;
                        self.sh.remove_banner("wmi");
                    }
                    Err(e) => {
                        if !self.sh.demo {
                            store::warn("storage", &format!("snapshot error={e:?}"));
                        }
                        self.sh.storage_error = Some(e);
                        self.sh.push_banner(Banner {
                            key: "wmi",
                            kind: BannerKind::Warn,
                            text: "Windows のストレージ情報に接続できません。容量だけを表示しています。".into(),
                            closable: false,
                        });
                    }
                }
            } else if p.lost() {
                self.loading = None;
            } else {
                // E-7: 10 秒で応答しなければ「接続できません」にする(取得は続け、後から届いた結果で戻す)
                let now = ctx.input(|i| i.time);
                let since = *self.loading_since.get_or_insert(now);
                if now - since > 10.0 && self.sh.storage_error.is_none() {
                    self.sh.storage_error = Some(StorageError::Timeout);
                    self.sh.push_banner(Banner {
                        key: "wmi",
                        kind: BannerKind::Warn,
                        text: "Windows のストレージ情報に接続できません。容量だけを表示しています。".into(),
                        closable: false,
                    });
                }
                ctx.request_repaint_after(std::time::Duration::from_millis(100));
            }
        }
        if self.loading.is_none() {
            self.loading_since = None;
        }
        if let Some((_, until)) = &self.sh.toast
            && ctx.input(|i| i.time) > *until
        {
            self.sh.toast = None;
        }
    }

    /// 1フレーム分(殻と試験の両方から呼ぶ)
    pub fn ui(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        self.poll(&ctx);
        self.keys(&ctx);
        self.overview.tick(&mut self.sh, &ctx);
        self.analysis.tick(&mut self.sh, &ctx);
        self.history.tick(&mut self.sh, &ctx);
        self.health.tick(&mut self.sh, &ctx);
        self.cleanup.tick(&mut self.sh, &ctx);
        self.partition.tick(&mut self.sh, &ctx);
        self.settings.tick(&mut self.sh, &ctx);
        // 案内は操作の実行中には出さない(実行中の窓の邪魔をしない)
        // 実行中に頼まれた分は捨てる(終わった瞬間に開いて、結果の窓から概要へ飛ばないように)
        let want = std::mem::take(&mut self.sh.open_guide);
        if self.sh.op_running {
            self.guide = None;
        } else if want {
            self.guide = Some(guide::Guide::default());
            self.tab = Tab::Overview;
        }
        if let Some(t) = self.sh.goto.take() {
            self.tab = t;
            if t == Tab::Overview {
                self.sh.refresh_requested = true;
            }
        }

        egui::Panel::top("top").show(ui, |ui| self.top(ui));
        egui::Panel::bottom("status").show(ui, |ui| self.status(ui));
        egui::CentralPanel::default_margins().show(ui, |ui| {
            if self.sh.settings.show_hints {
                widgets::hint(ui, guide::hint(self.tab));
                ui.add_space(theme::GAP);
            }
            egui::ScrollArea::both().auto_shrink([false, false]).show(ui, |ui| {
                ui.set_min_size(egui::vec2(940.0, 0.0));
                match self.tab {
                    Tab::Overview => self.overview.ui(&mut self.sh, ui),
                    Tab::Analysis => self.analysis.ui(&mut self.sh, ui),
                    Tab::History => self.history.ui(&mut self.sh, ui),
                    Tab::Health => self.health.ui(&mut self.sh, ui),
                    Tab::Cleanup => self.cleanup.ui(&mut self.sh, ui),
                    Tab::Partition => self.partition.ui(&mut self.sh, ui),
                    Tab::Settings => self.settings.ui(&mut self.sh, ui),
                }
            });
        });
        self.dialogs(&ctx);
        if let Some(g) = self.guide.as_mut() {
            let (open, moved) = g.show(&ctx);
            // ページに合わせてタブを移す(タブの帯と同じく、操作の実行中は移らない)
            if moved && !self.sh.op_running && let Some(t) = g.tab() {
                self.tab = t;
            }
            if !open {
                self.guide = None;
            }
        }
    }

    fn keys(&mut self, ctx: &egui::Context) {
        if self.sh.op_running {
            return;
        }
        let (f5, num) = ctx.input(|i| {
            let n = (0..7).find(|k| {
                let key = [egui::Key::Num1, egui::Key::Num2, egui::Key::Num3, egui::Key::Num4, egui::Key::Num5, egui::Key::Num6, egui::Key::Num7][*k];
                i.modifiers.ctrl && i.key_pressed(key)
            });
            (i.key_pressed(egui::Key::F5), n)
        });
        if f5 {
            self.start_refresh();
        }
        if let Some(n) = num {
            self.tab = Tab::ALL[n];
        }
    }

    fn top(&mut self, ui: &mut Ui) {
        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new(if self.sh.elevated { "権限: 管理者" } else { "権限: 一般" }).strong());
            if !self.sh.elevated && ui.add_enabled(!self.sh.demo || true, egui::Button::new("管理者として再起動")).clicked() {
                if self.sh.scan_status == ScanStatus::Running || self.sh.op_running {
                    self.confirm_restart = true;
                } else {
                    self.restart_elevated(ui.ctx());
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let busy = self.loading.is_some();
                if ui.add_enabled(!busy && !self.sh.op_running, egui::Button::new("更新")).on_hover_text("F5").clicked() {
                    self.start_refresh();
                }
                if ui.add_enabled(!self.sh.op_running, egui::Button::new("使い方")).on_hover_text("画面の見方と用語集").clicked() {
                    self.sh.open_guide = true;
                }
                if busy {
                    ui.label("取得中");
                }
            });
        });
        ui.add_space(2.0);
        ui.horizontal(|ui| {
            for t in Tab::ALL {
                let enabled = !self.sh.op_running || t == self.tab;
                if ui.add_enabled(enabled, egui::Button::selectable(self.tab == t, t.label())).clicked() {
                    self.tab = t;
                    if t == Tab::Overview {
                        self.start_refresh();
                    }
                }
            }
        });
        let p = theme::palette(ui);
        let mut close = None;
        let mut banners: Vec<Banner> = self.sh.banners.clone();
        if self.font_missing {
            banners.insert(0, Banner { key: "font", kind: BannerKind::Warn, text: "Japanese font not found. Install Yu Gothic UI or Meiryo.".into(), closable: false });
        }
        for b in &banners {
            egui::Frame::new().fill(if b.kind == BannerKind::Warn { p.band_warn } else { p.band_info }).inner_margin(6.0).show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal_wrapped(|ui| {
                    ui.label(&b.text);
                    if b.closable && ui.button("確認した").clicked() {
                        close = Some(b.key);
                    }
                });
            });
        }
        if let Some(k) = close {
            self.sh.remove_banner(k);
        }
        ui.add_space(4.0);
    }

    fn status(&mut self, ui: &mut Ui) {
        ui.horizontal(|ui| {
            let t = self.sh.refreshed_at.map(|t| slicesight_core::units::jst_second(t)[11..].to_string()).unwrap_or_else(|| "-".into());
            ui.label(format!("最終更新 {t}"));
            ui.separator();
            ui.label(format!("ストレージ情報: {}", if self.sh.storage_error.is_some() { "接続できません" } else { "接続中" }));
            ui.separator();
            ui.label(format!(
                "走査: {}",
                match self.sh.scan_status {
                    ScanStatus::None => "なし",
                    ScanStatus::Running => "走査中",
                    ScanStatus::Done => "完了",
                    ScanStatus::Partial => "途中まで",
                }
            ));
            ui.separator();
            ui.label(format!("操作: {}", if self.sh.op_running { "実行中" } else { "なし" }));
            if let Some((t, _)) = &self.sh.toast {
                ui.separator();
                ui.label(t);
            }
        });
    }

    fn restart_elevated(&mut self, ctx: &egui::Context) {
        if self.sh.demo {
            return;
        }
        match slicesight_win::sys::restart_elevated() {
            slicesight_win::sys::Restart::Started => {
                store::info("elevate", "result=started");
                self.close_now = true;
            }
            slicesight_win::sys::Restart::Cancelled => self.sh.toast(ctx, "管理者での再起動を取りやめました"),
            slicesight_win::sys::Restart::Failed(c) => self.sh.toast(ctx, format!("管理者として再起動できませんでした(番号 {c})")),
        }
    }

    fn dialogs(&mut self, ctx: &egui::Context) {
        if self.confirm_restart {
            let mut open = true;
            egui::Modal::new(egui::Id::unique("confirm_restart")).show(ctx, |ui| {
                ui.label("走査中(または操作中)です。再起動すると、途中の結果は失われます。");
                ui.horizontal(|ui| {
                    let cancel = ui.button("やめる");
                    if ui.input(|i| i.key_pressed(egui::Key::Escape)) || cancel.clicked() {
                        open = false;
                    }
                    cancel.request_focus();
                    if ui.button("再起動する").clicked() {
                        open = false;
                        self.restart_elevated(ctx);
                    }
                });
            });
            self.confirm_restart = open;
        }
        if self.confirm_close {
            let mut open = true;
            egui::Modal::new(egui::Id::unique("confirm_close")).show(ctx, |ui| {
                ui.label("ディスクの操作を実行中です。今閉じると、操作が途中で止まり、ディスクの状態が分からなくなるおそれがあります。");
                ui.horizontal(|ui| {
                    let wait = ui.button("待つ");
                    wait.request_focus();
                    if wait.clicked() {
                        open = false;
                    }
                    if ui.button("それでも閉じる").clicked() {
                        open = false;
                        self.close_now = true;
                    }
                });
            });
            self.confirm_close = open;
        }
    }

    /// 閉じる時(履歴の終了時の記録など)
    pub fn on_exit(&mut self) {
        self.history.on_exit(&mut self.sh);
    }
}
