//! 共通の枠(権限・タブ・バナー・状態行)を PNG に描いて確かめる(土台)。
mod common;

use common::*;
use slicesight_app::app::{Banner, BannerKind, State, Tab};

#[test]
fn shell_frame() {
    isolate();
    shoot("shell-overview", BIG, || {
        let mut st = State::demo();
        st.sh.push_banner(Banner { key: "x", kind: BannerKind::Warn, text: "Windows のストレージ情報に接続できません。容量だけを表示しています。".into(), closable: false });
        st
    });
    for t in Tab::ALL {
        let mut h = harness(
            {
                let mut st = State::demo();
                st.tab = t;
                st
            },
            true,
            BIG,
        );
        save(&mut h, &format!("shell-tab-{:?}", t).to_lowercase());
    }
}
