//! 配置図の計算(仕様書 §9.3)。パーティションを開始位置の順に並べ、1 MiB 以上の隙間を未割り当て領域にする。
//! 開始位置は MSFT_Partition.Offset を使う(この PC の実物にある。Win32_DiskPartition との突き合わせは不要になった)。
//! 幅はサイズの割合で、1項目の最小幅を持たせ、足りない分は広い項目から比例で引く。

use crate::model::{Partition, Snapshot};

pub const MIB: u64 = 1024 * 1024;
/// 1項目の最小幅(ピクセル)
pub const MIN_WIDTH: f32 = 24.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Segment {
    /// snapshot.partitions の添字
    Partition { index: usize, offset: u64, size: u64 },
    Free { offset: u64, size: u64 },
}

impl Segment {
    pub fn offset(&self) -> u64 {
        match self {
            Segment::Partition { offset, .. } | Segment::Free { offset, .. } => *offset,
        }
    }
    pub fn size(&self) -> u64 {
        match self {
            Segment::Partition { size, .. } | Segment::Free { size, .. } => *size,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DiskLayout {
    pub disk_number: u32,
    pub disk_size: u64,
    pub segments: Vec<Segment>,
    /// 最大の隙間と LargestFreeExtent が 1 MiB を超えて食い違う(§9.3 の4。新規作成を無効にする)
    pub free_mismatch: bool,
}

/// 配置を作れない理由(§9.3 の1。NG_LAYOUT)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LayoutError {
    /// パーティションが重なっている・ディスクの外にはみ出す
    Inconsistent,
    NoDisk,
}

/// 1台分の配置
pub fn disk_layout(snap: &Snapshot, disk_number: u32) -> Result<DiskLayout, LayoutError> {
    let disk = snap.disk(disk_number).ok_or(LayoutError::NoDisk)?;
    let mut parts: Vec<(usize, &Partition)> = snap.partitions.iter().enumerate().filter(|(_, p)| p.disk_number == disk_number).collect();
    parts.sort_by_key(|(_, p)| p.offset);
    // 読み落としたパーティションがあると、その場所が未割り当てに見えてしまう
    if disk.number_of_partitions.is_some_and(|n| n as usize != parts.len()) {
        return Err(LayoutError::Inconsistent);
    }
    let lo = MIB.min(disk.size);
    let hi = disk.size.saturating_sub(MIB);
    let mut segments = Vec::new();
    let mut cursor = lo;
    let mut prev_end = 0u64;
    for (index, p) in &parts {
        if p.offset < prev_end || p.end() > disk.size {
            return Err(LayoutError::Inconsistent);
        }
        if p.offset > cursor && p.offset - cursor >= MIB {
            segments.push(Segment::Free { offset: cursor, size: p.offset - cursor });
        }
        segments.push(Segment::Partition { index: *index, offset: p.offset, size: p.size });
        prev_end = p.end();
        cursor = cursor.max(p.end());
    }
    if hi > cursor && hi - cursor >= MIB {
        segments.push(Segment::Free { offset: cursor, size: hi - cursor });
    }
    let largest = segments.iter().filter(|s| matches!(s, Segment::Free { .. })).map(Segment::size).max().unwrap_or(0);
    let free_mismatch = largest.abs_diff(disk.largest_free_extent) > MIB && (largest > 0 || disk.largest_free_extent > MIB);
    Ok(DiskLayout { disk_number, disk_size: disk.size, segments, free_mismatch })
}

/// 幅を割り当てる。合計は total、各項目は最小 MIN_WIDTH(項目が多すぎて足りない時は均等)
pub fn widths(sizes: &[u64], total: f32) -> Vec<f32> {
    let n = sizes.len();
    if n == 0 {
        return Vec::new();
    }
    if total <= MIN_WIDTH * n as f32 {
        return vec![total / n as f32; n];
    }
    let sum: u64 = sizes.iter().sum::<u64>().max(1);
    let mut w: Vec<f32> = sizes.iter().map(|&s| s as f32 / sum as f32 * total).collect();
    // 最小幅に満たない物を持ち上げ、その分を残りから比例で引く(収まるまで繰り返す)
    for _ in 0..n {
        let small: Vec<bool> = w.iter().map(|&x| x < MIN_WIDTH - 0.01).collect();
        if !small.iter().any(|&s| s) {
            break;
        }
        let deficit: f32 = w.iter().zip(&small).filter(|(_, s)| **s).map(|(x, _)| MIN_WIDTH - x).sum();
        let big_sum: f32 = w.iter().zip(&small).filter(|(_, s)| !**s).map(|(x, _)| *x - MIN_WIDTH).sum();
        if big_sum <= 0.0 {
            return vec![total / n as f32; n];
        }
        for (x, s) in w.iter_mut().zip(&small) {
            if *s {
                *x = MIN_WIDTH;
            } else {
                *x -= (*x - MIN_WIDTH) / big_sum * deficit;
            }
        }
    }
    w
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{GIB, demo_snapshot};

    #[test]
    fn vhdx_has_tail_free() {
        let s = demo_snapshot();
        let l = disk_layout(&s, 3).unwrap();
        assert_eq!(l.segments.len(), 3);
        assert_eq!(l.segments[2], Segment::Free { offset: 2 * GIB + MIB, size: 2 * GIB - 2 * MIB });
        assert!(!l.free_mismatch);
    }

    #[test]
    fn small_gaps_ignored_and_overlap_rejected() {
        let s = demo_snapshot();
        let l = disk_layout(&s, 0).unwrap();
        assert!(l.segments.iter().all(|x| matches!(x, Segment::Partition { .. })), "{l:?}");
        let mut bad = s.clone();
        let i = bad.partitions.iter().position(|p| p.drive_letter == Some('S')).unwrap();
        bad.partitions[i].offset -= MIB;
        assert_eq!(disk_layout(&bad, 3), Err(LayoutError::Inconsistent));
        let mut missing = s.clone();
        missing.disks[3].number_of_partitions = Some(3);
        assert_eq!(disk_layout(&missing, 3), Err(LayoutError::Inconsistent));
        missing.disks[3].number_of_partitions = Some(2);
        assert!(disk_layout(&missing, 3).is_ok());
    }

    #[test]
    fn mismatch_with_largest_free_extent() {
        let mut s = demo_snapshot();
        s.disks[3].largest_free_extent = GIB;
        assert!(disk_layout(&s, 3).unwrap().free_mismatch);
    }

    #[test]
    fn widths_keep_minimum_and_total() {
        let w = widths(&[100, 1, 1, 10_000], 400.0);
        assert!(w.iter().all(|&x| x >= MIN_WIDTH - 0.1), "{w:?}");
        assert!((w.iter().sum::<f32>() - 400.0).abs() < 0.5);
        assert!(w[3] > w[0]);
        assert_eq!(widths(&[1, 1, 1], 30.0), vec![10.0; 3]);
    }
}
