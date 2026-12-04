//!  の画面(S1 概要・S4 健康)を PNG に描く。窓は出さない(egui_kittest)。
//! 見本の State::demo() と、WMI に接続できない状態(容量だけ)の概要。
mod common;

use common::*;
use slicesight_app::app::{Banner, BannerKind, State, Tab};
use slicesight_core::model::Unavailable;
use slicesight_core::storage::StorageError;

#[test]
fn a_screens() {
    isolate();
    shoot("a-overview", [BIG[0], 880.0], || {
        let mut st = State::demo();
        st.tab = Tab::Overview;
        st
    });
    // 4台が収まる高さ
    shoot("a-health", [BIG[0], 1080.0], || {
        let mut st = State::demo();
        st.tab = Tab::Health;
        // 良好(権限で拒否)・注意(見本は 83 %)・不明・警告の4つを並べる
        let snap = st.sh.snapshot.as_mut().unwrap();
        snap.physical[0].reliability = Err(Unavailable::Permission);
        snap.physical[2].health_status = 5;
        let mut hot = snap.physical[1].clone();
        hot.device_id = "3".into();
        if let Ok(r) = hot.reliability.as_mut() {
            r.temperature = Some(71);
            r.read_errors_uncorrected = Some(2);
        }
        snap.physical.push(hot);
        st
    });
    shoot("a-overview-nowmi", BIG, || {
        let mut st = State::demo();
        st.tab = Tab::Overview;
        st.sh.snapshot = None;
        st.sh.storage_error = Some(StorageError::Connect("試験".into()));
        st.sh.push_banner(Banner { key: "wmi", kind: BannerKind::Warn, text: "Windows のストレージ情報に接続できません。容量だけを表示しています。".into(), closable: false });
        if let Some(s) = st.sh.spaces.iter_mut().find(|s| s.letter == 'S') {
            s.locked = true;
        }
        st
    });
}
