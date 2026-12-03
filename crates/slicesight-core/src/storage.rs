//! Storage Management API を呼ぶ層の約束(trait)。win が本物を、fake.rs が試験用の偽物を実装する。
//! 変更系は ops.rs の手順(§9.2)からだけ呼ぶ。Format は NewPartition(core だけが作れる)からしか受け取らない(INV-5)。
//! 削除・初期化・形式変換・オンライン/オフライン・属性の変更の口は、ここに作らない(INV-6)。

use crate::model::{Disk, Partition, Snapshot, Volume};

/// WMI に接続できない・応答しない(NG_WMI・E-7)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StorageError {
    Connect(String),
    Timeout,
}

/// メソッドの失敗。Code はメソッドの戻り値(4097・40001・42008 など。画面設計書 §10)
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpFail {
    Code(u32),
    /// 呼び出しそのものが失敗した(COM の HRESULT など)
    Call(String),
    /// INV-1・INV-9 などで、呼ぶ手前で止めた(呼んでいない)
    Refused(String),
}

/// GetSupportedSize の結果
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SupportedSize {
    pub min: u64,
    pub max: u64,
}

/// MSFT_Disk.CreatePartition の引数(§9.2 の表。Alignment は 1048576)
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CreateRequest {
    pub offset: u64,
    pub size: u64,
    pub alignment: u32,
    /// GPT なら Basic data
    pub gpt_type: Option<String>,
    /// MBR なら 7
    pub mbr_type: Option<u16>,
    pub drive_letter: char,
}

/// CreatePartition が返した後に、取り直して見つけた新しいパーティション
#[derive(Clone, Debug, PartialEq)]
pub struct CreatedRaw {
    pub partition: Partition,
    /// 戻り値 42002(指定の文字が使えず、文字なしで作られた。E-33)
    pub letter_unavailable: bool,
}

/// 同じ操作の中で CreatePartition が返した直後のパーティション。core の ops だけが作れる(INV-5)
#[derive(Clone, Debug, PartialEq)]
pub struct NewPartition {
    partition: Partition,
}

impl NewPartition {
    pub(crate) fn new(partition: Partition) -> NewPartition {
        NewPartition { partition }
    }

    pub fn partition(&self) -> &Partition {
        &self.partition
    }
}

/// 呼ぶ API の名前(偽物の失敗の差し込みと、呼んだ順の記録に使う)
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Call {
    Snapshot,
    SupportedSize,
    SetLabel,
    AddAccessPath,
    RemoveAccessPath,
    Resize,
    CreatePartition,
    FormatNew,
}

/// Storage Management API の口。メソッドは WMI を呼ぶ専用のスレッドから1つずつ呼ぶ
/// (本物は COM の接続がスレッドに結び付くので Send でない。そのスレッドの中で作る)
pub trait Storage {
    /// ディスク・パーティション・ボリューム・物理ディスク(と信頼性カウンター・BitLocker)を全部読む
    fn snapshot(&mut self) -> Result<Snapshot, StorageError>;
    /// MSFT_Partition.GetSupportedSize(読み取り)
    fn supported_size(&mut self, p: &Partition) -> Result<SupportedSize, OpFail>;
    /// MSFT_Volume.SetFileSystemLabel
    fn set_label(&mut self, v: &Volume, label: &str) -> Result<(), OpFail>;
    /// MSFT_Partition.AddAccessPath(`path` は `E:` か `E:\`。書式は win が決める)
    fn add_access_path(&mut self, p: &Partition, letter: char) -> Result<(), OpFail>;
    /// MSFT_Partition.RemoveAccessPath
    fn remove_access_path(&mut self, p: &Partition, letter: char) -> Result<(), OpFail>;
    /// MSFT_Partition.Resize
    fn resize(&mut self, p: &Partition, size: u64) -> Result<(), OpFail>;
    /// MSFT_Disk.CreatePartition。作られたパーティションを取り直して返す
    fn create_partition(&mut self, d: &Disk, req: &CreateRequest) -> Result<CreatedRaw, OpFail>;
    /// 新しいパーティションの MSFT_Volume.Format(Full=FALSE)。`fs` は `NTFS` か `exFAT`
    fn format_new(&mut self, new: &NewPartition, fs: &str, label: &str) -> Result<(), OpFail>;
}
