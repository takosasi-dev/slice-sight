//! サイズの範囲と MiB の丸め(縮小・拡張・新規作成。画面設計書 §9 の入力の窓・仕様書 §9.2)。
//! 範囲は MiB の整数で持ち、外なら「{下限} MiB 以上、{上限} MiB 以下で入力してください」。
//! 結果の照合の許容(R2_TOL_MIB)もここ。値は仮置き(docs/DECISIONS-b.md)。

use crate::storage::SupportedSize;
use crate::units;

pub const MIB: u64 = 1024 * 1024;
/// 新規作成の最小(仮置き。§13 Q-10)
pub const CREATE_MIN_MIB: u64 = 100;
/// CreatePartition の Alignment(§9.2)
pub const ALIGN: u32 = 1_048_576;
/// 縮小・拡張・新規作成の後、取り直したサイズが指定より小さくてよい幅(R-2 の {{R2_TOL_MIB}}。仮置き)
pub const R2_TOL_MIB: u64 = 8;

/// MiB の整数の範囲(両端を含む)。lo > hi なら空
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Range {
    pub lo: u64,
    pub hi: u64,
}

impl Range {
    pub fn is_empty(&self) -> bool {
        self.lo > self.hi
    }
    pub fn contains(&self, mib: u64) -> bool {
        self.lo <= mib && mib <= self.hi
    }
    /// 範囲の外の時に欄の下に出す文
    pub fn message(&self) -> String {
        format!("{} MiB 以上、{} MiB 以下で入力してください", units::count(self.lo), units::count(self.hi))
    }
}

/// 縮小: 下限は SizeMin を MiB に切り上げ、上限は 現在 − 1 MiB
pub fn shrink(current: u64, s: SupportedSize) -> Range {
    Range { lo: s.min.div_ceil(MIB), hi: current.saturating_sub(MIB) / MIB }
}

/// 拡張: 下限は 現在 + 1 MiB(MiB に切り上げ)、上限は SizeMax を MiB に切り下げ
pub fn extend(current: u64, s: SupportedSize) -> Range {
    Range { lo: (current + MIB).div_ceil(MIB), hi: s.max / MIB }
}

/// 新規作成の位置と範囲
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CreateSpot {
    /// 未割り当ての開始を 1 MiB の倍数へ切り上げた値(CreatePartition の Offset)
    pub offset: u64,
    pub range: Range,
}

/// 新規作成: Size の上限は min(隙間の残り, LargestFreeExtent) を MiB に切り下げ、下限は 100 MiB
pub fn create(free_offset: u64, free_size: u64, largest_free_extent: u64) -> CreateSpot {
    let offset = free_offset.div_ceil(MIB) * MIB;
    let room = (free_offset + free_size).saturating_sub(offset);
    CreateSpot { offset, range: Range { lo: CREATE_MIN_MIB, hi: room.min(largest_free_extent) / MIB } }
}

/// 取り直したサイズが指定どおりか(指定以下で、差が R2_TOL_MIB 以内。§9.2 の表)
pub fn size_matches(wanted: u64, got: u64) -> bool {
    got <= wanted && wanted - got <= R2_TOL_MIB * MIB
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shrink_and_extend_round_inward() {
        let s = SupportedSize { min: 300 * MIB + 1, max: 2000 * MIB + MIB / 2 };
        assert_eq!(shrink(1024 * MIB, s), Range { lo: 301, hi: 1023 });
        assert_eq!(extend(1024 * MIB, s), Range { lo: 1025, hi: 2000 });
        // 端数のある現在のサイズ
        assert_eq!(shrink(1024 * MIB + 10, s).hi, 1023);
        assert_eq!(extend(1024 * MIB + 10, s).lo, 1026);
        // 縮小できない・拡張できない
        let none = SupportedSize { min: 1024 * MIB, max: 1024 * MIB };
        assert!(shrink(1024 * MIB, none).is_empty());
        assert!(extend(1024 * MIB, none).is_empty());
    }

    #[test]
    fn create_aligns_offset_and_caps_size() {
        let c = create(17_408, 500 * MIB, u64::MAX);
        assert_eq!(c.offset, MIB);
        assert_eq!(c.range, Range { lo: 100, hi: 499 });
        assert_eq!(create(2 * MIB, 500 * MIB, 300 * MIB + 5).range.hi, 300);
        assert!(create(MIB, 99 * MIB, u64::MAX).range.is_empty());
        assert!(!create(MIB, 100 * MIB, u64::MAX).range.is_empty());
    }

    #[test]
    fn message_and_tolerance() {
        assert_eq!(Range { lo: 301, hi: 1023 }.message(), "301 MiB 以上、1,023 MiB 以下で入力してください");
        assert!(Range { lo: 1, hi: 3 }.contains(3) && !Range { lo: 1, hi: 3 }.contains(4));
        assert!(size_matches(800 * MIB, 800 * MIB));
        assert!(size_matches(800 * MIB, 792 * MIB));
        assert!(!size_matches(800 * MIB, 791 * MIB));
        assert!(!size_matches(800 * MIB, 800 * MIB + 1));
    }
}
