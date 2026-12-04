//! SliceSight の規則。Windows・画面に依存しない純粋なモジュールで、単体テストの対象(仕様書 §2)。
//! Windows API を呼ぶ部分は storage::Storage の裏(win が実装、fake が試験用)。
//! 設計の決定は docs/DECISIONS.md。
#![forbid(unsafe_code)]

pub mod fake;
pub mod glossary;
pub mod model;
pub mod settings;
pub mod storage;
pub mod units;

// 概要・健康
pub mod health_rules;
pub mod layout;

// パーティション操作
pub mod guard;
pub mod ops;
pub mod sizing;
pub mod texts;

// 容量分析
pub mod tree;
pub mod treemap;

// 推移・掃除
pub mod cleanup_plan;
pub mod history;
