//! 掃除の種類・境の時刻・許可ルートの下かの文字列の判定・プレビューと結果の集計の形(§9.6・INV-11・INV-15)。
//! v1 の種類は一般権限でできる3つだけ(§13 Q-13 で (b))。ファイルを触るのは win::cleanup。
//! 判定は文字列だけで行う(大文字小文字を区別しない・`\\?\` の有無をそろえる・`..` を含む物とルートそのものは不可)。

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    UserTemp,
    RecycleBin,
    CrashDumps,
}

impl Kind {
    pub const ALL: [Kind; 3] = [Kind::UserTemp, Kind::RecycleBin, Kind::CrashDumps];
    pub fn label(self) -> &'static str {
        match self {
            Kind::UserTemp => "ユーザーの一時ファイル",
            Kind::RecycleBin => "ごみ箱",
            Kind::CrashDumps => "クラッシュダンプ",
        }
    }
}

/// 境の時刻(UNIX 秒) = プレビューを作った時刻 − N 日(FR-31)
pub fn cutoff_unix(preview_at: i64, days: u32) -> i64 {
    preview_at - days as i64 * 86_400
}

/// UNIX 秒 → FILETIME(100 ナノ秒、1601 年から)。比較は FILETIME のまま行う
pub fn unix_to_filetime(u: i64) -> u64 {
    ((u + 11_644_473_600).max(0) as u64) * 10_000_000
}

/// 比べるための形: `\\?\` を外し、`/` を `\` に、末尾の `\` を外し、小文字に
pub fn norm(p: &str) -> String {
    let p = p.replace('/', "\\");
    let p = p.strip_prefix("\\\\?\\").unwrap_or(&p);
    p.trim_end_matches('\\').to_lowercase()
}

fn has_dots(p: &str) -> bool {
    p.split('\\').any(|c| c == ".." || c == ".")
}

/// path が root の下にあるか(root そのものは不可)
pub fn is_under(root: &str, path: &str) -> bool {
    let (r, p) = (norm(root), norm(path));
    !r.is_empty() && !has_dots(&r) && !has_dots(&p) && p.len() > r.len() + 1 && p.starts_with(&r) && p.as_bytes()[r.len()] == b'\\'
}

/// 許可ルートとして使ってよいか。ドライブ文字から始まる絶対パスで、ドライブのルートではなく、`..` を含まない。
/// ユーザーの一時ファイルは、最後のフォルダ名が temp か tmp の時だけ(TEMP がホームなどに向いていた時に広く消さないため)
pub fn root_ok(kind: Kind, root: &str) -> bool {
    let r = norm(root);
    let b = r.as_bytes();
    if b.len() < 4 || !b[0].is_ascii_alphabetic() || b[1] != b':' || b[2] != b'\\' || has_dots(&r) || r.contains("\\\\") {
        return false;
    }
    match kind {
        Kind::UserTemp => matches!(r.rsplit('\\').next(), Some("temp" | "tmp")),
        _ => true,
    }
}

/// 1つの種類のプレビュー(FR-29・FR-33)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Summary {
    /// 消す対象のファイルの件数(フォルダは消すが数えない)
    pub count: u64,
    pub bytes: u64,
    /// 再解析ポイント(入らず消さず数える)
    pub links: u64,
    /// 許可ルート自体が再解析ポイント(この種類は中止。INV-11)
    pub root_link: bool,
    /// 許可ルートとして使えない場所(root_ok が偽)
    pub refused: bool,
}

/// 消せなかった理由(FR-32)
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Skip {
    InUse,
    Denied,
    Other,
}

impl Skip {
    /// Win32 のエラー番号から(32 = ERROR_SHARING_VIOLATION、5 = ERROR_ACCESS_DENIED)
    pub fn from_code(code: u32) -> Skip {
        match code {
            32 | 33 => Skip::InUse,
            5 => Skip::Denied,
            _ => Skip::Other,
        }
    }
}

/// 掃除の結果(FR-32・FR-34)
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub deleted: u64,
    pub bytes: u64,
    pub in_use: u64,
    pub denied: u64,
    pub other: u64,
    pub links: u64,
}

impl Outcome {
    pub fn skip(&mut self, s: Skip) {
        match s {
            Skip::InUse => self.in_use += 1,
            Skip::Denied => self.denied += 1,
            Skip::Other => self.other += 1,
        }
    }
    pub fn skipped(&self) -> u64 {
        self.in_use + self.denied + self.other
    }
    pub fn add(&mut self, o: &Outcome) {
        self.deleted += o.deleted;
        self.bytes += o.bytes;
        self.in_use += o.in_use;
        self.denied += o.denied;
        self.other += o.other;
        self.links += o.links;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn under_root() {
        let r = "C:\\Users\\u\\AppData\\Local\\Temp\\";
        assert!(is_under(r, "C:\\Users\\u\\AppData\\Local\\Temp\\a.txt"));
        assert!(is_under(r, "\\\\?\\c:\\users\\U\\appdata\\local\\temp\\x\\y"));
        assert!(is_under("\\\\?\\C:\\T", "C:/T/a"));
        assert!(!is_under(r, r)); // ルートそのもの
        assert!(!is_under(r, "C:\\Users\\u\\AppData\\Local\\Temp"));
        assert!(!is_under("C:\\Temp", "C:\\Temp2\\x")); // 区切りの境
        assert!(!is_under(r, "C:\\Users\\u\\AppData\\Local\\Temp\\..\\x"));
        assert!(!is_under(r, "C:\\Users\\u\\AppData\\Local\\Temp\\.\\x"));
        assert!(!is_under("", "C:\\x"));
        assert!(!is_under("C:\\T\\..", "C:\\T\\..\\x"));
    }

    #[test]
    fn roots() {
        assert!(root_ok(Kind::UserTemp, "C:\\Users\\u\\AppData\\Local\\Temp\\"));
        assert!(root_ok(Kind::UserTemp, "\\\\?\\D:\\tmp"));
        assert!(!root_ok(Kind::UserTemp, "C:\\"));
        assert!(!root_ok(Kind::UserTemp, "C:\\Users\\u")); // temp でない
        assert!(!root_ok(Kind::UserTemp, "C:\\x\\..\\Temp"));
        assert!(!root_ok(Kind::UserTemp, "\\\\srv\\share\\Temp"));
        assert!(root_ok(Kind::CrashDumps, "C:\\Users\\u\\AppData\\Local\\CrashDumps"));
        assert!(!root_ok(Kind::CrashDumps, "D:"));
    }

    #[test]
    fn times_and_outcome() {
        assert_eq!(cutoff_unix(1_000_000, 7), 1_000_000 - 7 * 86_400);
        assert_eq!(unix_to_filetime(0), 116_444_736_000_000_000);
        assert_eq!(Skip::from_code(32), Skip::InUse);
        assert_eq!(Skip::from_code(5), Skip::Denied);
        assert_eq!(Skip::from_code(2), Skip::Other);
        let mut o = Outcome::default();
        o.skip(Skip::InUse);
        o.skip(Skip::Other);
        let mut t = Outcome { deleted: 3, ..Default::default() };
        t.add(&o);
        assert_eq!((t.deleted, t.skipped()), (3, 2));
    }
}
