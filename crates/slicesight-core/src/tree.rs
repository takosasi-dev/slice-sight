//! 走査結果の木と集計(D-5・D-6・D-9・FR-8〜FR-16)。
//! 1フォルダの一覧を Listing に分類し(クラウド・リンク・keep_min)、Tree::fill で木につないで祖先へ合計を足す。
//! 大きなファイルの上位・treemap の材料・CSV もここ(サイズの基準はその場で選ぶので走査し直さない。FR-11)。

use crate::settings::SizeBasis;

pub const REPARSE_MOUNT_POINT: u32 = 0xA000_0003;
pub const REPARSE_SYMLINK: u32 = 0xA000_000C;
pub const ATTR_DIRECTORY: u32 = 0x10;
pub const ATTR_REPARSE_POINT: u32 = 0x400;
pub const ATTR_RECALL_ON_OPEN: u32 = 0x4_0000;
pub const ATTR_RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
/// アクセスできなかったフォルダを名前つきで残す数(FR-10)
pub const DENIED_TOP: usize = 20;
/// 大きなファイルの一覧の件数(FR-14)
pub const TOP_FILES: usize = 100;
const NONE: u32 = u32::MAX;

/// 件数と両方のサイズ(D-5)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sizes {
    pub files: u64,
    pub allocated: u64,
    pub logical: u64,
}

impl Sizes {
    pub fn get(&self, basis: SizeBasis) -> u64 {
        match basis {
            SizeBasis::Allocated => self.allocated,
            SizeBasis::Logical => self.logical,
        }
    }
    fn add(&mut self, o: Sizes) {
        self.files += o.files;
        self.allocated += o.allocated;
        self.logical += o.logical;
    }
}

/// keep_min 以上で個別に持つファイル
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileItem {
    pub name: String,
    pub allocated: u64,
    pub logical: u64,
}

impl FileItem {
    pub fn size(&self, basis: SizeBasis) -> u64 {
        match basis {
            SizeBasis::Allocated => self.allocated,
            SizeBasis::Logical => self.logical,
        }
    }
}

/// 一覧の1項目(名前は別に渡す。小さいファイルの名前は文字にしない)
#[derive(Clone, Copy, Debug, Default)]
pub struct RawEntry {
    pub attributes: u32,
    pub reparse_tag: u32,
    pub logical: u64,
    pub allocated: u64,
}

impl RawEntry {
    /// たどらないリンク(マウントポイントとシンボリックリンク。D-6)
    pub fn is_link(&self) -> bool {
        self.attributes & ATTR_REPARSE_POINT != 0 && matches!(self.reparse_tag, REPARSE_MOUNT_POINT | REPARSE_SYMLINK)
    }
    pub fn is_cloud(&self) -> bool {
        self.attributes & (ATTR_RECALL_ON_OPEN | ATTR_RECALL_ON_DATA_ACCESS) != 0
    }
}

/// 1フォルダの直下の一覧を分類した物
#[derive(Clone, Debug, Default)]
pub struct Listing {
    /// 入るフォルダ
    pub subdirs: Vec<String>,
    pub big: Vec<FileItem>,
    /// 直下の全ファイル(大きな物も含む)
    pub files: Sizes,
    /// keep_min 未満のファイルの合計
    pub small: Sizes,
    pub links: u64,
    /// クラウド上のみ(割り当ては 0 で数え、件数と論理サイズをここにも足す。FR-8)
    pub cloud: Sizes,
}

impl Listing {
    pub fn push(&mut self, e: &RawEntry, name: impl FnOnce() -> String, keep_min: u64) {
        if e.is_link() {
            self.links += 1;
            return;
        }
        if e.attributes & ATTR_DIRECTORY != 0 {
            self.subdirs.push(name());
            return;
        }
        let allocated = if e.is_cloud() { 0 } else { e.allocated };
        let one = Sizes { files: 1, allocated, logical: e.logical };
        if e.is_cloud() {
            self.cloud.add(one);
        }
        self.files.add(one);
        // 割り当てか論理のどちらかが keep_min 以上なら個別に持つ(どちらの基準の上位にも出せる)
        if allocated.max(e.logical) >= keep_min {
            self.big.push(FileItem { name: name(), allocated, logical: e.logical });
        } else {
            self.small.add(one);
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Node {
    pub name: String,
    pub parent: u32,
    pub children: Vec<u32>,
    pub big: Vec<FileItem>,
    pub small: Sizes,
    /// このフォルダの下の全部(再帰)
    pub total: Sizes,
    /// 開けなかった時の Win32 のエラー番号
    pub error: Option<u32>,
    /// 一覧を取り終えた
    pub filled: bool,
}

impl Node {
    pub fn parent(&self) -> Option<u32> {
        (self.parent != NONE).then_some(self.parent)
    }
}

/// 途中で止まった理由
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stop {
    Cancelled,
    VolumeGone,
}

/// treemap の1枚の中身
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Piece {
    Dir(u32),
    /// (フォルダ, big の番号)
    File(u32, u32),
    /// 小さいファイルの塊(件数)
    Small(u64),
}

/// 大きなファイルの一覧の1行
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TopFile {
    pub name: String,
    /// 置き場所のフォルダ(表示の形)
    pub dir: String,
    pub size: u64,
}

impl TopFile {
    pub fn path(&self) -> String {
        join(&self.dir, &self.name)
    }
}

/// 走査の結果。node 0 が対象のフォルダ
#[derive(Clone, Debug)]
pub struct Tree {
    /// 対象のパス(表示の形)
    pub root: String,
    pub keep_min: u64,
    pub nodes: Vec<Node>,
    /// 一覧を取り終えたフォルダの数
    pub dirs: u64,
    pub links: u64,
    pub cloud: Sizes,
    pub denied: u64,
    /// アクセスできなかったフォルダ(表示のパス, エラー番号)。浅い順に DENIED_TOP 件
    pub denied_top: Vec<(String, u32)>,
    pub stop: Option<Stop>,
    /// 中身が変わるたびに増える(画面の作り直しの目印)
    pub version: u64,
}

pub fn join(dir: &str, name: &str) -> String {
    if dir.ends_with('\\') { format!("{dir}{name}") } else { format!("{dir}\\{name}") }
}

impl Tree {
    pub fn new(root: &str, keep_min: u64) -> Tree {
        Tree {
            root: root.to_string(),
            keep_min,
            nodes: vec![Node { name: root.to_string(), parent: NONE, ..Default::default() }],
            dirs: 0,
            links: 0,
            cloud: Sizes::default(),
            denied: 0,
            denied_top: Vec::new(),
            stop: None,
            version: 0,
        }
    }

    pub fn total(&self) -> Sizes {
        self.nodes[0].total
    }

    /// フォルダ id の一覧の結果を入れる。子のフォルダの id を、listing.subdirs と同じ順で返す
    pub fn fill(&mut self, id: u32, listing: Listing, error: Option<u32>) -> Vec<u32> {
        self.version += 1;
        self.dirs += 1;
        self.links += listing.links;
        self.cloud.add(listing.cloud);
        if let Some(code) = error {
            self.denied += 1;
            let p = self.path(id);
            let depth = |s: &str| s.matches('\\').count();
            self.denied_top.push((p, code));
            self.denied_top.sort_by(|a, b| (depth(&a.0), &a.0).cmp(&(depth(&b.0), &b.0)));
            self.denied_top.truncate(DENIED_TOP);
        }
        let mut cur = id;
        while cur != NONE {
            let n = &mut self.nodes[cur as usize];
            n.total.add(listing.files);
            cur = n.parent;
        }
        let first = self.nodes.len() as u32;
        let ids: Vec<u32> = (first..first + listing.subdirs.len() as u32).collect();
        for name in listing.subdirs {
            self.nodes.push(Node { name, parent: id, ..Default::default() });
        }
        let n = &mut self.nodes[id as usize];
        n.children.extend_from_slice(&ids);
        n.big = listing.big;
        n.small = listing.small;
        n.error = error;
        n.filled = true;
        ids
    }

    /// 表示の形のパス
    pub fn path(&self, id: u32) -> String {
        let mut names = Vec::new();
        let mut cur = id;
        while cur != 0 && cur != NONE {
            let n = &self.nodes[cur as usize];
            names.push(n.name.as_str());
            cur = n.parent;
        }
        names.iter().rev().fold(self.root.clone(), |acc, n| join(&acc, n))
    }

    /// 根から id までの並び(パンくず)
    pub fn chain(&self, id: u32) -> Vec<u32> {
        let mut v = vec![id];
        let mut cur = id;
        while let Some(p) = self.nodes[cur as usize].parent() {
            v.push(p);
            cur = p;
        }
        v.reverse();
        v
    }

    /// 子のフォルダ(大きい順。同じなら名前の順)
    pub fn sorted_children(&self, id: u32, basis: SizeBasis) -> Vec<u32> {
        let mut c = self.nodes[id as usize].children.clone();
        c.sort_by(|a, b| {
            let (x, y) = (&self.nodes[*a as usize], &self.nodes[*b as usize]);
            y.total.get(basis).cmp(&x.total.get(basis)).then_with(|| x.name.cmp(&y.name))
        });
        c
    }

    /// treemap の材料: 直下のフォルダ・個別のファイル・小さいファイルの塊(大きい順。サイズ 0 は除く。FR-13)
    pub fn pieces(&self, id: u32, basis: SizeBasis) -> Vec<(u64, Piece)> {
        let n = &self.nodes[id as usize];
        let mut v: Vec<(u64, Piece)> = n.children.iter().map(|c| (self.nodes[*c as usize].total.get(basis), Piece::Dir(*c))).collect();
        v.extend(n.big.iter().enumerate().map(|(i, f)| (f.size(basis), Piece::File(id, i as u32))));
        if n.small.files > 0 {
            v.push((n.small.get(basis), Piece::Small(n.small.files)));
        }
        v.retain(|(s, _)| *s > 0);
        v.sort_by_key(|p| std::cmp::Reverse(p.0));
        v
    }

    /// 大きなファイルの上位 n 件(サイズの降順)。min 以上、exts が空でなければその拡張子だけ(FR-14)
    pub fn top_files(&self, basis: SizeBasis, min: u64, exts: &[String], n: usize) -> Vec<TopFile> {
        let mut c: Vec<(u64, u32, u32)> = Vec::new();
        for (id, node) in self.nodes.iter().enumerate() {
            for (i, f) in node.big.iter().enumerate() {
                let s = f.size(basis);
                if s >= min && ext_match(&f.name, exts) {
                    c.push((s, id as u32, i as u32));
                }
            }
        }
        let key = |a: &(u64, u32, u32)| (std::cmp::Reverse(a.0), a.1, a.2);
        if c.len() > n {
            c.select_nth_unstable_by_key(n, key);
            c.truncate(n);
        }
        c.sort_by_key(key);
        c.into_iter().map(|(size, id, i)| TopFile { name: self.nodes[id as usize].big[i as usize].name.clone(), dir: self.path(id), size }).collect()
    }
}

/// 「iso, .VHDX」→ ["iso", "vhdx"]
pub fn parse_exts(s: &str) -> Vec<String> {
    s.split(',').map(|e| e.trim().trim_start_matches('.').to_lowercase()).filter(|e| !e.is_empty()).collect()
}

fn ext_match(name: &str, exts: &[String]) -> bool {
    exts.is_empty() || name.rsplit_once('.').is_some_and(|(_, e)| exts.contains(&e.to_lowercase()))
}

/// 大きなファイルの CSV(FR-17。UTF-8 BOM・CRLF、列「順位,サイズ,パス」。サイズはバイト)
pub fn top_csv(rows: &[TopFile]) -> String {
    let mut s = String::from("\u{FEFF}順位,サイズ,パス\r\n");
    for (i, r) in rows.iter().enumerate() {
        let p = r.path();
        let p = if p.contains([',', '"', '\r', '\n']) { format!("\"{}\"", p.replace('"', "\"\"")) } else { p };
        s.push_str(&format!("{},{},{}\r\n", i + 1, r.size, p));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use SizeBasis::*;

    const K: u64 = 1024 * 1024;

    fn file(a: u64, l: u64) -> RawEntry {
        RawEntry { attributes: 0x20, reparse_tag: 0, logical: l, allocated: a }
    }
    fn dir() -> RawEntry {
        RawEntry { attributes: ATTR_DIRECTORY, ..Default::default() }
    }

    fn listing(items: &[(&str, RawEntry)]) -> Listing {
        let mut l = Listing::default();
        for (n, e) in items {
            l.push(e, || n.to_string(), K);
        }
        l
    }

    /// C:\T ─ a(大 3M・小 2件) ─ b(大 5M、圧縮で割り当て 1M)
    ///      └ 小1件
    fn sample() -> Tree {
        let mut t = Tree::new("C:\\T", K);
        let ids = t.fill(0, listing(&[("a", dir()), ("x.txt", file(4096, 100))]), None);
        let a = ids[0];
        let b = t.fill(a, listing(&[("b", dir()), ("big.iso", file(3 * K, 3 * K)), ("s1", file(4096, 10)), ("s2", file(8192, 5000))]), None)[0];
        t.fill(b, listing(&[("comp.vhdx", file(K, 5 * K))]), None);
        t
    }

    #[test]
    fn sums_up_to_ancestors() {
        let t = sample();
        assert_eq!(t.total(), Sizes { files: 5, allocated: 4096 + 3 * K + 4096 + 8192 + K, logical: 100 + 3 * K + 10 + 5000 + 5 * K });
        assert_eq!(t.nodes[1].total.files, 4);
        assert_eq!(t.nodes[1].small, Sizes { files: 2, allocated: 4096 + 8192, logical: 5010 });
        assert_eq!(t.nodes[1].big.len(), 1);
        assert_eq!(t.dirs, 3);
        assert_eq!(t.path(2), "C:\\T\\a\\b");
        assert_eq!(t.chain(2), [0, 1, 2]);
        assert_eq!(Tree::new("C:\\", K).path(0), "C:\\");
    }

    #[test]
    fn keep_min_by_either_size() {
        let l = listing(&[("under", file(K - 1, K - 1)), ("at", file(K, 10)), ("logical_only", file(4096, K))]);
        assert_eq!(l.big.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["at", "logical_only"]);
        assert_eq!(l.small.files, 1);
        assert_eq!(l.files.files, 3);
    }

    #[test]
    fn cloud_is_zero_allocated_and_counted_apart() {
        let mut c = file(64 * K, 64 * K);
        c.attributes |= ATTR_RECALL_ON_DATA_ACCESS | ATTR_REPARSE_POINT;
        c.reparse_tag = 0x9000_701A; // クラウドのタグは普通に扱う
        let mut o = file(4096, 100);
        o.attributes |= ATTR_RECALL_ON_OPEN;
        let mut t = Tree::new("C:\\", K);
        t.fill(0, listing(&[("c.bin", c), ("o.txt", o)]), None);
        assert_eq!(t.cloud, Sizes { files: 2, allocated: 0, logical: 64 * K + 100 });
        assert_eq!(t.total(), Sizes { files: 2, allocated: 0, logical: 64 * K + 100 });
        assert_eq!(t.links, 0);
        assert_eq!(t.nodes[0].big[0].allocated, 0);
    }

    #[test]
    fn links_not_followed_other_reparse_followed() {
        let rp = |mut e: RawEntry, tag| {
            e.attributes |= ATTR_REPARSE_POINT;
            e.reparse_tag = tag;
            e
        };
        // 0x400 が無ければタグがあってもリンクにしない
        let mut no_attr = dir();
        no_attr.reparse_tag = REPARSE_MOUNT_POINT;
        let l = listing(&[
            ("j", rp(dir(), REPARSE_MOUNT_POINT)),
            ("s", rp(file(0, 0), REPARSE_SYMLINK)),
            ("sd", rp(dir(), REPARSE_SYMLINK)),
            ("OneDrive", rp(dir(), 0x9000_601A)),
            ("d.dat", rp(file(4096, 2 * K), 0x8000_0013)),
            ("plain", no_attr),
        ]);
        assert_eq!(l.links, 3);
        assert_eq!(l.subdirs, ["OneDrive", "plain"]);
        assert_eq!(l.big.len(), 1);
        let mut t = Tree::new("C:\\", K);
        t.fill(0, l, None);
        assert_eq!(t.links, 3);
        assert_eq!(t.nodes.len(), 3);
    }

    #[test]
    fn denied_count_and_top_20_shallow_first() {
        let mut t = Tree::new("C:\\", K);
        let names: Vec<String> = (0..30).map(|i| format!("d{i:02}")).collect();
        let ids = t.fill(0, Listing { subdirs: names, ..Default::default() }, None);
        let deep = t.fill(ids[0], listing(&[("deep", dir())]), None)[0];
        t.fill(deep, Listing::default(), Some(5));
        for id in &ids[1..] {
            t.fill(*id, Listing::default(), Some(5));
        }
        assert_eq!(t.denied, 30);
        assert_eq!(t.denied_top.len(), 20);
        assert_eq!(t.denied_top[0], ("C:\\d01".to_string(), 5));
        assert!(t.denied_top.iter().all(|(p, _)| !p.contains("deep")));
    }

    #[test]
    fn top_files_order_filter_and_basis_switch() {
        let t = sample();
        let all = t.top_files(Allocated, K, &[], TOP_FILES);
        assert_eq!(all.iter().map(|f| f.name.as_str()).collect::<Vec<_>>(), ["big.iso", "comp.vhdx"]);
        assert_eq!(all[1].path(), "C:\\T\\a\\b\\comp.vhdx");
        // 基準の切り替え(走査し直さない。FR-11): 論理では圧縮のファイルが上
        let lg = t.top_files(Logical, K, &[], TOP_FILES);
        assert_eq!(lg[0].name, "comp.vhdx");
        assert_eq!(lg[0].size, 5 * K);
        // 最小サイズ
        assert_eq!(t.top_files(Allocated, 2 * K, &[], TOP_FILES).len(), 1);
        // 拡張子(大文字・点つきも)
        let e = parse_exts(" .VHDX ,, iso2");
        assert_eq!(e, ["vhdx", "iso2"]);
        assert_eq!(t.top_files(Allocated, K, &e, TOP_FILES)[0].name, "comp.vhdx");
        assert!(t.top_files(Allocated, K, &parse_exts("txt"), TOP_FILES).is_empty());
    }

    #[test]
    fn top_100_of_many() {
        let mut t = Tree::new("D:\\", K);
        let mut l = Listing::default();
        for i in 0..250u64 {
            l.push(&file(K + i * 7919 % 1000 * 4096, K), || format!("f{i}.bin"), K);
        }
        t.fill(0, l, None);
        let top = t.top_files(Allocated, K, &[], TOP_FILES);
        assert_eq!(top.len(), 100);
        let mut sizes: Vec<u64> = t.nodes[0].big.iter().map(|f| f.allocated).collect();
        sizes.sort_unstable_by(|a, b| b.cmp(a));
        assert_eq!(top.iter().map(|f| f.size).collect::<Vec<_>>(), sizes[..100]);
    }

    #[test]
    fn pieces_and_csv() {
        let t = sample();
        let p = t.pieces(1, Allocated);
        assert_eq!(p[0], (3 * K, Piece::File(1, 0)));
        assert_eq!(p[1], (K, Piece::Dir(2)));
        assert_eq!(p[2], (4096 + 8192, Piece::Small(2)));
        let rows = vec![TopFile { name: "a,b.iso".into(), dir: "C:\\x \"y\"".into(), size: 10 }, TopFile { name: "c".into(), dir: "D:\\".into(), size: 5 }];
        assert_eq!(top_csv(&rows), "\u{FEFF}順位,サイズ,パス\r\n1,10,\"C:\\x \"\"y\"\"\\a,b.iso\"\r\n2,5,D:\\c\r\n");
    }
}
