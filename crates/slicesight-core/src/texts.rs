//! パーティションの画面の文(画面設計書 §9・§10 の「」の中をそのまま)。
//! 操作できない理由(§9.4 のキーごと。NG_FS と NG_LAYOUT は場面で出し分け)と、メソッドの戻り値の文。
//! 結果の窓・実行中の窓・E-18 のバナーの文もここに集める。

use crate::guard::{Ng, OpKind};

/// ボタンの名前(操作の名前)
pub fn op_name(op: OpKind) -> &'static str {
    match op {
        OpKind::Label => "ラベル変更",
        OpKind::Letter => "ドライブ文字変更",
        OpKind::Shrink => "縮小",
        OpKind::Extend => "拡張",
        OpKind::Create => "新規作成",
    }
}

/// 操作できない理由の文(画面設計書 §10)
pub fn ng(n: Ng, op: OpKind) -> &'static str {
    match n {
        Ng::NotAdmin => "管理者として動かしていないため、変更できません。上の『管理者として再起動』を押してください。",
        Ng::Boot => "Windows が起動に使っているパーティションです。SliceSight では変更できません。",
        Ng::System => "システムのパーティションです。SliceSight では変更できません。",
        Ng::Hidden => "隠しパーティションです。SliceSight では変更できません。",
        Ng::Down => "オフラインのため変更できません。Windows のディスクの管理でオンラインにしてください。",
        Ng::ReadOnly => "読み取り専用のため変更できません。",
        Ng::Shadow => "シャドウコピー用の領域です。変更できません。",
        Ng::Type => "この種類のパーティションは変更できません。対応しているのは、通常のデータ用のパーティションだけです。",
        Ng::DiskStyle => "このディスクは MBR でも GPT でもないため、変更できません。",
        Ng::DiskBus => "記憶域スペースのディスクは、変更できません。",
        Ng::BitLocker => "BitLocker が使われていないと確認できないため、変更できません。暗号化中・暗号化済み・ロック中・状態を取得できない場合が、これに当たります。",
        Ng::Unstable => "Windows がこのパーティションを処理中です。終わってから、更新してください。",
        Ng::Fs => match op {
            OpKind::Shrink | OpKind::Extend => "縮小と拡張に対応しているのは、NTFS だけです。",
            _ => "ラベルとドライブ文字の変更に対応しているのは、NTFS・exFAT・FAT32 だけです。",
        },
        Ng::NoShrink => "これ以上縮小できません。動かせないファイルがあるため、縮小できる下限が、今のサイズ以上になっています。",
        Ng::NoExtend => "拡張できる領域がありません。",
        Ng::NoLetter => "使えるドライブ文字がありません。D〜Z がすべて使われています。",
        Ng::NoFree => "新しいパーティションを作れる大きさの未割り当て領域がありません。最小は 100 MiB です。",
        Ng::Layout => "このディスクの配置を取得できないため、操作できません。",
        Ng::FreeMismatch => "未割り当て領域の大きさが一致しないため、新規作成できません。",
        Ng::Busy => "ほかの操作を実行中です。終わるまでお待ちください。",
        Ng::VhdOnly => "開発用の制限により、仮想ディスク(VHDX)以外には、変更できません。",
        Ng::Wmi => "Windows のストレージ情報に接続できないため、操作できません。",
        Ng::PickPartition => "パーティションを選んでください。",
        Ng::PickFree => "未割り当て領域を選んでください。",
    }
}

/// メソッドの戻り値の文(画面設計書 §10。42002 は letter_unavailable)
pub fn code(c: u32) -> String {
    let t = match c {
        4097 => "指定したサイズが、Windows が許す範囲の外です。範囲を取り直して、もう一度行ってください。",
        40000 => "空き領域が足りません。",
        40001 => "アクセスが拒否されました。管理者として動かしているか、確認してください。",
        40002 => "リソースが足りません。",
        41000 => "ディスクが初期化されていません。Windows のディスクの管理で初期化してください。",
        41002 => "ディスクが読み取り専用です。",
        41003 => "ディスクがオフラインです。",
        41004 => "パーティションの数の上限に達しています。",
        41005 => "境界の指定が正しくありません。",
        41011 => "MBR のディスクでは、先頭の 2 TB までの領域にしか作れません。",
        42002 => return letter_unavailable('?'),
        42008 => "ボリュームにエラーがあるため、縮小できません。Windows の chkdsk で修復してから、もう一度行ってください。",
        42009 => "ファイルシステムを認識できないため、縮小・拡張できません。",
        43002 => "このボリュームは、クイックフォーマットに対応していません。パーティションは作られています。Windows のディスクの管理で扱ってください。",
        _ => return format!("想定していない戻り値です(番号: {c})。Windows のディスクの管理で、現在の状態を確認してください。"),
    };
    t.to_string()
}

/// 42002(E-33)。結果の窓の「注意あり」に出す
pub fn letter_unavailable(letter: char) -> String {
    format!("ドライブ文字 {letter} は使えなかったため、文字なしで作成しました。『ドライブ文字変更』で付けられます。")
}

pub const DONE: &str = "完了しました。";
pub const DONE_NOTE: &str = "完了しました。ただし、次の点があります。";
pub const FAILED: &str = "失敗しました。";
pub const MISMATCH: &str = "操作は完了しましたが、結果が期待と違います。";
pub const CHANGED: &str = "状態が変わりました。取り直しました。もう一度、操作を選び直してください";
pub const REVERTED: &str = "元の文字に戻しました";
pub const NOT_REVERTED: &str = "元の文字に戻せませんでした。";
/// E-17
pub const CREATED_UNFORMATTED: &str = "領域は作られましたが、フォーマットに失敗しました。Windows のディスクの管理で扱ってください";
/// E-20
pub const DISK_REMOVED: &str = "ディスクが取り外されました。データの状態は確認できません";
/// 実行後の取り直しに失敗した(ディスクが無いとは限らない)
pub const AFTER_UNKNOWN: &str = "実行後の状態を取得できませんでした。Windows のディスクの管理で確認してください。";
/// 新規作成の後、位置から新しいパーティションを見つけられない
pub const CREATE_UNCONFIRMED: &str = "作られたパーティションを確認できませんでした。もう一度作る前に、Windows のディスクの管理で確認してください。";
/// ops.log の start の行が書けなかった(呼んでいない)
pub const LOG_UNWRITABLE: &str = "操作の記録を書けないため、実行しませんでした。";
pub const RUNNING: &str = "実行中です。終わるまで、アプリを閉じないでください。";
pub const CREATE_NOTE: &str = "作った直後の新しいパーティションだけをクイックフォーマットします";
pub const RECHECK_NOTE: &str = "下限は、実行の直前にもう一度確かめます";
pub const BACKUP: &str = "バックアップを取りました";

/// 呼び出しそのものが失敗した(COM の誤りなど。戻り値の番号が無い)
pub fn call_failed(detail: &str) -> String {
    format!("Windows のストレージ情報の呼び出しに失敗しました({detail})。Windows のディスクの管理で、現在の状態を確認してください。")
}

/// E-18 のバナー(画面設計書 §3)。when は日本時間の日時
pub fn unfinished_banner(op: &str, when: &str) -> String {
    format!("前回の操作が完了していない可能性があります(操作: {op}、開始: {when})。配置を取り直して表示しています。")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_reason_has_text_and_fs_differs_by_op() {
        for op in OpKind::ALL {
            for n in [Ng::NotAdmin, Ng::Down, Ng::Fs, Ng::Layout, Ng::FreeMismatch, Ng::PickFree] {
                assert!(ng(n, op).ends_with('。'), "{n:?}");
            }
        }
        assert_ne!(ng(Ng::Fs, OpKind::Label), ng(Ng::Fs, OpKind::Shrink));
        assert_eq!(ng(Ng::Fs, OpKind::Extend), "縮小と拡張に対応しているのは、NTFS だけです。");
    }

    #[test]
    fn return_codes() {
        assert!(code(42008).contains("chkdsk"));
        assert_eq!(code(12345), "想定していない戻り値です(番号: 12345)。Windows のディスクの管理で、現在の状態を確認してください。");
        assert!(letter_unavailable('T').starts_with("ドライブ文字 T は"));
        for c in [4097, 40000, 40001, 40002, 41000, 41002, 41003, 41004, 41005, 41011, 42009, 43002] {
            assert!(!code(c).contains("想定していない"), "{c}");
        }
    }
}
