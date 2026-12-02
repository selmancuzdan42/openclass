//! Öğrenci klavye ve faresinin geçici olarak kilitlenmesi.
//!
//! # Vazgeçilmez kurallar
//!
//! * Kilit **oturuma bağlıdır**: ders bitince, öğretmen bıraktığında,
//!   bağlantı koptuğunda veya zaman aşımında kendiliğinden kalkar.
//! * Ekranda **neden kilitlendiğini açıklayan** bir pencere durur; sessizce
//!   donmuş bir makine bırakılmaz.
//! * **Ctrl+Alt+Del engellenmez.** Windows bunu zaten engelletmez ve
//!   engellemeye çalışılmaz: öğrenci o ekrandan oturumu kapatıp bilgisayarı
//!   yeniden başlatabilir. Vazgeçip masaüstüne dönerse kilit sürer.
//! * Kilit sürerken bilgisayar uykuya geçmez.
//! * Ajan kapanırsa kilit de kalkar (işletim sistemi girdi engelini süreç
//!   sonlandığında kaldırır).
//! * Kalıcılık veya gizlenme numarası yoktur.
//!
//! # Üst sınır
//!
//! Öğretmen kilidi açmayı unutursa makine sonsuza kadar kilitli kalmamalıdır.
//! [`MAX_DURATION`] dolduğunda kilit kendiliğinden kalkar.

use std::time::Duration;

/// Kilidin kendiliğinden kalkacağı süre.
///
/// Bir ders saatinden uzun; ama unutulmuş bir kilidin makineyi süresiz
/// kilitlemesini engelleyecek kadar kısa.
pub const MAX_DURATION: Duration = Duration::from_secs(60 * 60);

/// Bu platformda kilit uygulanabilir mi?
pub fn is_supported() -> bool {
    cfg!(windows)
}

/// Girdi engelini açar. Kilit sürerken bilgisayar uykuya geçmez.
pub fn engage() {
    platform::set(true);
    crate::awake::set(crate::awake::Reason::Lock, true);
}

/// Girdi engelini kaldırır.
pub fn release() {
    platform::set(false);
    crate::awake::set(crate::awake::Reason::Lock, false);
}

#[cfg(windows)]
mod platform {
    use std::sync::mpsc::{self, RecvTimeoutError, Sender};
    use std::sync::{Mutex, OnceLock};
    use std::time::Duration;

    use windows_sys::Win32::UI::Input::KeyboardAndMouse::BlockInput;

    /// Kilit sürerken engelin yeniden uygulanma aralığı.
    ///
    /// Ctrl+Alt+Del'e basılıp vazgeçildiğinde Windows girdi engelini kaldırır.
    /// Öğrenci bu yolla kilit penceresinin altındaki bilgisayarı kullanmaya
    /// devam edemesin diye engel kısa aralıklarla yenilenir. Ctrl+Alt+Del
    /// ekranının kendisi (oturumu kapat, yeniden başlat) engellenmez.
    const REAPPLY: Duration = Duration::from_millis(500);

    /// Girdi engelini açıp kapatan tek iş parçacığına komut kanalı.
    ///
    /// Windows'ta `BlockInput` engelini **yalnızca onu koyan iş parçacığı**
    /// kaldırabilir. Kilit ve açma komutları ağ çalıştırıcısının rastgele iş
    /// parçacıklarından gelir; engel doğrudan oradan konulduğunda başka bir iş
    /// parçacığından yapılan açma sessizce başarısız oluyor, klavye ve fare
    /// Ctrl+Alt+Del'e basılana kadar kilitli kalıyordu. Bu yüzden her iki
    /// çağrı da ömür boyu yaşayan tek bir iş parçacığında yapılır.
    static WORKER: OnceLock<Mutex<Sender<bool>>> = OnceLock::new();

    pub fn set(blocked: bool) {
        let worker = WORKER.get_or_init(|| {
            let (tx, rx) = mpsc::channel::<bool>();
            let spawned = std::thread::Builder::new()
                .name("openclass-input-lock".into())
                .spawn(move || run(rx));
            if let Err(err) = spawned {
                tracing::error!(%err, "girdi kilidi iş parçacığı başlatılamadı");
            }
            Mutex::new(tx)
        });
        let sent = worker
            .lock()
            .map(|tx| tx.send(blocked).is_ok())
            .unwrap_or(false);
        if !sent {
            tracing::error!(blocked, "girdi kilidi komutu iletilemedi");
        }
    }

    fn run(rx: mpsc::Receiver<bool>) {
        let mut locked = false;
        loop {
            let command = if locked {
                rx.recv_timeout(REAPPLY)
            } else {
                rx.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            match command {
                Ok(true) => {
                    locked = true;
                    apply(true);
                }
                Ok(false) => {
                    locked = false;
                    apply(false);
                }
                // Kilit sürüyor: engel kaldırıldıysa yeniden konur. Zaten
                // yürürlükteyse çağrı sıfır döner; bu bir hata değildir.
                Err(RecvTimeoutError::Timeout) => unsafe {
                    BlockInput(1);
                },
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    /// `BlockInput` klavye ve fare girdisini engeller.
    fn apply(blocked: bool) {
        let ok = unsafe { BlockInput(i32::from(blocked)) };
        if ok == 0 {
            // Yönetici yetkisi yoksa ya da güvenli masaüstü etkinse başarısız olur.
            tracing::warn!(
                blocked,
                hata = %std::io::Error::last_os_error(),
                "girdi engeli uygulanamadı"
            );
        } else {
            tracing::info!(blocked, "girdi engeli değişti");
        }
    }
}

#[cfg(not(windows))]
mod platform {
    /// Windows dışında girdi engeli yoktur.
    pub fn set(blocked: bool) {
        tracing::debug!(blocked, "girdi engeli bu platformda desteklenmiyor");
    }
}
