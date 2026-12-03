//! 変更系の対象にできるかの判定(許可リスト。INV-2・§9.4)。操作の種類ごとに、できない理由のキーを全部返す。
//! 条件を全部満たす物だけが対象(禁止リストにしない。D-15)。理由の文は texts.rs。
//! INV-9(VHDX だけに限る)の判定もここ。環境は引数で受け、試験できるようにする。

use crate::layout::{self, Segment};
use crate::model::{Snapshot, bus, gpt, style};
use crate::sizing;
use crate::storage::SupportedSize;

/// 変更系の操作の種類
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum OpKind {
    Label,
    Letter,
    Shrink,
    Extend,
    Create,
}

impl OpKind {
    pub const ALL: [OpKind; 5] = [OpKind::Label, OpKind::Letter, OpKind::Shrink, OpKind::Extend, OpKind::Create];
}

/// 操作できない理由(§9.4 のキー)。Layout と FreeMismatch はどちらも NG_LAYOUT(文が違う)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Ng {
    NotAdmin,
    Boot,
    System,
    Hidden,
    /// NG_OFFLINE(パーティションかディスク)
    Down,
    ReadOnly,
    Shadow,
    Type,
    DiskStyle,
    DiskBus,
    BitLocker,
    Unstable,
    Fs,
    NoShrink,
    NoExtend,
    NoLetter,
    NoFree,
    Layout,
    FreeMismatch,
    Busy,
    VhdOnly,
    Wmi,
    /// パーティションの操作で、パーティションを選んでいない(画面設計書 §9 の例の文)
    PickPartition,
    /// 新規作成で、未割り当て領域を選んでいない
    PickFree,
}

impl Ng {
    /// §9.4 のキー
    pub fn key(self) -> &'static str {
        match self {
            Ng::NotAdmin => "NG_NOT_ADMIN",
            Ng::Boot => "NG_BOOT",
            Ng::System => "NG_SYSTEM",
            Ng::Hidden => "NG_HIDDEN",
            Ng::Down => "NG_OFFLINE",
            Ng::ReadOnly => "NG_READONLY",
            Ng::Shadow => "NG_SHADOW",
            Ng::Type => "NG_TYPE",
            Ng::DiskStyle => "NG_DISK_STYLE",
            Ng::DiskBus => "NG_DISK_BUS",
            Ng::BitLocker => "NG_BITLOCKER",
            Ng::Unstable => "NG_UNSTABLE",
            Ng::Fs => "NG_FS",
            Ng::NoShrink => "NG_NO_SHRINK",
            Ng::NoExtend => "NG_NO_EXTEND",
            Ng::NoLetter => "NG_NO_LETTER",
            Ng::NoFree => "NG_NO_FREE",
            Ng::Layout | Ng::FreeMismatch => "NG_LAYOUT",
            Ng::Busy => "NG_BUSY",
            Ng::VhdOnly => "NG_VHD_ONLY",
            Ng::Wmi => "NG_WMI",
            Ng::PickPartition => "PICK_PARTITION",
            Ng::PickFree => "PICK_FREE",
        }
    }
}

/// 選んでいる物。パーティションと未割り当て領域は開始位置(バイト)で持つ(取り直しても同じ物を指せる)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sel {
    #[default]
    Nothing,
    Part(u64),
    Free(u64),
}

/// 判定に使う環境
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Env {
    pub elevated: bool,
    /// 別の変更系を実行中
    pub busy: bool,
    pub wmi_ok: bool,
    /// INV-9 が効いている(vhd_only() の値)
    pub vhd_only: bool,
}

/// INV-9 が効くか。debug ビルドか、環境変数 SLICESIGHT_VHD_ONLY が "1"
pub fn vhd_only_from(debug: bool, var: Option<&str>) -> bool {
    debug || var.map(str::trim) == Some("1")
}

/// このプロセスで INV-9 が効くか
pub fn vhd_only() -> bool {
    vhd_only_from(cfg!(debug_assertions), std::env::var("SLICESIGHT_VHD_ONLY").ok().as_deref())
}

/// INV-9 で拒否するか(VHDX = BusType 15 以外)
pub fn vhd_refused(vhd_only: bool, bus_type: u16) -> bool {
    vhd_only && bus_type != bus::FILE_BACKED_VIRTUAL
}

/// D〜Z のうち使われていない文字(A・B・C は出さない。FR-39)
pub fn free_letters(snap: &Snapshot) -> Vec<char> {
    let used = snap.used_letters();
    ('D'..='Z').filter(|c| !used.contains(c)).collect()
}

/// MBR で許す MbrType(FAT12・FAT16・Huge・IFS・FAT32。INV-2)
const MBR_OK: [u16; 5] = [1, 4, 6, 7, 12];

fn fs_is(fs: &str, list: &[&str]) -> bool {
    list.iter().any(|x| x.eq_ignore_ascii_case(fs))
}

/// 操作 op が、選んだ物 sel にできない理由を全部(重複なし。NG_NOT_ADMIN が先頭)。空ならできる。
/// supported は GetSupportedSize の結果(取れていれば NG_NO_SHRINK・NG_NO_EXTEND を判定する)
pub fn reasons(op: OpKind, snap: &Snapshot, disk: u32, sel: Sel, supported: Option<SupportedSize>, env: &Env) -> Vec<Ng> {
    let mut r: Vec<Ng> = Vec::new();
    let mut add = |cond: bool, n: Ng| {
        if cond && !r.contains(&n) {
            r.push(n);
        }
    };
    add(!env.elevated, Ng::NotAdmin);
    add(env.busy, Ng::Busy);
    add(!env.wmi_ok, Ng::Wmi);
    let Some(d) = snap.disk(disk) else {
        add(true, Ng::Layout);
        return r;
    };
    add(vhd_refused(env.vhd_only, d.bus), Ng::VhdOnly);
    add(d.partition_style != style::MBR && d.partition_style != style::GPT, Ng::DiskStyle);
    add(d.is_offline, Ng::Down);
    add(d.is_read_only, Ng::ReadOnly);
    // 0(不明。null で届いた時も)は記憶域スペースでないと確かめられないので対象外
    add(d.bus == bus::STORAGE_SPACES || d.bus == 0, Ng::DiskBus);
    let lay = layout::disk_layout(snap, disk);
    add(lay.is_err(), Ng::Layout);

    if op == OpKind::Create {
        let seg = match sel {
            Sel::Free(off) => lay.as_ref().ok().and_then(|l| l.segments.iter().find(|s| matches!(s, Segment::Free { .. }) && s.offset() == off).cloned()),
            _ => None,
        };
        let Some(seg) = seg else {
            add(true, Ng::PickFree);
            return r;
        };
        add(lay.as_ref().is_ok_and(|l| l.free_mismatch), Ng::FreeMismatch);
        add(sizing::create(seg.offset(), seg.size(), d.largest_free_extent).range.is_empty(), Ng::NoFree);
        add(free_letters(snap).is_empty(), Ng::NoLetter);
        return r;
    }

    let part = match sel {
        Sel::Part(off) => snap.partitions.iter().find(|p| p.disk_number == disk && p.offset == off),
        _ => None,
    };
    let Some(p) = part else {
        add(true, Ng::PickPartition);
        return r;
    };
    add(p.is_boot, Ng::Boot);
    add(p.is_system, Ng::System);
    add(p.is_hidden, Ng::Hidden);
    add(p.is_offline, Ng::Down);
    add(p.is_read_only, Ng::ReadOnly);
    add(p.is_shadow_copy, Ng::Shadow);
    let type_ok = match d.partition_style {
        style::GPT => p.gpt_type.as_deref() == Some(gpt::BASIC_DATA),
        style::MBR => p.mbr_type.is_some_and(|t| MBR_OK.contains(&t)),
        _ => false,
    };
    add(!type_ok, Ng::Type);
    add(p.transition_state != 1, Ng::Unstable);
    let vol = snap.volume_of(p);
    // 許可リスト: ボリュームが引けない時は、BitLocker もファイルシステムも確かめられないので対象外
    add(!vol.is_some_and(|v| v.bitlocker.confirmed_decrypted()), Ng::BitLocker);
    let fs = vol.map(|v| v.file_system.as_str()).unwrap_or("");
    match op {
        OpKind::Label | OpKind::Letter => add(!fs_is(fs, &["NTFS", "exFAT", "FAT32"]), Ng::Fs),
        // 縮小は NTFS だけ(RAW に見える暗号化・他 OS の領域の末尾を切らない)。拡張は NTFS か RAW(INV-2)
        OpKind::Shrink => add(!fs_is(fs, &["NTFS"]), Ng::Fs),
        _ => add(!fs_is(fs, &["NTFS", "RAW"]), Ng::Fs),
    }
    match op {
        OpKind::Letter => add(free_letters(snap).is_empty(), Ng::NoLetter),
        OpKind::Shrink => add(supported.is_some_and(|s| sizing::shrink(p.size, s).is_empty()), Ng::NoShrink),
        OpKind::Extend => add(supported.is_some_and(|s| sizing::extend(p.size, s).is_empty()), Ng::NoExtend),
        _ => {}
    }
    r
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{GIB, MIB, demo_snapshot};
    use crate::model::{BitLocker, Disk, Partition, Volume};

    const OK_ENV: Env = Env { elevated: true, busy: false, wmi_ok: true, vhd_only: true };
    const S_OFF: u64 = GIB + MIB;
    const FREE3: u64 = 2 * GIB + MIB;

    /// VHDX(ディスク3)の S: に対する理由
    fn rs(snap: &Snapshot, op: OpKind) -> Vec<Ng> {
        reasons(op, snap, 3, Sel::Part(S_OFF), None, &OK_ENV)
    }

    fn s_mut(snap: &mut Snapshot) -> &mut Partition {
        snap.partitions.iter_mut().find(|p| p.drive_letter == Some('S')).unwrap()
    }

    #[test]
    fn vhdx_partition_passes_every_partition_op() {
        let s = demo_snapshot();
        for op in [OpKind::Label, OpKind::Letter, OpKind::Shrink, OpKind::Extend] {
            assert_eq!(rs(&s, op), vec![], "{op:?}");
        }
        assert_eq!(rs(&s, OpKind::Create), vec![Ng::PickFree]);
        assert_eq!(reasons(OpKind::Create, &s, 3, Sel::Free(FREE3), None, &OK_ENV), vec![]);
        assert_eq!(reasons(OpKind::Label, &s, 3, Sel::Free(FREE3), None, &OK_ENV), vec![Ng::PickPartition]);
        assert_eq!(reasons(OpKind::Label, &s, 3, Sel::Nothing, None, &OK_ENV), vec![Ng::PickPartition]);
    }

    /// INV-2 のパーティションの条件を1つずつ崩す
    #[test]
    fn partition_flags_each_give_their_reason() {
        type Bend = fn(&mut Partition);
        let cases: [(Bend, Ng); 7] = [
            (|p| p.is_boot = true, Ng::Boot),
            (|p| p.is_system = true, Ng::System),
            (|p| p.is_hidden = true, Ng::Hidden),
            (|p| p.is_offline = true, Ng::Down),
            (|p| p.is_read_only = true, Ng::ReadOnly),
            (|p| p.is_shadow_copy = true, Ng::Shadow),
            (|p| p.transition_state = 3, Ng::Unstable),
        ];
        for (bend, ng) in cases {
            let mut s = demo_snapshot();
            bend(s_mut(&mut s));
            for op in [OpKind::Label, OpKind::Letter, OpKind::Shrink, OpKind::Extend] {
                assert_eq!(rs(&s, op), vec![ng], "{ng:?} {op:?}");
            }
        }
    }

    #[test]
    fn gpt_type_and_mbr_type_allow_list() {
        for t in [gpt::EFI, gpt::MSR, gpt::RECOVERY, gpt::LDM_DATA, gpt::LDM_METADATA, "00000000-1111-2222-3333-444444444444"] {
            let mut s = demo_snapshot();
            s_mut(&mut s).gpt_type = Some(t.into());
            assert_eq!(rs(&s, OpKind::Label), vec![Ng::Type], "{t}");
        }
        let mut s = demo_snapshot();
        s_mut(&mut s).gpt_type = None;
        assert_eq!(rs(&s, OpKind::Label), vec![Ng::Type]);
        // MBR(ディスク4の U:)
        for (t, ok) in [(1, true), (4, true), (5, false), (6, true), (7, true), (12, true), (0x27, false), (0xEE, false)] {
            let mut s = demo_snapshot();
            s.partitions.iter_mut().find(|p| p.drive_letter == Some('U')).unwrap().mbr_type = Some(t);
            let r = reasons(OpKind::Label, &s, 4, Sel::Part(GIB + MIB), None, &OK_ENV);
            assert_eq!(r.is_empty(), ok, "MbrType {t}: {r:?}");
        }
    }

    #[test]
    fn disk_conditions() {
        type Bend = fn(&mut Disk);
        let cases: [(Bend, Ng); 6] = [
            (|d| d.partition_style = crate::model::style::UNKNOWN, Ng::DiskStyle),
            (|d| d.is_offline = true, Ng::Down),
            (|d| d.is_read_only = true, Ng::ReadOnly),
            (|d| d.bus = bus::STORAGE_SPACES, Ng::DiskBus),
            (|d| d.bus = 0, Ng::DiskBus),
            (|d| d.bus = bus::NVME, Ng::VhdOnly),
        ];
        for (bend, ng) in cases {
            let mut s = demo_snapshot();
            bend(&mut s.disks[3]);
            // 新規作成も、ディスクの条件だけは見る
            let c = reasons(OpKind::Create, &s, 3, Sel::Free(FREE3), None, &OK_ENV);
            assert!(c.contains(&ng), "{ng:?} {c:?}");
            assert!(rs(&s, OpKind::Label).contains(&ng), "{ng:?}");
        }
        // 物理ディスクは debug で NG_VHD_ONLY、VHD_ONLY が無ければ通る
        let s = demo_snapshot();
        let d_off = 16 * MIB;
        assert_eq!(reasons(OpKind::Label, &s, 1, Sel::Part(d_off), None, &OK_ENV), vec![Ng::VhdOnly]);
        let free_env = Env { vhd_only: false, ..OK_ENV };
        assert_eq!(reasons(OpKind::Label, &s, 1, Sel::Part(d_off), None, &free_env), vec![]);
    }

    #[test]
    fn bitlocker_must_be_confirmed_decrypted() {
        for (b, ok) in [
            (BitLocker::NotPresent, true),
            (BitLocker::Status(0), true),
            (BitLocker::Status(1), false),
            (BitLocker::Status(2), false),
            (BitLocker::Status(4), false),
            (BitLocker::Locked, false),
            (BitLocker::Unknown, false),
        ] {
            let mut s = demo_snapshot();
            s.volumes.iter_mut().find(|v| v.drive_letter == Some('S')).unwrap().bitlocker = b;
            assert_eq!(rs(&s, OpKind::Label).is_empty(), ok, "{b:?}");
        }
        // ボリュームが引けない
        let mut s = demo_snapshot();
        s_mut(&mut s).access_paths.retain(|a| !a.starts_with("\\\\?\\"));
        assert!(rs(&s, OpKind::Label).contains(&Ng::BitLocker));
    }

    #[test]
    fn file_system_depends_on_operation() {
        for (fs, label_ok, shrink_ok, extend_ok) in [
            ("NTFS", true, true, true),
            ("exFAT", true, false, false),
            ("FAT32", true, false, false),
            ("RAW", false, false, true),
            ("ReFS", false, false, false),
            ("", false, false, false),
        ] {
            let mut s = demo_snapshot();
            s.volumes.iter_mut().find(|v| v.drive_letter == Some('S')).unwrap().file_system = fs.into();
            assert_eq!(rs(&s, OpKind::Label).is_empty(), label_ok, "{fs}");
            assert_eq!(rs(&s, OpKind::Letter).is_empty(), label_ok, "{fs}");
            assert_eq!(rs(&s, OpKind::Shrink).is_empty(), shrink_ok, "{fs}");
            assert_eq!(rs(&s, OpKind::Extend).is_empty(), extend_ok, "{fs}");
        }
    }

    #[test]
    fn environment_reasons_lead_and_system_partitions_refused() {
        let s = demo_snapshot();
        let c_off = 122_683_392;
        let env = Env { elevated: false, busy: true, wmi_ok: false, vhd_only: true };
        let r = reasons(OpKind::Label, &s, 0, Sel::Part(c_off), None, &env);
        assert_eq!(&r[..4], &[Ng::NotAdmin, Ng::Busy, Ng::Wmi, Ng::VhdOnly]);
        let mut s2 = s.clone();
        s2.partitions[2].is_boot = true;
        for op in OpKind::ALL {
            let sel = if op == OpKind::Create { Sel::Free(c_off) } else { Sel::Part(c_off) };
            assert!(!reasons(op, &s2, 0, sel, None, &OK_ENV).is_empty(), "{op:?}");
        }
        assert!(reasons(OpKind::Extend, &s2, 0, Sel::Part(c_off), None, &OK_ENV).contains(&Ng::Boot));
        // EFI・MSR・回復
        let efi = reasons(OpKind::Label, &s, 0, Sel::Part(MIB), None, &OK_ENV);
        assert!(efi.contains(&Ng::System) && efi.contains(&Ng::Hidden) && efi.contains(&Ng::Type), "{efi:?}");
        let msr = reasons(OpKind::Label, &s, 0, Sel::Part(101 * MIB), None, &OK_ENV);
        assert!(msr.contains(&Ng::Hidden) && msr.contains(&Ng::Type), "{msr:?}");
        let rec = reasons(OpKind::Label, &s, 0, Sel::Part(c_off + s.partitions[2].size), None, &OK_ENV);
        assert!(rec.contains(&Ng::Hidden) && rec.contains(&Ng::Type), "{rec:?}");
        let mut d = rec.clone();
        d.dedup();
        assert_eq!(d.len(), rec.len());
    }

    #[test]
    fn letters_shrink_extend_and_free() {
        let mut s = demo_snapshot();
        for (i, c) in ('D'..='Z').enumerate() {
            s.volumes.push(Volume { path: format!("x{i}"), drive_letter: Some(c), ..Default::default() });
        }
        assert!(rs(&s, OpKind::Letter).contains(&Ng::NoLetter));
        assert!(!rs(&s, OpKind::Label).contains(&Ng::NoLetter));
        assert!(reasons(OpKind::Create, &s, 3, Sel::Free(FREE3), None, &OK_ENV).contains(&Ng::NoLetter));

        let s = demo_snapshot();
        let full = SupportedSize { min: GIB, max: GIB };
        assert_eq!(reasons(OpKind::Shrink, &s, 3, Sel::Part(S_OFF), Some(full), &OK_ENV), vec![Ng::NoShrink]);
        assert_eq!(reasons(OpKind::Extend, &s, 3, Sel::Part(S_OFF), Some(full), &OK_ENV), vec![Ng::NoExtend]);
        let room = SupportedSize { min: 100 * MIB, max: 2 * GIB };
        assert!(reasons(OpKind::Shrink, &s, 3, Sel::Part(S_OFF), Some(room), &OK_ENV).is_empty());
        assert!(reasons(OpKind::Extend, &s, 3, Sel::Part(S_OFF), Some(room), &OK_ENV).is_empty());

        // 100 MiB 未満は NG_NO_FREE、LargestFreeExtent の食い違いは NG_LAYOUT(新規作成の文)
        let mut s = demo_snapshot();
        s.disks[3].largest_free_extent = 50 * MIB;
        let c = reasons(OpKind::Create, &s, 3, Sel::Free(FREE3), None, &OK_ENV);
        assert!(c.contains(&Ng::NoFree) && c.contains(&Ng::FreeMismatch), "{c:?}");
        // 配置が作れない
        let mut s = demo_snapshot();
        s_mut(&mut s).offset -= MIB;
        assert!(reasons(OpKind::Label, &s, 3, Sel::Part(S_OFF - MIB), None, &OK_ENV).contains(&Ng::Layout));
    }

    #[test]
    fn vhd_only_switch() {
        assert!(vhd_only_from(true, None));
        assert!(vhd_only_from(false, Some("1")));
        assert!(!vhd_only_from(false, Some("0")));
        assert!(!vhd_only_from(false, None));
        assert!(vhd_refused(true, bus::NVME));
        assert!(!vhd_refused(true, bus::FILE_BACKED_VIRTUAL));
        assert!(!vhd_refused(false, bus::USB));
        // テストは debug ビルドなので効いている
        assert!(vhd_only());
    }
}
