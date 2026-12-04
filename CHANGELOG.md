# Değişiklik Günlüğü

Bu dosya [Keep a Changelog](https://keepachangelog.com/tr/1.1.0/) biçimini,
sürüm numaraları [Semantic Versioning](https://semver.org/lang/tr/) kurallarını izler.

## [0.7.5] — 2026-12-04

Arayüz sürümü. 0.7.0 ile uyumludur; öğretmen ve öğrenci ayrı ayrı güncellenebilir.

### Değiştirildi
- **Açılıştaki sınıf seçimi yenilendi.** Sınıflar, kaç bilgisayarın açık
  olduğunu gösteren kutular hâlinde listelenir; "Başlat" düğmesi seçili
  sınıfın adını taşır.
- **Yeni sınıf tanımlama adım adım.** Ad yazıldıkça sınıfa girecek
  bilgisayarlar listelenir; hiçbiri uymuyorsa nedeni söylenir.
- **Öğrencinin ilk kurulum ekranı tek soruya indi:** lab adı. Ağda açık olan
  öğretmen konsollarının sınıfları öneri olarak çıkar. Eşleştirme kodu ayrı
  bir bağlantının arkasındadır.
- "Ağda görülenler" önerilerinde anlamsız ara adlar (`LAB`, `LAB10`) çıkmaz.
- README'deki hızlı başlangıç lab adıyla bağlanma akışına göre yeniden
  yazıldı; ekran görüntüleri ve kurulum videosu yenilendi.

### Düzeltildi
- İlk kurulumdaki "Şimdilik atla" düğmesi hiçbir şey yapmıyordu; yerine
  pencereyi kapatan "Sonra ayarla" geldi.

### Bilinen sorun
- Öğrenci programı ilk çalıştırmada Windows Güvenlik Duvarı sorusunu yine
  gösterebiliyor; "Erişime izin ver" denmelidir.

## [0.7.0] — 2026-12-02

Öğretmen ve öğrenci programı birlikte güncellenmelidir. Bu sürümdeki
Windows'a özgü düzeltmelerin çoğu yalnızca derlenip lint'ten geçirildi;
okulda sınanması gerekir.

### Eklendi
- **Rastgele öğrenci seçimi.** "Seçim" sekmesindeki "Rastgele Seç" bağlı
  bilgisayarlardan birini seçip adını büyük yazıyla gösterir.
- **Bağlı olmayanların özeti.** Durum çubuğunda seçili sınıftan eksik olan
  bilgisayarların sayısı ve adları görünür.
- **Toplama klasörü seçimi.** "Dosya topla" penceresinde kayıt klasörü
  değiştirilebilir; seçim konsol kapatılıp açıldığında da korunur.
- **Kısıtlamalar yeniden bağlanınca geri gelir.** İnterneti ya da USB'si
  kesilmiş bir bilgisayar kopup yeniden bağlanırsa konsol kısıtlamayı
  yeniden uygular. Kısıtlama açıldığında, o an bağlı olmayan bilgisayarlar
  için de unutulur.
- Öğrenci ajanı Windows Güvenlik Duvarı iznini açılışta kendisi ekler.
- Kilit ve öğretmen ekranı yayını sürerken öğrenci bilgisayarı uykuya
  geçmez.

### Değiştirildi
- Arayüzde "oda adı" yerine "lab adı" yazılır.
- **Öğrenci penceresinden "Ajanı kapat" düğmesi kaldırıldı.**
- Öğrenci, öğretmen ekranı yayını penceresini kapatamaz ve küçültemez;
  bağlantı koparsa pencere kendiliğinden kapanır.
- Yetkisi kaldırılan bilgisayar izleme ekranından kalkar; "Cihazlar"
  görünümünde listelenmeye devam eder.
- Bağlı olan her bilgisayar, adı sınıfa uymasa da listede görünür.
- Lab adı karşılaştırmasında büyük/küçük harf ve Türkçe "i" harfleri
  (`İ`, `I`, `ı`, `i`) fark etmez.

### Düzeltildi
- **Bir pencere kapanınca öğrenci ajanı sonlanıyordu.** Yayın durdurulduğunda,
  kilit açıldığında ya da bildirim kapatıldığında bağlantı kopuyor, ajan
  birkaç saniye sonra yeniden bağlanıyor, internet ve USB kısıtlamaları
  düşüyordu ("İnterneti Kes"e iki kez basma gereği).
- **Tepsi simgesinden yapılandırma penceresi açılınca ajan çöküyordu**
  ("event handler is re-entrant").
- **Sonsuz ayna.** Öğretmen, ekranını izlediği öğrenciye kendi ekranını
  yayınladığında görüntü iç içe tekrarlanıyordu; yayın penceresi artık
  öğrencinin ekran yakalamasına girmez.
- **Ölü bağlantı fark edilmiyordu.** Konsol donduğunda ya da uyuduğunda
  öğrenci "bağlı" kalıp yeniden bağlanmayı denemiyor, uyuyan öğrenci de
  konsolda bağlı görünüyordu. İki taraf da 45 saniye sessizlikten sonra
  bağlantıyı bırakır.
- Kilit açıldıktan sonra klavye ve fare kilitli kalabiliyordu.
- Kilitliyken Ctrl+Alt+Del ile girdi engeli aşılabiliyordu.
- Kare bildirimleri arayüze toplu gönderilir; konsol simge durumundayken
  biriken bildirimler dönüşte konsolu dondurabiliyordu.
- "Dosya Al" gezgininde klasörler dosya olarak görünüyordu.
- İnternet engeli uygulanırken öğrencinin bağlantısı bekliyordu.
- Bozuk yapılandırma dosyası öğrenci ajanını açılışta çökertebiliyordu.

## [0.6.1] — 2026-11-27

Öğretmen ve öğrenci programı birlikte güncellenmelidir.

### Değiştirildi
- **Oda adı sınıf eşleşmesinde sayılır.** Öğretmenin sınıfı `LAB2` ise,
  Windows bilgisayar adı uymayan ama öğrenci penceresinde oda adına `LAB2`
  yazılmış bilgisayar da kendiliğinden bağlanır. Windows adını değiştirip
  yeniden başlatmak gerekmez.
- Öğrenci penceresi, öğretmen konsolunu gördüğü hâlde sınıfına uymadığı için
  bağlanamıyorsa nedenini ve çözüm yollarını yazar.

### Düzeltildi
- **Ekran yakalama reddedildiğinde yayın bir daha gelmiyordu.** Öğretmen
  konsolu kapatılıp açıldığında bazı bilgisayarlarda "DXGI Desktop
  Duplication başlatılamadı: Erişim engellendi (0x80070005)" çıkıyor ve ekran
  o oturum boyunca gelmiyordu. Windows, kilit ekranı ya da yönetici izni
  penceresi gibi korumalı ekranlar açıkken yakalamayı reddeder; ajan artık
  yayın isteğini bırakmıyor ve yakalamayı birkaç saniyede bir yeniden
  deniyor. Yakalama sonradan durursa da aynı şekilde toparlanır.
- Ekran yakalama başlatılırken öğretmenin diğer komutları bekliyordu.

## [0.6.0] — 2026-11-26

Öğretmen ve öğrenci programı **birlikte** güncellenmelidir: toplama sonuçları,
öğrenci hata raporları ve klasörsüz dosya gönderimi yeni öğrenci ajanını
gerektirir.

### Eklendi
- **Toplu kapatma ve yeniden başlatma.** Komut seçili bilgisayarlara, seçim
  yoksa listedeki bağlı bilgisayarların tümüne uygulanır. Önce etkilenecek
  bilgisayarlar gösterilip onay alınır; sonuç tek bildirimde özetlenir.
- **Birden çok dosya gönderme.** Yeni "Dosya gönder" penceresinde birden çok
  dosya seçilir; hepsi bütün hedef bilgisayarlara sırayla gider.
- **Dosya toplama sonuç tablosu.** Kimin kaç dosya teslim ettiği, kimde dosya
  bulunmadığı, kimin yanıt vermediği konsolda canlı görünür.
- **Güncelleme denetimi.** Konsol açılışta GitHub'daki son sürüme bakar ve
  yeni sürüm varsa öğretmene sorar. Hiçbir şey kendiliğinden indirilmez ya
  da kurulmaz; onay verilirse yalnızca indirme sayfası açılır.
- **Öğrenci hata raporları.** Öğrenci ajanının çökme kaydı öğretmen
  konsoluna iletilir ve öğretmenin onayıyla gönderilir. Kayıt hangi
  bilgisayardan geldiğini taşımaz.
- **"İnternet kesildi" sayfası.** İnternet kesikken öğrenci herhangi bir
  tarayıcıyı açtığında sayfa alanı "İnternet bağlantınız kesildi" sayfasıyla
  kaplanır; sekmeler ve adres çubuğu açıkta kalır. Engel uygulanırken ve
  kaldırılırken de öğrenciye bildirilir. Yalnızca öndeki programın adına ve
  pencere konumuna bakılır; adres ya da içerik okunmaz.
- Sınıf, öğretmen bilgisayarının adından kendiliğinden önerilir ve kaydedilir
  (`BLAB1-OGR` → `BLAB1`). Açılıştaki sınıf sorusu sürer; öneri seçili gelir.

### Değiştirildi
- **Gönderilen dosyalar artık `OpenClass` klasörüne değil, doğrudan seçilen
  klasöre** (Masaüstü, Belgeler ya da İndirilenler) kaydedilir. İsteğe bağlı
  bir alt klasör adı verilebilir. Hedef, öğretmenin kendi bilgisayarında
  klasör seçtirilerek değil, üç düğmeyle belirlenir.
- "Dosya topla" penceresi yeniden tasarlandı: hazır dosya türleri ve
  toplananların kaydedileceği klasör pencerede görünür.
- **İnternet engeli oturuma bağlandı.** Bağlantı kopunca ve ajan açılırken
  kendiliğinden kalkar; öğretmen yokken bilgisayar internetsiz kalmaz.
- Öğrenci yapılandırma penceresi yalnızca hiçbir konsola bağlanmamış
  bilgisayarda kendiliğinden açılır.
- Denetim kaydında 90 günden eski satırlar konsol açılışında silinir.

### Düzeltildi
- **Yeniden bağlanan öğrenci "ağda görünüyor, bağlı değil" kalıyordu.**
  Öğrenci kısa bir kopmadan sonra yeniden bağlandığında, eski bağlantı
  kapanırken yenisinin kaydını da siliyordu. Öğrenci bağlıydı ve ekran
  gönderiyordu, konsol ise bağlı değil gösteriyordu.
- Öğrenci, kapanmış bir öğretmen konsoluna bağlanmaya çalışıp duruyordu;
  artık yalnızca duyurusu süren konsollara başvurur.
- **Eşleştirme kodu girmeden bağlanan öğrencide** bağlantı kopunca ekran
  kilidi, klavye izleme ve USB kısıtlaması kalkmıyordu.
- "Ekranları Göster" yayın sürerken ikinci bir ekran yakalama başlatıyordu;
  bazı bilgisayarlarda "Parametre hatalı (0x80070057)" hatası veriyordu.
- Yetkisi kaldırılan öğrenci kayıtlı eşleştirmesini bırakmıyor ve sonsuza
  kadar yeniden deniyordu; her denemesi denetim kaydına yazılıyordu.
- Dosya gezgini başka bir öğrencide açıkken toplanan dosyalar kayboluyordu.
- Kontrol edilen öğrenci düştüğünde konsol "Kontrol sizde" göstermeye devam
  ediyordu.
- Konsol, gelen her ekran karesinde bütün arayüzü yeniden çiziyordu; artık
  yalnızca ilgili ekran çizilir.

## [0.5.2] — 2026-11-26

### Eklendi
- **Onaylı hata raporu.** Uygulama çökerse nedeni kaydedilir; öğretmen
  konsolu bir sonraki açılışta raporun gönderilmesini sorar ve gidecek
  bilginin tamamını gösterir. Onay verilmezse hiçbir şey gönderilmez. Rapor
  bilgisayar adı, IP adresi ya da ekran içeriği taşımaz.
- **Bağlantı kopma bildirimi.** Bir öğrencinin bağlantısı kopunca öğretmen
  konsolunda bildirim çıkar; aynı anda düşenler tek bildirimde toplanır.

### Değiştirildi
- Öğrenci ajanı ilk çalıştırmada otomatik başlatmayı kendiliğinden açar.
  Sonradan elle kapatılırsa kapalı kalır.

### Düzeltildi
- Öğretmen konsolu kapatılıp açıldığında bazı öğrencilerde ekran yerine
  "DXGI Desktop Duplication başlatılamadı: Parametre hatalı (0x80070057)"
  çıkıyordu. Bağlantı kopunca ekran yakalama durdurulmuyordu ve Windows
  ikinci yakalamayı reddediyordu.

## [0.5.1] — 2026-11-25

### Eklendi
- **Öğrenci ekranını sınıfa yansıtma.** Seçilen öğrencinin ekranı diğer
  öğrencilere gösterilir. Görüntü yeniden kodlanmadan öğretmen yayınının
  taşıma yoluna (multicast + TLS yedeği) aktarılır; izleyen ajanların eski
  sürümde olması sorun değildir. Ekranı gösterilen öğrenciye bildirilir.
- **Ekran görüntüsü kaydetme.** Büyütülmüş görünümden ya da sağ tık
  menüsünden o anki öğrenci ekranı `Resimler/OpenClass` altına PNG olarak
  kaydedilir ve denetim günlüğüne yazılır. Ekranlar kendiliğinden hâlâ
  diske yazılmaz.
- **USB bellek kısıtlama** (Windows). Kısıtlama oturuma bağlıdır: bağlantı
  kopunca ya da ajan yeniden başlayınca kendiliğinden kalkar. Okulun önceden
  kapattığı ayar geri açılmaz. Klavye ve fare etkilenmez. Öğrenciye her
  değişiklik bildirilir.
- **Uzaktan yeniden başlatma.**

### Değiştirildi
- Ajan ve konsol tanımadıkları mesajı atlayıp bağlantıyı korur. Önceden
  bilinmeyen bir komut oturumu koparıyordu.
- Yeni komutlar (yeniden başlatma, USB kısıtlama) yalnızca 0.5.1 ve üstü
  ajanlara gönderilir; eski ajanlar için konsol uyarı verir.

## [0.5.0] — 2026-11-25

### Eklendi
- **Sınıf seçim penceresi.** Konsol her açılışta hangi sınıfın yönetileceğini
  sorar (NetSupport'un Class Wizard'ı gibi). Kayıtlı sınıflar listelenir;
  sınıf, bilgisayar adı başlangıcıyla (`LAB1`) ya da oda adıyla tanımlanır.
  "Açılışta sorma" ile son sınıfla doğrudan açılır; durum çubuğundaki ya da
  başlıktaki sınıf adına tıklanarak ders sırasında değiştirilir.
- **Bilgisayar adından sınıf önerisi.** Öğretmen bilgisayarının adı
  `LAB1-OGR` gibi bilinen bir ekle bitiyorsa `LAB1` sınıfı önerilir.

### Değiştirildi
- **Laboratuvar ayrımı artık bağlantı düzeyinde.** Konsol yönettiği kapsamı
  (oda adı / ad başlangıcı) keşif paketinde duyurur. Öğrenci yalnızca kendisini
  kapsayan konsola başvurur; konsol yalnızca kapsamına giren yeni cihazı
  kendiliğinden yetkilendirir. Aynı ağdaki iki laboratuvar birbirine karışmaz.
- **Otomatik kabul koda gömülü `LAB`/`BLAB` önekine bağlı değil.** Ölçüt
  öğretmenin seçtiği sınıftır; `BIL101`, `PC-01` gibi adlandırmalar da çalışır.
  Henüz sınıf seçilmemiş konsol kimseyi kendiliğinden kabul etmez; "Tüm
  bilgisayarlar" ayrı ve açık bir seçenektir.
- Arayüz rötuşları: kartlarda gölge ve yuvarlak köşe, pencere açılış
  animasyonu, yeni başlık çubuğu.

### Düzeltildi
- Küçük pencerede küçük resimler sıkışıp bilgisayar adı şeridi kayboluyordu.
- Ön eki boş (yalnızca odaya göre eşleşen) grup kaydedilemiyordu.
- Bölmeli seçicilerin ve bilgi kutularının arka plan rengi tanımsızdı.

## [0.2.0] — 2026-11-03

### Eklendi
- **Açılışta laboratuvar seçimi.** Konsol ilk açılışta hangi bilgisayarların
  yönetileceğini sorar: laboratuvar adı, bilgisayar adı ön eki veya tümü.
  Ölçüt yazılır — ağda henüz makine görünmese de girilebilir, bilgisayarlar
  açıldıkça süzgece takılırlar. Ayarlar'dan değiştirilir, **Yeniden sor** ile
  ekran tekrar getirilir.
- **Oda adı keşif duyurusunda taşınıyor.** Öğretmen bir laboratuvarı
  eşleştirme yapmadan, cihaz bağlanmadan önce süzebilir.
- **IP aralığı taraması.** Ek keşif adresleri `192.168.1.10-40` biçimini
  kabul eder; yayının engellendiği ağlarda tek tek unicast probe gönderilir.
  En fazla 254 adres, yalnızca son sekizlide aralık.
- **Laboratuvar/oda adı.** Öğrenci ilk kurulumda bulunduğu laboratuvarın adını
  girer; öğretmen konsolu cihazları buna göre gruplar. Listede **Oda** sütunu,
  aramada oda adı, Grup Ekle penceresinde oda önerileri.
- **İlk açılış sihirbazı** (öğrenci). İki adım: laboratuvar adı, ardından
  eşleştirme. Yalnızca oda adı **ve** eşleştirme ikisi de yokken açılır;
  0.1.0'dan yükselen eşleşmiş cihazlar sihirbaz görmez.
- **İndirme klasörü seçimi.** Uzak gezginden alınan dosyalar öğretmenin
  seçtiği klasöre toplanabilir; seçim oturum boyunca korunur, bilgisayar adı
  alt klasörü korunur.
- Veritabanı şema sürümleme (`PRAGMA user_version`). Geçişler yeniden
  çalıştırılabilir; yarıda kalan geçiş sonraki açılışta tamamlanır.

### Değiştirildi
- **Ders oturumu kavramı kaldırıldı.** "Dersi Başlat/Bitir" düğmeleri,
  `SessionStart`/`SessionEnd` protokol mesajları, `sessions` tablosu ve
  oturuma bağlı bütün kapılar gitti. Konsol açıkken bağlanan bilgisayarların
  önizlemesi kendiliğinden gelir, konsol kapanınca yayın durur.

  Öğrenci tarafında paylaşımın gizlenmesini engelleyen tek koruma artık
  **görünür göstergedir**: tepsi simgesi ve "EKRANINIZ PAYLAŞILIYOR" yazısı.
  Bu gösterge hiçbir mesajla bastırılamaz.
- **Dosya gönderiminde hedef, öğrencinin gezgininden seçiliyor.** Üç seçenekli
  liste yerine öğrencinin klasörlerinde gezilip hedef işaretleniyor. Birden
  çok cihaza gönderirken seçim köke göre göreli taşınır: `Belgeler\Ödevler`
  her öğrencinin kendi klasöründe çözülür.
- **Açılışta laboratuvar seçimi.** Konsol ilk açılışta hangi laboratuvarın
  yönetileceğini sorar; liste o odaya süzülür. Seçim Ayarlar'dan
  değiştirilebilir, boş bırakılırsa bütün bilgisayarlar listelenir.
- Şeritte **Sınıf → Dosyalar** grubu: `Dosya Gönder` · `Dosya Al` ·
  `Gönderimler` yan yana. Daha önce alma komutu (`Dosya Gezgini`) Yönetim
  sekmesindeydi ve bulunması zordu.
- Gruplama önceliği: **oda adı > bilgisayar adı öneki**. Odası bilinen cihaz
  yalnızca o odanın grubunda görünür.
- Şeritte klavye odağı halkası, basılı durum geri bildirimi ve daha okunur
  grup başlıkları.

### Düzeltildi
- `CREATE TABLE IF NOT EXISTS` var olan bir veritabanında sütun eklemediği
  için yeni alanlar sessizce eksik kalıyordu; şema sürümleme bunu kapattı.

## [0.1.0] — 2026-11-02

### Eklendi
- Monorepo iskeleti: `crates/protocol`, `crates/common`, `apps/teacher`, `apps/student`.
- Ağ protokolü: UDP keşif, TLS + WebSocket kontrol kanalı, MessagePack çerçeveleme.
- Cihaz eşleştirme: 6 haneli tek kullanımlık kod, Ed25519 cihaz kimliği,
  TLS sertifika parmak izine kanal bağlama.
- Öğretmen konsolu: cihaz keşfi, ön ek araması (`LAB1` → `LAB101`…),
  cihaz ızgarası, canlı ekran önizleme, ekran büyütme, mesajlaşma,
  yardım talepleri, ders oturumu yönetimi, denetim kayıtları.
- Öğrenci ajanı: hostname okuma, keşif cevabı, eşleştirme, otomatik yeniden
  bağlanma, Windows Graphics Capture (DXGI Desktop Duplication yedekli)
  ile ekran yakalama, görünür paylaşım göstergesi, yardım talebi.
- **UDP multicast yayın.** Kare telden bir kez geçiyor; 30 öğrenciye
  gönderirken 27 MB/s yerine ~918 KB/s. Yük ChaCha20-Poly1305 ile
  şifreleniyor, oturum anahtarı yalnızca TLS kanalından dağıtılıyor.
  Paketi ulaşmayan öğrenci kendini bildiriyor ve ona TLS unicast yapılıyor.
- **Pencereli / penceresiz yayın modu.** Penceresiz modda öğretmen ekranı
  öğrencinin ekranını kaplar; pencereli modda öğrenci Alt+Tab ile not
  alabilir.
- **Öğrenci klavye/fare kilidi.** Ekranda nedenini açıklayan pencere durur,
  bir saatlik zaman aşımı var, Ctrl+Alt+Del engellenmiyor, ders bitince
  kendiliğinden kalkıyor.
- **Dosya gönderme.** TLS kanalından 64 KiB'lık parçalar, SHA-256
  doğrulaması, disk payı kontrolü, öğrenciye bildirim. Dosya adı
  temizleniyor ve var olan dosyanın üzerine yazılmıyor.
- **Uzak dosya gezgini.** Yalnızca listeleme ve indirme; yazma/silme
  protokolde bile yok. Kapsam öğrenci tarafında kısıtlı, her listeleme ve
  indirme denetim kaydında, öğrencide görünür gösterge var.
- **Uzaktan fare/klavye/scroll kontrolü.** Öğretmen büyütülmüş görünümde
  kontrolü devralabiliyor. Koordinatlar normalleştirilmiş gönderiliyor,
  olaylar ~30 Hz'de toplu iletiliyor. Öğrenci ekranında kapatılamayan bir
  gösterge duruyor; kontrol ders bitince, pencere kapanınca veya bağlantı
  kopunca kendiliğinden sona eriyor.
- **Otomatik başlatma** (Windows `Run` anahtarı, gizlenmeden, yalnızca
  geçerli kullanıcı için).
- **IP adresine göre arama**: arama kutusu hem bilgisayar adını hem IP'yi
  kabul ediyor.
- **Öğretmen ekranı yayını.** Öğretmen kendi ekranını bağlı tüm öğrencilere
  yayınlayabiliyor; öğrencide tam ekran, üstte kalan ve kimin yayınladığını
  yazan bir pencere açılıyor. Kare bir kez kodlanıp çok sayıda alıcıya
  gönderiliyor. Multicast henüz yok, gönderim öğrenci başına.
- **Paylaşılan `openclass-screen` crate'i** ve `@openclass/screen-view`
  paketi: yakalama/kodlama/çizim artık iki uygulamanın ortak kodu.
- Kontrol portu bağlanamadığında öğretmen konsolu artık sessizce bozuk
  çalışmıyor; kalıcı bir uyarı şeridi gösteriyor. Yerel test betiği de
  ikinci bir örnek başlatmayı reddediyor.
- `ocframe://` ve `ocbcast://` yanıtlarına CORS başlığı (fetch için gerekli).
- **Değişen bölge aktarımı.** Ekran artık tam kare olarak değil, 64×64
  karolara bölünüp değişen dikdörtgenler hâlinde gönderiliyor. Ölçülen
  kazanç: durağan ekranda trafik sıfır, metin yazarken 62×, pencere
  kaydırırken 9,5×, tam hareketli içerikte 2,8× azalma. Birleştirme
  öğretmen tarafında tarayıcı tuvalinde yapılır; Rust hiç görüntü işlemez.
- Akış başına verim tavanı (`StreamQuality::max_kbps`), periyodik anahtar
  kare ve öğretmenin anahtar kare isteyebilmesi.
- Başarım: kaynak piksellerde sıfır kopya, tam sayı katlarında kutu
  filtresiyle hızlı küçültme, 1,5x altı oranlarda hiç ölçekleme yapmama.
  Öğrenci ajanı penceresiz çalışıyor (WebView talep üzerine açılır).
- Laboratuvar grupları: bilgisayar adı ön ekine dayalı, kalıcı, ağdaki
  adlardan otomatik öneri üreten grup çubuğu.
- Öğretmen konsolu arayüzü sınıf yönetimi yazılımlarının bilgi mimarisine
  göre yeniden kuruldu: komut şeridi, grup çubuğu, görünüm rayı, durum
  çubuğu, küçük resim ızgarası ↔ ayrıntılı tablo, sağ tık menüsü
  (bkz. `docs/ARAYUZ.md`).
- Öğrenci ajanı sınıf yönetimi yazılımlarının modeline geçirildi: pencere
  yerine **sistem tepsisi**. Simge bağlantı ve ekran paylaşımı durumunu
  gösterir, menüden yardım talebi gönderilir. Pencere yalnızca
  **yapılandırma** içindir ve öğretmen/yönetici tarafından kullanılır;
  öğretmen mesajları açılır pencerede gösterilir.
- Arayüzü Rust derlemeden geliştirebilmek için tarayıcıda çalışan sahte
  arka uç (`src/dev-mock.ts`, yalnızca geliştirme derlemesinde).
- Windows kurulum paketleri (NSIS), Linux'tan cross-compile desteği.

[0.1.0]: https://github.com/selmancuzdan42/openclass/releases/tag/v0.1.0
