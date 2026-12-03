//! 窓の外の Windows の呼び出し: 管理者かどうか・管理者として再起動(runas)・二重起動の判定・
//! エクスプローラーで場所を開く・フォルダを選ぶ窓・保存先を選ぶ窓・クリップボード。
//! 窓を出す物はテストでは動かさず、渡す文字列だけを確かめる。

use crate::util::{Com, from_wide, pcwstr, pwstr_to_string, wide, win32_code};
use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, GlobalFree, HANDLE};
use windows::Win32::Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation};
use windows::Win32::System::DataExchange::{CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData};
use windows::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, OpenProcessToken};
use windows::Win32::UI::Shell::{SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};

pub fn is_elevated() -> bool {
    let mut h = HANDLE::default();
    // SAFETY: 自分の擬似ハンドルからトークンを開き、TOKEN_ELEVATION(4 バイト)だけを読んで閉じる
    unsafe {
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut h).is_err() {
            return false;
        }
        let mut e = TOKEN_ELEVATION::default();
        let mut n = 0u32;
        let ok = GetTokenInformation(h, TokenElevation, Some(&mut e as *mut _ as *mut _), size_of::<TOKEN_ELEVATION>() as u32, &mut n).is_ok();
        let _ = CloseHandle(h);
        ok && e.TokenIsElevated != 0
    }
}

/// 動かしているアカウント名(画面だけに出す。ログには書かない。INV-13・E-31)
pub fn user_name() -> String {
    std::env::var("USERNAME").unwrap_or_default()
}

/// 管理者として再起動の結果
#[derive(Debug, PartialEq, Eq)]
pub enum Restart {
    /// 新しいプロセスが起動できた(呼ぶ側が窓を閉じる)
    Started,
    /// UAC を断られた(E-30)
    Cancelled,
    Failed(u32),
}

/// ShellExecuteExW の runas で自分自身を `--after-restart <PID>` 付きで起動する(FR-4)
pub fn restart_elevated() -> Restart {
    let Ok(exe) = std::env::current_exe() else { return Restart::Failed(2) };
    let file = wide(&exe.to_string_lossy());
    let verb = wide("runas");
    let params = wide(&format!("--after-restart {}", std::process::id()));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC | SEE_MASK_NOCLOSEPROCESS,
        lpVerb: pcwstr(&verb),
        lpFile: pcwstr(&file),
        lpParameters: pcwstr(&params),
        nShow: 1,
        ..Default::default()
    };
    // SAFETY: info の文字列はこの関数の中の配列を指し、呼び出しの間生きている。返ったプロセスのハンドルは閉じる
    match unsafe { ShellExecuteExW(&mut info) } {
        Ok(()) => {
            if !info.hProcess.is_invalid() {
                // SAFETY: SEE_MASK_NOCLOSEPROCESS で返った有効なハンドルを1回だけ閉じる
                unsafe {
                    let _ = CloseHandle(info.hProcess);
                }
                Restart::Started
            } else {
                Restart::Failed(0)
            }
        }
        Err(e) if win32_code(&e) == 1223 => Restart::Cancelled,
        Err(e) => Restart::Failed(win32_code(&e)),
    }
}

/// 二重起動の印(名前つきミューテックス。§9.1)。持っている間だけ1つ目
pub struct SingleInstance(HANDLE);

// SAFETY: カーネルのハンドルはスレッドに結び付かない。閉じるのは Drop の1回だけ
unsafe impl Send for SingleInstance {}

impl Drop for SingleInstance {
    fn drop(&mut self) {
        // SAFETY: CreateMutexW が返した有効なハンドル
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// 1つ目なら Some。2つ目なら、1つ目の窓(題名が `title`)を前面に出して None
pub fn single_instance(name: &str, title: &str) -> Option<SingleInstance> {
    let n = wide(name);
    // SAFETY: n は 0 で終わる。成功の直後に GetLastError で「すでにあった」かを読む
    let (h, existed) = unsafe {
        let Ok(h) = CreateMutexW(None, false, pcwstr(&n)) else { return None };
        (h, GetLastError() == ERROR_ALREADY_EXISTS)
    };
    if !existed {
        return Some(SingleInstance(h));
    }
    // SAFETY: 上で開いたハンドル
    unsafe {
        let _ = CloseHandle(h);
    }
    bring_to_front(title);
    None
}

fn bring_to_front(title: &str) {
    use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, SW_RESTORE, SetForegroundWindow, ShowWindow};
    let t = wide(title);
    // SAFETY: 題名で窓を探し、見つかれば元に戻して前面に出すだけ
    unsafe {
        if let Ok(hwnd) = FindWindowW(None, pcwstr(&t))
            && !hwnd.is_invalid()
        {
            let _ = ShowWindow(hwnd, SW_RESTORE);
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

fn shell_execute(file: &str, params: Option<&str>) -> Result<(), u32> {
    let _com = Com::sta();
    let f = wide(file);
    let p = params.map(wide);
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOASYNC,
        lpFile: pcwstr(&f),
        lpParameters: p.as_ref().map(|p| pcwstr(p)).unwrap_or_default(),
        nShow: 1,
        ..Default::default()
    };
    // SAFETY: info の文字列はこの関数の中の配列を指し、呼び出しの間生きている
    unsafe { ShellExecuteExW(&mut info) }.map_err(|e| win32_code(&e))
}

fn windows_dir() -> String {
    std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())
}

/// explorer.exe に渡す引数(`\\?\` は外す。E-6)
pub fn select_args(path: &str) -> String {
    format!("/select,\"{}\"", display_path(path.trim_matches('"')))
}

/// 表示とコピーの形(`\\?\` を外し、`\\?\UNC\` は `\\` に直す。E-6)
pub fn display_path(p: &str) -> String {
    if let Some(rest) = p.strip_prefix("\\\\?\\UNC\\") {
        format!("\\\\{rest}")
    } else {
        p.strip_prefix("\\\\?\\").unwrap_or(p).to_string()
    }
}

/// エクスプローラーで、その項目を選んだ状態で場所を開く(FR-15)
pub fn open_location(path: &str) -> Result<(), u32> {
    shell_execute(&format!("{}\\explorer.exe", windows_dir()), Some(&select_args(path)))
}

/// エクスプローラーでフォルダを開く(FR-48)
pub fn open_folder(path: &str) -> Result<(), u32> {
    shell_execute(&format!("{}\\explorer.exe", windows_dir()), Some(&format!("\"{}\"", display_path(path))))
}

/// クリップボードに文字を入れる(FR-15。eframe の clipboard の機能は BSL-1.0 の arboard を引くので使わない)
pub fn set_clipboard(text: &str) -> bool {
    let w: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 開けた時だけ閉じる。確保した大きさの中にだけ書き、SetClipboardData が失敗した時だけ自分で解放する
    unsafe {
        let mut opened = false;
        for _ in 0..5 {
            if OpenClipboard(None).is_ok() {
                opened = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        if !opened {
            return false;
        }
        let ok = (|| {
            EmptyClipboard().ok()?;
            let mem = GlobalAlloc(GMEM_MOVEABLE, w.len() * 2).ok()?;
            let p = GlobalLock(mem) as *mut u16;
            if p.is_null() {
                let _ = GlobalFree(Some(mem));
                return None;
            }
            std::ptr::copy_nonoverlapping(w.as_ptr(), p, w.len());
            let _ = GlobalUnlock(mem);
            if SetClipboardData(13, Some(HANDLE(mem.0))).is_err() {
                let _ = GlobalFree(Some(mem));
                return None;
            }
            Some(())
        })()
        .is_some();
        let _ = CloseClipboard();
        ok
    }
}

/// フォルダを選ぶ窓(FR-6)。やめたら None。COM の STA が要るので専用のスレッドで出す
pub fn pick_folder() -> Option<String> {
    std::thread::spawn(|| {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
        use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, SIGDN_FILESYSPATH};
        let _com = Com::sta();
        // SAFETY: COM はこのスレッドで初期化した。返った文字列は CoTaskMemFree で返す
        unsafe {
            let dlg = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dlg.GetOptions().ok()?;
            dlg.SetOptions(opts | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM).ok()?;
            dlg.Show(None).ok()?;
            let item = dlg.GetResult().ok()?;
            let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr_to_string(p);
            CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
            (!path.is_empty()).then_some(path)
        }
    })
    .join()
    .ok()
    .flatten()
}

/// CSV の保存先を選ぶ窓(FR-17)。やめたら None
pub fn pick_save_csv(suggested: &str) -> Option<String> {
    let suggested = suggested.to_string();
    std::thread::spawn(move || {
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
        use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
        use windows::Win32::UI::Shell::{FOS_FORCEFILESYSTEM, FOS_OVERWRITEPROMPT, FOS_PATHMUSTEXIST, FileSaveDialog, IFileSaveDialog, SIGDN_FILESYSPATH};
        let _com = Com::sta();
        let name = wide("CSV ファイル (*.csv)");
        let spec = wide("*.csv");
        let ext = wide("csv");
        let file = wide(&suggested);
        let types = [COMDLG_FILTERSPEC { pszName: pcwstr(&name), pszSpec: pcwstr(&spec) }];
        // SAFETY: COM はこのスレッドで初期化した。渡す文字列は上の配列を指し、Show が戻るまで生きている
        unsafe {
            let dlg = CoCreateInstance::<_, IFileSaveDialog>(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
            let opts = dlg.GetOptions().ok()?;
            dlg.SetOptions(opts | FOS_OVERWRITEPROMPT | FOS_PATHMUSTEXIST | FOS_FORCEFILESYSTEM).ok()?;
            dlg.SetFileTypes(&types).ok()?;
            dlg.SetDefaultExtension(pcwstr(&ext)).ok()?;
            dlg.SetFileName(pcwstr(&file)).ok()?;
            dlg.Show(None).ok()?;
            let item = dlg.GetResult().ok()?;
            let p = item.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
            let path = pwstr_to_string(p);
            CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
            (!path.is_empty()).then_some(path)
        }
    })
    .join()
    .ok()
    .flatten()
}

/// %LOCALAPPDATA%(SHGetKnownFolderPath。取れなければ環境変数)
pub fn local_app_data() -> Option<String> {
    use windows::Win32::System::Com::CoTaskMemFree;
    use windows::Win32::UI::Shell::{FOLDERID_LocalAppData, KF_FLAG_DEFAULT, SHGetKnownFolderPath};
    // SAFETY: 返った文字列は CoTaskMemFree で1回だけ解放する
    let known = unsafe {
        SHGetKnownFolderPath(&FOLDERID_LocalAppData, KF_FLAG_DEFAULT, None).ok().map(|p| {
            let s = pwstr_to_string(p);
            CoTaskMemFree(Some(p.0 as *const core::ffi::c_void));
            s
        })
    };
    known.filter(|s| !s.is_empty()).or_else(|| std::env::var("LOCALAPPDATA").ok())
}

#[allow(dead_code)]
fn _unused(b: &[u16]) -> String {
    from_wide(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strings_without_launching() {
        assert_eq!(select_args("\\\\?\\C:\\a b\\c.txt"), "/select,\"C:\\a b\\c.txt\"");
        assert_eq!(display_path("\\\\?\\UNC\\srv\\s\\a"), "\\\\srv\\s\\a");
        let _ = is_elevated();
        assert!(local_app_data().is_some());
        let id = format!("Local\\SliceSightTest.{}", std::process::id());
        let first = single_instance(&id, "SliceSightTest-no-window").expect("1つ目");
        assert!(single_instance(&id, "SliceSightTest-no-window").is_none());
        drop(first);
        assert!(single_instance(&id, "SliceSightTest-no-window").is_some());
    }
}
