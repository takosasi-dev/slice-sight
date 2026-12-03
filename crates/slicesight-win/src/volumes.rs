//! GetLogicalDrives・GetDiskFreeSpaceExW でボリュームの容量を読む(FR-2・E-7・E-9・E-35)。
//! WMI に頼らないので、WMI が無い時も概要の表を出せる。固定とリムーバブルだけ(光学・ネットワークは除く)。
//! 媒体の無いリムーバブル(ERROR_NOT_READY)は出さない。ほかの理由で容量が読めない物はロック中として出す(E-27)。

use crate::util::{from_wide, pcwstr, wide, win32_code};
use slicesight_core::model::VolumeSpace;
use windows::Win32::Foundation::ERROR_NOT_READY;
use windows::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives, GetVolumeInformationW, GetVolumeNameForVolumeMountPointW};
use windows::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode, THREAD_ERROR_MODE};
use windows::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOVABLE};

/// ドライブ文字を持つ固定・リムーバブルのボリューム(光学・ネットワークは除く。E-35)
pub fn read_all() -> Vec<VolumeSpace> {
    // 媒体の無いドライブで「ディスクがありません」の窓を出させない(このスレッドだけ。終わったら戻す)
    let mut old = THREAD_ERROR_MODE(0);
    // SAFETY: 引数は値と、生きている変数へのポインターだけ
    let set = unsafe { SetThreadErrorMode(SEM_FAILCRITICALERRORS, Some(&mut old)) }.is_ok();
    // SAFETY: 引数なし
    let mask = unsafe { GetLogicalDrives() };
    let out = (0..26u8).filter(|i| mask & (1 << i) != 0).filter_map(|i| read_one(char::from(b'A' + i))).collect();
    if set {
        // SAFETY: 上で取った元の値に戻すだけ
        let _ = unsafe { SetThreadErrorMode(old, None) };
    }
    out
}

fn read_one(letter: char) -> Option<VolumeSpace> {
    let root = wide(&format!("{letter}:\\"));
    // SAFETY: root は 0 で終わる UTF-16 で、呼び出しの間生きている
    let drive_type = unsafe { GetDriveTypeW(pcwstr(&root)) };
    if drive_type != DRIVE_FIXED && drive_type != DRIVE_REMOVABLE {
        return None;
    }
    let (mut total, mut free) = (0u64, 0u64);
    // SAFETY: root は上と同じ。出力は生きている u64 へのポインター
    let space = unsafe { GetDiskFreeSpaceExW(pcwstr(&root), None, Some(&mut total), Some(&mut free)) };
    if let Err(e) = &space
        && win32_code(e) == ERROR_NOT_READY.0
    {
        return None;
    }
    let mut guid = [0u16; 64];
    // SAFETY: root は上と同じ。guid は書き込めるバッファで、長さは windows クレートが渡す
    let guid_path = unsafe { GetVolumeNameForVolumeMountPointW(pcwstr(&root), &mut guid) }.map(|_| from_wide(&guid)).unwrap_or_default();
    let (mut label, mut fs) = ([0u16; 261], [0u16; 261]);
    // SAFETY: root は上と同じ。label・fs は書き込めるバッファ
    let info = unsafe { GetVolumeInformationW(pcwstr(&root), Some(&mut label), None, None, None, Some(&mut fs)) }.is_ok();
    Some(VolumeSpace {
        letter,
        guid_path,
        label: if info { from_wide(&label) } else { String::new() },
        file_system: if info { from_wide(&fs) } else { String::new() },
        drive_type,
        total,
        free,
        locked: space.is_err(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// この PC の実物を読む(C: は必ずある)
    #[test]
    fn reads_c_drive() {
        let v = read_all();
        for s in &v {
            eprintln!("{}: type={} total={} free={} locked={} fs={} guid={}", s.letter, s.drive_type, s.total, s.free, s.locked, s.file_system, !s.guid_path.is_empty());
        }
        let c = v.iter().find(|s| s.letter == 'C').expect("C: が無い");
        assert_eq!(c.drive_type, 3);
        assert!(!c.locked && c.total > 0 && c.free <= c.total);
        assert!(c.guid_path.starts_with("\\\\?\\Volume{") && c.guid_path.ends_with("}\\"), "{}", c.guid_path);
        assert_eq!(c.file_system, "NTFS");
        assert!(v.iter().all(|s| s.drive_type == 2 || s.drive_type == 3));
    }
}
