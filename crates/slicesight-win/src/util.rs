//! この crate の中で共有する小道具: Win32 のエラー番号、UTF-16 との変換、COM の初期化、FILETIME。
//! どれも画面のスレッドから呼んでよい(すぐ返る)。

use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, COINIT_DISABLE_OLE1DDE, CoInitializeEx, CoUninitialize};
use windows::core::{Error, PCWSTR, PWSTR};

/// windows::core::Error から Win32 のエラー番号を取り出す(HRESULT_FROM_WIN32 の形なら下 16 ビット)
pub fn win32_code(e: &Error) -> u32 {
    let hr = e.code().0 as u32;
    if hr & 0xFFFF_0000 == 0x8007_0000 { hr & 0xFFFF } else { hr }
}

/// 末尾に 0 を付けた UTF-16
pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

/// `wide` の結果を PCWSTR として渡す。v は呼び出しの間生きていること
pub fn pcwstr(v: &[u16]) -> PCWSTR {
    PCWSTR(v.as_ptr())
}

/// 0 で終わる UTF-16 のバッファから String に(0 が無ければ全部)
pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// PWSTR(0 で終わる)を String に。null なら空
pub fn pwstr_to_string(p: PWSTR) -> String {
    if p.is_null() {
        return String::new();
    }
    // SAFETY: 呼ぶ側が、p が 0 で終わる有効な UTF-16 の文字列を指すことを保証する(Win32 が返した物だけを渡す)
    unsafe { p.to_string().unwrap_or_default() }
}

/// FILETIME(100 ナノ秒、1601 年から)を UNIX 秒に
pub fn filetime_to_unix(ft: u64) -> i64 {
    (ft / 10_000_000) as i64 - 11_644_473_600
}

/// 呼んだスレッドで COM を初期化し、Drop で戻す。すでに別の形で初期化されていればそのまま使う(戻さない)
pub struct Com(bool);

impl Com {
    /// STA(シェルの窓・ごみ箱)
    pub fn sta() -> Com {
        // SAFETY: 引数の値だけを渡す。S_OK と S_FALSE のときだけ Drop で CoUninitialize を呼ぶ
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED | COINIT_DISABLE_OLE1DDE) };
        Com(hr.is_ok())
    }
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: 同じスレッドで成功した CoInitializeEx と対にする
            unsafe { CoUninitialize() };
        }
    }
}
