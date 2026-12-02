import { useEffect } from "react";

import { ToastProvider } from "./components";
import { BroadcastWindow } from "./BroadcastWindow";
import { ActivityIndicator } from "./ActivityIndicator";
import { LockScreen } from "./LockScreen";
import { ConfigWindow } from "./ConfigWindow";
import { NetBlockPage } from "./NetBlockPage";
import { NoticeWindow } from "./NoticeWindow";

/**
 * Öğrenci ajanının iki penceresi vardır:
 *
 * * **Yapılandırma** (varsayılan) — öğretmen/yönetici içindir. Eşleştirme ve
 *   bağlantı ayarları buradan yapılır. Normal kullanımda kapalıdır.
 * * **Mesaj** (`?view=notice`) — öğretmen mesaj gönderdiğinde Rust tarafı
 *   açar, öğrenci okuyup kapatır.
 * * **Öğretmen ekranı** (`?view=broadcast`) — yayın başladığında tam ekran
 *   açılır, bittiğinde Rust tarafı kapatır.
 * * **Etkinlik göstergesi** (`?view=activity`) — uzaktan kontrol veya
 *   dosya gezgini açıkken üstte duran, kapatılamayan şerit.
 * * **Kilit ekranı** (`?view=lock`) — klavye/fare kilitliyken nedenini
 *   açıklayan tam ekran pencere.
 *
 * * **İnternet kesildi sayfası** (`?view=netblock`) — internet kesikken
 *   öndeki tarayıcının sayfa alanını kaplar.
 *
 * Öğrencinin sürekli gördüğü yüzey pencere değil, **sistem tepsisi
 * simgesidir**. Durum ve yardım talebi oradadır.
 */
export default function App() {
  const view = new URLSearchParams(window.location.search).get("view");

  // Öğrencinin kapatamadığı pencerelerde (yayın, kilit, uyarı) sağ tık menüsü
  // de açılmaz: menüdeki "yeniden yükle" gibi seçenekler pencereyi bozardı.
  useEffect(() => {
    if (!view || view === "notice") return;
    const block = (e: Event) => e.preventDefault();
    window.addEventListener("contextmenu", block);
    return () => window.removeEventListener("contextmenu", block);
  }, [view]);

  if (view === "broadcast") {
    return <BroadcastWindow />;
  }

  if (view === "activity") {
    return <ActivityIndicator />;
  }

  if (view === "lock") {
    return <LockScreen />;
  }

  if (view === "netblock") {
    return <NetBlockPage />;
  }

  return (
    <ToastProvider>{view === "notice" ? <NoticeWindow /> : <ConfigWindow />}</ToastProvider>
  );
}
