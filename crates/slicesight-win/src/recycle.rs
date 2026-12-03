//! ごみ箱(全ドライブ)の件数と大きさ(SHQueryRecycleBinW)と、空にする(SHEmptyRecycleBinW。§9.6)。
//! 空にする時は確認・進捗・音を出さない。0 件の時は呼ばない(空のごみ箱に呼ぶとエラーが返るため。E-24)。
//! 試験では件数の取得だけを呼ぶ。空にする関数は試験で呼ばない。

use crate::util::{Com, win32_code};
use windows::Win32::UI::Shell::{SHERB_NOCONFIRMATION, SHERB_NOPROGRESSUI, SHERB_NOSOUND, SHEmptyRecycleBinW, SHQUERYRBINFO, SHQueryRecycleBinW};
use windows::core::PCWSTR;

/// (件数, バイト)
pub fn query() -> Result<(u64, u64), u32> {
    let _com = Com::sta();
    let mut info = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
    // SAFETY: ルートは null(全ドライブ)。info は cbSize を入れた構造体
    unsafe { SHQueryRecycleBinW(PCWSTR::null(), &mut info) }.map_err(|e| win32_code(&e))?;
    Ok((info.i64NumItems.max(0) as u64, info.i64Size.max(0) as u64))
}

/// 全ドライブのごみ箱を空にする。0 件なら何もしない
pub fn empty() -> Result<(), u32> {
    if query()?.0 == 0 {
        return Ok(());
    }
    let _com = Com::sta();
    // SAFETY: 窓なし・ルートは null(全ドライブ)・旗は定数だけ
    unsafe { SHEmptyRecycleBinW(None, PCWSTR::null(), SHERB_NOCONFIRMATION | SHERB_NOPROGRESSUI | SHERB_NOSOUND) }.map_err(|e| win32_code(&e))
}

#[cfg(test)]
mod tests {
    #[test]
    fn query_only() {
        // 件数を読むだけ(空にしない)
        assert!(super::query().is_ok());
    }
}
