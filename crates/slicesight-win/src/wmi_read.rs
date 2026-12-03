//! Storage Management API の読み取り(MSFT_Disk・Partition・Volume・PhysicalDisk・信頼性カウンター)と BitLocker の状態。
//! MSFT_Disk が読めない時だけ接続の誤り。ほかは読めた分で続ける(空・Unknown・取得できません)。
//! BitLocker は分からなければ Unknown に倒す(NotPresent は名前空間・クラスが無い時だけ。INV-2 で変更系が通ってしまうため)。

use crate::wmi_storage::{Conns, NS_BITLOCKER};
use serde::Deserialize;
use slicesight_core::model::{BitLocker, Disk, Partition, PhysicalDisk, Reliability, Snapshot, Unavailable, Volume, style};
use slicesight_core::storage::StorageError;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{E_ACCESSDENIED, FVE_E_LOCKED_VOLUME};
use windows::Win32::System::Wmi::{WBEM_E_ACCESS_DENIED, WBEM_E_INVALID_CLASS, WBEM_E_INVALID_NAMESPACE};
use wmi::{AuthLevel, WMIConnection, WMIError};

/// E-7 の応答待ちの上限
const LIMIT: Duration = Duration::from_secs(10);

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WDisk {
    #[serde(rename = "__PATH")]
    path: Option<String>,
    number: Option<u32>,
    unique_id: Option<String>,
    friendly_name: Option<String>,
    bus_type: Option<u16>,
    partition_style: Option<u16>,
    size: Option<u64>,
    largest_free_extent: Option<u64>,
    logical_sector_size: Option<u32>,
    is_offline: Option<bool>,
    is_read_only: Option<bool>,
    is_boot: Option<bool>,
    is_system: Option<bool>,
    guid: Option<String>,
    signature: Option<u32>,
    number_of_partitions: Option<u32>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WPartition {
    #[serde(rename = "__PATH")]
    path: Option<String>,
    disk_number: Option<u32>,
    partition_number: Option<u32>,
    offset: Option<u64>,
    size: Option<u64>,
    drive_letter: Option<String>,
    access_paths: Option<Vec<String>>,
    gpt_type: Option<String>,
    mbr_type: Option<u16>,
    is_boot: Option<bool>,
    is_system: Option<bool>,
    is_hidden: Option<bool>,
    is_offline: Option<bool>,
    is_read_only: Option<bool>,
    is_shadow_copy: Option<bool>,
    is_active: Option<bool>,
    transition_state: Option<u16>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WVolume {
    #[serde(rename = "__PATH")]
    obj: Option<String>,
    path: Option<String>,
    drive_letter: Option<String>,
    file_system_label: Option<String>,
    file_system: Option<String>,
    drive_type: Option<u32>,
    size: Option<u64>,
    size_remaining: Option<u64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WPhysical {
    #[serde(rename = "__PATH")]
    path: Option<String>,
    device_id: Option<String>,
    friendly_name: Option<String>,
    media_type: Option<u16>,
    bus_type: Option<u16>,
    size: Option<u64>,
    firmware_version: Option<String>,
    health_status: Option<u16>,
    operational_status: Option<Vec<u16>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct WReliability {
    device_id: Option<String>,
    temperature: Option<u8>,
    temperature_max: Option<u8>,
    wear: Option<u8>,
    power_on_hours: Option<u32>,
    read_errors_total: Option<u64>,
    read_errors_uncorrected: Option<u64>,
    write_errors_total: Option<u64>,
    write_errors_uncorrected: Option<u64>,
}

#[derive(Deserialize)]
struct WEncryptable {
    #[serde(rename = "__PATH")]
    path: Option<String>,
    #[serde(rename = "DeviceID")]
    device_id: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct ConversionOut {
    return_value: Option<u32>,
    conversion_status: Option<u32>,
}

/// WMI の誤りの HRESULT(u32)
fn hres(e: &WMIError) -> Option<u32> {
    match e {
        WMIError::HResultError { hres } => Some(*hres as u32),
        _ => None,
    }
}

fn is_denied(code: Option<u32>) -> bool {
    code == Some(WBEM_E_ACCESS_DENIED.0 as u32) || code == Some(E_ACCESSDENIED.0 as u32)
}

fn is_absent(code: Option<u32>) -> bool {
    code == Some(WBEM_E_INVALID_NAMESPACE.0 as u32) || code == Some(WBEM_E_INVALID_CLASS.0 as u32)
}

/// 1行ずつ変換し、変換できない行は捨てる(1行の失敗で全部を失わない)。問い合わせ自体の失敗は Err
fn rows<T: serde::de::DeserializeOwned>(c: &WMIConnection, q: &str) -> Result<Vec<T>, WMIError> {
    let mut out = Vec::new();
    for r in c.exec_query(q)? {
        // 列挙の途中の誤り(アクセス拒否はここで返ることがある)は、1行目なら全体の誤りにする
        match r {
            Ok(w) => out.extend(w.into_desr::<T>().ok()),
            Err(e) if out.is_empty() => return Err(e),
            Err(_) => {}
        }
    }
    Ok(out)
}

/// DriveLetter(char16)は文字列で届く(実物: 文字なしは "\0")
fn letter(v: Option<String>) -> Option<char> {
    v?.chars().next().filter(|c| c.is_ascii_alphabetic()).map(|c| c.to_ascii_uppercase())
}

/// `{EBD0A0A2-...}` → `ebd0a0a2-...`。空は None
fn norm_guid(s: Option<String>) -> Option<String> {
    let t = s?.trim().trim_start_matches('{').trim_end_matches('}').to_ascii_lowercase();
    (!t.is_empty()).then_some(t)
}

pub(crate) fn snapshot(c: &Conns) -> Result<Snapshot, StorageError> {
    let start = Instant::now();
    let wd: Vec<WDisk> = rows(&c.storage, "SELECT * FROM MSFT_Disk").map_err(|e| StorageError::Connect(e.to_string()))?;
    let disks: Vec<Disk> = wd.into_iter().filter_map(disk).collect();
    let partitions: Vec<Partition> = rows::<WPartition>(&c.storage, "SELECT * FROM MSFT_Partition")
        .unwrap_or_default()
        .into_iter()
        .filter_map(|p| partition(p, &disks))
        .collect();
    let mut volumes: Vec<Volume> = rows::<WVolume>(&c.storage, "SELECT * FROM MSFT_Volume").unwrap_or_default().into_iter().map(volume).collect();
    let wp: Vec<WPhysical> = rows(&c.storage, "SELECT * FROM MSFT_PhysicalDisk").unwrap_or_default();
    // ponytail: 上限は問い合わせの間で見るだけ。1つの問い合わせが固まった時は止められない(wmi クレートの Next は無期限)
    if start.elapsed() > LIMIT {
        return Err(StorageError::Timeout);
    }
    let physical = physical_disks(c, wp);
    bitlocker(c, &mut volumes);
    Ok(Snapshot { disks, partitions, volumes, physical })
}

fn disk(d: WDisk) -> Option<Disk> {
    let ps = d.partition_style.unwrap_or(style::UNKNOWN);
    Some(Disk {
        object_path: d.path.unwrap_or_default(),
        number: d.number?,
        unique_id: d.unique_id.unwrap_or_default(),
        friendly_name: d.friendly_name.unwrap_or_default(),
        bus: d.bus_type.unwrap_or(0),
        partition_style: ps,
        size: d.size.unwrap_or(0),
        largest_free_extent: d.largest_free_extent.unwrap_or(0),
        logical_sector_size: d.logical_sector_size.unwrap_or(0),
        is_offline: d.is_offline.unwrap_or(true),
        is_read_only: d.is_read_only.unwrap_or(true),
        is_boot: d.is_boot.unwrap_or(true),
        is_system: d.is_system.unwrap_or(true),
        guid: if ps == style::GPT { d.guid.filter(|g| !g.is_empty()) } else { None },
        signature: if ps == style::MBR { d.signature } else { None },
        number_of_partitions: d.number_of_partitions,
    })
}

/// 状態の印(IsBoot など)が null の時は真にする(許可リストで対象外に倒す。INV-2)。Offset・Size が null の行は落とし、
/// その分は配置図の数の照合(MSFT_Disk.NumberOfPartitions)で「配置を取得できません」になる
fn partition(p: WPartition, disks: &[Disk]) -> Option<Partition> {
    let disk_number = p.disk_number?;
    let ps = disks.iter().find(|d| d.number == disk_number).map_or(style::UNKNOWN, |d| d.partition_style);
    Some(Partition {
        object_path: p.path.unwrap_or_default(),
        disk_number,
        partition_number: p.partition_number.unwrap_or(0),
        offset: p.offset?,
        size: p.size?,
        drive_letter: letter(p.drive_letter),
        access_paths: p.access_paths.unwrap_or_default(),
        gpt_type: if ps == style::GPT { norm_guid(p.gpt_type) } else { None },
        mbr_type: if ps == style::MBR { p.mbr_type } else { None },
        is_boot: p.is_boot.unwrap_or(true),
        is_system: p.is_system.unwrap_or(true),
        is_hidden: p.is_hidden.unwrap_or(true),
        is_offline: p.is_offline.unwrap_or(true),
        is_read_only: p.is_read_only.unwrap_or(true),
        is_shadow_copy: p.is_shadow_copy.unwrap_or(true),
        is_active: p.is_active.unwrap_or(false),
        transition_state: p.transition_state.unwrap_or(0),
    })
}

fn volume(v: WVolume) -> Volume {
    Volume {
        object_path: v.obj.unwrap_or_default(),
        path: v.path.unwrap_or_default(),
        drive_letter: letter(v.drive_letter),
        label: v.file_system_label.unwrap_or_default(),
        file_system: v.file_system.unwrap_or_default(),
        drive_type: v.drive_type.unwrap_or(0),
        size: v.size.unwrap_or(0),
        size_remaining: v.size_remaining.unwrap_or(0),
        bitlocker: BitLocker::Unknown,
    }
}

fn reliability(r: WReliability) -> Reliability {
    Reliability {
        temperature: r.temperature,
        temperature_max: r.temperature_max,
        wear: r.wear,
        power_on_hours: r.power_on_hours,
        read_errors_total: r.read_errors_total,
        read_errors_uncorrected: r.read_errors_uncorrected,
        write_errors_total: r.write_errors_total,
        write_errors_uncorrected: r.write_errors_uncorrected,
    }
}

/// 物理ディスクと信頼性カウンター。カウンターは DeviceId の一致で結び、合わなければ ASSOCIATORS OF で引く
fn physical_disks(c: &Conns, wp: Vec<WPhysical>) -> Vec<PhysicalDisk> {
    let mut all: Result<Vec<WReliability>, Unavailable> = rows(&c.storage, "SELECT * FROM MSFT_StorageReliabilityCounter")
        .map_err(|e| if is_denied(hres(&e)) { Unavailable::Permission } else { Unavailable::NotSupported });
    wp.into_iter()
        .map(|p| {
            let id = p.device_id.unwrap_or_default();
            let reliability = match &mut all {
                Err(u) => Err(*u),
                Ok(list) => match list.iter().position(|r| r.device_id.as_deref() == Some(id.as_str())) {
                    Some(i) => Ok(reliability(list.remove(i))),
                    None => associated(c, p.path.as_deref()),
                },
            };
            PhysicalDisk {
                device_id: id,
                friendly_name: p.friendly_name.unwrap_or_default(),
                media_type: p.media_type.unwrap_or(0),
                bus: p.bus_type.unwrap_or(0),
                size: p.size.unwrap_or(0),
                firmware: p.firmware_version.unwrap_or_default(),
                health_status: p.health_status.unwrap_or(slicesight_core::health_rules::health::UNKNOWN),
                operational_status: p.operational_status.unwrap_or_default(),
                reliability,
            }
        })
        .collect()
}

fn associated(c: &Conns, path: Option<&str>) -> Result<Reliability, Unavailable> {
    let path = path.ok_or(Unavailable::NotSupported)?;
    let q = format!("ASSOCIATORS OF {{{path}}} WHERE ResultClass = MSFT_StorageReliabilityCounter");
    match rows::<WReliability>(&c.storage, &q) {
        Ok(mut v) if !v.is_empty() => Ok(reliability(v.remove(0))),
        Ok(_) => Err(Unavailable::NotSupported),
        Err(e) if is_denied(hres(&e)) => Err(Unavailable::Permission),
        Err(_) => Err(Unavailable::NotSupported),
    }
}

/// 接続の誤りは HRESULT の16進を文字で持つ(OnceCell の型が String のため)
fn connect_bitlocker() -> Result<WMIConnection, String> {
    let err = |e: WMIError| hres(&e).map(|h| format!("{h:#010X}")).unwrap_or_else(|| e.to_string());
    let con = WMIConnection::with_namespace_path(NS_BITLOCKER).map_err(err)?;
    con.set_proxy_blanket(AuthLevel::PktPrivacy).map_err(err)?;
    Ok(con)
}

/// 接続の誤りの文が、名前空間・クラスが無い物か
fn absent_text(s: &str) -> bool {
    u32::from_str_radix(s.trim_start_matches("0x").trim_start_matches("0X"), 16).is_ok_and(|h| is_absent(Some(h)))
}

/// 各ボリュームの BitLocker の状態を入れる(§8.7)
fn bitlocker(c: &Conns, volumes: &mut [Volume]) {
    let set = |volumes: &mut [Volume], b: BitLocker| volumes.iter_mut().for_each(|v| v.bitlocker = b);
    let con = match c.bitlocker.get_or_init(connect_bitlocker) {
        Ok(con) => con,
        Err(s) => return set(volumes, if absent_text(s) { BitLocker::NotPresent } else { BitLocker::Unknown }),
    };
    let list: Vec<WEncryptable> = match rows(con, "SELECT * FROM Win32_EncryptableVolume") {
        Ok(l) => l,
        Err(e) => return set(volumes, if is_absent(hres(&e)) { BitLocker::NotPresent } else { BitLocker::Unknown }),
    };
    for v in volumes.iter_mut() {
        let found = list.iter().find(|e| e.device_id.as_deref().is_some_and(|d| d.eq_ignore_ascii_case(&v.path)));
        v.bitlocker = match found.and_then(|e| e.path.as_deref()) {
            Some(path) => conversion_status(con, path),
            None => BitLocker::Unknown,
        };
    }
}

fn conversion_status(con: &WMIConnection, path: &str) -> BitLocker {
    let out = match con.exec_method(path, "GetConversionStatus", None) {
        Ok(Some(o)) => o,
        Ok(None) => return BitLocker::Unknown,
        Err(e) if hres(&e) == Some(FVE_E_LOCKED_VOLUME.0 as u32) => return BitLocker::Locked,
        Err(_) => return BitLocker::Unknown,
    };
    match out.into_desr::<ConversionOut>() {
        Ok(ConversionOut { return_value: Some(0), conversion_status: Some(s) }) => BitLocker::Status(s),
        Ok(ConversionOut { return_value: Some(r), .. }) if r == FVE_E_LOCKED_VOLUME.0 as u32 => BitLocker::Locked,
        _ => BitLocker::Unknown,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wmi_storage::NS_STORAGE;
    use slicesight_core::model::gpt;

    #[test]
    fn guid_letter_and_codes() {
        assert_eq!(norm_guid(Some("{EBD0A0A2-B9E5-4433-87C0-68B6B72699C7}".into())).as_deref(), Some(gpt::BASIC_DATA));
        assert_eq!(norm_guid(Some(String::new())), None);
        assert_eq!(letter(Some("c".into())), Some('C'));
        assert_eq!(letter(Some("\0".into())), None);
        assert!(absent_text("0x8004100E"));
        assert!(absent_text("0x80041010"));
        assert!(!absent_text("0x80041003"));
        assert!(!absent_text("何か"));
    }

    /// この PC の実物を読む(読み取りだけ)
    #[test]
    fn reads_this_pc() {
        let c = Conns { storage: WMIConnection::with_namespace_path(NS_STORAGE).expect("WMI に接続できない"), bitlocker: Default::default() };
        let t = Instant::now();
        let s = snapshot(&c).expect("snapshot");
        let first = t.elapsed().as_millis();
        let t = Instant::now();
        assert_eq!(snapshot(&c).expect("2回目").disks.len(), s.disks.len());
        eprintln!("1回目 {first} ms / 2回目 {} ms", t.elapsed().as_millis());
        eprintln!("disks={} partitions={} volumes={} physical={}", s.disks.len(), s.partitions.len(), s.volumes.len(), s.physical.len());
        for d in &s.disks {
            assert!(slicesight_core::layout::disk_layout(&s, d.number).is_ok(), "配置図 {}", d.number);
        }
        let cp = s.partitions.iter().find(|p| p.drive_letter == Some('C')).expect("C:");
        assert_eq!(s.volume_of(cp).and_then(|v| v.drive_letter), Some('C'));
        for p in &s.physical {
            eprintln!("physical {} health={} op={:?} rel={:?}", p.device_id, p.health_status, p.operational_status, p.reliability);
        }
        for p in &s.partitions {
            eprintln!("partition {}/{} off={} {:?} gpt={:?} mbr={:?} paths={}", p.disk_number, p.partition_number, p.offset, p.drive_letter, p.gpt_type, p.mbr_type, p.access_paths.len());
        }
        for v in &s.volumes {
            eprintln!("volume {:?} {} type={} bitlocker={:?}", v.drive_letter, v.file_system, v.drive_type, v.bitlocker);
        }
        if let Some(Err(e)) = c.bitlocker.get() {
            eprintln!("bitlocker connect: {e}");
        }
        assert!(!s.disks.is_empty() && !s.partitions.is_empty() && !s.volumes.is_empty() && !s.physical.is_empty());
        assert!(s.disks.iter().all(|d| !d.object_path.is_empty()));
        assert!(s.partitions.iter().all(|p| !p.object_path.is_empty()));
        for p in &s.partitions {
            let d = s.disk(p.disk_number).expect("パーティションのディスク");
            match d.partition_style {
                style::GPT => {
                    assert!(p.mbr_type.is_none());
                    let g = p.gpt_type.as_deref().expect("GPT の種類");
                    assert!(!g.contains('{') && g == g.to_ascii_lowercase(), "{g}");
                }
                style::MBR => assert!(p.gpt_type.is_none()),
                _ => {}
            }
        }
        for d in &s.disks {
            assert_eq!(d.guid.is_some(), d.partition_style == style::GPT);
            assert!(d.partition_style == style::MBR || d.signature.is_none());
        }
        assert!(s.partitions.iter().any(|p| p.drive_letter == Some('C') && p.offset > 0 && p.volume_path().is_some()));
        if !crate::sys::is_elevated() {
            // 一般権限: 信頼性カウンターと BitLocker はアクセス拒否(この PC の実物)
            assert!(s.physical.iter().all(|p| p.reliability == Err(Unavailable::Permission)), "{:?}", s.physical);
            assert!(s.volumes.iter().all(|v| v.bitlocker == BitLocker::Unknown));
        }
    }
}
