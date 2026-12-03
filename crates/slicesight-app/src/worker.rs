//! WMI を呼ぶ専用のスレッド(仕様書 §2)。Storage を1つ持ち、頼まれた仕事を1つずつ順に実行する。
//! 画面は `call` で仕事(閉じた関数)を渡し、返った Pending を毎フレーム `take` で見る(画面を止めない)。
//! 変更系もここで直列に実行されるので、同時に2つは走らない(FR-45 の土台)。

use slicesight_core::storage::Storage;
use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};

type Job = Box<dyn FnOnce(&mut dyn Storage) + Send>;

pub struct Worker {
    tx: Sender<Job>,
}

/// 結果の受け口
pub struct Pending<R> {
    rx: Receiver<R>,
    done: Option<R>,
    lost: bool,
}

impl<R> Pending<R> {
    /// 終わっていれば結果を取り出す(1回だけ)
    pub fn take(&mut self) -> Option<R> {
        if let Some(r) = self.done.take() {
            return Some(r);
        }
        match self.rx.try_recv() {
            Ok(r) => Some(r),
            Err(TryRecvError::Disconnected) => {
                self.lost = true;
                None
            }
            Err(TryRecvError::Empty) => None,
        }
    }

    /// 仕事が結果を返さずに終わった(スレッドが落ちた)
    pub fn lost(&self) -> bool {
        self.lost
    }

    /// 試験用: 終わるまで待つ
    pub fn wait(mut self) -> Option<R> {
        self.done.take().or_else(|| self.rx.recv().ok())
    }
}

impl Worker {
    /// `make` はスレッドの中で呼ぶ(COM の初期化をそのスレッドで行うため)
    pub fn start(make: impl FnOnce() -> Box<dyn Storage> + Send + 'static, repaint: impl Fn() + Send + 'static) -> Worker {
        let (tx, rx) = channel::<Job>();
        std::thread::Builder::new()
            .name("wmi".into())
            .spawn(move || {
                let mut storage = make();
                while let Ok(job) = rx.recv() {
                    job(storage.as_mut());
                    repaint();
                }
            })
            .expect("WMI のスレッドを作れない");
        Worker { tx }
    }

    pub fn call<R: Send + 'static>(&self, f: impl FnOnce(&mut dyn Storage) -> R + Send + 'static) -> Pending<R> {
        let (rtx, rrx) = channel();
        let _ = self.tx.send(Box::new(move |s: &mut dyn Storage| {
            let _ = rtx.send(f(s));
        }));
        Pending { rx: rrx, done: None, lost: false }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use slicesight_core::fake::FakeStorage;

    #[test]
    fn runs_jobs_in_order() {
        let w = Worker::start(|| Box::new(FakeStorage::demo()), || {});
        let a = w.call(|s| s.snapshot().map(|x| x.disks.len()));
        let b = w.call(|_| 7);
        assert_eq!(a.wait(), Some(Ok(5)));
        assert_eq!(b.wait(), Some(7));
    }
}
