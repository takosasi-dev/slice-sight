//! 使い方の案内(最初・概要・パーティション・用語集)を PNG に描き、開き方の決まりを確かめる。窓は出さない(egui_kittest)。
mod common;

use common::*;
use egui_kittest::kittest::Queryable;
use slicesight_app::app::{State, Tab};
use slicesight_app::guide::{Guide, PAGES, page_count};

fn at(page: usize) -> State {
    let mut st = State::demo();
    st.guide = Some(Guide { page });
    st.tab = PAGES.get(page).map(|p| p.tab).unwrap_or(Tab::Overview);
    st
}

#[test]
fn guide_screens() {
    isolate();
    shoot("g-guide-first", BIG, || at(0));
    shoot("g-guide-overview", BIG, || at(1));
    shoot("g-guide-partition", BIG, || at(PAGES.len() - 1));
    shoot("g-guide-glossary", BIG, || at(page_count() - 1));
    // 一番小さい窓(960×600)に収まるか
    shoot("g-guide-min", [960.0, 600.0], || at(PAGES.len() - 1));
    shoot("g-guide-glossary-min", [960.0, 600.0], || at(page_count() - 1));
}

#[test]
fn guide_opens_moves_tabs_and_stays_shut_while_running() {
    isolate();
    // 開くと最初のページ・概要のタブ
    let mut st = State::demo();
    st.tab = Tab::Settings;
    st.sh.open_guide = true;
    let mut h = harness(st, false, BIG);
    h.run_steps(2);
    assert_eq!(h.state().guide.as_ref().map(|g| g.page), Some(0));
    assert_eq!(h.state().tab, Tab::Overview);
    // 「次へ」を2回で容量分析のページとタブ
    for _ in 0..2 {
        h.get_by_label("次へ").click();
        h.run_steps(5);
    }
    assert_eq!((h.state().guide.as_ref().map(|g| g.page), h.state().tab), (Some(2), Tab::Analysis));
    // 「閉じる」で消える
    h.get_by_label("閉じる").click();
    h.run_steps(2);
    assert!(h.state().guide.is_none());

    // 操作の実行中は開かない
    let mut st = State::demo();
    st.sh.op_running = true;
    st.sh.open_guide = true;
    let mut h = harness(st, false, BIG);
    h.run_steps(2);
    assert!(h.state().guide.is_none());
    // 実行中に頼まれた分は、終わった後にも開かない
    h.state_mut().sh.op_running = false;
    h.run_steps(2);
    assert!(h.state().guide.is_none());
}

#[test]
fn hints_follow_the_setting() {
    isolate();
    let mut st = State::demo();
    st.tab = Tab::Health;
    let mut h = harness(st, false, BIG);
    h.run_steps(2);
    h.get_by_label(slicesight_app::guide::hint(Tab::Health));
    h.state_mut().sh.settings.show_hints = false;
    h.run_steps(2);
    assert!(h.query_by_label(slicesight_app::guide::hint(Tab::Health)).is_none());
}
