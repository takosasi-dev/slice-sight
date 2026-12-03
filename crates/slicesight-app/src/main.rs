//! slice-sight.exe の入口。引数なしは画面、`--record` は画面なしで1回記録して終わる(§9.1)。
#![windows_subsystem = "windows"]

fn main() -> std::process::ExitCode {
    slicesight_app::shell::run()
}
