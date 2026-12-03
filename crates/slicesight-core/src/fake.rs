//! 試験と画面の見本のための偽の Storage。メモリの Snapshot を、本物と同じ形で変えていく。
//! 「途中で失敗する」(fail に積んだ失敗を、その API の次の呼び出しで返す)と、
//! 「状態が途中で変わる」(before で呼ぶ直前に Snapshot を書き換える)を作れる(仕様書 §0)。

use crate::model::{BitLocker, Disk, Partition, PhysicalDisk, Reliability, Snapshot, Unavailable, Volume, bus, gpt, style};
use crate::storage::{Call, CreateRequest, CreatedRaw, NewPartition, OpFail, Storage, StorageError, SupportedSize};

pub const MIB: u64 = 1024 * 1024;
pub const GIB: u64 = 1024 * MIB;

type Hook = Box<dyn FnMut(Call, &mut Snapshot) + Send>;

pub struct FakeStorage {
    pub snap: Snapshot,
    /// (API, 失敗)。その API が次に呼ばれた時に、先頭から1つ取り出して返す
    pub fail: Vec<(Call, OpFail)>,
    /// 各 API を呼ぶ直前に呼ぶ(状態が途中で変わる場面を作る)
    pub before: Option<Hook>,
    /// 呼ばれた順
    pub calls: Vec<Call>,
    /// Some なら snapshot() がこの誤りを返す
    pub snapshot_error: Option<StorageError>,
    next_guid: u32,
}

impl FakeStorage {
    pub fn new(snap: Snapshot) -> FakeStorage {
        FakeStorage { snap, fail: Vec::new(), before: None, calls: Vec::new(), snapshot_error: None, next_guid: 0x100 }
    }

    /// 見本の PC(物理ディスク3台と、検証用の VHDX が GPT と MBR の2台)
    pub fn demo() -> FakeStorage {
        FakeStorage::new(demo_snapshot())
    }

    fn enter(&mut self, call: Call) -> Result<(), OpFail> {
        self.calls.push(call);
        if let Some(h) = self.before.as_mut() {
            h(call, &mut self.snap);
        }
        if let Some(i) = self.fail.iter().position(|(c, _)| *c == call) {
            return Err(self.fail.remove(i).1);
        }
        Ok(())
    }

    fn part_mut(&mut self, p: &Partition) -> Result<&mut Partition, OpFail> {
        self.snap
            .partitions
            .iter_mut()
            .find(|x| x.object_path == p.object_path)
            .ok_or(OpFail::Call("パーティションが見つかりません".into()))
    }

    fn vol_mut(&mut self, path: &str) -> Option<&mut Volume> {
        self.snap.volumes.iter_mut().find(|v| v.path.eq_ignore_ascii_case(path))
    }
}

impl Storage for FakeStorage {
    fn snapshot(&mut self) -> Result<Snapshot, StorageError> {
        self.calls.push(Call::Snapshot);
        if let Some(h) = self.before.as_mut() {
            h(Call::Snapshot, &mut self.snap);
        }
        match &self.snapshot_error {
            Some(e) => Err(e.clone()),
            None => Ok(self.snap.clone()),
        }
    }

    fn supported_size(&mut self, p: &Partition) -> Result<SupportedSize, OpFail> {
        self.enter(Call::SupportedSize)?;
        let cur = self.part_mut(p)?.clone();
        let disk = self.snap.disk(cur.disk_number).cloned().unwrap_or_default();
        let next = self
            .snap
            .partitions_of(cur.disk_number)
            .into_iter()
            .map(|x| x.offset)
            .filter(|&o| o > cur.offset)
            .min()
            .unwrap_or(disk.size.saturating_sub(MIB));
        let min = (cur.size / 2 / MIB * MIB).max(64 * MIB).min(cur.size);
        Ok(SupportedSize { min, max: next - cur.offset })
    }

    fn set_label(&mut self, v: &Volume, label: &str) -> Result<(), OpFail> {
        self.enter(Call::SetLabel)?;
        let vol = self.vol_mut(&v.path).ok_or(OpFail::Call("ボリュームが見つかりません".into()))?;
        vol.label = label.to_string();
        Ok(())
    }

    fn add_access_path(&mut self, p: &Partition, letter: char) -> Result<(), OpFail> {
        self.enter(Call::AddAccessPath)?;
        if self.snap.used_letters().contains(&letter) {
            return Err(OpFail::Code(42002));
        }
        let part = self.part_mut(p)?;
        part.access_paths.insert(0, format!("{letter}:\\"));
        if part.drive_letter.is_none() {
            part.drive_letter = Some(letter);
        }
        let vp = part.volume_path().map(str::to_string);
        let cur = part.drive_letter;
        if let Some(v) = vp.and_then(|vp| self.vol_mut(&vp)) {
            v.drive_letter = cur;
        }
        Ok(())
    }

    fn remove_access_path(&mut self, p: &Partition, letter: char) -> Result<(), OpFail> {
        self.enter(Call::RemoveAccessPath)?;
        let part = self.part_mut(p)?;
        let path = format!("{letter}:\\");
        let before = part.access_paths.len();
        part.access_paths.retain(|a| !a.eq_ignore_ascii_case(&path));
        if part.access_paths.len() == before {
            return Err(OpFail::Code(40001));
        }
        part.drive_letter = part.access_paths.iter().find_map(|a| {
            let c = a.chars().next()?;
            (a.len() == 3 && a.ends_with(":\\")).then_some(c)
        });
        let vp = part.volume_path().map(str::to_string);
        let cur = part.drive_letter;
        if let Some(v) = vp.and_then(|vp| self.vol_mut(&vp)) {
            v.drive_letter = cur;
        }
        Ok(())
    }

    fn resize(&mut self, p: &Partition, size: u64) -> Result<(), OpFail> {
        self.enter(Call::Resize)?;
        let part = self.part_mut(p)?;
        part.size = size;
        let vp = part.volume_path().map(str::to_string);
        if let Some(v) = vp.and_then(|vp| self.vol_mut(&vp)) {
            let used = v.size - v.size_remaining;
            v.size = size;
            v.size_remaining = size.saturating_sub(used);
        }
        Ok(())
    }

    fn create_partition(&mut self, d: &Disk, req: &CreateRequest) -> Result<CreatedRaw, OpFail> {
        self.enter(Call::CreatePartition)?;
        let letter_unavailable = self.snap.used_letters().contains(&req.drive_letter);
        self.next_guid += 1;
        let vpath = format!("\\\\?\\Volume{{fa4e0000-0000-0000-0000-{:012x}}}\\", self.next_guid);
        let number = self.snap.partitions_of(d.number).len() as u32 + 1;
        let letter = (!letter_unavailable).then_some(req.drive_letter);
        let mut access_paths = vec![vpath.clone()];
        if let Some(l) = letter {
            access_paths.insert(0, format!("{l}:\\"));
        }
        let part = Partition {
            object_path: format!("fake:part:{}:{}", d.number, req.offset),
            disk_number: d.number,
            partition_number: number,
            offset: req.offset,
            size: req.size,
            drive_letter: letter,
            access_paths,
            gpt_type: req.gpt_type.clone(),
            mbr_type: req.mbr_type,
            transition_state: 1,
            ..Default::default()
        };
        self.snap.partitions.push(part.clone());
        self.snap.volumes.push(Volume {
            object_path: format!("fake:vol:{vpath}"),
            path: vpath,
            drive_letter: letter,
            drive_type: 3,
            size: req.size,
            size_remaining: req.size,
            bitlocker: BitLocker::NotPresent,
            ..Default::default()
        });
        if let Some(disk) = self.snap.disks.iter_mut().find(|x| x.number == d.number) {
            disk.largest_free_extent = disk.largest_free_extent.saturating_sub(req.size);
        }
        Ok(CreatedRaw { partition: part, letter_unavailable })
    }

    fn format_new(&mut self, new: &NewPartition, fs: &str, label: &str) -> Result<(), OpFail> {
        self.enter(Call::FormatNew)?;
        let vp = new.partition().volume_path().ok_or(OpFail::Call("ボリュームが見つかりません".into()))?.to_string();
        let v = self.vol_mut(&vp).ok_or(OpFail::Call("ボリュームが見つかりません".into()))?;
        v.file_system = fs.to_string();
        v.label = label.to_string();
        v.size_remaining = v.size - v.size / 100;
        Ok(())
    }
}

fn disk(number: u32, name: &str, bus_type: u16, part_style: u16, size: u64, id: &str) -> Disk {
    Disk {
        object_path: format!("fake:disk:{number}"),
        number,
        unique_id: id.into(),
        friendly_name: name.into(),
        bus: bus_type,
        partition_style: part_style,
        size,
        largest_free_extent: MIB,
        logical_sector_size: 512,
        guid: (part_style == style::GPT).then(|| format!("{{0000aaaa-0000-0000-0000-00000000000{number}}}")),
        signature: (part_style == style::MBR).then_some(0x1234_5600 + number),
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn part(disk: u32, n: u32, offset: u64, size: u64, letter: Option<char>, gpt_type: Option<&str>, mbr: Option<u16>, vol: Option<&str>) -> Partition {
    let mut access_paths = Vec::new();
    if let Some(l) = letter {
        access_paths.push(format!("{l}:\\"));
    }
    if let Some(v) = vol {
        access_paths.push(format!("\\\\?\\Volume{{{v}}}\\"));
    }
    let g = gpt_type.unwrap_or("");
    Partition {
        object_path: format!("fake:part:{disk}:{offset}"),
        disk_number: disk,
        partition_number: n,
        offset,
        size,
        drive_letter: letter,
        access_paths,
        gpt_type: gpt_type.map(str::to_string),
        mbr_type: mbr,
        is_system: g == gpt::EFI,
        is_hidden: g == gpt::EFI || g == gpt::MSR || g == gpt::RECOVERY,
        transition_state: 1,
        ..Default::default()
    }
}

fn vol(guid: &str, letter: Option<char>, label: &str, fs: &str, size: u64, free: u64) -> Volume {
    Volume {
        object_path: format!("fake:vol:{guid}"),
        path: format!("\\\\?\\Volume{{{guid}}}\\"),
        drive_letter: letter,
        label: label.into(),
        file_system: fs.into(),
        drive_type: 3,
        size,
        size_remaining: free,
        bitlocker: BitLocker::NotPresent,
    }
}

fn rel(temp: u8, max: u8, wear: u8, hours: u32) -> Reliability {
    Reliability {
        temperature: Some(temp),
        temperature_max: Some(max),
        wear: Some(wear),
        power_on_hours: Some(hours),
        read_errors_total: Some(0),
        read_errors_uncorrected: Some(0),
        write_errors_total: Some(0),
        write_errors_uncorrected: Some(0),
    }
}

/// 見本の構成。番号・ID は架空
pub fn demo_snapshot() -> Snapshot {
    let tb = 1_000_204_886_016u64;
    let c_size = tb - 122_683_392 - 1_000_341_504 - MIB;
    let mut s = Snapshot {
        disks: vec![
            disk(0, "CT1000MX500SSD1", bus::SATA, style::GPT, tb, "500A0715E4B70001"),
            disk(1, "Samsung SSD 980 1TB", bus::NVME, style::GPT, tb, "eui.002538D621A00002"),
            disk(2, "WD My Passport 0827", bus::USB, style::MBR, 1_000_170_586_112, "USBSTOR\\DISK&VEN_WD&PROD_MY_PASSPORT\\0003"),
            disk(3, "Msft Virtual Disk", bus::FILE_BACKED_VIRTUAL, style::GPT, 4 * GIB, "60022480A1B2C3D43F9A01C2"),
            disk(4, "Msft Virtual Disk", bus::FILE_BACKED_VIRTUAL, style::MBR, 4 * GIB, "60022480E5F6A7B89C0D11E4"),
        ],
        partitions: vec![
            part(0, 1, MIB, 100 * MIB, None, Some(gpt::EFI), None, Some("11111111-0000-0000-0000-000000000001")),
            part(0, 2, 101 * MIB, 16 * MIB, None, Some(gpt::MSR), None, None),
            part(0, 3, 122_683_392, c_size, Some('C'), Some(gpt::BASIC_DATA), None, Some("11111111-0000-0000-0000-000000000003")),
            part(0, 4, 122_683_392 + c_size, 1_000_341_504, None, Some(gpt::RECOVERY), None, Some("11111111-0000-0000-0000-000000000004")),
            part(1, 1, 17_408, 16_759_808, None, Some(gpt::MSR), None, None),
            part(1, 2, 16 * MIB, tb - 17 * MIB, Some('D'), Some(gpt::BASIC_DATA), None, Some("22222222-0000-0000-0000-000000000002")),
            part(2, 1, MIB, 1_000_169_520_640, Some('L'), None, Some(7), Some("33333333-0000-0000-0000-000000000001")),
            part(3, 1, MIB, GIB, Some('R'), Some(gpt::BASIC_DATA), None, Some("44444444-0000-0000-0000-000000000001")),
            part(3, 2, GIB + MIB, GIB, Some('S'), Some(gpt::BASIC_DATA), None, Some("44444444-0000-0000-0000-000000000002")),
            part(4, 1, MIB, GIB, Some('T'), None, Some(7), Some("55555555-0000-0000-0000-000000000001")),
            part(4, 2, GIB + MIB, GIB, Some('U'), None, Some(7), Some("55555555-0000-0000-0000-000000000002")),
        ],
        volumes: vec![
            vol("11111111-0000-0000-0000-000000000001", None, "", "FAT32", 100 * MIB, 70 * MIB),
            vol("11111111-0000-0000-0000-000000000003", Some('C'), "", "NTFS", c_size, 367 * GIB),
            vol("11111111-0000-0000-0000-000000000004", None, "", "NTFS", 1_000_337_408, 109_674_496),
            vol("22222222-0000-0000-0000-000000000002", Some('D'), "Data", "NTFS", tb - 17 * MIB, 152 * GIB),
            vol("33333333-0000-0000-0000-000000000001", Some('L'), "Backup", "exFAT", 1_000_138_866_688, 605 * GIB),
            vol("44444444-0000-0000-0000-000000000001", Some('R'), "Test1", "NTFS", GIB, 700 * MIB),
            vol("44444444-0000-0000-0000-000000000002", Some('S'), "Test2", "NTFS", GIB, 900 * MIB),
            vol("55555555-0000-0000-0000-000000000001", Some('T'), "Mbr1", "NTFS", GIB, 700 * MIB),
            vol("55555555-0000-0000-0000-000000000002", Some('U'), "Mbr2", "NTFS", GIB, 900 * MIB),
        ],
        physical: vec![
            PhysicalDisk {
                device_id: "0".into(),
                friendly_name: "CT1000MX500SSD1".into(),
                media_type: 4,
                bus: bus::SATA,
                size: tb,
                firmware: "M3CR033".into(),
                health_status: 0,
                operational_status: vec![2],
                reliability: Ok(rel(36, 70, 12, 9_120)),
            },
            PhysicalDisk {
                device_id: "1".into(),
                friendly_name: "Samsung SSD 980 1TB".into(),
                media_type: 4,
                bus: bus::NVME,
                size: tb,
                firmware: "2B4QFXO7".into(),
                health_status: 0,
                operational_status: vec![2],
                reliability: Ok(rel(58, 70, 83, 12_034)),
            },
            PhysicalDisk {
                device_id: "2".into(),
                friendly_name: "WD My Passport 0827".into(),
                media_type: 3,
                bus: bus::USB,
                size: 1_000_170_586_112,
                firmware: "1012".into(),
                health_status: 0,
                operational_status: vec![2],
                reliability: Err(Unavailable::NotSupported),
            },
        ],
    };
    // C: は Windows の起動ドライブ(IsBoot)
    s.partitions.iter_mut().filter(|p| p.drive_letter == Some('C')).for_each(|p| p.is_boot = true);
    // 末尾の未割り当て(VHDX の約 2 GiB)
    for d in s.disks.iter_mut().filter(|d| d.bus == bus::FILE_BACKED_VIRTUAL) {
        d.largest_free_extent = 2 * GIB - 2 * MIB;
    }
    s
}
