//! ディレクトリの列挙(中身を読まない。INV-10)。
//! フォルダだけを CreateFileW で開き、GetFileInformationByHandleEx(FileIdExtdDirectoryInfo。使えない時は FileFull)で一覧を取る。
//! 複数のスレッドが LIFO の作業の列から取り、結果を共有の Tree に入れる。中止の印は1回の一覧の取得ごとに見る。

use crate::util::{pcwstr, wide, win32_code};
use slicesight_core::tree::{Listing, RawEntry, Stop, Tree, join};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::JoinHandle;
use std::time::Duration;
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::Storage::FileSystem::{
    CreateFileW, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_FULL_DIR_INFO, FILE_ID_EXTD_DIR_INFO, FILE_INFO_BY_HANDLE_CLASS, FILE_LIST_DIRECTORY,
    FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, FileFullDirectoryInfo, FileFullDirectoryRestartInfo, FileIdExtdDirectoryInfo, FileIdExtdDirectoryRestartInfo,
    GetFileAttributesW, GetFileInformationByHandleEx, OPEN_EXISTING,
};
use windows::Win32::System::Threading::{GetCurrentThread, SetThreadPriority, THREAD_MODE_BACKGROUND_BEGIN};

/// 走査のスレッド数の既定(D-10。設定の欄は無い)
pub const THREADS: usize = 4;
const INVALID_FILE_ATTRIBUTES: u32 = u32::MAX;
const ATTR_DIRECTORY: u32 = 0x10;

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub threads: usize,
    /// 走査のスレッドをバックグラウンドモードにする(settings.scan_background)
    pub background: bool,
    pub keep_min: u64,
    /// 試験用: 最初から FileFullDirectoryInfo を使う(FAT などでの切り替えの経路)
    pub full_info: bool,
}

impl Options {
    pub fn new(keep_min: u64, background: bool) -> Options {
        Options { threads: THREADS, background, keep_min, full_info: false }
    }
}

/// `\\?\` つきの絶対パス(E-6)。末尾の `\` はドライブの直下だけ残す
pub fn long_path(p: &str) -> String {
    let p = p.trim().replace('/', "\\");
    let mut s = if p.starts_with("\\\\?\\") {
        p
    } else if let Some(rest) = p.strip_prefix("\\\\") {
        format!("\\\\?\\UNC\\{rest}")
    } else {
        let abs = std::path::absolute(&p).map(|a| a.to_string_lossy().into_owned()).unwrap_or(p);
        format!("\\\\?\\{abs}")
    };
    while s.ends_with('\\') && !is_drive_root(&s) {
        s.pop();
    }
    if s.len() == 6 && s.ends_with(':') {
        s.push('\\');
    }
    s
}

fn is_drive_root(long: &str) -> bool {
    long.len() == 7 && long.as_bytes()[5] == b':' && long.ends_with('\\')
}

/// ボリュームの直下(`\\?\C:\`)。ドライブ文字が無ければそのまま
fn volume_root(long: &str) -> String {
    if long.len() >= 7 && long.as_bytes()[5] == b':' { long[..7].to_string() } else { long.to_string() }
}

/// フォルダとして在るか(GetFileAttributesW。開かない)
pub fn is_dir(p: &str) -> bool {
    let w = wide(&long_path(p));
    // SAFETY: w は 0 で終わる。属性を読むだけ
    let a = unsafe { GetFileAttributesW(pcwstr(&w)) };
    a != INVALID_FILE_ATTRIBUTES && a & ATTR_DIRECTORY != 0
}

struct Queue {
    items: Vec<(u32, String)>,
    busy: usize,
}

struct Inner {
    tree: Arc<Mutex<Tree>>,
    queue: Mutex<Queue>,
    cv: Condvar,
    cancel: AtomicBool,
    current: Mutex<String>,
    volume_root: String,
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 走査中の1回分。Drop で中止して待つ
pub struct Scan {
    inner: Arc<Inner>,
    threads: Vec<JoinHandle<()>>,
}

impl Scan {
    pub fn start(target: &str, opt: Options) -> Scan {
        let long = long_path(target);
        let tree = Arc::new(Mutex::new(Tree::new(&crate::sys::display_path(&long), opt.keep_min)));
        let inner = Arc::new(Inner {
            tree,
            queue: Mutex::new(Queue { items: vec![(0, long.clone())], busy: 0 }),
            cv: Condvar::new(),
            cancel: AtomicBool::new(false),
            current: Mutex::new(String::new()),
            volume_root: volume_root(&long),
        });
        let threads = (0..opt.threads.max(1))
            .map(|_| {
                let inner = inner.clone();
                std::thread::spawn(move || worker(&inner, opt))
            })
            .collect();
        Scan { inner, threads }
    }

    /// 途中の結果も見られる木(画面は1秒ごとに読む)
    pub fn tree(&self) -> Arc<Mutex<Tree>> {
        self.inner.tree.clone()
    }

    /// 中止(1秒以内に止まる)。止めた結果には「途中まで」の印が付く
    pub fn cancel(&self) {
        if !self.finished() {
            lock(&self.inner.tree).stop.get_or_insert(Stop::Cancelled);
            self.inner.cancel.store(true, Ordering::SeqCst);
            self.inner.cv.notify_all();
        }
    }

    pub fn finished(&self) -> bool {
        self.threads.iter().all(|t| t.is_finished())
    }

    /// 今見ているフォルダ(表示の形)
    pub fn current(&self) -> String {
        crate::sys::display_path(&lock(&self.inner.current))
    }

    /// 終わるまで待って木を返す
    pub fn wait(mut self) -> Tree {
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        lock(&self.inner.tree).clone()
    }
}

impl Drop for Scan {
    fn drop(&mut self) {
        self.inner.cancel.store(true, Ordering::SeqCst);
        self.inner.cv.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

/// 終わるまで走査する(試験用)
pub fn run(target: &str, opt: Options) -> Tree {
    Scan::start(target, opt).wait()
}

fn worker(inner: &Inner, opt: Options) {
    if opt.background {
        // SAFETY: 自分のスレッドの擬似ハンドルに優先度を付けるだけ
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN);
        }
    }
    let mut buf = vec![0u64; 64 * 1024 / 8];
    loop {
        let (id, path) = {
            let mut q = lock(&inner.queue);
            loop {
                if inner.cancel.load(Ordering::SeqCst) {
                    return;
                }
                if let Some(w) = q.items.pop() {
                    q.busy += 1;
                    break w;
                }
                if q.busy == 0 {
                    inner.cv.notify_all();
                    return;
                }
                q = inner.cv.wait_timeout(q, Duration::from_millis(200)).unwrap_or_else(|e| e.into_inner()).0;
            }
        };
        lock(&inner.current).clone_from(&path);
        let (listing, error) = list_dir(&path, &mut buf, &opt, &inner.cancel);
        if let Some(code) = error
            && code != 5
        {
            // 開けなかった時だけ、ボリュームごと消えたかを確かめる(E-4)
            let w = wide(&inner.volume_root);
            // SAFETY: w は 0 で終わる。属性を読むだけ
            if unsafe { GetFileAttributesW(pcwstr(&w)) } == INVALID_FILE_ATTRIBUTES {
                lock(&inner.tree).stop = Some(Stop::VolumeGone);
                inner.cancel.store(true, Ordering::SeqCst);
            }
        }
        let child_paths: Vec<String> = listing.subdirs.iter().map(|n| join(&path, n)).collect();
        let ids = lock(&inner.tree).fill(id, listing, error);
        let mut q = lock(&inner.queue);
        q.items.extend(ids.into_iter().zip(child_paths));
        q.busy -= 1;
        drop(q);
        inner.cv.notify_all();
    }
}

struct Handle(HANDLE);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: CreateFileW が返した有効なハンドルを1回だけ閉じる
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

/// 1つのフォルダの直下を分類する。開けない・途中で読めない時はエラー番号(そこまでの結果は返す)
fn list_dir(path: &str, buf: &mut [u64], opt: &Options, cancel: &AtomicBool) -> (Listing, Option<u32>) {
    let w = wide(path);
    // SAFETY: w は 0 で終わる。ディレクトリだけを一覧の権限で開く(中身は読まない。INV-10)
    let h = unsafe {
        CreateFileW(
            pcwstr(&w),
            FILE_LIST_DIRECTORY.0,
            FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            None,
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT,
            None,
        )
    };
    let h = match h {
        Ok(h) => Handle(h),
        Err(e) => return (Listing::default(), Some(win32_code(&e))),
    };
    let mut l = Listing::default();
    let mut full = opt.full_info;
    let mut first = true;
    while !cancel.load(Ordering::Relaxed) {
        let class: FILE_INFO_BY_HANDLE_CLASS = match (full, first) {
            (false, true) => FileIdExtdDirectoryRestartInfo,
            (false, false) => FileIdExtdDirectoryInfo,
            (true, true) => FileFullDirectoryRestartInfo,
            (true, false) => FileFullDirectoryInfo,
        };
        // SAFETY: buf は 8 バイト境界の書ける領域で、大きさをバイトで渡す
        let r = unsafe { GetFileInformationByHandleEx(h.0, class, buf.as_mut_ptr().cast(), (buf.len() * 8) as u32) };
        if let Err(e) = r {
            match win32_code(&e) {
                // 終わり(空のフォルダは 2 を返すことがある)
                18 | 2 => break,
                // この情報クラスに対応しないファイルシステム(FAT など)は FileFull で取り直す
                1 | 50 | 87 | 124 if first && !full => {
                    full = true;
                    continue;
                }
                c => return (l, Some(c)),
            }
        }
        first = false;
        // SAFETY: 成功した呼び出しが buf に書いた項目の並びを、NextEntryOffset に従って読む
        unsafe { parse(buf, full, opt.keep_min, &mut l) };
    }
    (l, None)
}

/// 一覧の項目を読む。項目は 8 バイト境界に並ぶ(FileName は 2 バイト境界)
///
/// # Safety
/// buf は GetFileInformationByHandleEx が成功して書いた FILE_ID_EXTD_DIR_INFO(full なら FILE_FULL_DIR_INFO)の並び
unsafe fn parse(buf: &[u64], full: bool, keep_min: u64, l: &mut Listing) {
    use std::mem::offset_of;
    type X = FILE_ID_EXTD_DIR_INFO;
    type F = FILE_FULL_DIR_INFO;
    let base = buf.as_ptr().cast::<u8>();
    let end = buf.len() * 8;
    let (tag_off, name_off) = if full { (offset_of!(F, EaSize), offset_of!(F, FileName)) } else { (offset_of!(X, ReparsePointTag), offset_of!(X, FileName)) };
    let mut off = 0usize;
    while off + name_off <= end {
        // SAFETY: off + name_off は buf の中。各欄は読める位置にあり、名前は長さを確かめてから読む
        unsafe {
            let p = base.add(off);
            let rd32 = |o: usize| p.add(o).cast::<u32>().read_unaligned();
            let rd64 = |o: usize| p.add(o).cast::<i64>().read_unaligned();
            let next = rd32(offset_of!(X, NextEntryOffset)) as usize;
            let name_len = rd32(offset_of!(X, FileNameLength)) as usize / 2;
            if off + name_off + name_len * 2 > end {
                break;
            }
            let name = std::slice::from_raw_parts(p.add(name_off).cast::<u16>(), name_len);
            if name != [0x2E] && name != [0x2E, 0x2E] {
                let attributes = rd32(offset_of!(X, FileAttributes));
                let e = RawEntry {
                    attributes,
                    reparse_tag: if attributes & 0x400 != 0 { rd32(tag_off) } else { 0 },
                    logical: rd64(offset_of!(X, EndOfFile)).max(0) as u64,
                    allocated: rd64(offset_of!(X, AllocationSize)).max(0) as u64,
                };
                l.push(&e, || String::from_utf16_lossy(name), keep_min);
            }
            if next == 0 {
                break;
            }
            off += next;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::{Path, PathBuf};
    use std::process::Command;
    use std::time::Instant;

    const K: u64 = 1024 * 1024;

    /// この試験だけの一時フォルダ(終わりに自分で消す)
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(name: &str) -> Tmp {
            let p = std::env::temp_dir().join(format!("slicesight-c-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&p);
            std::fs::create_dir_all(&p).unwrap();
            Tmp(p)
        }
        fn s(&self) -> String {
            self.0.to_string_lossy().into_owned()
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            // リンクを先に外してから消す(リンクの先を消さない)
            for l in &["A\\toB", "B\\toA", "sym"] {
                let _ = std::fs::remove_dir(self.0.join(l));
            }
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn mklink(args: &[&str]) -> bool {
        Command::new("cmd").arg("/c").arg("mklink").args(args).output().is_ok_and(|o| o.status.success())
    }

    fn write(p: &Path, n: usize) {
        std::fs::write(p, vec![b'x'; n]).unwrap();
    }

    fn opt(full: bool) -> Options {
        Options { threads: 3, background: true, keep_min: K, full_info: full }
    }

    #[test]
    fn paths() {
        assert_eq!(long_path("C:\\Users\\"), "\\\\?\\C:\\Users");
        assert_eq!(long_path("C:"), "\\\\?\\C:\\");
        assert_eq!(long_path("C:\\"), "\\\\?\\C:\\");
        assert_eq!(long_path("D:/a/b"), "\\\\?\\D:\\a\\b");
        assert_eq!(long_path("\\\\srv\\s\\x"), "\\\\?\\UNC\\srv\\s\\x");
        assert_eq!(volume_root("\\\\?\\C:\\Users"), "\\\\?\\C:\\");
        assert!(is_dir(&std::env::temp_dir().to_string_lossy()));
    }

    #[test]
    fn known_tree_counts_match() {
        let t = Tmp::new("known");
        let r = &t.0;
        for d in ["a", "b\\c", "empty"] {
            std::fs::create_dir_all(r.join(d)).unwrap();
        }
        write(&r.join("f0"), 1);
        write(&r.join("a\\big.bin"), 2 * K as usize);
        write(&r.join("a\\f2.txt"), 10);
        write(&r.join("b\\c\\f3"), 100);
        for full in [false, true] {
            let tree = run(&t.s(), opt(full));
            let tot = tree.total();
            assert_eq!(tot.files, 4, "full={full}");
            assert_eq!(tot.logical, 1 + 2 * K + 10 + 100);
            assert!(tot.allocated >= 2 * K);
            assert_eq!(tree.dirs, 5);
            assert_eq!(tree.denied, 0, "空のフォルダを拒否と数えない");
            assert_eq!(tree.stop, None);
            assert_eq!(tree.root, t.s());
            let top = tree.top_files(slicesight_core::settings::SizeBasis::Logical, K, &[], 100);
            assert_eq!(top.len(), 1);
            assert_eq!(top[0].path(), format!("{}\\a\\big.bin", t.s()));
        }
    }

    #[test]
    fn junction_loop_ends_and_counts_links() {
        let t = Tmp::new("junction");
        let r = &t.0;
        std::fs::create_dir_all(r.join("A")).unwrap();
        std::fs::create_dir_all(r.join("B")).unwrap();
        write(&r.join("A\\a.txt"), 10);
        write(&r.join("B\\b.txt"), 20);
        let (a, b) = (r.join("A").to_string_lossy().into_owned(), r.join("B").to_string_lossy().into_owned());
        assert!(mklink(&["/J", &format!("{a}\\toB"), &b]), "ジャンクションを作れない");
        assert!(mklink(&["/J", &format!("{b}\\toA"), &a]));
        let sym = mklink(&["/D", &r.join("sym").to_string_lossy(), &a]);
        for full in [false, true] {
            let tree = run(&t.s(), opt(full));
            assert_eq!(tree.total().files, 2, "二重に数えない full={full}");
            assert_eq!(tree.total().logical, 30);
            assert_eq!(tree.links, if sym { 3 } else { 2 }, "full={full}");
            assert_eq!(tree.dirs, 3);
        }
        if !sym {
            eprintln!("シンボリックリンクは作れなかった(権限)ので飛ばした");
        }
    }

    #[test]
    fn cancel_stops_within_a_second() {
        let t = Tmp::new("cancel");
        for i in 0..1500 {
            let d = t.0.join(format!("d{:02}\\e{i}", i % 30));
            std::fs::create_dir_all(&d).unwrap();
        }
        let s = Scan::start(&t.s(), Options { threads: 1, ..opt(false) });
        std::thread::sleep(Duration::from_millis(5));
        let t0 = Instant::now();
        s.cancel();
        let tree = s.wait();
        assert!(t0.elapsed() < Duration::from_secs(1), "{:?}", t0.elapsed());
        if tree.dirs < 1531 {
            assert_eq!(tree.stop, Some(Stop::Cancelled));
        }
    }

    #[test]
    fn compressed_file_allocated_below_logical() {
        let t = Tmp::new("compact");
        let f = t.0.join("zeros.bin");
        std::fs::write(&f, vec![0u8; 4 * K as usize]).unwrap();
        let ok = Command::new("compact").args(["/c", "/q"]).arg(&f).output().is_ok_and(|o| o.status.success());
        if !ok {
            eprintln!("compact が使えないので飛ばした");
            return;
        }
        let tree = run(&t.s(), opt(false));
        let file = &tree.nodes[0].big[0];
        assert_eq!(file.logical, 4 * K);
        assert!(file.allocated < file.logical, "割り当て {} 論理 {}", file.allocated, file.logical);
    }

    #[test]
    fn missing_target_is_counted_unreadable() {
        let t = Tmp::new("missing");
        let tree = run(&t.0.join("nothing").to_string_lossy(), opt(false));
        assert_eq!(tree.denied, 1);
        assert_eq!(tree.denied_top[0].1, 2);
        assert_eq!(tree.stop, None);
    }

    /// 小さな実物のフォルダを1回(速さの目安を出す)
    #[test]
    fn real_small_folder() {
        let root = format!("{}\\Web", std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()));
        if !is_dir(&root) {
            return;
        }
        let t0 = Instant::now();
        let tree = run(&root, Options::new(K, true));
        eprintln!("{root}: {} ファイル {} フォルダ {} バイト {:?}", tree.total().files, tree.dirs, tree.total().allocated, t0.elapsed());
        assert!(tree.dirs >= 1 && tree.total().files > 0);
    }
}
