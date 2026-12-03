//! core の Storage を WMI で実装する入れ物。接続(名前空間ごと)を持ち、読み取りは wmi_read、変更系は wmi_ops に渡す。
//! 接続は WMI を呼ぶ専用のスレッドの中で作る(COM の接続はスレッドに結び付く。Send でない)。
//! 接続できなければ、次の snapshot でもう一度試す(E-7)。

use slicesight_core::model::{Disk, Partition, Snapshot, Volume};
use slicesight_core::storage::{CreateRequest, CreatedRaw, NewPartition, OpFail, Storage, StorageError, SupportedSize};
use std::cell::OnceCell;
use wmi::WMIConnection;

pub const NS_STORAGE: &str = "ROOT\\Microsoft\\Windows\\Storage";
pub const NS_BITLOCKER: &str = "ROOT\\CIMV2\\Security\\MicrosoftVolumeEncryption";

/// 名前空間ごとの接続。Storage 以外は使う時に初めて作る
pub struct Conns {
    pub storage: WMIConnection,
    /// BitLocker の名前空間。Err は接続できなかった理由(名前空間が無い・権限が無い)
    pub bitlocker: OnceCell<Result<WMIConnection, String>>,
}

pub struct WmiStorage {
    conns: Option<Conns>,
}

impl WmiStorage {
    /// WMI を呼ぶスレッドの中で呼ぶ。接続に失敗しても作れる(snapshot が Connect の誤りを返す)
    pub fn new() -> WmiStorage {
        WmiStorage { conns: connect().ok() }
    }

    fn conns(&mut self) -> Result<&Conns, StorageError> {
        if self.conns.is_none() {
            self.conns = Some(connect()?);
        }
        Ok(self.conns.as_ref().expect("上で入れた"))
    }

    fn op_conns(&mut self) -> Result<&Conns, OpFail> {
        self.conns().map_err(|e| OpFail::Call(format!("{e:?}")))
    }
}

impl Default for WmiStorage {
    fn default() -> Self {
        WmiStorage::new()
    }
}

fn connect() -> Result<Conns, StorageError> {
    let storage = WMIConnection::with_namespace_path(NS_STORAGE).map_err(|e| StorageError::Connect(e.to_string()))?;
    Ok(Conns { storage, bitlocker: OnceCell::new() })
}

impl Storage for WmiStorage {
    fn snapshot(&mut self) -> Result<Snapshot, StorageError> {
        let r = crate::wmi_read::snapshot(self.conns()?);
        if matches!(r, Err(StorageError::Connect(_))) {
            self.conns = None; // 次はつなぎ直す
        }
        r
    }

    fn supported_size(&mut self, p: &Partition) -> Result<SupportedSize, OpFail> {
        crate::wmi_ops::supported_size(self.op_conns()?, p)
    }

    fn set_label(&mut self, v: &Volume, label: &str) -> Result<(), OpFail> {
        crate::wmi_ops::set_label(self.op_conns()?, v, label)
    }

    fn add_access_path(&mut self, p: &Partition, letter: char) -> Result<(), OpFail> {
        crate::wmi_ops::add_access_path(self.op_conns()?, p, letter)
    }

    fn remove_access_path(&mut self, p: &Partition, letter: char) -> Result<(), OpFail> {
        crate::wmi_ops::remove_access_path(self.op_conns()?, p, letter)
    }

    fn resize(&mut self, p: &Partition, size: u64) -> Result<(), OpFail> {
        crate::wmi_ops::resize(self.op_conns()?, p, size)
    }

    fn create_partition(&mut self, d: &Disk, req: &CreateRequest) -> Result<CreatedRaw, OpFail> {
        crate::wmi_ops::create_partition(self.op_conns()?, d, req)
    }

    fn format_new(&mut self, new: &NewPartition, fs: &str, label: &str) -> Result<(), OpFail> {
        crate::wmi_ops::format_new(self.op_conns()?, new, fs, label)
    }
}
