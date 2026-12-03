//! タスク スケジューラーへの「SliceSight 記録」の登録・解除・照会(FR-20)。%SystemRoot%\System32\schtasks.exe を呼ぶ。
//! ログオン時と毎日1回の2つの引き金は schtasks の引数だけでは作れないので、XML(UTF-16)を一時ファイルに書いて /XML で登録する。
//! 現在の利用者・最上位の特権なし。試験では登録せず、引数と XML の組み立てだけを確かめる。

use std::os::windows::process::CommandExt;

pub const TASK_NAME: &str = "SliceSight 記録";
const NO_WINDOW: u32 = 0x0800_0000;

fn schtasks_exe() -> String {
    format!("{}\\System32\\schtasks.exe", std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into()))
}

fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// 登録する XML。user は `DOMAIN\name`
pub fn task_xml(exe: &str, user: &str) -> String {
    let (exe, user) = (esc(exe), esc(user));
    format!(
        r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo>
    <Description>SliceSight の空き容量の記録</Description>
  </RegistrationInfo>
  <Triggers>
    <LogonTrigger>
      <Enabled>true</Enabled>
      <UserId>{user}</UserId>
    </LogonTrigger>
    <CalendarTrigger>
      <StartBoundary>2026-01-01T12:00:00</StartBoundary>
      <Enabled>true</Enabled>
      <ScheduleByDay>
        <DaysInterval>1</DaysInterval>
      </ScheduleByDay>
    </CalendarTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author">
      <UserId>{user}</UserId>
      <LogonType>InteractiveToken</LogonType>
      <RunLevel>LeastPrivilege</RunLevel>
    </Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <StartWhenAvailable>true</StartWhenAvailable>
    <ExecutionTimeLimit>PT10M</ExecutionTimeLimit>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author">
    <Exec>
      <Command>"{exe}"</Command>
      <Arguments>--record</Arguments>
    </Exec>
  </Actions>
</Task>
"#
    )
}

/// UTF-16LE の BOM つき
pub fn utf16_bytes(s: &str) -> Vec<u8> {
    [0xFF, 0xFE].into_iter().chain(s.encode_utf16().flat_map(u16::to_le_bytes)).collect()
}

pub fn create_args(xml_path: &str) -> Vec<String> {
    ["/Create", "/TN", TASK_NAME, "/XML", xml_path, "/F"].map(String::from).to_vec()
}
pub fn delete_args() -> Vec<String> {
    ["/Delete", "/TN", TASK_NAME, "/F"].map(String::from).to_vec()
}
pub fn query_args() -> Vec<String> {
    ["/Query", "/TN", TASK_NAME].map(String::from).to_vec()
}

/// schtasks.exe を窓なしで動かし、終了コードを返す(起動できなければ -1)
fn run(args: &[String]) -> i32 {
    std::process::Command::new(schtasks_exe())
        .args(args)
        .stdin(std::process::Stdio::null())
        .creation_flags(NO_WINDOW)
        .output()
        .ok()
        .and_then(|o| o.status.code())
        .unwrap_or(-1)
}

/// 自分の exe を `--record` で呼ぶタスクを登録する。終了コード(0 が成功)
pub fn register() -> i32 {
    let Ok(exe) = std::env::current_exe() else { return -1 };
    let user = format!("{}\\{}", std::env::var("USERDOMAIN").unwrap_or_default(), crate::sys::user_name());
    let path = std::env::temp_dir().join(format!("slicesight-task-{}.xml", std::process::id()));
    if std::fs::write(&path, utf16_bytes(&task_xml(&exe.to_string_lossy(), &user))).is_err() {
        return -1;
    }
    let code = run(&create_args(&path.to_string_lossy()));
    let _ = std::fs::remove_file(&path);
    code
}

pub fn unregister() -> i32 {
    run(&delete_args())
}

/// 登録済みか(照会の終了コードが 0)
pub fn is_registered() -> bool {
    run(&query_args()) == 0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn args_and_xml_without_registering() {
        assert_eq!(create_args("C:\\t\\a.xml"), ["/Create", "/TN", "SliceSight 記録", "/XML", "C:\\t\\a.xml", "/F"]);
        assert_eq!(delete_args(), ["/Delete", "/TN", "SliceSight 記録", "/F"]);
        assert_eq!(query_args(), ["/Query", "/TN", "SliceSight 記録"]);
        let x = task_xml("C:\\A & B\\slice-sight.exe", "PC\\u");
        assert!(x.contains("<Command>\"C:\\A &amp; B\\slice-sight.exe\"</Command>"));
        assert!(x.contains("<Arguments>--record</Arguments>"));
        assert!(x.contains("<LogonTrigger>") && x.contains("<DaysInterval>1</DaysInterval>"));
        assert!(x.contains("<RunLevel>LeastPrivilege</RunLevel>") && x.contains("<UserId>PC\\u</UserId>"));
        let b = utf16_bytes("<a");
        assert_eq!(b, [0xFF, 0xFE, b'<', 0, b'a', 0]);
        assert!(schtasks_exe().ends_with("\\System32\\schtasks.exe"));
    }
}
