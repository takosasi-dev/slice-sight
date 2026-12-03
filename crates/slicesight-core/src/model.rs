//! Storage Management API(MSFT_Disk・MSFT_Partition・MSFT_Volume・MSFT_PhysicalDisk・信頼性カウンター)から取った値の形。
//! Windows の型に依存しない。win が埋め、core の規則と app の画面が読む。
//! 数値の種類(BusType・PartitionStyle・HealthStatus 等)は生の番号のまま持ち、意味は関数で引く。

use serde::{Deserialize, Serialize};

/// MSFT_Disk.BusType の番号(仕様書 §4)
pub mod bus {
    pub const USB: u16 = 7;
    pub const SATA: u16 = 11;
    pub const FILE_BACKED_VIRTUAL: u16 = 15;
    pub const STORAGE_SPACES: u16 = 16;
    pub const NVME: u16 = 17;
}

/// MSFT_Disk.PartitionStyle
pub mod style {
    pub const UNKNOWN: u16 = 0;
    pub const MBR: u16 = 1;
    pub const GPT: u16 = 2;
}

/// MSFT_Partition.GptType(小文字・波かっこなし。win が `{...}` を外して小文字にして入れる)
pub mod gpt {
    pub const EFI: &str = "c12a7328-f81f-11d2-ba4b-00a0c93ec93b";
    pub const MSR: &str = "e3c9e316-0b5c-4db8-817d-f92df00215ae";
    pub const BASIC_DATA: &str = "ebd0a0a2-b9e5-4433-87c0-68b6b72699c7";
    pub const RECOVERY: &str = "de94bba4-06d1-4d40-a16a-bfd50179d6ac";
    pub const LDM_METADATA: &str = "5808c8aa-7e8f-42e0-85d2-e1e90434cfb3";
    pub const LDM_DATA: &str = "af9b60a0-1431-4f62-bc68-3311714a69ad";
}

/// 画面に出すバスの名前(画面設計書 §4)
pub fn bus_name(bus: u16) -> &'static str {
    match bus {
        bus::USB => "USB",
        bus::SATA => "SATA",
        bus::NVME => "NVMe",
        bus::FILE_BACKED_VIRTUAL => "仮想(VHDX)",
        bus::STORAGE_SPACES => "記憶域スペース",
        _ => "その他",
    }
}

pub fn style_name(style: u16) -> &'static str {
    match style {
        style::MBR => "MBR",
        style::GPT => "GPT",
        _ => "不明",
    }
}

/// MSFT_Disk の1台
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Disk {
    /// WMI のインスタンスの識別(メソッドを呼ぶ時に使う。__PATH)
    pub object_path: String,
    pub number: u32,
    pub unique_id: String,
    pub friendly_name: String,
    pub bus: u16,
    pub partition_style: u16,
    pub size: u64,
    pub largest_free_extent: u64,
    pub logical_sector_size: u32,
    pub is_offline: bool,
    pub is_read_only: bool,
    pub is_boot: bool,
    pub is_system: bool,
    /// GPT の時だけ
    pub guid: Option<String>,
    /// MBR の時だけ
    pub signature: Option<u32>,
    /// MSFT_Disk.NumberOfPartitions。読めたパーティションの数と違えば、配置図を作らない(行の読み落とし)
    pub number_of_partitions: Option<u32>,
}

impl Disk {
    /// 確認の窓に出す UniqueId の末尾8文字(INV-8)
    pub fn id_tail(&self) -> String {
        let chars: Vec<char> = self.unique_id.chars().collect();
        chars[chars.len().saturating_sub(8)..].iter().collect()
    }
}

/// MSFT_Partition の1つ。開始位置は MSFT_Partition.Offset(この PC の実物にはある。仕様書 §4 の前提と違う。docs/DECISIONS.md)
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Partition {
    pub object_path: String,
    pub disk_number: u32,
    pub partition_number: u32,
    pub offset: u64,
    pub size: u64,
    pub drive_letter: Option<char>,
    /// `C:\`・`\\?\Volume{...}\` など
    pub access_paths: Vec<String>,
    /// 小文字・波かっこなし。MBR のディスクでは None
    pub gpt_type: Option<String>,
    /// GPT のディスクでは None
    pub mbr_type: Option<u16>,
    pub is_boot: bool,
    pub is_system: bool,
    pub is_hidden: bool,
    pub is_offline: bool,
    pub is_read_only: bool,
    pub is_shadow_copy: bool,
    pub is_active: bool,
    /// 1=安定、2=拡張中、3=縮小中
    pub transition_state: u16,
}

impl Partition {
    /// AccessPaths の中のボリュームの GUID パス(`\\?\Volume{...}\`)
    pub fn volume_path(&self) -> Option<&str> {
        self.access_paths.iter().map(String::as_str).find(|p| p.starts_with("\\\\?\\Volume{"))
    }

    pub fn end(&self) -> u64 {
        self.offset + self.size
    }

    /// 配置図に書く種類の名前(EFI・MSR・回復)。ふつうのデータ用は None
    pub fn kind_name(&self) -> Option<&'static str> {
        match self.gpt_type.as_deref() {
            Some(gpt::EFI) => Some("EFI"),
            Some(gpt::MSR) => Some("MSR"),
            Some(gpt::RECOVERY) => Some("回復"),
            Some(gpt::LDM_METADATA) | Some(gpt::LDM_DATA) => Some("LDM"),
            Some(gpt::BASIC_DATA) | None => None,
            Some(_) => Some("その他"),
        }
    }
}

/// BitLocker の状態(Win32_EncryptableVolume.GetConversionStatus。仕様書 §4・§8.7)
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum BitLocker {
    /// BitLocker の仕組みが無い PC(名前空間かクラスが無い)。ConversionStatus 0 と同じに扱う(§8.7 の決定)
    NotPresent,
    /// ConversionStatus の値(0=FullyDecrypted … 5=DecryptionPaused)
    Status(u32),
    /// FVE_E_LOCKED_VOLUME
    Locked,
    /// 権限が無い・取れない
    #[default]
    Unknown,
}

impl BitLocker {
    /// 変更系の対象にできる(ConversionStatus が 0 と確認できる)か(INV-2)
    pub fn confirmed_decrypted(self) -> bool {
        matches!(self, BitLocker::NotPresent | BitLocker::Status(0))
    }

    /// 概要の表に出す文字
    pub fn label(self) -> &'static str {
        match self {
            BitLocker::NotPresent | BitLocker::Status(0) => "なし",
            BitLocker::Status(1) => "暗号化済み",
            BitLocker::Status(2) => "暗号化中",
            BitLocker::Status(3) => "復号中",
            BitLocker::Status(4) => "暗号化を一時停止",
            BitLocker::Status(5) => "復号を一時停止",
            BitLocker::Status(_) => "不明",
            BitLocker::Locked => "ロック中",
            BitLocker::Unknown => "不明",
        }
    }
}

/// MSFT_Volume の1つ
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Volume {
    pub object_path: String,
    /// `\\?\Volume{...}\`
    pub path: String,
    pub drive_letter: Option<char>,
    pub label: String,
    /// `NTFS`・`exFAT`・`FAT32`・`ReFS`・`CDFS`・空
    pub file_system: String,
    /// 2=リムーバブル、3=固定、4=ネットワーク、5=光学
    pub drive_type: u32,
    pub size: u64,
    pub size_remaining: u64,
    pub bitlocker: BitLocker,
}

/// 取れなかった理由(画面設計書 §7「取得できません(…)」)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Unavailable {
    NotSupported,
    NoValue,
    Permission,
}

impl Unavailable {
    pub fn text(self) -> &'static str {
        match self {
            Unavailable::NotSupported => "取得できません(未対応)",
            Unavailable::NoValue => "取得できません(値なし)",
            Unavailable::Permission => "取得できません(権限)",
        }
    }
}

/// MSFT_StorageReliabilityCounter。None は値が空(null)
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reliability {
    pub temperature: Option<u8>,
    pub temperature_max: Option<u8>,
    pub wear: Option<u8>,
    pub power_on_hours: Option<u32>,
    pub read_errors_total: Option<u64>,
    pub read_errors_uncorrected: Option<u64>,
    pub write_errors_total: Option<u64>,
    pub write_errors_uncorrected: Option<u64>,
}

/// MSFT_PhysicalDisk の1台
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PhysicalDisk {
    pub device_id: String,
    pub friendly_name: String,
    /// 3=HDD、4=SSD、0=不明
    pub media_type: u16,
    pub bus: u16,
    pub size: u64,
    pub firmware: String,
    /// 0=Healthy、1=Warning、2=Unhealthy、5=Unknown(この PC の実物の文字の対応は docs/DECISIONS.md)
    pub health_status: u16,
    /// 2=OK など(複数)
    pub operational_status: Vec<u16>,
    pub reliability: Result<Reliability, Unavailable>,
}

/// ボリュームの容量(GetDiskFreeSpaceExW。WMI が無くても取れる。FR-2・E-7)
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct VolumeSpace {
    pub letter: char,
    /// `\\?\Volume{...}\`(GetVolumeNameForVolumeMountPointW)。取れなければ空
    pub guid_path: String,
    pub label: String,
    pub file_system: String,
    /// 2=リムーバブル、3=固定(GetDriveTypeW)
    pub drive_type: u32,
    pub total: u64,
    /// 全体の空き(lpTotalNumberOfFreeBytes。E-9)
    pub free: u64,
    /// BitLocker でロック中などで容量が読めない
    pub locked: bool,
}

/// 1回の取得の結果(FR-1)。WMI が読めなかった部分は空で、理由を error に持つ
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub disks: Vec<Disk>,
    pub partitions: Vec<Partition>,
    pub volumes: Vec<Volume>,
    pub physical: Vec<PhysicalDisk>,
}

impl Snapshot {
    pub fn disk(&self, number: u32) -> Option<&Disk> {
        self.disks.iter().find(|d| d.number == number)
    }

    /// そのディスクのパーティションを開始位置の順に
    pub fn partitions_of(&self, disk: u32) -> Vec<&Partition> {
        let mut v: Vec<&Partition> = self.partitions.iter().filter(|p| p.disk_number == disk).collect();
        v.sort_by_key(|p| p.offset);
        v
    }

    /// パーティションのボリューム(GUID パスで結ぶ)
    pub fn volume_of(&self, p: &Partition) -> Option<&Volume> {
        let vp = p.volume_path()?;
        self.volumes.iter().find(|v| v.path.eq_ignore_ascii_case(vp))
    }

    /// 使われているドライブ文字
    pub fn used_letters(&self) -> Vec<char> {
        let mut v: Vec<char> = self
            .partitions
            .iter()
            .filter_map(|p| p.drive_letter)
            .chain(self.volumes.iter().filter_map(|v| v.drive_letter))
            .collect();
        v.sort();
        v.dedup();
        v
    }
}
