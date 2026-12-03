//! 変更系の操作の共通の手順(§9.2)。プレビュー(Plan)を作り、実行の直前に取り直して照合し(INV-4)、
//! INV-1・INV-2・INV-9 を通った時だけ Storage を呼ぶ。縮小・拡張は範囲を取り直し(INV-3)、文字変更は戻す(INV-7)。
//! ops.log の start/end の行(JSON Lines)を作る。NewPartition を作って新しいパーティションを整えるのはここだけ(INV-5)。

use crate::guard::{self, Env, Ng, OpKind, Sel};
use crate::layout::{self, Segment};
use crate::model::{BitLocker, Partition, Snapshot, Volume, gpt, style};
use crate::sizing::{self, MIB};
use crate::storage::{CreateRequest, NewPartition, OpFail, Storage};
use crate::{texts, units};
use serde_json::{Value, json};

/// 何をするか。サイズはバイト(MiB の倍数)
#[derive(Clone, Debug, PartialEq)]
pub enum Action {
    Label(String),
    Letter(char),
    Shrink(u64),
    Extend(u64),
    Create { size: u64, fs: String, label: String, letter: char },
}

impl Action {
    pub fn kind(&self) -> OpKind {
        match self {
            Action::Label(_) => OpKind::Label,
            Action::Letter(_) => OpKind::Letter,
            Action::Shrink(_) => OpKind::Shrink,
            Action::Extend(_) => OpKind::Extend,
            Action::Create { .. } => OpKind::Create,
        }
    }
}

/// INV-4 で照合する、プレビューの時の値の写し
#[derive(Clone, Debug, PartialEq)]
pub struct Before {
    pub disk_id: String,
    /// GPT の時
    pub disk_guid: Option<String>,
    /// MBR の時
    pub disk_signature: Option<u32>,
    /// パーティションの (Offset, Size)。新規作成では未割り当て領域の (開始, 長さ)
    pub span: (u64, u64),
    pub letter: Option<char>,
    pub fs: Option<String>,
}

/// プレビュー(D1 に出す物と、実行に要る物)
#[derive(Clone, Debug)]
pub struct Plan {
    pub action: Action,
    pub disk_number: u32,
    pub disk_name: String,
    /// UniqueId の末尾8文字(INV-8)
    pub disk_id_tail: String,
    /// 「パーティション S:」「未割り当て領域」
    pub target: String,
    pub before: Before,
    /// 新規作成の CreatePartition の Offset(1 MiB の倍数へ切り上げた値)。他はパーティションの Offset
    pub offset: u64,
    pub size_before: u64,
    pub size_after: u64,
    pub label_before: String,
    /// 実行する内容(呼ぶ API と主な引数)
    pub api: String,
    pub snap_before: Snapshot,
    /// 実行後の予測(D1 の破線の配置図)
    pub snap_after: Snapshot,
}

impl Plan {
    fn sel(&self) -> Sel {
        match self.action {
            Action::Create { .. } => Sel::Free(self.before.span.0),
            _ => Sel::Part(self.before.span.0),
        }
    }
}

/// AddAccessPath・RemoveAccessPath に渡すドライブ文字の書式(`E:\`。§8.2 (d) の実物は未確認)
pub fn access_path(letter: char) -> String {
    format!("{letter}:\\")
}

fn letter_text(l: Option<char>) -> String {
    l.map(|c| format!("{c}:")).unwrap_or_else(|| "(文字なし)".into())
}

fn mib_text(bytes: u64) -> String {
    format!("{} MiB", units::count(bytes / MIB))
}

/// プレビューを作る。選んだ物と操作が合わなければ None
pub fn plan(snap: &Snapshot, disk: u32, sel: Sel, action: Action) -> Option<Plan> {
    let d = snap.disk(disk)?;
    let mut after = snap.clone();
    let kind = action.kind();
    let (before, target, offset, size_before, label_before, api) = match (sel, &action) {
        (Sel::Free(off), Action::Create { size, fs, label, letter }) => {
            let lay = layout::disk_layout(snap, disk).ok()?;
            let seg = lay.segments.iter().find(|s| matches!(s, Segment::Free { .. }) && s.offset() == off)?;
            let spot = sizing::create(seg.offset(), seg.size(), d.largest_free_extent);
            if !create_fits(seg.offset(), seg.size(), d.largest_free_extent, spot.offset, *size) {
                return None;
            }
            let (gpt_type, mbr_type) = new_types(d.partition_style);
            let vpath = "\\\\?\\Volume{plan-new}\\".to_string();
            after.partitions.push(Partition {
                object_path: "plan:new".into(),
                disk_number: disk,
                partition_number: 0,
                offset: spot.offset,
                size: *size,
                drive_letter: Some(*letter),
                access_paths: vec![access_path(*letter), vpath.clone()],
                gpt_type: gpt_type.clone(),
                mbr_type,
                transition_state: 1,
                ..Default::default()
            });
            after.volumes.push(Volume {
                object_path: "plan:new".into(),
                path: vpath,
                drive_letter: Some(*letter),
                label: label.clone(),
                file_system: fs.clone(),
                drive_type: 3,
                size: *size,
                size_remaining: *size,
                bitlocker: BitLocker::NotPresent,
            });
            let ty = match (&gpt_type, mbr_type) {
                (Some(g), _) => format!("GptType = {{{g}}}"),
                (_, Some(m)) => format!("MbrType = {m}"),
                _ => String::new(),
            };
            let api = format!(
                "MSFT_Disk.CreatePartition(Offset = {}, Size = {}, Alignment = {}, {ty}, DriveLetter = {letter}) を呼んでから、新しいボリュームを {fs}・ラベル「{label}」でクイックフォーマット(Full = FALSE)します",
                spot.offset,
                size,
                sizing::ALIGN
            );
            let before = Before { disk_id: d.unique_id.clone(), disk_guid: d.guid.clone(), disk_signature: d.signature, span: (seg.offset(), seg.size()), letter: None, fs: None };
            (before, "未割り当て領域".to_string(), spot.offset, 0, String::new(), api)
        }
        (Sel::Part(off), _) if kind != OpKind::Create => {
            let i = snap.partitions.iter().position(|p| p.disk_number == disk && p.offset == off)?;
            let p = snap.partitions[i].clone();
            let vol = snap.volume_of(&p).cloned();
            let vi = vol.as_ref().and_then(|v| snap.volumes.iter().position(|x| x.path == v.path));
            let api = match &action {
                Action::Label(new) => {
                    after.volumes[vi?].label = new.clone();
                    format!("MSFT_Volume.SetFileSystemLabel(FileSystemLabel = \"{new}\") を呼びます")
                }
                Action::Letter(new) => {
                    let ap = &mut after.partitions[i];
                    ap.access_paths.retain(|a| !(a.len() == 3 && a.ends_with(":\\")));
                    ap.access_paths.insert(0, access_path(*new));
                    ap.drive_letter = Some(*new);
                    if let Some(vi) = vi {
                        after.volumes[vi].drive_letter = Some(*new);
                    }
                    let add = format!("MSFT_Partition.AddAccessPath(AccessPath = \"{}\")", access_path(*new));
                    match p.drive_letter {
                        Some(old) => format!(
                            "{add} を呼んでから、MSFT_Partition.RemoveAccessPath(AccessPath = \"{}\") を呼びます。2つ目が失敗した時は、追加した {new}: を外して元に戻します",
                            access_path(old)
                        ),
                        None => format!("{add} を呼びます"),
                    }
                }
                Action::Shrink(size) | Action::Extend(size) => {
                    after.partitions[i].size = *size;
                    if let Some(vi) = vi {
                        let v = &mut after.volumes[vi];
                        let used = v.size.saturating_sub(v.size_remaining);
                        v.size = *size;
                        v.size_remaining = size.saturating_sub(used);
                    }
                    format!("MSFT_Partition.GetSupportedSize を呼んでから、MSFT_Partition.Resize(Size = {size}) を呼びます")
                }
                Action::Create { .. } => return None,
            };
            let before = Before {
                disk_id: d.unique_id.clone(),
                disk_guid: d.guid.clone(),
                disk_signature: d.signature,
                span: (p.offset, p.size),
                letter: p.drive_letter,
                fs: vol.as_ref().map(|v| v.file_system.clone()),
            };
            let label = vol.map(|v| v.label).unwrap_or_default();
            (before, format!("パーティション {}", letter_text(p.drive_letter)), p.offset, p.size, label, api)
        }
        _ => return None,
    };
    let size_after = match &action {
        Action::Shrink(s) | Action::Extend(s) | Action::Create { size: s, .. } => *s,
        _ => size_before,
    };
    Some(Plan {
        action,
        disk_number: disk,
        disk_name: d.friendly_name.clone(),
        disk_id_tail: d.id_tail(),
        target,
        before,
        offset,
        size_before,
        size_after,
        label_before,
        api,
        snap_before: snap.clone(),
        snap_after: after,
    })
}

/// 新規作成の開始位置とサイズが、その隙間の範囲(隙間の中・1 MiB の倍数・最小 100 MiB・LargestFreeExtent 以下)に入るか
fn create_fits(free_offset: u64, free_size: u64, largest_free_extent: u64, offset: u64, size: u64) -> bool {
    let spot = sizing::create(free_offset, free_size, largest_free_extent);
    spot.offset == offset && size.is_multiple_of(MIB) && spot.range.contains(size / MIB)
}

/// 新規作成の種類(GPT なら Basic data、MBR なら 7。§9.2)
fn new_types(partition_style: u16) -> (Option<String>, Option<u16>) {
    match partition_style {
        style::GPT => (Some(gpt::BASIC_DATA.to_string()), None),
        style::MBR => (None, Some(7)),
        _ => (None, None),
    }
}

/// 実行の環境
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExecEnv {
    pub elevated: bool,
    /// INV-9(guard::vhd_only() の値)
    pub vhd_only: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Status {
    /// 呼んで、取り直した状態が期待どおり
    Done,
    /// 呼んだが失敗した(code はメソッドの戻り値。text は画面の文)
    Failed { code: Option<u32>, text: String },
    /// 呼んで成功したが、取り直した状態が期待と違う(§9.2 手順9)
    Mismatch,
    /// 実行の直前に取り直したら、プレビューの時と違った(INV-4。呼んでいない)
    Changed,
    /// 呼ぶ手前で止めた(INV-1・INV-2・INV-9・NG_WMI。呼んでいない)
    Refused(Ng),
}

/// 実行の結果
#[derive(Clone, Debug)]
pub struct Outcome {
    pub status: Status,
    /// 注意(42002 の文。E-33)
    pub note: Option<String>,
    /// ドライブ文字変更の2段階目が失敗した時: Some(true)=元の文字に戻した、Some(false)=戻せなかった(INV-7)
    pub reverted: Option<bool>,
    /// 取り直した状態(取れなければ None)
    pub after: Option<Snapshot>,
    /// 対象の現在の状態の文
    pub current: String,
    /// ops.log に書いた行(末尾に LF)
    pub log: Vec<String>,
}

/// 実行する(行は Outcome.log にだけ入れる)
pub fn execute(st: &mut dyn Storage, plan: &Plan, env: &ExecEnv) -> Outcome {
    execute_logged(st, plan, env, &mut |_| true)
}

/// 実行する。ops.log の行は、書くべき時(start は API を呼ぶ前)に sink へ渡す(途中で落ちても start が残るように。E-18)。
/// sink は書けた時に true を返す。start の行が書けなければ、API を呼ばずに失敗にする
pub fn execute_logged(st: &mut dyn Storage, plan: &Plan, env: &ExecEnv, sink: &mut dyn FnMut(&str) -> bool) -> Outcome {
    let mut out = Outcome { status: Status::Done, note: None, reverted: None, after: None, current: String::new(), log: Vec::new() };
    // INV-1: 一般権限では何も呼ばない
    if !env.elevated {
        out.status = Status::Refused(Ng::NotAdmin);
        return out;
    }
    let fresh = match st.snapshot() {
        Ok(s) => s,
        Err(_) => {
            out.status = Status::Refused(Ng::Wmi);
            return out;
        }
    };
    // INV-4: プレビューの時の値と照合
    let Some((disk, part, vol)) = locate(&fresh, plan) else {
        out.current = current_state(&fresh, plan);
        out.after = Some(fresh);
        out.status = Status::Changed;
        return out;
    };
    // 新規作成: 取り直した隙間と LargestFreeExtent で、開始位置とサイズが範囲に入るか
    if let Action::Create { size, .. } = &plan.action {
        let lfe = fresh.disk(disk).map(|d| d.largest_free_extent).unwrap_or(0);
        if !create_fits(plan.before.span.0, plan.before.span.1, lfe, plan.offset, *size) {
            out.status = Status::Failed { code: None, text: texts::code(4097) };
            out.current = current_state(&fresh, plan);
            out.after = Some(fresh);
            return out;
        }
    }
    // INV-2(取り直した状態で、許可リストをもう一度)・INV-9
    let genv = Env { elevated: true, busy: false, wmi_ok: true, vhd_only: env.vhd_only };
    if let Some(n) = guard::reasons(plan.action.kind(), &fresh, disk, plan.sel(), None, &genv).first() {
        out.current = current_state(&fresh, plan);
        out.after = Some(fresh);
        out.status = Status::Refused(*n);
        return out;
    }
    let start = log_line("start", plan, Some(plan.size_after), None, None);
    if !sink(&start) {
        out.status = Status::Failed { code: None, text: texts::LOG_UNWRITABLE.to_string() };
        out.current = current_state(&fresh, plan);
        out.after = Some(fresh);
        return out;
    }
    out.log.push(start);

    let fresh_disk = fresh.disk(disk).cloned().unwrap_or_default();
    let run = run(st, plan, &fresh_disk, part.as_ref(), vol.as_ref(), &mut out);
    let after = st.snapshot().ok();
    let (result, code) = match &run {
        Ok(()) => {
            let ok = after.as_ref().is_some_and(|a| verify(a, plan, out.note.is_some()));
            out.status = if ok { Status::Done } else { Status::Mismatch };
            (if !ok { "mismatch" } else if out.note.is_some() { "note" } else { "ok" }, None)
        }
        Err(f) => {
            out.status = Status::Failed { code: f.code, text: f.text.clone() };
            (f.key, f.code)
        }
    };
    out.current = after.as_ref().map(|a| current_state(a, plan)).unwrap_or_else(|| texts::AFTER_UNKNOWN.to_string());
    let got = after.as_ref().and_then(|a| find_part(a, plan)).map(|p| p.size);
    let end = log_line("end", plan, got, Some(result), code);
    let _ = sink(&end);
    out.log.push(end);
    out.after = after;
    out
}

struct Fail {
    code: Option<u32>,
    text: String,
    /// ops.log の result
    key: &'static str,
}

fn fail(e: &OpFail) -> Fail {
    let (code, text) = match e {
        OpFail::Code(c) => (Some(*c), texts::code(*c)),
        OpFail::Call(s) => (None, texts::call_failed(s)),
        OpFail::Refused(s) => (None, s.clone()),
    };
    Fail { code, text, key: if matches!(e, OpFail::Refused(_)) { "refused" } else { "failed" } }
}

fn run(st: &mut dyn Storage, plan: &Plan, disk: &crate::model::Disk, part: Option<&Partition>, vol: Option<&Volume>, out: &mut Outcome) -> Result<(), Fail> {
    let no_target = || Fail { code: None, text: texts::CHANGED.to_string(), key: "failed" };
    match &plan.action {
        Action::Label(new) => st.set_label(vol.ok_or_else(no_target)?, new).map_err(|e| fail(&e)),
        Action::Letter(new) => {
            let p = part.ok_or_else(no_target)?;
            st.add_access_path(p, *new).map_err(|e| fail(&e))?;
            if let Some(old) = p.drive_letter
                && let Err(e) = st.remove_access_path(p, old)
            {
                // INV-7: 追加した文字を外して、変更前の文字だけを持つ状態に戻す
                let back = st.remove_access_path(p, *new).is_ok() && st.snapshot().ok().is_some_and(|s| has_letter(&s, plan, old));
                out.reverted = Some(back);
                let mut f = fail(&e);
                f.key = if back { "reverted" } else { "revert_failed" };
                return Err(f);
            }
            Ok(())
        }
        Action::Shrink(size) | Action::Extend(size) => {
            let p = part.ok_or_else(no_target)?;
            // INV-3: 範囲を取り直し、外なら Resize を呼ばない
            let sup = st.supported_size(p).map_err(|e| fail(&e))?;
            if *size < sup.min || *size > sup.max {
                return Err(Fail { code: None, text: texts::code(4097), key: "range" });
            }
            st.resize(p, *size).map_err(|e| fail(&e))
        }
        Action::Create { size, fs, label, letter } => {
            let (gpt_type, mbr_type) = new_types(disk.partition_style);
            let req = CreateRequest { offset: plan.offset, size: *size, alignment: sizing::ALIGN, gpt_type, mbr_type, drive_letter: *letter };
            let raw = st.create_partition(disk, &req).map_err(|e| fail(&e))?;
            if raw.letter_unavailable {
                out.note = Some(texts::letter_unavailable(*letter));
            }
            // INV-5: CreatePartition が返した直後のパーティションだけ
            let new = NewPartition::new(raw.partition);
            st.format_new(&new, fs, label).map_err(|e| {
                let mut f = fail(&e);
                if f.code != Some(43002) {
                    f.text = format!("{}\n{}", texts::CREATED_UNFORMATTED, f.text);
                }
                f.key = "unformatted";
                f
            })
        }
    }
}

/// 取り直した状態で対象を探し、プレビューの時の値と照合する。違えば None(INV-4)
fn locate(snap: &Snapshot, plan: &Plan) -> Option<(u32, Option<Partition>, Option<Volume>)> {
    let b = &plan.before;
    let d = snap.disks.iter().find(|d| d.unique_id == b.disk_id)?;
    if d.guid != b.disk_guid || d.signature != b.disk_signature {
        return None;
    }
    if let Action::Create { .. } = plan.action {
        let lay = layout::disk_layout(snap, d.number).ok()?;
        let same = lay.segments.iter().any(|s| matches!(s, Segment::Free { .. }) && (s.offset(), s.size()) == b.span);
        return same.then_some((d.number, None, None));
    }
    let p = snap.partitions.iter().find(|p| p.disk_number == d.number && p.offset == b.span.0)?;
    let vol = snap.volume_of(p);
    if p.size != b.span.1 || p.drive_letter != b.letter || vol.map(|v| v.file_system.clone()) != b.fs {
        return None;
    }
    Some((d.number, Some(p.clone()), vol.cloned()))
}

/// 取り直した状態で、対象のパーティションがその文字を持っているか(INV-7 の戻しの確かめ)
fn has_letter(snap: &Snapshot, plan: &Plan, letter: char) -> bool {
    find_part(snap, plan).is_some_and(|p| p.drive_letter == Some(letter) || p.access_paths.iter().any(|a| a.eq_ignore_ascii_case(&access_path(letter))))
}

fn find_part<'a>(snap: &'a Snapshot, plan: &Plan) -> Option<&'a Partition> {
    let d = snap.disks.iter().find(|d| d.unique_id == plan.before.disk_id)?;
    snap.partitions.iter().find(|p| p.disk_number == d.number && p.offset == plan.offset)
}

/// 取り直した状態が期待どおりか(§9.2 の表の「成功の照合」)
fn verify(snap: &Snapshot, plan: &Plan, letter_unavailable: bool) -> bool {
    let Some(p) = find_part(snap, plan) else { return false };
    let vol = snap.volume_of(p);
    match &plan.action {
        Action::Label(new) => vol.is_some_and(|v| &v.label == new),
        Action::Letter(new) => p.drive_letter == Some(*new),
        Action::Shrink(size) | Action::Extend(size) => sizing::size_matches(*size, p.size),
        Action::Create { size, fs, label, letter } => {
            p.offset.is_multiple_of(MIB)
                && sizing::size_matches(*size, p.size)
                && vol.is_some_and(|v| v.file_system.eq_ignore_ascii_case(fs) && &v.label == label)
                && (letter_unavailable || p.drive_letter == Some(*letter))
        }
    }
}

/// 対象の現在の状態の文(結果の窓)
pub fn current_state(snap: &Snapshot, plan: &Plan) -> String {
    if !snap.disks.iter().any(|d| d.unique_id == plan.before.disk_id) {
        return texts::DISK_REMOVED.to_string();
    }
    let Some(p) = find_part(snap, plan) else {
        return if let Action::Create { .. } = plan.action { texts::CREATE_UNCONFIRMED.into() } else { "対象のパーティションが見つかりません。".into() };
    };
    let vol = snap.volume_of(p);
    format!(
        "パーティション {}(サイズ {}、ファイルシステム {}、ラベル {})",
        letter_text(p.drive_letter),
        mib_text(p.size),
        vol.map(|v| if v.file_system.is_empty() { "なし" } else { v.file_system.as_str() }).unwrap_or("不明"),
        vol.map(|v| if v.label.is_empty() { "なし" } else { v.label.as_str() }).unwrap_or("不明"),
    )
}

/// ops.log の op の値
pub fn op_key(op: OpKind) -> &'static str {
    match op {
        OpKind::Label => "label",
        OpKind::Letter => "letter",
        OpKind::Shrink => "shrink",
        OpKind::Extend => "extend",
        OpKind::Create => "create",
    }
}

fn now_unix() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0)
}

/// 1行(JSON。ファイル名・ラベル・ユーザー名は入れない。INV-13)
fn log_line(ev: &str, plan: &Plan, after: Option<u64>, result: Option<&str>, code: Option<u32>) -> String {
    let mut v = json!({
        "t": units::utc_iso(now_unix()),
        "ev": ev,
        "op": op_key(plan.action.kind()),
        "disk": plan.before.disk_id,
        "part": plan.offset,
        "before": plan.size_before,
        "after": after,
    });
    if ev == "end" {
        v["result"] = json!(result);
        v["code"] = json!(code);
    }
    format!("{v}\n")
}

/// E-18 のバナーを「確認した」で閉じた印の行(次の起動で同じ記録に出さない)
pub fn ack_line(now_unix: i64) -> String {
    format!("{}\n", json!({ "t": units::utc_iso(now_unix), "ev": "ack" }))
}

/// ops.log の最後の行が start のままか(E-18)。そうなら (操作, 開始の UNIX 秒)
pub fn last_unfinished(text: &str) -> Option<(OpKind, Option<i64>)> {
    let last: Value = text.lines().rev().find_map(|l| serde_json::from_str(l.trim()).ok())?;
    if last["ev"] != "start" {
        return None;
    }
    let op = OpKind::ALL.into_iter().find(|k| last["op"] == op_key(*k))?;
    Some((op, last["t"].as_str().and_then(units::parse_utc_iso)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{FakeStorage, GIB};
    use crate::storage::Call;

    const ENV: ExecEnv = ExecEnv { elevated: true, vhd_only: true };
    const S_OFF: u64 = GIB + MIB;
    const FREE3: u64 = 2 * GIB + MIB;

    fn fake() -> FakeStorage {
        FakeStorage::demo()
    }

    fn plan_s(f: &FakeStorage, a: Action) -> Plan {
        plan(&f.snap, 3, Sel::Part(S_OFF), a).unwrap()
    }

    fn s_part(s: &Snapshot) -> &Partition {
        s.partitions.iter().find(|p| p.disk_number == 3 && p.offset == S_OFF).unwrap()
    }

    fn lines(o: &Outcome) -> Vec<Value> {
        o.log.iter().map(|l| serde_json::from_str(l).unwrap()).collect()
    }

    /// 新しいパーティションを整える呼び出しの Call(名前を書かずに、成功した新規作成の3つ目の呼び出しから取る)
    fn new_volume_call() -> Call {
        let mut f = fake();
        let p = plan(&f.snap, 3, Sel::Free(FREE3), Action::Create { size: 200 * MIB, fs: "NTFS".into(), label: "x".into(), letter: 'V' }).unwrap();
        execute(&mut f, &p, &ENV);
        f.calls[2]
    }

    #[test]
    fn label_success_logs_start_and_end() {
        let mut f = fake();
        let p = plan_s(&f, Action::Label("New".into()));
        assert_eq!(p.disk_id_tail, "3F9A01C2");
        let mut sunk = Vec::new();
        let o = execute_logged(&mut f, &p, &ENV, &mut |l| {
            sunk.push(l.to_string());
            true
        });
        assert_eq!(o.status, Status::Done, "{o:?}");
        assert_eq!(f.calls, vec![Call::Snapshot, Call::SetLabel, Call::Snapshot]);
        assert_eq!(sunk, o.log);
        let l = lines(&o);
        assert_eq!((l[0]["ev"].as_str(), l[1]["ev"].as_str()), (Some("start"), Some("end")));
        assert_eq!(l[1]["result"], "ok");
        assert_eq!(l[0]["disk"], "60022480A1B2C3D43F9A01C2");
        assert_eq!(l[0]["part"], S_OFF);
        // INV-13: ラベル(利用者の文字)は書かない
        assert!(!o.log.concat().contains("New"));
        assert!(o.current.contains("ラベル New"), "{}", o.current);
    }

    #[test]
    fn letter_change_adds_then_removes() {
        let mut f = fake();
        let p = plan_s(&f, Action::Letter('V'));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Done);
        assert_eq!(f.calls, vec![Call::Snapshot, Call::AddAccessPath, Call::RemoveAccessPath, Call::Snapshot]);
        assert_eq!(s_part(&f.snap).drive_letter, Some('V'));
        assert_eq!(s_part(&p.snap_after).drive_letter, Some('V'));
    }

    /// AC-25・INV-7: 2段階目が失敗したら、追加した文字を外して元の文字に戻す
    #[test]
    fn letter_second_step_failure_is_reverted() {
        let mut f = fake();
        f.fail.push((Call::RemoveAccessPath, OpFail::Code(40001)));
        let p = plan_s(&f, Action::Letter('V'));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Failed { code: Some(40001), text: texts::code(40001) });
        assert_eq!(o.reverted, Some(true));
        let s = s_part(&f.snap);
        assert_eq!(s.drive_letter, Some('S'));
        assert!(!s.access_paths.iter().any(|a| a.starts_with('V')), "{:?}", s.access_paths);
        assert_eq!(lines(&o)[1]["result"], "reverted");
        assert_eq!(lines(&o)[1]["code"], 40001);
    }

    #[test]
    fn letter_revert_failure_is_reported() {
        let mut f = fake();
        f.fail.push((Call::RemoveAccessPath, OpFail::Code(40001)));
        f.fail.push((Call::RemoveAccessPath, OpFail::Call("x".into())));
        let p = plan_s(&f, Action::Letter('V'));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.reverted, Some(false));
        assert!(matches!(o.status, Status::Failed { code: Some(40001), .. }));
        assert_eq!(lines(&o)[1]["result"], "revert_failed");
        // 今の状態(両方の文字を持つ)を出せる
        assert!(o.current.contains("パーティション S:"), "{}", o.current);
    }

    #[test]
    fn letter_first_step_failure_changes_nothing() {
        let mut f = fake();
        f.fail.push((Call::AddAccessPath, OpFail::Code(40002)));
        let p = plan_s(&f, Action::Letter('V'));
        let o = execute(&mut f, &p, &ENV);
        assert!(matches!(o.status, Status::Failed { code: Some(40002), .. }));
        assert_eq!(o.reverted, None);
        assert_eq!(f.calls, vec![Call::Snapshot, Call::AddAccessPath, Call::Snapshot]);
    }

    /// AC-27・INV-4: 実行の直前に状態が変わっていたら呼ばない
    #[test]
    fn state_change_before_execute_calls_nothing() {
        type Bend = fn(&mut Snapshot);
        let bends: [Bend; 5] = [
            |s| s.partitions.iter_mut().find(|p| p.drive_letter == Some('S')).unwrap().size -= MIB,
            |s| s.partitions.iter_mut().find(|p| p.drive_letter == Some('S')).unwrap().drive_letter = Some('W'),
            |s| s.volumes.iter_mut().find(|v| v.drive_letter == Some('S')).unwrap().file_system = "FAT32".into(),
            |s| s.disks[3].guid = Some("{other}".into()),
            |s| s.disks[3].unique_id = "other".into(),
        ];
        for bend in bends {
            let mut f = fake();
            let p = plan_s(&f, Action::Shrink(600 * MIB));
            f.before = Some(Box::new(move |c, s| {
                if c == Call::Snapshot {
                    bend(s)
                }
            }));
            let o = execute(&mut f, &p, &ENV);
            assert_eq!(o.status, Status::Changed);
            assert_eq!(f.calls, vec![Call::Snapshot]);
            assert!(o.log.is_empty() && o.after.is_some());
        }
        // 新規作成: 未割り当て領域が変わった
        let mut f = fake();
        let p = plan(&f.snap, 3, Sel::Free(FREE3), Action::Create { size: 200 * MIB, fs: "NTFS".into(), label: "n".into(), letter: 'V' }).unwrap();
        f.snap.partitions.iter_mut().find(|p| p.drive_letter == Some('S')).unwrap().size += 10 * MIB;
        assert_eq!(execute(&mut f, &p, &ENV).status, Status::Changed);
        assert_eq!(f.calls, vec![Call::Snapshot]);
    }

    /// 照合の項目に無い許可リストの変化(IsBoot など)も、取り直した状態で拾う
    #[test]
    fn allow_list_is_checked_again() {
        let mut f = fake();
        let p = plan_s(&f, Action::Label("x".into()));
        f.snap.partitions.iter_mut().find(|p| p.drive_letter == Some('S')).unwrap().is_boot = true;
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Refused(Ng::Boot));
        assert_eq!(f.calls, vec![Call::Snapshot]);
    }

    /// AC-26・INV-9・INV-1
    #[test]
    fn physical_disk_and_non_admin_are_refused() {
        let mut f = fake();
        let p = plan(&f.snap, 1, Sel::Part(16 * MIB), Action::Label("x".into())).unwrap();
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Refused(Ng::VhdOnly));
        assert_eq!(f.calls, vec![Call::Snapshot]);
        assert!(o.log.is_empty());
        // VHD_ONLY が無ければ(release の既定)通る
        let o = execute(&mut f, &p, &ExecEnv { elevated: true, vhd_only: false });
        assert_eq!(o.status, Status::Done);

        let mut f = fake();
        let p = plan_s(&f, Action::Label("x".into()));
        let o = execute(&mut f, &p, &ExecEnv { elevated: false, vhd_only: true });
        assert_eq!(o.status, Status::Refused(Ng::NotAdmin));
        assert!(f.calls.is_empty());
    }

    #[test]
    fn shrink_and_extend() {
        let mut f = fake();
        let p = plan_s(&f, Action::Shrink(600 * MIB));
        assert!(p.api.contains("Resize(Size = 629145600)"), "{}", p.api);
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Done);
        assert_eq!(f.calls, vec![Call::Snapshot, Call::SupportedSize, Call::Resize, Call::Snapshot]);
        assert_eq!(s_part(&f.snap).size, 600 * MIB);
        let l = lines(&o);
        assert_eq!((l[0]["before"].as_u64(), l[0]["after"].as_u64(), l[1]["after"].as_u64()), (Some(GIB), Some(600 * MIB), Some(600 * MIB)));

        let mut f = fake();
        let p = plan_s(&f, Action::Extend(GIB + 500 * MIB));
        assert_eq!(execute(&mut f, &p, &ENV).status, Status::Done);
        assert_eq!(s_part(&f.snap).size, GIB + 500 * MIB);
    }

    /// INV-3: 実行の直前の範囲の外なら Resize を呼ばない
    #[test]
    fn out_of_range_does_not_resize() {
        let mut f = fake();
        let p = plan_s(&f, Action::Shrink(300 * MIB));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Failed { code: None, text: texts::code(4097) });
        assert!(!f.calls.contains(&Call::Resize));
        assert_eq!(s_part(&f.snap).size, GIB);
        assert_eq!(lines(&o)[1]["result"], "range");
        let mut f = fake();
        let p = plan_s(&f, Action::Extend(3 * GIB));
        assert!(matches!(execute(&mut f, &p, &ENV).status, Status::Failed { code: None, .. }));
        assert!(!f.calls.contains(&Call::Resize));
    }

    #[test]
    fn resize_return_code_and_mismatch() {
        let mut f = fake();
        f.fail.push((Call::Resize, OpFail::Code(42008)));
        let p = plan_s(&f, Action::Shrink(600 * MIB));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Failed { code: Some(42008), text: texts::code(42008) });
        // 取り直したサイズが許容の外(§9.2 手順9)
        let mut f = fake();
        let p = plan_s(&f, Action::Shrink(600 * MIB));
        let mut n = 0;
        f.before = Some(Box::new(move |c, s| {
            if c == Call::Snapshot {
                n += 1;
                if n == 2 {
                    s.partitions.iter_mut().find(|p| p.drive_letter == Some('S')).unwrap().size = 580 * MIB;
                }
            }
        }));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Mismatch);
        assert_eq!(lines(&o)[1]["result"], "mismatch");
        assert!(o.current.contains("580 MiB"), "{}", o.current);
    }

    fn create(f: &FakeStorage, disk: u32, off: u64, letter: char) -> Plan {
        plan(&f.snap, disk, Sel::Free(off), Action::Create { size: 500 * MIB, fs: "exFAT".into(), label: "New1".into(), letter }).unwrap()
    }

    #[test]
    fn create_then_quick_prepare_only_the_new_partition() {
        for disk in [3, 4] {
            let mut f = fake();
            let p = create(&f, disk, FREE3, 'V');
            assert_eq!(p.offset % MIB, 0);
            let o = execute(&mut f, &p, &ENV);
            assert_eq!(o.status, Status::Done, "{o:?}");
            assert_eq!(f.calls[..2], [Call::Snapshot, Call::CreatePartition]);
            assert_eq!(f.calls.len(), 4);
            let np = f.snap.partitions.iter().find(|x| x.disk_number == disk && x.offset == p.offset).unwrap();
            assert_eq!((np.size, np.drive_letter), (500 * MIB, Some('V')));
            if disk == 3 {
                assert_eq!(np.gpt_type.as_deref(), Some(gpt::BASIC_DATA));
            } else {
                assert_eq!(np.mbr_type, Some(7));
            }
            let v = f.snap.volume_of(np).unwrap();
            assert_eq!((v.file_system.as_str(), v.label.as_str()), ("exFAT", "New1"));
            // 既存のパーティションは変わらない
            assert_eq!(f.snap.partitions_of(disk).len(), 3);
            assert_eq!(s_part(&f.snap).size, GIB);
        }
    }

    /// E-33: 42002(文字が使えなかった)は注意ありの成功で、新しいパーティションの準備を続ける
    #[test]
    fn create_with_letter_taken_continues() {
        let mut f = fake();
        let p = create(&f, 3, FREE3, 'V');
        f.before = Some(Box::new(|c, s| {
            if c == Call::CreatePartition {
                s.volumes.push(Volume { path: "usb".into(), drive_letter: Some('V'), ..Default::default() });
            }
        }));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Done, "{o:?}");
        assert_eq!(o.note, Some(texts::letter_unavailable('V')));
        assert_eq!(f.calls.len(), 4);
        assert_eq!(lines(&o)[1]["result"], "note");
        let np = f.snap.partitions.iter().find(|x| x.offset == p.offset && x.disk_number == 3).unwrap();
        assert_eq!(np.drive_letter, None);
        assert_eq!(f.snap.volume_of(np).unwrap().file_system, "exFAT");
    }

    /// E-17: 新しいパーティションの準備が失敗しても、パーティションは消さない
    #[test]
    fn create_keeps_partition_when_second_step_fails() {
        let call = new_volume_call();
        for (code, e17) in [(43002, false), (1, true)] {
            let mut f = fake();
            f.fail.push((call, OpFail::Code(code)));
            let p = create(&f, 3, FREE3, 'V');
            let o = execute(&mut f, &p, &ENV);
            let Status::Failed { code: Some(c), text } = &o.status else { panic!("{o:?}") };
            assert_eq!(*c, code);
            assert_eq!(text.contains(texts::CREATED_UNFORMATTED), e17, "{text}");
            assert!(f.snap.partitions.iter().any(|x| x.offset == p.offset && x.disk_number == 3));
            assert_eq!(lines(&o)[1]["result"], "unformatted");
            assert!(o.current.starts_with("パーティション V:"), "{}", o.current);
        }
        // CreatePartition 自体の失敗(E-16)
        let mut f = fake();
        f.fail.push((Call::CreatePartition, OpFail::Code(41004)));
        let p = create(&f, 4, FREE3, 'V');
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Failed { code: Some(41004), text: texts::code(41004) });
        assert_eq!(o.current, texts::CREATE_UNCONFIRMED);
    }

    #[test]
    fn plan_requires_matching_selection() {
        let f = fake();
        assert!(plan(&f.snap, 3, Sel::Free(FREE3), Action::Label("x".into())).is_none());
        assert!(plan(&f.snap, 3, Sel::Part(S_OFF), Action::Create { size: 1, fs: "NTFS".into(), label: String::new(), letter: 'V' }).is_none());
        let p = create(&f, 3, FREE3, 'V');
        assert_eq!(p.snap_after.partitions.len(), f.snap.partitions.len() + 1);
        assert!(p.api.contains("CreatePartition(Offset = 2148532224, Size = 524288000, Alignment = 1048576, GptType = {ebd0a0a2"), "{}", p.api);
        let m = create(&f, 4, FREE3, 'V');
        assert!(m.api.contains("MbrType = 7"), "{}", m.api);
        let l = plan_s(&f, Action::Letter('V'));
        assert!(l.api.contains("AddAccessPath(AccessPath = \"V:\\\")") && l.api.contains("RemoveAccessPath(AccessPath = \"S:\\\")"), "{}", l.api);
    }

    /// INV-7: 戻しの呼び出しが成功しても、取り直した状態に古い文字が無ければ「戻せなかった」
    #[test]
    fn letter_revert_is_checked_in_fresh_state() {
        let mut f = fake();
        f.fail.push((Call::RemoveAccessPath, OpFail::Code(40001)));
        let mut n = 0;
        f.before = Some(Box::new(move |c, s| {
            if c == Call::Snapshot {
                n += 1;
                if n == 2 {
                    let p = s.partitions.iter_mut().find(|p| p.offset == S_OFF && p.disk_number == 3).unwrap();
                    p.access_paths.retain(|a| !a.starts_with('S'));
                    p.drive_letter = None;
                }
            }
        }));
        let p = plan_s(&f, Action::Letter('V'));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.reverted, Some(false));
        assert_eq!(lines(&o)[1]["result"], "revert_failed");
    }

    /// ops.log の start の行が書けなければ、何も呼ばない
    #[test]
    fn unwritable_log_calls_nothing() {
        let mut f = fake();
        let p = plan_s(&f, Action::Shrink(600 * MIB));
        let o = execute_logged(&mut f, &p, &ENV, &mut |_| false);
        assert_eq!(o.status, Status::Failed { code: None, text: texts::LOG_UNWRITABLE.to_string() });
        assert_eq!(f.calls, vec![Call::Snapshot]);
        assert!(o.log.is_empty());
        assert_eq!(s_part(&f.snap).size, GIB);
    }

    /// 新規作成のサイズと開始位置は、plan と execute の両方で範囲を照合する
    #[test]
    fn create_out_of_range_is_not_called() {
        let f = fake();
        let mk = |size: u64| plan(&f.snap, 3, Sel::Free(FREE3), Action::Create { size, fs: "NTFS".into(), label: String::new(), letter: 'V' });
        assert!(mk(50 * MIB).is_none(), "100 MiB 未満");
        assert!(mk(200 * MIB + 1).is_none(), "1 MiB の倍数でない");
        assert!(mk(3 * GIB).is_none(), "隙間より大きい");
        assert!(mk(100 * MIB).is_some());
        // 確認の後に LargestFreeExtent が小さくなった
        let mut f = fake();
        let p = create(&f, 3, FREE3, 'V');
        f.snap.disks[3].largest_free_extent = 300 * MIB;
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Failed { code: None, text: texts::code(4097) });
        assert_eq!(f.calls, vec![Call::Snapshot]);
    }

    /// 実行後の取り直しだけが失敗した
    #[test]
    fn after_snapshot_failure_is_not_called_removed() {
        struct Flaky(FakeStorage);
        impl Storage for Flaky {
            fn snapshot(&mut self) -> Result<Snapshot, crate::storage::StorageError> {
                let r = self.0.snapshot();
                if self.0.calls.iter().filter(|c| **c == Call::Snapshot).count() >= 2 { Err(crate::storage::StorageError::Timeout) } else { r }
            }
            fn supported_size(&mut self, p: &Partition) -> Result<crate::storage::SupportedSize, OpFail> {
                self.0.supported_size(p)
            }
            fn set_label(&mut self, v: &Volume, label: &str) -> Result<(), OpFail> {
                self.0.set_label(v, label)
            }
            fn add_access_path(&mut self, p: &Partition, l: char) -> Result<(), OpFail> {
                self.0.add_access_path(p, l)
            }
            fn remove_access_path(&mut self, p: &Partition, l: char) -> Result<(), OpFail> {
                self.0.remove_access_path(p, l)
            }
            fn resize(&mut self, p: &Partition, size: u64) -> Result<(), OpFail> {
                self.0.resize(p, size)
            }
            fn create_partition(&mut self, d: &crate::model::Disk, req: &CreateRequest) -> Result<crate::storage::CreatedRaw, OpFail> {
                self.0.create_partition(d, req)
            }
            fn format_new(&mut self, new: &NewPartition, fs: &str, label: &str) -> Result<(), OpFail> {
                self.0.format_new(new, fs, label)
            }
        }
        let mut f = Flaky(fake());
        let p = plan_s(&f.0, Action::Label("x".into()));
        let o = execute(&mut f, &p, &ENV);
        assert_eq!(o.status, Status::Mismatch);
        assert_eq!(o.current, texts::AFTER_UNKNOWN);
        // 取り直せてディスクが無い時だけ「取り外されました」
        let mut g = fake();
        let p = plan_s(&g, Action::Label("y".into()));
        let mut n = 0;
        g.before = Some(Box::new(move |c, s| {
            if c == Call::Snapshot {
                n += 1;
                if n == 2 {
                    s.disks.retain(|d| d.number != 3);
                }
            }
        }));
        assert_eq!(execute(&mut g, &p, &ENV).current, texts::DISK_REMOVED);
    }

    #[test]
    fn unfinished_log_is_detected() {
        let start = "{\"t\":\"2026-12-02T04:50:12Z\",\"ev\":\"start\",\"op\":\"shrink\",\"disk\":\"x\",\"part\":1}\n";
        let end = "{\"t\":\"2026-12-02T04:50:15Z\",\"ev\":\"end\",\"op\":\"shrink\",\"result\":\"ok\"}\n";
        assert_eq!(last_unfinished(start), Some((OpKind::Shrink, units::parse_utc_iso("2026-12-02T04:50:12Z"))));
        assert_eq!(last_unfinished(&format!("{start}{end}")), None);
        assert_eq!(last_unfinished(&format!("{start}{end}{start}broken\n\n")), Some((OpKind::Shrink, units::parse_utc_iso("2026-12-02T04:50:12Z"))));
        assert_eq!(last_unfinished(&format!("{start}{}", ack_line(0))), None);
        assert_eq!(last_unfinished(""), None);
    }
}
