//! SliceSight の画面(eframe / egui)と保存。Windows API は slicesight-win を通して呼び、unsafe は書かない。
//! app.rs が共通の枠と共有の状態、各タブは Page(タブごとのモジュール)。shell.rs が起動の手順。
//! 設計の決定は docs/DECISIONS.md。
#![forbid(unsafe_code)]

pub mod app;
pub mod fonts;
pub mod guide;
pub mod record;
pub mod shell;
pub mod store;
pub mod theme;
pub mod ttc;
pub mod widgets;
pub mod worker;

// 概要・健康
pub mod health;
pub mod overview;
// パーティション操作
pub mod partition;
// 容量分析
pub mod analysis;
// 推移・掃除・設定
pub mod cleanup_view;
pub mod history_view;
pub mod settings_view;
