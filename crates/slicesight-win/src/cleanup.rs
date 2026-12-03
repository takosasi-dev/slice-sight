//! 掃除の一覧の取得と削除(§9.6・FR-29〜FR-34・INV-10・INV-11・INV-15)。
//! 一覧はフォルダの列挙だけ(中身を開かない)。再解析ポイントには入らず消さず数え、ルート自体がそうなら中止する。
//! 削除はプレビューの一覧の中の物だけを、ごみ箱を経由せずに消す(D-18)。消す直前に場所・属性・最終更新を見直す。

use crate::util::{pcwstr, wide, win32_code};
use slicesight_core::cleanup_plan::{Kind, Outcome, Skip, Summary, is_under, norm, root_ok, unix_to_filetime};
use std::os::windows::fs::MetadataExt;
use std::sync::atomic::{AtomicU64, Ordering};
use windows::Win32::Storage::FileSystem::{DeleteFileW, GetFileAttributesExW, GetFileExInfoStandard, GetTempPathW, RemoveDirectoryW, WIN32_FILE_ATTRIBUTE_DATA};

const READONLY: u32 = 0x1;
const DIRECTORY: u32 = 0x10;
const REPARSE: u32 = 0x400;

/// 消す対象の1つ(子が親より先に並ぶ)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    /// `\\?\` つきの絶対パス
    pub path: String,
    pub dir: bool,
    pub size: u64,
}

/// 1つの種類のプレビュー
#[derive(Clone, Debug, Default)]
pub struct Listing {
    pub root: String,
    /// 境の時刻(FILETIME)。これより前に更新された物だけが対象
    pub cutoff_ft: u64,
    pub items: Vec<Item>,
    pub summary: Summary,
}

/// GetTempPathW が返すフォルダ(末尾の `\` は外す)
pub fn user_temp_root() -> Option<String> {
    let mut buf = [0u16; 1024];
    // SAFETY: 渡した長さの中にだけ書かれる。戻り値は書いた文字数(0 は失敗)
    let n = unsafe { GetTempPathW(Some(&mut buf)) } as usize;
    (n > 0 && n < buf.len()).then(|| String::from_utf16_lossy(&buf[..n]).trim_end_matches('\\').to_string())
}

/// `%LOCALAPPDATA%\CrashDumps`
pub fn crash_dumps_root() -> Option<String> {
    crate::sys::local_app_data().map(|d| format!("{}\\CrashDumps", d.trim_end_matches('\\')))
}

fn long(p: &str) -> String {
    if p.starts_with("\\\\?\\") { p.to_string() } else { format!("\\\\?\\{p}") }
}

/// 属性・最終更新(FILETIME)・大きさ。中身を開かない(GetFileAttributesExW)
fn attrs(path: &str) -> Result<(u32, u64, u64), u32> {
    let w = wide(path);
    let mut d = WIN32_FILE_ATTRIBUTE_DATA::default();
    // SAFETY: w は 0 で終わり、d は WIN32_FILE_ATTRIBUTE_DATA の大きさ
    unsafe { GetFileAttributesExW(pcwstr(&w), GetFileExInfoStandard, &mut d as *mut _ as *mut _) }.map_err(|e| win32_code(&e))?;
    let ft = ((d.ftLastWriteTime.dwHighDateTime as u64) << 32) | d.ftLastWriteTime.dwLowDateTime as u64;
    let size = ((d.nFileSizeHigh as u64) << 32) | d.nFileSizeLow as u64;
    Ok((d.dwFileAttributes, ft, size))
}

/// 許可ルートの中を調べる。何も消さない(FR-29)
pub fn list(kind: Kind, root: &str, cutoff_unix: i64) -> Listing {
    let root = long(root.trim_end_matches('\\'));
    let mut l = Listing { root: root.clone(), cutoff_ft: unix_to_filetime(cutoff_unix), ..Default::default() };
    if !root_ok(kind, &root) {
        l.summary.refused = true;
        return l;
    }
    let Ok(md) = std::fs::symlink_metadata(&root) else { return l }; // 無ければ 0 件(E-24)
    if md.file_attributes() & REPARSE != 0 {
        l.summary.root_link = true;
        return l;
    }
    if md.is_dir() {
        walk(&root, &mut l);
    }
    l
}

/// 中の全部が消す対象(= 消せば空になる)なら true
fn walk(dir: &str, l: &mut Listing) -> bool {
    let Ok(rd) = std::fs::read_dir(dir) else { return false };
    let mut all = true;
    for e in rd.flatten() {
        // DirEntry::metadata は列挙の結果をそのまま使う(ファイルを開かない。INV-10)
        let (Ok(md), Some(name)) = (e.metadata(), e.file_name().to_str().map(str::to_string)) else {
            all = false;
            continue;
        };
        let path = format!("{dir}\\{name}");
        let a = md.file_attributes();
        let old = md.last_write_time() < l.cutoff_ft;
        if a & REPARSE != 0 {
            l.summary.links += 1;
            all = false;
        } else if a & DIRECTORY != 0 {
            if walk(&path, l) && old {
                l.items.push(Item { path, dir: true, size: 0 });
            } else {
                all = false;
            }
        } else if old {
            l.summary.count += 1;
            l.summary.bytes += md.file_size();
            l.items.push(Item { path, dir: false, size: md.file_size() });
        } else {
            all = false;
        }
    }
    all
}

/// root から dir までのどのフォルダも再解析ポイントでない(途中で差し替えられていない)
fn chain_ok(root: &str, dir: &str) -> bool {
    // 一覧のパスは root の文字列をそのまま頭に付けて作っている
    let Some(rest) = dir.strip_prefix(root) else { return false };
    let mut cur = root.to_string();
    for part in rest.split('\\').filter(|s| !s.is_empty()) {
        cur = format!("{cur}\\{part}");
        match attrs(&long(&cur)) {
            Ok((a, ..)) if a & REPARSE == 0 && a & DIRECTORY != 0 => {}
            _ => return false,
        }
    }
    true
}

/// プレビューの一覧の中の物だけを消す(INV-15)。`done` は消したファイルの数を逐次入れる(画面の「削除中…」)
pub fn delete(l: &Listing, done: &AtomicU64) -> Outcome {
    let mut out = Outcome { links: l.summary.links, ..Default::default() };
    if l.summary.root_link || l.summary.refused || l.items.is_empty() {
        return out;
    }
    // ルートが今リンクになっていれば中止(INV-11)
    match attrs(&l.root) {
        Ok((a, ..)) if a & REPARSE == 0 && a & DIRECTORY != 0 => {}
        _ => {
            out.other = l.items.iter().filter(|i| !i.dir).count() as u64;
            return out;
        }
    }
    let mut checked_parent = (String::new(), false);
    for it in &l.items {
        let parent = it.path.rsplit_once('\\').map(|(p, _)| p.to_string()).unwrap_or_default();
        if checked_parent.0 != parent {
            let ok = norm(&parent) == norm(&l.root) || (is_under(&l.root, &parent) && chain_ok(&l.root, &parent));
            checked_parent = (parent, ok);
        }
        // 消す直前に、許可ルートの下かを文字列で確かめる(INV-11)
        if !checked_parent.1 || !is_under(&l.root, &it.path) {
            if !it.dir {
                out.skip(Skip::Other);
            }
            continue;
        }
        let w = wide(&it.path);
        match attrs(&it.path) {
            Err(2 | 3) => {} // もう無い
            Err(c) => {
                if !it.dir {
                    out.skip(Skip::from_code(c));
                }
            }
            Ok((a, ft, size)) if !it.dir => {
                if a & (REPARSE | DIRECTORY) != 0 || ft >= l.cutoff_ft {
                    out.skip(Skip::Other); // 種類が変わった・プレビュー後に更新された
                } else if a & READONLY != 0 {
                    out.skip(Skip::Denied); // 属性を外して消すことはしない(E-23)
                } else {
                    // SAFETY: w は 0 で終わる
                    match unsafe { DeleteFileW(pcwstr(&w)) } {
                        Ok(()) => {
                            out.deleted += 1;
                            out.bytes += size;
                            done.fetch_add(1, Ordering::Relaxed);
                        }
                        Err(e) => out.skip(Skip::from_code(win32_code(&e))),
                    }
                }
            }
            Ok((a, ..)) => {
                // フォルダ: 空でなければ RemoveDirectoryW が断る(145)。数えない
                if a & (REPARSE | READONLY) == 0 && a & DIRECTORY != 0 {
                    // SAFETY: w は 0 で終わる
                    let _ = unsafe { RemoveDirectoryW(pcwstr(&w)) };
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};
    use std::time::{Duration, SystemTime};

    const DAY: u64 = 86_400;

    ///  の試験用フォルダ(本物の %TEMP% の他のファイルには触らない)
    fn base(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("slicesight-d-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("Temp")).unwrap();
        d
    }

    fn set_age(p: &Path, days: u64) {
        let t = SystemTime::now() - Duration::from_secs(days * DAY);
        // FILE_WRITE_ATTRIBUTES と、フォルダも開ける FILE_FLAG_BACKUP_SEMANTICS
        let f = OpenOptions::new().access_mode(0x100).custom_flags(0x0200_0000).open(p).unwrap();
        f.set_modified(t).unwrap();
    }

    fn file(p: &Path, bytes: usize, days: u64) {
        std::fs::write(p, vec![b'x'; bytes]).unwrap();
        set_age(p, days);
    }

    fn total_size(d: &Path) -> u64 {
        std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .map(|e| {
                let md = e.metadata().unwrap();
                if md.file_attributes() & REPARSE != 0 { 0 } else if md.is_dir() { total_size(&e.path()) } else { md.len() }
            })
            .sum()
    }

    fn now() -> i64 {
        SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap().as_secs() as i64
    }

    fn cleanup(d: &Path) {
        for e in std::fs::read_dir(d.join("Temp")).into_iter().flatten().flatten() {
            let mut p = e.metadata().unwrap().permissions();
            #[allow(clippy::permissions_set_readonly_false)]
            p.set_readonly(false);
            let _ = std::fs::set_permissions(e.path(), p);
        }
        let _ = std::fs::remove_dir_all(d);
    }

    /// AC-18・AC-19: 10日前の100個だけが消え、1日前の100個は残る。読み取り専用は消さない(E-23)
    #[test]
    fn old_files_only() {
        let d = base("age");
        let root = d.join("Temp");
        for i in 0..100 {
            file(&root.join(format!("old{i}.tmp")), 1024, 10);
            file(&root.join(format!("new{i}.tmp")), 2048, 1);
        }
        std::fs::create_dir(root.join("olddir")).unwrap();
        file(&root.join("olddir").join("a.tmp"), 100, 10);
        set_age(&root.join("olddir"), 10);
        file(&root.join("ro.tmp"), 10, 10);
        let mut p = std::fs::metadata(root.join("ro.tmp")).unwrap().permissions();
        p.set_readonly(true);
        std::fs::set_permissions(root.join("ro.tmp"), p).unwrap();

        let l = list(Kind::UserTemp, &format!("{}\\", root.display()), now() - 7 * DAY as i64);
        assert_eq!(l.summary.count, 102);
        assert_eq!(l.summary.bytes, 100 * 1024 + 100 + 10);
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 202); // まだ何も消えていない

        let before = total_size(&root);
        let done = AtomicU64::new(0);
        let o = delete(&l, &done);
        assert_eq!((o.deleted, o.denied, o.in_use, o.other), (101, 1, 0, 0));
        assert_eq!(o.bytes, before - total_size(&root));
        assert_eq!(done.load(Ordering::Relaxed), 101);
        assert!(!root.join("olddir").exists());
        assert!(root.join("ro.tmp").exists());
        assert!(root.join("new0.tmp").exists() && !root.join("old0.tmp").exists());
        assert_eq!(std::fs::read_dir(&root).unwrap().count(), 101);
        cleanup(&d);
    }

    /// AC-20: 開いたままのファイルは「使用中」で飛ばし、他は消し続ける
    #[test]
    fn in_use_is_skipped() {
        let d = base("busy");
        let root = d.join("Temp");
        file(&root.join("a.tmp"), 10, 10);
        file(&root.join("b.tmp"), 10, 10);
        let held = OpenOptions::new().read(true).share_mode(0).open(root.join("a.tmp")).unwrap();
        let l = list(Kind::UserTemp, &root.to_string_lossy(), now() - 7 * DAY as i64);
        let o = delete(&l, &AtomicU64::new(0));
        assert_eq!((o.deleted, o.in_use), (1, 1));
        drop(held);
        assert!(root.join("a.tmp").exists() && !root.join("b.tmp").exists());
        cleanup(&d);
    }

    fn junction(link: &Path, target: &Path) -> bool {
        std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(link)
            .arg(target)
            .creation_flags(0x0800_0000)
            .output()
            .map(|o| o.status.success())
            .unwrap_or(false)
    }
    use std::os::windows::process::CommandExt;

    /// AC-21: ジャンクションの先は消えず、ジャンクション自体も残り、リンクとして数える。ルートがリンクなら中止(INV-11)
    #[test]
    fn junctions_are_not_followed() {
        let d = base("link");
        let root = d.join("Temp");
        std::fs::create_dir(d.join("outside")).unwrap();
        file(&d.join("outside").join("keep.tmp"), 10, 10);
        assert!(junction(&root.join("j"), &d.join("outside")));
        file(&root.join("x.tmp"), 10, 10);
        let l = list(Kind::UserTemp, &root.to_string_lossy(), now() - 7 * DAY as i64);
        assert_eq!((l.summary.count, l.summary.links), (1, 1));
        let o = delete(&l, &AtomicU64::new(0));
        assert_eq!((o.deleted, o.links), (1, 1));
        assert!(d.join("outside").join("keep.tmp").exists());
        assert!(std::fs::symlink_metadata(root.join("j")).is_ok());

        // 許可ルート自体がジャンクション
        assert!(junction(&d.join("Temp2"), &d.join("outside")));
        let r = list(Kind::CrashDumps, &d.join("Temp2").to_string_lossy(), now());
        assert!(r.summary.root_link && r.items.is_empty());
        let _ = std::fs::remove_dir(d.join("Temp2"));
        let _ = std::fs::remove_dir(root.join("j"));
        cleanup(&d);
    }

    /// INV-15: プレビュー以後に増えた物・更新された物は消さない。ルートが無ければ 0 件(E-24)
    #[test]
    fn later_files_are_kept() {
        let d = base("later");
        let root = d.join("Temp");
        file(&root.join("a.tmp"), 10, 10);
        let l = list(Kind::UserTemp, &root.to_string_lossy(), now() - 7 * DAY as i64);
        file(&root.join("added.tmp"), 10, 10);
        std::fs::write(root.join("a.tmp"), b"changed").unwrap();
        let o = delete(&l, &AtomicU64::new(0));
        assert_eq!((o.deleted, o.other), (0, 1));
        assert!(root.join("a.tmp").exists() && root.join("added.tmp").exists());

        let none = list(Kind::CrashDumps, &d.join("nothing").to_string_lossy(), now());
        assert_eq!(none.summary, Summary::default());
        assert!(list(Kind::UserTemp, "C:\\", now()).summary.refused);
        assert!(user_temp_root().is_some() && crash_dumps_root().is_some());
        cleanup(&d);
    }
}
