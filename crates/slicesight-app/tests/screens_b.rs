//! S6 パーティションの画面・入力の窓・D1・結果の窓を、偽のストレージ(State::demo)で PNG に描いて確かめる。
//! ラベル変更は、ボタンを押して入力 → D1 → 実行 → 結果まで通し、偽物の状態が変わることも確かめる。
//! demo なので ops.log は書かない。
mod common;

use common::*;
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use slicesight_app::app::{State, Tab};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

/// 画面の試験は1つずつ(GPU と worker の待ちが重ならないように)
fn one_at_a_time() -> MutexGuard<'static, ()> {
    static LOCK: Mutex<()> = Mutex::new(());
    LOCK.lock().unwrap_or_else(|e| e.into_inner())
}

const GIB: u64 = 1024 * 1024 * 1024;
const MIB: u64 = 1024 * 1024;
const S_OFF: u64 = GIB + MIB;
const C_OFF: u64 = 122_683_392;
const FREE3: u64 = 2 * GIB + MIB;

fn s6(elevated: bool, disk: u32, off: u64) -> State {
    let mut st = State::demo();
    st.tab = Tab::Partition;
    st.sh.elevated = elevated;
    st.sh.open_partition = Some((disk, Some(off)));
    st
}

fn c_boot() -> State {
    let mut st = s6(true, 0, C_OFF);
    if let Some(s) = st.sh.snapshot.as_mut() {
        // 見本の C: は IsBoot が偽なので、ここで立てる
        s.partitions[2].is_boot = true;
    }
    st
}

/// worker の返事(GetSupportedSize・実行)を待つ
fn settle(h: &mut Harness<'_, State>) {
    for _ in 0..8 {
        h.run_steps(2);
        std::thread::sleep(Duration::from_millis(15));
    }
}

fn click(h: &mut Harness<'_, State>, label: &str) {
    h.get_by_label(label).click();
    settle(h);
}

fn wait_done(h: &mut Harness<'_, State>) {
    for _ in 0..40 {
        settle(h);
        if !h.state().sh.op_running {
            break;
        }
    }
    settle(h);
}

fn mode(dark: bool) -> &'static str {
    if dark { "dark" } else { "light" }
}

#[test]
fn s6_screens() {
    let _g = one_at_a_time();
    isolate();
    for (name, make) in [
        ("b-s6-vhdx", (|| s6(true, 3, S_OFF)) as fn() -> State),
        ("b-s6-free", || s6(true, 3, FREE3)),
        ("b-s6-c-boot", c_boot),
        ("b-s6-not-admin", || s6(false, 3, S_OFF)),
    ] {
        for dark in [true, false] {
            let mut h = harness(make(), dark, BIG);
            settle(&mut h);
            save(&mut h, &format!("{name}-{}", mode(dark)));
        }
    }
}

#[test]
fn reasons_are_shown_as_text() {
    let _g = one_at_a_time();
    isolate();
    let mut h = harness(c_boot(), true, BIG);
    settle(&mut h);
    h.get_by_label("Windows が起動に使っているパーティションです。SliceSight では変更できません。");
    h.get_by_label("開発用の制限により、仮想ディスク(VHDX)以外には、変更できません。");
    h.get_by_label("未割り当て領域を選んでください。");
    let mut h = harness(s6(false, 3, S_OFF), true, BIG);
    settle(&mut h);
    h.get_by_label("管理者として動かしていないため、変更できません。上の『管理者として再起動』を押してください。");
}

#[test]
fn shrink_and_create_windows() {
    let _g = one_at_a_time();
    isolate();
    for dark in [true, false] {
        let mut h = harness(s6(true, 3, S_OFF), dark, BIG);
        settle(&mut h);
        click(&mut h, "縮小");
        save(&mut h, &format!("b-input-shrink-{}", mode(dark)));
        click(&mut h, "次へ(プレビュー)");
        save(&mut h, &format!("b-d1-shrink-{}", mode(dark)));

        let mut h = harness(s6(true, 3, FREE3), dark, BIG);
        settle(&mut h);
        click(&mut h, "新規作成");
        save(&mut h, &format!("b-input-create-{}", mode(dark)));
        click(&mut h, "次へ(プレビュー)");
        save(&mut h, &format!("b-d1-create-{}", mode(dark)));
    }
}

/// 偽物での一連の流れ: ラベル変更 → D1 → 実行 → 結果
#[test]
fn label_change_flow_on_fake() {
    let _g = one_at_a_time();
    isolate();
    for dark in [true, false] {
        let mut h = harness(s6(true, 3, S_OFF), dark, BIG);
        settle(&mut h);
        click(&mut h, "ラベル変更");
        let edit = h.get_by_role(eframe::egui::accesskit::Role::TextInput);
        edit.focus();
        edit.type_text("X");
        settle(&mut h);
        save(&mut h, &format!("b-input-label-{}", mode(dark)));
        click(&mut h, "次へ(プレビュー)");
        save(&mut h, &format!("b-d1-label-{}", mode(dark)));
        click(&mut h, "実行");
        wait_done(&mut h);
        save(&mut h, &format!("b-result-label-{}", mode(dark)));
        h.get_by_label("完了しました。");
        let label = h.state().sh.snapshot.as_ref().and_then(|s| s.volumes.iter().find(|v| v.drive_letter == Some('S')).map(|v| v.label.clone())).unwrap();
        assert!(label.len() == 6 && label.contains('X') && label.contains("Test2"), "{label}");
        click(&mut h, "閉じる");
        assert!(!h.state().sh.op_running);
    }
}

/// 確認の後に状態が変わっていたら、呼ばずに「状態が変わりました」(INV-4・E-19)
#[test]
fn letter_change_after_state_changed() {
    let _g = one_at_a_time();
    isolate();
    for dark in [true, false] {
        let mut h = harness(s6(true, 3, S_OFF), dark, BIG);
        settle(&mut h);
        click(&mut h, "ドライブ文字変更");
        save(&mut h, &format!("b-input-letter-{}", mode(dark)));
        // 画面が持っている状態を、偽物の本当の状態からずらす(見せた後にディスクが変わった場面)
        h.state_mut().sh.snapshot.as_mut().unwrap().partitions.iter_mut().find(|p| p.drive_letter == Some('S')).unwrap().size -= MIB;
        settle(&mut h);
        click(&mut h, "次へ(プレビュー)");
        save(&mut h, &format!("b-d1-letter-{}", mode(dark)));
        click(&mut h, "実行");
        wait_done(&mut h);
        save(&mut h, &format!("b-result-changed-{}", mode(dark)));
        h.get_by_label("状態が変わりました。取り直しました。もう一度、操作を選び直してください");
        // 呼んでいないので、文字は S: のまま
        let s = h.state().sh.snapshot.as_ref().unwrap();
        assert!(s.partitions.iter().any(|p| p.drive_letter == Some('S') && p.size == GIB));
    }
}

fn s_label(h: &Harness<'_, State>) -> Option<String> {
    h.state().sh.snapshot.as_ref().and_then(|s| s.volumes.iter().find(|v| v.drive_letter == Some('S')).map(|v| v.label.clone()))
}

/// D1 の「実行」は、キーボード(Enter・Space)では押せない。マウスで押した時だけ
#[test]
fn d1_execute_ignores_keyboard() {
    let _g = one_at_a_time();
    isolate();
    let mut h = harness(s6(true, 3, S_OFF), true, BIG);
    settle(&mut h);
    click(&mut h, "ラベル変更");
    let edit = h.get_by_role(eframe::egui::accesskit::Role::TextInput);
    edit.focus();
    edit.type_text("K");
    settle(&mut h);
    click(&mut h, "次へ(プレビュー)");
    for key in [eframe::egui::Key::Enter, eframe::egui::Key::Space] {
        h.get_by_label("実行").focus();
        h.run_steps(2);
        h.key_press(key);
        settle(&mut h);
        assert!(!h.state().sh.op_running, "{key:?}");
        assert_eq!(s_label(&h).as_deref(), Some("Test2"), "{key:?} で実行された");
    }
    click(&mut h, "実行");
    wait_done(&mut h);
    assert_ne!(s_label(&h).as_deref(), Some("Test2"), "マウスでは実行する");
}

/// 入力の窓を開いた後にディスクの番号が入れ替わったら、計画を作らずに閉じる
#[test]
fn disk_swapped_after_input_is_refused() {
    let _g = one_at_a_time();
    isolate();
    let mut h = harness(s6(true, 3, S_OFF), true, BIG);
    settle(&mut h);
    click(&mut h, "ラベル変更");
    let edit = h.get_by_role(eframe::egui::accesskit::Role::TextInput);
    edit.focus();
    edit.type_text("Z");
    settle(&mut h);
    // ディスク 3 と 4 の番号が入れ替わった(UniqueId が入れ替わる)
    {
        let snap = h.state_mut().sh.snapshot.as_mut().unwrap();
        let (a, b) = (snap.disks[3].unique_id.clone(), snap.disks[4].unique_id.clone());
        snap.disks[3].unique_id = b;
        snap.disks[4].unique_id = a;
    }
    settle(&mut h);
    click(&mut h, "次へ(プレビュー)");
    h.get_by_label("状態が変わりました。取り直しました。もう一度、操作を選び直してください");
    assert!(h.query_by_label("変更の確認").is_none(), "D1 に進んでいない");
    click(&mut h, "閉じる");
    assert!(!h.state().sh.op_running);
}
