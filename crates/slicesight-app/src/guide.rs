//! 初めての人のための「使い方」の案内と、各タブの上に出す1行の説明。
//! 案内は右下の小さな窓で、ページを進めると、そのページのタブへ移る(移るかは app.rs が決める)。最後のページは用語集。
//! 初回だけ殻(shell.rs)が自動で開く。見本(State::demo)では開かない。

use crate::app::Tab;
use eframe::egui;
use egui::RichText;
use slicesight_core::glossary;

pub struct Page {
    pub title: &'static str,
    pub tab: Tab,
    pub lines: &'static [&'static str],
}

pub const PAGES: &[Page] = &[
    Page {
        title: "SliceSight へようこそ",
        tab: Tab::Overview,
        lines: &[
            "ディスクの空き容量・調子・中の区切りを、1 か所で見るためのアプリです。通信はしません。",
            "ほとんどの画面は見るだけです。ファイルを消すのは『掃除』、ディスクを変えるのは『パーティション』の画面だけで、どちらも実行の前に確認が出ます。",
            "この案内は、右上の『使い方』からいつでも開けます。",
        ],
    },
    Page {
        title: "概要: ディスクの全体を見る",
        tab: Tab::Overview,
        lines: &[
            "1 本の帯が 1 台のディスクです。帯の中の区切りがパーティション(C: や D: など)で、幅は大きさに比例します。",
            "区画の下の細い棒が使用率です。灰色の『未割り当て』は、どこにも使われていない空き場所です。",
            "EFI・MSR・回復は、Windows が使う小さな領域です。触らなくて大丈夫です。",
            "下線の付いた言葉や区画にマウスを乗せると、説明が出ます。",
        ],
    },
    Page {
        title: "容量分析: 何が場所を取っているか",
        tab: Tab::Analysis,
        lines: &[
            "ドライブかフォルダを選んで『走査する』を押すと、大きいフォルダとファイルが分かります。",
            "『四角の図』は、四角の広さがそのまま大きさです。大きい四角から見ていくと早く見つかります。",
            "このアプリはファイルの中身を読まず、ここでは何も消しません。要らない物は『エクスプローラーで場所を開く』から、自分で消してください。",
        ],
    },
    Page {
        title: "推移: 空きの減り方を見る",
        tab: Tab::History,
        lines: &[
            "空き容量を記録して、グラフにします。アプリを開いている間、決まった間隔で記録します。",
            "閉じている間も記録したいときは、『設定』の『記録』で、タスク スケジューラーに登録します。",
            "記録が 7 日分以上貯まり、空きが減っているときは、このままの減り方で何日後に満杯になるかの目安が出ます。",
        ],
    },
    Page {
        title: "健康: ディスクの調子",
        tab: Tab::Health,
        lines: &[
            "Windows から取れる値で、ディスクごとに『良好・注意・警告・不明』を判定します。",
            "『注意』や『警告』が出たら、大事なファイルを早めに別の場所へ写してください。",
            "温度や消耗は、管理者として起動すると取れる場合があります。『取得できません』は、故障という意味ではありません。",
        ],
    },
    Page {
        title: "掃除: 要らないファイルを消す",
        tab: Tab::Cleanup,
        lines: &[
            "一時ファイル・ごみ箱・クラッシュダンプ(アプリが落ちたときの記録)を消して、場所を空けます。",
            "まず『調べる』で、消える件数と大きさを確かめます。消す前に、もう一度確認が出ます。",
            "消した物は元に戻せません。ごみ箱を選ぶと、ごみ箱も空になります。",
        ],
    },
    Page {
        title: "パーティション: 区切りを変える(上級者向け)",
        tab: Tab::Partition,
        lines: &[
            "ラベル・ドライブ文字の変更、縮小・拡張、未割り当てへの新規作成ができます。中のファイルを消す操作はありません(新規作成では、作ったばかりの空のパーティションだけをフォーマットします)。",
            "変更は、管理者として起動したときだけできます。押せない操作は、その理由が下に出ます。",
            "使う前に、必ず大事なファイルのバックアップを取ってください。この版は、まだ多くの PC での確認が済んでいません。仮想ディスク(VHDX)で練習してから使うと安心です。",
        ],
    },
];

/// 案内のページの数(最後の用語集を含む)
pub fn page_count() -> usize {
    PAGES.len() + 1
}

/// 各タブの上に出す1行の説明
pub fn hint(tab: Tab) -> &'static str {
    match tab {
        Tab::Overview => "ディスクごとに、中の区切り(パーティション)と容量を帯で表します。下線の付いた言葉や区画にマウスを乗せると、説明が出ます。",
        Tab::Analysis => "何が場所を取っているかを調べます。ドライブかフォルダを選んで『走査する』を押してください。ファイルの中身は読みません。",
        Tab::History => "空き容量の記録をグラフで見ます。記録はアプリを開いている間に貯まります。",
        Tab::Health => "ディスクの調子を判定します。『注意』や『警告』が出たら、早めにバックアップを取ってください。",
        Tab::Cleanup => "要らないファイルを消して場所を空けます。『調べる』で中身を確かめてから消します。消した物は元に戻せません。",
        Tab::Partition => "ディスクの区切りを変える、上級者向けの画面です。使う前に必ずバックアップを取ってください。",
        Tab::Settings => "表示・容量の数え方・記録の間隔などを変えます。この説明の行は『表示』で消せます。",
    }
}

#[derive(Default)]
pub struct Guide {
    pub page: usize,
}

impl Guide {
    /// 今のページのタブ(用語集のページは None)
    pub fn tab(&self) -> Option<Tab> {
        PAGES.get(self.page).map(|p| p.tab)
    }

    /// 窓を描く。戻り値は (まだ開いているか, ページが変わったか)
    pub fn show(&mut self, ctx: &egui::Context) -> (bool, bool) {
        let mut open = true;
        let before = self.page;
        let last = page_count() - 1;
        egui::Window::new("使い方")
            .id(egui::Id::unique("guide"))
            .collapsible(false)
            .resizable(false)
            // 初めは右下。下の物に被ったら、題名の帯をつかんで動かせる
            .pivot(egui::Align2::RIGHT_BOTTOM)
            .default_pos(ctx.content_rect().right_bottom() - egui::vec2(16.0, 40.0))
            .default_width(440.0)
            .show(ctx, |ui| {
                ui.set_width(440.0);
                ui.horizontal(|ui| {
                    let title = PAGES.get(self.page).map(|p| p.title).unwrap_or("用語集");
                    ui.label(RichText::new(title).strong().size(16.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(format!("{} / {}", self.page + 1, page_count()));
                    });
                });
                ui.separator();
                match PAGES.get(self.page) {
                    Some(p) => {
                        for l in p.lines {
                            ui.label(*l);
                            ui.add_space(4.0);
                        }
                    }
                    None => {
                        egui::ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                            for (w, e) in glossary::TERMS {
                                ui.label(RichText::new(*w).strong());
                                ui.label(*e);
                                ui.add_space(4.0);
                            }
                        });
                    }
                }
                ui.separator();
                ui.horizontal(|ui| {
                    if ui.add_enabled(self.page > 0, egui::Button::new("戻る")).clicked() {
                        self.page -= 1;
                    }
                    if self.page < last {
                        if ui.button("次へ").clicked() {
                            self.page += 1;
                        }
                    } else if ui.button("終わる").clicked() {
                        open = false;
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("閉じる").clicked() {
                            open = false;
                        }
                        if self.page < last && ui.button("用語集").clicked() {
                            self.page = last;
                        }
                    });
                });
            });
        (open, self.page != before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_tab_has_a_hint_and_pages_end_with_glossary() {
        for t in Tab::ALL {
            assert!(hint(t).ends_with('。'), "{t:?}");
        }
        assert_eq!(page_count(), PAGES.len() + 1);
        let g = Guide { page: PAGES.len() };
        assert_eq!(g.tab(), None);
        assert_eq!(Guide::default().tab(), Some(Tab::Overview));
    }
}
