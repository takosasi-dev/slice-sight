//! Storage Management API の変更系のメソッド呼び出しと GetSupportedSize。引数は、メソッドの定義から作った
//! 入れ物に要る物だけを入れる(build_in。呼ぶのは invoke だけ)。戻り値 0 以外は OpFail::Code。
//! debug ビルドと SLICESIGHT_VHD_ONLY=1 では、呼ぶ対象のディスクの BusType を読み直し、15 以外は呼ばない(INV-9 の二重の守り)。

use crate::wmi_storage::Conns;
use serde::Deserialize;
use slicesight_core::guard::{self, Ng, OpKind};
use slicesight_core::model::{Disk, Partition, Volume, bus};
use slicesight_core::ops::access_path;
use slicesight_core::sizing;
use slicesight_core::storage::{CreateRequest, CreatedRaw, NewPartition, OpFail, SupportedSize};
use slicesight_core::texts;
use wmi::{IWbemClassWrapper, Variant, WMIConnection, quote_and_escape_wql_str};

const PARTITION: &str = "MSFT_Partition";
const VOLUME: &str = "MSFT_Volume";
const DISK: &str = "MSFT_Disk";
/// 新しいボリュームをクイックフォーマットするメソッドの名前。format_new だけが呼ぶ(INV-5。試験は入れ物を作るだけ)
const NEW_VOLUME_METHOD: &str = "Format";

fn call_err(e: impl std::fmt::Debug) -> OpFail {
    OpFail::Call(format!("{e:?}"))
}

/// メソッドの入力の入れ物を作り、引数を入れる(ここでは呼ばない)
fn build_in(c: &WMIConnection, class: &str, method: &str, args: &[(&str, Variant)]) -> Result<Option<IWbemClassWrapper>, OpFail> {
    let Some(sig) = c.get_object(class).map_err(call_err)?.get_method(method).map_err(call_err)? else {
        return if args.is_empty() { Ok(None) } else { Err(OpFail::Call(format!("{class}.{method} に引数がありません"))) };
    };
    let inst = sig.spawn_instance().map_err(call_err)?;
    for (name, v) in args {
        inst.put_property(name, v.clone()).map_err(|e| OpFail::Call(format!("{name}: {e:?}")))?;
    }
    Ok(Some(inst))
}

/// インスタンス path のメソッドを呼び、(ReturnValue, 出力) を返す
fn invoke(c: &WMIConnection, class: &str, path: &str, method: &str, args: &[(&str, Variant)]) -> Result<(u32, IWbemClassWrapper), OpFail> {
    let input = build_in(c, class, method, args)?;
    let out = c.exec_method(path, method, input.as_ref()).map_err(call_err)?.ok_or_else(|| OpFail::Call(format!("{method} の出力がありません")))?;
    let rv = out.get_property("ReturnValue").map_err(call_err)?;
    let rv = u32::try_from(rv).map_err(call_err)?;
    Ok((rv, out))
}

fn ok(rv: u32) -> Result<(), OpFail> {
    if rv == 0 { Ok(()) } else { Err(OpFail::Code(rv)) }
}

fn refused() -> OpFail {
    OpFail::Refused(texts::ng(Ng::VhdOnly, OpKind::Label).into())
}

fn u32_prop(c: &WMIConnection, path: &str, name: &str) -> Result<u32, OpFail> {
    let v = c.get_object(path).map_err(call_err)?.get_property(name).map_err(call_err)?;
    match v {
        Variant::UI1(n) => Ok(n as u32),
        Variant::UI2(n) => Ok(n as u32),
        Variant::UI4(n) => Ok(n),
        other => Err(OpFail::Call(format!("{name}: {other:?}"))),
    }
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct DiskBus {
    BusType: u16,
}

fn bus_of_disk(c: &WMIConnection, number: u32) -> Result<u16, OpFail> {
    let v: Vec<DiskBus> = c.raw_query(format!("SELECT BusType FROM MSFT_Disk WHERE Number = {number}")).map_err(call_err)?;
    match v.as_slice() {
        [d] => Ok(d.BusType),
        _ => Err(OpFail::Call(format!("ディスク {number} が {} 件", v.len()))),
    }
}

/// INV-9: ディスク番号の BusType を読み直す。読めなければ拒否(閉じる側に倒す)
fn ensure_vhd_disk(c: &WMIConnection, number: u32) -> Result<(), OpFail> {
    if !guard::vhd_only() {
        return Ok(());
    }
    match bus_of_disk(c, number) {
        Ok(b) if b == bus::FILE_BACKED_VIRTUAL => Ok(()),
        _ => Err(refused()),
    }
}

/// メソッドを呼ぶパーティションそのもの(object_path)から DiskNumber を読み直して確かめる
fn ensure_vhd_part(c: &WMIConnection, p: &Partition) -> Result<(), OpFail> {
    if !guard::vhd_only() {
        return Ok(());
    }
    let n = u32_prop(c, &p.object_path, "DiskNumber").map_err(|_| refused())?;
    ensure_vhd_disk(c, n)
}

#[derive(Deserialize)]
#[allow(non_snake_case)]
struct PartPaths {
    DiskNumber: u32,
    AccessPaths: Option<Vec<String>>,
}

/// ボリュームは、その GUID パスを AccessPaths に持つパーティションのディスクで確かめる(見つからなければ拒否)
fn ensure_vhd_volume(c: &WMIConnection, v: &Volume) -> Result<(), OpFail> {
    if !guard::vhd_only() {
        return Ok(());
    }
    let parts: Vec<PartPaths> = c.raw_query("SELECT DiskNumber, AccessPaths FROM MSFT_Partition").map_err(|_| refused())?;
    let disks: Vec<u32> = parts.iter().filter(|p| p.AccessPaths.iter().flatten().any(|a| a.eq_ignore_ascii_case(&v.path))).map(|p| p.DiskNumber).collect();
    if disks.is_empty() {
        return Err(refused());
    }
    disks.into_iter().try_for_each(|n| ensure_vhd_disk(c, n))
}

/// 読み直し用の MSFT_Partition の項目(ここで要る物だけ)
#[derive(Deserialize)]
#[allow(non_snake_case)]
struct RawPart {
    __PATH: String,
    DiskNumber: u32,
    PartitionNumber: u32,
    Offset: u64,
    Size: u64,
    DriveLetter: Option<String>,
    AccessPaths: Option<Vec<String>>,
    GptType: Option<String>,
    MbrType: Option<u16>,
    IsBoot: Option<bool>,
    IsSystem: Option<bool>,
    IsHidden: Option<bool>,
    IsReadOnly: Option<bool>,
    IsShadowCopy: Option<bool>,
    IsActive: Option<bool>,
    TransitionState: Option<u16>,
}

impl From<RawPart> for Partition {
    fn from(r: RawPart) -> Partition {
        let drive_letter = r.DriveLetter.and_then(|s| s.chars().next()).filter(char::is_ascii_alphabetic);
        let gpt_type = r.GptType.map(|g| g.trim_matches(['{', '}']).to_ascii_lowercase()).filter(|g| !g.is_empty());
        Partition {
            object_path: r.__PATH,
            disk_number: r.DiskNumber,
            partition_number: r.PartitionNumber,
            offset: r.Offset,
            size: r.Size,
            drive_letter,
            access_paths: r.AccessPaths.unwrap_or_default(),
            gpt_type,
            mbr_type: r.MbrType.filter(|&m| m != 0),
            is_boot: r.IsBoot.unwrap_or(false),
            is_system: r.IsSystem.unwrap_or(false),
            is_hidden: r.IsHidden.unwrap_or(false),
            is_read_only: r.IsReadOnly.unwrap_or(false),
            is_shadow_copy: r.IsShadowCopy.unwrap_or(false),
            is_active: r.IsActive.unwrap_or(false),
            transition_state: r.TransitionState.unwrap_or(0),
            ..Default::default()
        }
    }
}

/// MSFT_Partition を条件で読む(読み取り)
fn read_partitions(c: &WMIConnection, cond: &str) -> Result<Vec<Partition>, OpFail> {
    let v: Vec<RawPart> = c.raw_query(format!("SELECT * FROM MSFT_Partition WHERE {cond}")).map_err(call_err)?;
    Ok(v.into_iter().map(Partition::from).collect())
}

fn new_partition_at(c: &WMIConnection, disk: u32, offset: u64) -> Result<Option<Partition>, OpFail> {
    Ok(read_partitions(c, &format!("DiskNumber = {disk} AND Offset = {offset}"))?.into_iter().next())
}

pub(crate) fn supported_size(c: &Conns, p: &Partition) -> Result<SupportedSize, OpFail> {
    let (rv, out) = invoke(&c.storage, PARTITION, &p.object_path, "GetSupportedSize", &[])?;
    ok(rv)?;
    let get = |name: &str| out.get_property(name).map_err(call_err).and_then(|v| u64::try_from(v).map_err(call_err));
    Ok(SupportedSize { min: get("SizeMin")?, max: get("SizeMax")? })
}

pub(crate) fn set_label(c: &Conns, v: &Volume, label: &str) -> Result<(), OpFail> {
    ensure_vhd_volume(&c.storage, v)?;
    let (rv, _) = invoke(&c.storage, VOLUME, &v.object_path, "SetFileSystemLabel", &[("FileSystemLabel", Variant::from(label))])?;
    ok(rv)
}

pub(crate) fn add_access_path(c: &Conns, p: &Partition, letter: char) -> Result<(), OpFail> {
    ensure_vhd_part(&c.storage, p)?;
    let (rv, _) = invoke(&c.storage, PARTITION, &p.object_path, "AddAccessPath", &[("AccessPath", Variant::String(access_path(letter)))])?;
    ok(rv)
}

pub(crate) fn remove_access_path(c: &Conns, p: &Partition, letter: char) -> Result<(), OpFail> {
    ensure_vhd_part(&c.storage, p)?;
    let (rv, _) = invoke(&c.storage, PARTITION, &p.object_path, "RemoveAccessPath", &[("AccessPath", Variant::String(access_path(letter)))])?;
    ok(rv)
}

pub(crate) fn resize(c: &Conns, p: &Partition, size: u64) -> Result<(), OpFail> {
    ensure_vhd_part(&c.storage, p)?;
    let (rv, _) = invoke(&c.storage, PARTITION, &p.object_path, "Resize", &[("Size", Variant::UI8(size))])?;
    ok(rv)
}

/// CreatePartition の引数(GPT と MBR で種類の引数を出し分け、AssignDriveLetter は入れない)
fn create_args(req: &CreateRequest) -> Vec<(&'static str, Variant)> {
    let mut args = vec![
        ("Offset", Variant::UI8(req.offset)),
        ("Size", Variant::UI8(req.size)),
        ("Alignment", Variant::UI4(req.alignment)),
        ("DriveLetter", Variant::I2(req.drive_letter as i16)),
    ];
    if let Some(g) = &req.gpt_type {
        args.push(("GptType", Variant::String(format!("{{{g}}}"))));
    }
    if let Some(m) = req.mbr_type {
        args.push(("MbrType", Variant::UI2(m)));
    }
    args
}

pub(crate) fn create_partition(c: &Conns, d: &Disk, req: &CreateRequest) -> Result<CreatedRaw, OpFail> {
    let w = &c.storage;
    if guard::vhd_only() {
        // 呼ぶ対象のディスクそのものの BusType を読み直す
        if u32_prop(w, &d.object_path, "BusType").ok() != Some(bus::FILE_BACKED_VIRTUAL as u32) {
            return Err(refused());
        }
    }
    let (rv, _) = invoke(w, DISK, &d.object_path, "CreatePartition", &create_args(req))?;
    // 42002: 文字だけが使えず、パーティションは作られている(E-33)
    if rv != 0 && rv != 42002 {
        return Err(OpFail::Code(rv));
    }
    match new_partition_at(w, d.number, req.offset)? {
        Some(p) if sizing::size_matches(req.size, p.size) => Ok(CreatedRaw { partition: p, letter_unavailable: rv == 42002 }),
        _ => Err(OpFail::Call("作ったパーティションを、位置とサイズで見つけられません".into())),
    }
}

pub(crate) fn format_new(c: &Conns, new: &NewPartition, fs: &str, label: &str) -> Result<(), OpFail> {
    let w = &c.storage;
    let p = new.partition();
    ensure_vhd_part(w, p)?;
    // 作った直後は GUID パスがまだ無いことがある。位置で読み直して少し待つ(§8.2 (e) は未確認)
    let mut vpath = p.volume_path().map(str::to_string);
    for _ in 0..10 {
        if vpath.is_some() {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(300));
        vpath = new_partition_at(w, p.disk_number, p.offset)?.and_then(|x| x.volume_path().map(str::to_string));
    }
    let vpath = vpath.ok_or_else(|| OpFail::Call("新しいパーティションのボリュームが見つかりません".into()))?;
    #[derive(Deserialize)]
    #[allow(non_snake_case)]
    struct VolPath {
        __PATH: String,
    }
    let vols: Vec<VolPath> = w.raw_query(format!("SELECT __PATH FROM MSFT_Volume WHERE Path = {}", quote_and_escape_wql_str(&vpath))).map_err(call_err)?;
    let [v] = vols.as_slice() else {
        return Err(OpFail::Call(format!("新しいボリュームが {} 件", vols.len())));
    };
    let args = [("FileSystem", Variant::from(fs)), ("FileSystemLabel", Variant::from(label)), ("Full", Variant::Bool(false))];
    let (rv, _) = invoke(w, VOLUME, &v.__PATH, NEW_VOLUME_METHOD, &args)?;
    ok(rv)
}

/// この PC の実物で確かめる(読み取りと、入力の入れ物を作るところまで。変更系のメソッドは呼ばない)
#[cfg(test)]
mod tests {
    use super::*;
    use crate::wmi_storage::NS_STORAGE;

    fn conn() -> WMIConnection {
        WMIConnection::with_namespace_path(NS_STORAGE).expect("Storage の名前空間に接続できない")
    }

    /// 引数の名前と型が実物のメソッドの定義に入ること(入れ物を作るだけ。exec しない)
    #[test]
    fn arguments_fit_the_real_method_definitions() {
        let c = conn();
        let gpt = CreateRequest { offset: 2 * sizing::MIB, size: 100 * sizing::MIB, alignment: sizing::ALIGN, gpt_type: Some("ebd0a0a2-b9e5-4433-87c0-68b6b72699c7".into()), mbr_type: None, drive_letter: 'V' };
        let mbr = CreateRequest { gpt_type: None, mbr_type: Some(7), ..gpt.clone() };
        type Args = Vec<(&'static str, Variant)>;
        let cases: Vec<(&str, &str, Args)> = vec![
            (VOLUME, "SetFileSystemLabel", vec![("FileSystemLabel", Variant::from("x"))]),
            (PARTITION, "AddAccessPath", vec![("AccessPath", Variant::String(access_path('V')))]),
            (PARTITION, "RemoveAccessPath", vec![("AccessPath", Variant::String(access_path('V')))]),
            (PARTITION, "Resize", vec![("Size", Variant::UI8(123 * sizing::MIB))]),
            (DISK, "CreatePartition", create_args(&gpt)),
            (DISK, "CreatePartition", create_args(&mbr)),
            (VOLUME, NEW_VOLUME_METHOD, vec![("FileSystem", Variant::from("NTFS")), ("FileSystemLabel", Variant::from("x")), ("Full", Variant::Bool(false))]),
        ];
        for (class, method, args) in cases {
            let r = build_in(&c, class, method, &args);
            assert!(matches!(r, Ok(Some(_))), "{class}.{method}: {:?}", r.err());
        }
        assert!(build_in(&c, PARTITION, "GetSupportedSize", &[]).is_ok());
        // 定義に無い名前は入らない(入れ物の確かめが効いている)
        assert!(build_in(&c, PARTITION, "Resize", &[("NoSuchArg", Variant::UI8(1))]).is_err());
    }

    /// INV-9 の二重の守り: この PC の実物のディスク(VHDX は無い)は全部拒否される(読み取りだけ)
    #[test]
    fn real_disks_are_refused_in_debug() {
        let c = conn();
        let parts = read_partitions(&c, "DiskNumber >= 0").unwrap();
        assert!(!parts.is_empty());
        for p in &parts {
            assert!(matches!(ensure_vhd_part(&c, p), Err(OpFail::Refused(_))), "{}", p.disk_number);
            let v = Volume { path: p.volume_path().unwrap_or("none").into(), ..Default::default() };
            assert!(matches!(ensure_vhd_volume(&c, &v), Err(OpFail::Refused(_))));
        }
        for n in 0..8 {
            assert!(ensure_vhd_disk(&c, n).is_err());
        }
    }

    /// GetSupportedSize(読み取り)をこの PC の D: で1回呼ぶ
    #[test]
    fn supported_size_on_real_partition() {
        let w = conn();
        let parts = read_partitions(&w, "DiskNumber >= 0").unwrap();
        let Some(p) = parts.into_iter().find(|p| p.drive_letter == Some('D')) else {
            eprintln!("D: が無いので飛ばす");
            return;
        };
        assert_eq!(p.offset % sizing::MIB, 0);
        let c = Conns { storage: w, bitlocker: Default::default() };
        let r = supported_size(&c, &p);
        eprintln!("GetSupportedSize D: size={} -> {r:?}", p.size);
        if let Ok(s) = r {
            assert!(s.min <= p.size && p.size <= s.max, "{s:?}");
        }
    }
}
