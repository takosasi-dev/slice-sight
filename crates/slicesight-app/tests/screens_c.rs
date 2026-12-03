//! S2 容量分析を PNG に描いて確かめる。偽の木を core の Tree で手で組んで Page に入れる。
//! ツリー・treemap・大きなファイル・走査中・途中まで・走査の前・一覧の窓・タイルが MAX_TILES を超える場合。
mod common;

use common::*;
use slicesight_app::analysis::{Progress, Sel, View};
use slicesight_app::app::{ScanStatus, State, Tab};
use slicesight_core::tree::{ATTR_DIRECTORY, ATTR_RECALL_ON_DATA_ACCESS, ATTR_REPARSE_POINT, Listing, REPARSE_MOUNT_POINT, RawEntry, Stop, Tree};
use slicesight_core::units::{GIB, MIB};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const KEEP: u64 = MIB;

fn file(size: u64) -> RawEntry {
    RawEntry { attributes: 0x20, reparse_tag: 0, logical: size, allocated: size.div_ceil(4096) * 4096 }
}

/// フォルダ名・大きなファイル(名前, 割り当て, 論理)・小さいファイルの数と1件の大きさ
fn listing(dirs: &[&str], big: &[(&str, u64, u64)], small: (u64, u64)) -> Listing {
    let mut l = Listing::default();
    for d in dirs {
        l.push(&RawEntry { attributes: ATTR_DIRECTORY, ..Default::default() }, || d.to_string(), KEEP);
    }
    for (n, a, lg) in big {
        l.push(&RawEntry { attributes: 0x20, reparse_tag: 0, logical: *lg, allocated: *a }, || n.to_string(), KEEP);
    }
    for _ in 0..small.0 {
        l.push(&file(small.1), || unreachable!(), KEEP);
    }
    l
}

/// 見本の木(名前は架空)。返すのは (木, user, AppData, Local)
fn sample() -> (Tree, u32, u32, u32) {
    let mut t = Tree::new("C:\\Users", KEEP);
    let top = t.fill(0, listing(&["user", "Public", "Default"], &[], (3, 2000)), None);
    let (user, public, default) = (top[0], top[1], top[2]);
    let mut ul = listing(&["AppData", "Documents", "Videos", "Downloads", "Pictures", "Music"], &[("pagefile-copy.bin", 2 * GIB, 2 * GIB)], (40, 30_000));
    let mut link = RawEntry { attributes: ATTR_DIRECTORY | ATTR_REPARSE_POINT, reparse_tag: REPARSE_MOUNT_POINT, ..Default::default() };
    ul.push(&link, || "Application Data".into(), KEEP);
    link.reparse_tag = REPARSE_MOUNT_POINT;
    ul.push(&link, || "Cookies".into(), KEEP);
    let u = t.fill(user, ul, None);
    let (appdata, docs, videos, downloads, pictures, music) = (u[0], u[1], u[2], u[3], u[4], u[5]);
    let a = t.fill(appdata, listing(&["Local", "Roaming", "LocalLow"], &[], (2, 500)), None);
    let local = a[0];
    let l = t.fill(local, listing(&["Temp", "Packages", "Microsoft", "Programs"], &[("cache.db", 900 * MIB, 900 * MIB)], (800, 900_000)), None);
    t.fill(l[0], listing(&[], &[("setup-tmp.exe", 350 * MIB, 350 * MIB), ("dump.dmp", 1200 * MIB, 1200 * MIB)], (3000, 8_000)), None);
    t.fill(l[1], listing(&[], &[("store.dat", 6 * GIB, 6 * GIB)], (5000, 40_000)), None);
    t.fill(l[2], listing(&[], &[("model.bin", 3 * GIB, 3 * GIB)], (2000, 20_000)), None);
    t.fill(l[3], listing(&[], &[("app.asar", 250 * MIB, 250 * MIB)], (1200, 60_000)), None);
    t.fill(a[1], listing(&[], &[("profile.sqlite", 40 * MIB, 40 * MIB)], (900, 9_000)), None);
    t.fill(a[2], listing(&[], &[], (120, 3_000)), None);
    t.fill(docs, listing(&["VM"], &[("report.pdf", 12 * MIB, 12 * MIB)], (1500, 90_000)), None);
    let vm = t.nodes[docs as usize].children[0];
    // 圧縮で割り当てが小さい仮想ディスク(基準の切り替えで順位が変わる)
    t.fill(vm, listing(&[], &[("sample.vhdx", 60 * GIB, 100 * GIB)], (2, 1000)), None);
    t.fill(videos, listing(&[], &[("movie.mkv", 45 * GIB, 45 * GIB), ("trip.mp4", 8 * GIB, 8 * GIB), ("clip.mov", 700 * MIB, 700 * MIB)], (30, 200_000)), None);
    let mut dl = listing(&[], &[("os-image.iso", 5 * GIB, 5 * GIB), ("tools.zip", 300 * MIB, 300 * MIB)], (200, 150_000));
    let mut cloud = file(20 * GIB);
    cloud.attributes |= ATTR_RECALL_ON_DATA_ACCESS;
    dl.push(&cloud, || "archive-online.7z".into(), KEEP);
    t.fill(downloads, dl, None);
    t.fill(pictures, listing(&[], &[("raw-0001.dng", 48 * MIB, 48 * MIB)], (4000, 3 * MIB / 4)), None);
    t.fill(music, listing(&[], &[], (2500, 600_000)), None);
    t.fill(public, listing(&[], &[], (10, 2000)), None);
    t.fill(default, Listing::default(), Some(5));
    (t, user, appdata, local)
}

fn state(t: Tree) -> State {
    let mut st = State::demo();
    st.tab = Tab::Analysis;
    st.analysis.target = "C:\\Users".into();
    st.sh.scan_status = if t.stop.is_some() { ScanStatus::Partial } else { ScanStatus::Done };
    let tot = t.total();
    st.analysis.progress = Progress { files: tot.files, dirs: t.dirs, allocated: tot.allocated, logical: tot.logical, current: String::new(), elapsed_secs: 83 };
    st.analysis.tree = Some(Arc::new(Mutex::new(t)));
    st
}

fn with_sample(f: impl Fn(&mut State, u32, u32, u32) + Copy) -> impl Fn() -> State {
    move || {
        let (t, user, appdata, local) = sample();
        let mut st = state(t);
        f(&mut st, user, appdata, local);
        st
    }
}

#[test]
fn analysis_screens() {
    isolate();
    shoot(
        "c-tree",
        BIG,
        with_sample(|st, user, appdata, local| {
            st.analysis.view = View::Tree;
            st.analysis.open.extend([user, appdata, local]);
            st.analysis.sel = Some(Sel::Dir(appdata));
        }),
    );
    shoot(
        "c-treemap",
        BIG,
        with_sample(|st, user, _, _| {
            st.analysis.view = View::Treemap;
            st.analysis.map_node = user;
        }),
    );
    shoot(
        "c-treemap-local",
        BIG,
        with_sample(|st, _, _, local| {
            st.analysis.view = View::Treemap;
            st.analysis.map_node = local;
            st.analysis.sel = Some(Sel::File(local, 0));
        }),
    );
    shoot(
        "c-big",
        BIG,
        with_sample(|st, _, _, _| {
            st.analysis.view = View::Big;
            st.analysis.min_mib = 0.5; // keep_min 未満は直して注記を出す
            st.analysis.sel = Some(Sel::Top(1));
        }),
    );
    shoot(
        "c-big-logical-ext",
        BIG,
        with_sample(|st, _, _, _| {
            st.analysis.view = View::Big;
            st.sh.settings.size_basis = slicesight_core::settings::SizeBasis::Logical;
            st.analysis.exts = "vhdx, .ISO,mkv".into();
        }),
    );
    shoot(
        "c-running",
        BIG,
        with_sample(|st, user, _, _| {
            st.analysis.running = true;
            st.sh.scan_status = ScanStatus::Running;
            st.analysis.open.insert(user);
            st.analysis.progress.elapsed_secs = 3723;
            st.analysis.progress.current = "C:\\Users\\user\\AppData\\Local\\Packages\\Microsoft.WindowsStore_8wekyb3d8bbwe\\LocalCache\\Local\\Microsoft\\Windows\\INetCache\\IE\\XYZ12345\\very-long-folder-name".into();
        }),
    );
    shoot(
        "c-partial",
        BIG,
        with_sample(|st, user, _, _| {
            if let Some(t) = &st.analysis.tree {
                t.lock().unwrap().stop = Some(Stop::Cancelled);
            }
            st.sh.scan_status = ScanStatus::Partial;
            st.analysis.open.insert(user);
        }),
    );
    shoot(
        "c-volume-denied",
        BIG,
        with_sample(|st, user, _, _| {
            let l = st.sh.spaces[0].letter;
            st.analysis.target = format!("{l}:\\");
            st.analysis.whole_volume = Some(l);
            st.analysis.denied_window = true;
            st.analysis.open.insert(user);
        }),
    );
    shoot("c-empty", BIG, || {
        let mut st = State::demo();
        st.tab = Tab::Analysis;
        st
    });
}

/// タイルが MAX_TILES を超えても固まらない(AC-9)。1フレームの時間を出す
#[test]
fn treemap_over_max_tiles() {
    isolate();
    let make = || {
        let mut t = Tree::new("D:\\many", KEEP);
        let big: Vec<(String, u64, u64)> = (0..2600u64).map(|i| (format!("f{i:04}.bin"), MIB + i * 37 * 4096, MIB + i * 37 * 4096)).collect();
        let refs: Vec<(&str, u64, u64)> = big.iter().map(|(n, a, l)| (n.as_str(), *a, *l)).collect();
        t.fill(0, listing(&[], &refs, (100, 1000)), None);
        let mut st = state(t);
        st.analysis.view = View::Treemap;
        st
    };
    let mut h = harness(make(), true, BIG);
    h.run_steps(2);
    let t0 = Instant::now();
    h.run_steps(5);
    let per = t0.elapsed() / 5;
    eprintln!("treemap 2,600 件: 1フレーム {per:?}");
    save(&mut h, "c-treemap-many-dark");
}
