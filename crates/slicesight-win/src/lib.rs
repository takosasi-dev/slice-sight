//! SliceSight の Windows API の層。unsafe はこの crate だけ。core の Storage を WMI で実装し、
//! 走査・容量・掃除・ごみ箱・タスク スケジューラー・昇格・シェルの呼び出しを持つ。
//! 通信するコードは入れない(INV-12)。設計の決定は docs/DECISIONS.md。

pub mod sys;
pub mod util;
pub mod wmi_storage;

// 概要・健康
pub mod volumes;
pub mod wmi_read;

// パーティション操作
pub mod wmi_ops;

// 容量分析
pub mod scan;

// 推移・掃除・設定
pub mod cleanup;
pub mod recycle;
pub mod schtasks;
