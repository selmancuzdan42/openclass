//! Bilgisayarın uykuya geçmesini geçici olarak önleme.
//!
//! Ekran kilitliyken ya da öğrenci öğretmenin ekranını izlerken klavye ve
//! fare kullanılmaz; Windows bilgisayarı boşta sayar ve uyku süresi dolunca
//! uyutur ya da ekranı kapatır. Uyuyan bilgisayarın bağlantısı kopar, kilit
//! ve yayın penceresi kaybolur.
//!
//! İstek yalnızca bu durumlar sürerken geçerlidir; hepsi bitince bilgisayar
//! kendi uyku ayarına döner. Kalıcı bir güç ayarı değiştirilmez.

/// Bilgisayarı uyanık tutma nedeni.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// Klavye ve fare kilitli.
    Lock,
    /// Öğretmenin ekranı izleniyor.
    Broadcast,
}

/// Verilen neden için uyanık tutma isteğini açar ya da kapatır.
///
/// Nedenler birbirinden bağımsızdır: kilit açılırken yayın sürüyorsa
/// bilgisayar uyanık kalmaya devam eder.
pub fn set(reason: Reason, on: bool) {
    platform::set(reason, on);
}

#[cfg(windows)]
mod platform {
    use std::sync::mpsc::{self, Sender};
    use std::sync::{Mutex, OnceLock};

    use windows_sys::Win32::System::Power::{
        SetThreadExecutionState, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
    };

    use super::Reason;

    /// Güç isteği, onu yapan iş parçacığına bağlıdır ve o iş parçacığı
    /// yaşadığı sürece geçerlidir; bu yüzden ömür boyu yaşayan tek bir iş
    /// parçacığından yapılır.
    static WORKER: OnceLock<Mutex<Sender<(Reason, bool)>>> = OnceLock::new();

    pub fn set(reason: Reason, on: bool) {
        let worker = WORKER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<(Reason, bool)>();
            let spawned = std::thread::Builder::new()
                .name("openclass-keep-awake".into())
                .spawn(move || {
                    let (mut lock, mut broadcast) = (false, false);
                    let mut awake = false;
                    while let Ok((reason, on)) = rx.recv() {
                        match reason {
                            Reason::Lock => lock = on,
                            Reason::Broadcast => broadcast = on,
                        }
                        let want = lock || broadcast;
                        if want == awake {
                            continue;
                        }
                        awake = want;
                        let flags = if awake {
                            ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
                        } else {
                            ES_CONTINUOUS
                        };
                        // SAFETY: Yalnızca bu iş parçacığının güç isteğini değiştirir.
                        unsafe {
                            SetThreadExecutionState(flags);
                        }
                        tracing::info!(uyanik = awake, "uyku engeli değişti");
                    }
                });
            if let Err(err) = spawned {
                tracing::error!(%err, "uyku engeli iş parçacığı başlatılamadı");
            }
            Mutex::new(tx)
        });
        if let Ok(tx) = worker.lock() {
            let _ = tx.send((reason, on));
        }
    }
}

#[cfg(not(windows))]
mod platform {
    /// Windows dışında uyku engeli yoktur.
    pub fn set(reason: super::Reason, on: bool) {
        tracing::debug!(?reason, on, "uyku engeli bu platformda desteklenmiyor");
    }
}
