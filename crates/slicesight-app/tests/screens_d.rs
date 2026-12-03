//!  の画面(S3 推移・S5 掃除と D2 と結果・S7 設定・D4)を窓なしで PNG に描き、確認の窓のキーの動きを確かめる。
//! どれも State::demo(偽物)で、実物の記録・一時ファイル・ごみ箱・タスク スケジューラーには触らない。
mod common;

use common::*;
use eframe::egui;
use slicesight_app::app::{State, Tab};
use slicesight_app::cleanup_view::Preview;
use slicesight_core::cleanup_plan::Outcome;
use egui_kittest::Harness;
use slicesight_core::history::{HEADER, Period, line};
use slicesight_core::units::GIB;
use std::sync::{Mutex, MutexGuard};

/// wgpu の描画を同じプロセスの中で並べて走らせると落ちる(0xc0000005)ので、このファイルの試験は1つずつ
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

/// 合成の40日分(C: は1日 1 GiB ずつ減る、もう1つは今つながっていないボリューム)
fn synthetic(st: &State) -> String {
    let c = st.sh.spaces.iter().find(|s| s.letter == 'C').expect("C:").clone();
    let now = st.sh.now_unix;
    let mut s = format!("{HEADER}\n");
    for d in (0..40).rev() {
        for h in [0, 8, 16] {
            let t = now - d * 86_400 - h * 3600;
            let wobble = ((d * 7 + h) % 5) as f64 * 0.4;
            let free = ((120.0 - (39 - d) as f64 + wobble) * GIB as f64) as u64;
            s.push_str(&line(t, &c.guid_path, 'C', c.total, free));
            s.push_str(&line(t, "\\\\?\\Volume{0000-gone}\\", 'X', 64 * GIB, 20 * GIB + d as u64 * GIB / 10));
        }
    }
    s.push_str("broken,line\n");
    s
}

fn history() -> State {
    let mut st = State::demo();
    st.tab = Tab::History;
    st.history.demo_csv = Some(synthetic(&st));
    st
}

#[test]
fn d_history() {
    let _g = one_at_a_time();
    isolate();
    shoot("d-history", BIG, history);
    shoot("d-history-empty", BIG, || {
        let mut st = State::demo();
        st.tab = Tab::History;
        st
    });
    // マウスを置いた時の値(FR-22)
    let mut h = harness(history(), true, BIG);
    h.run_steps(3);
    h.hover_at(egui::pos2(700.0, 172.0));
    h.run_steps(8);
    save(&mut h, "d-history-hover-dark");
}

fn cleanup() -> State {
    let mut st = State::demo();
    st.tab = Tab::Cleanup;
    st.sh.settings.clean_selected.user_temp = true;
    st.sh.settings.clean_selected.recycle_bin = true;
    st.cleanup.preview = Some(Preview::demo(st.sh.now_unix, 7));
    st
}

#[test]
fn d_cleanup() {
    let _g = one_at_a_time();
    isolate();
    shoot("d-cleanup", BIG, cleanup);
    shoot("d-cleanup-d2", BIG, || {
        let mut st = cleanup();
        st.cleanup.confirm = true;
        st
    });
    shoot("d-cleanup-stale-link", BIG, || {
        let mut st = cleanup();
        st.cleanup.stale = true;
        st.cleanup.preview.as_mut().unwrap().dumps.summary.root_link = true;
        st
    });
    shoot("d-cleanup-deleting", BIG, || {
        let mut st = cleanup();
        st.cleanup.deleting_count = Some(4_321);
        st
    });
    shoot("d-cleanup-result", BIG, || {
        let mut st = cleanup();
        st.cleanup.result = Some(Outcome { deleted: 12_018, bytes: 4 * GIB - GIB / 10, in_use: 400, denied: 15, other: 3, links: 3 });
        st
    });
}

/// D2: 初期のフォーカスは「やめる」で、Enter では消さない
#[test]
fn d2_enter_does_not_delete() {
    let _g = one_at_a_time();
    isolate();
    let mut st = cleanup();
    st.cleanup.confirm = true;
    let mut h = harness(st, true, BIG);
    h.run_steps(3);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(!h.state().cleanup.confirm, "Enter は「やめる」を押す");
    assert!(h.state().cleanup.result.is_none(), "消していない");
}

/// マウスで押す(押す・離すを送る)
fn click(h: &mut Harness<'static, State>, label: &str) {
    use egui_kittest::kittest::Queryable;
    let c = h.get_by_label(label).rect().center();
    h.hover_at(c);
    h.run_steps(1);
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton { pos: c, button: egui::PointerButton::Primary, pressed, modifiers: Default::default() });
        h.run_steps(1);
    }
    h.run_steps(2);
}

/// D2: Tab で「消す」へ移して Enter でも消さない。マウスで押せば消す(demo では偽の結果だけ)
#[test]
fn d2_tab_enter_does_not_delete_but_mouse_does() {
    let _g = one_at_a_time();
    isolate();
    let mut st = cleanup();
    st.cleanup.confirm = true;
    let mut h = harness(st, true, BIG);
    h.run_steps(3);
    h.key_press(egui::Key::Tab);
    h.run_steps(2);
    h.key_press(egui::Key::Enter);
    h.run_steps(3);
    assert!(h.state().cleanup.result.is_none(), "Enter では消さない");
    if h.state().cleanup.confirm {
        click(&mut h, "消す");
        assert!(h.state().cleanup.result.is_some(), "マウスで押せば消す");
    }
    let o = {
        let mut st = cleanup();
        st.cleanup.confirm = true;
        let mut h = harness(st, true, BIG);
        h.run_steps(3);
        click(&mut h, "消す");
        h.state().cleanup.result.clone()
    };
    assert_eq!(o.map(|o| o.deleted), Some(12_034 + 402));
}

/// D3: ボリュームごとの記録の削除(S3)
#[test]
fn d3_delete_volume_records() {
    let _g = one_at_a_time();
    isolate();
    let mut h = harness(history(), true, BIG);
    h.run_steps(3);
    click(&mut h, "この記録を消す");
    click(&mut h, "消す");
    let csv = h.state().history.demo_csv.clone().unwrap();
    let hist = slicesight_core::history::parse(&csv);
    assert!(hist.rows.iter().all(|r| r.letter != 'C'), "C: の記録が消えた");
    assert!(!hist.rows.is_empty(), "他のボリュームは残る");
}

/// 記録が1行だけの時は点を1つ出す(30日と全期間)
#[test]
fn d_history_one_row() {
    let _g = one_at_a_time();
    isolate();
    for (name, period) in [("d-history-one-30d", Period::D30), ("d-history-one-all", Period::All)] {
        let mut st = State::demo();
        st.tab = Tab::History;
        let c = st.sh.spaces.iter().find(|s| s.letter == 'C').unwrap().clone();
        st.history.demo_csv = Some(format!("{HEADER}\n{}", line(st.sh.now_unix - 3600, &c.guid_path, 'C', c.total, c.free)));
        st.history.period = period;
        let mut h = harness(st, true, BIG);
        save(&mut h, &format!("{name}-dark"));
    }
}

fn settings() -> State {
    let mut st = State::demo();
    st.tab = Tab::Settings;
    st.settings.demo_csv = Some(synthetic(&st));
    st
}

#[test]
fn d_settings() {
    let _g = one_at_a_time();
    isolate();
    shoot("d-settings", BIG, settings);
    shoot("d-about", BIG, || {
        let mut st = settings();
        st.settings.about = true;
        st
    });
}
