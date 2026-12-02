//! Öğretmen konsoluna bağlantı: eşleştirme, kimlik doğrulama, ekran yayını.
//!
//! Tek bir görev olarak çalışır ve kendi kendini onarır:
//!
//! * Bağlantı koparsa üstel geri çekilmeyle (1s → 30s) yeniden denenir.
//! * Öğretmenin IP'si değişirse keşifte görülen yeni adres kullanılır.
//! * Öğretmen konsolu yeniden açıldığında bağlantı kendiliğinden kurulur.
//!
//! Ekran yayını **yalnızca** öğretmen açıkça başlattığında ve aktif bir ders
//! oturumu varken çalışır; ders bitince veya bağlantı koparsa durur.

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{anyhow, bail, Context, Result};
use futures_util::{SinkExt, StreamExt};
use openclass_protocol::auth::pairing_proof;
use openclass_protocol::control::{
    ClientMessage, DeviceStatus, FrameCodec, ScreenRect, ServerMessage, StreamQuality,
};
use openclass_protocol::{MAX_CONTROL_FRAME, PROTOCOL_VERSION, WS_PATH};
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_rustls::rustls::pki_types::ServerName;
use tokio_rustls::rustls::ClientConfig;
use tokio_rustls::TlsConnector;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;
use tokio_util::sync::CancellationToken;

use crate::config::PairedTeacher;
use crate::net::pinned_tls::PinnedFingerprintVerifier;
use crate::state::{AppState, ConnectTarget, ConnectionStatus, ReceivedNotice, SharingState};
use openclass_screen::CaptureSession;
use openclass_screen::TileEncoder;

/// İnternet kesikken öğrenciye gösterilen uyarı.
const INTERNET_BLOCKED_NOTICE: &str = "İnternet bağlantınız öğretmeniniz tarafından kesildi.\n\
     Öğretmeniniz yeniden açana kadar internet siteleri açılmaz.";

/// İlk yeniden deneme gecikmesi.
const BACKOFF_MIN: Duration = Duration::from_secs(1);
/// Azami yeniden deneme gecikmesi.
const BACKOFF_MAX: Duration = Duration::from_secs(30);
/// El sıkışma adımları için üst sınır.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(15);
/// Bu süre boyunca öğretmenden hiç mesaj gelmezse bağlantı ölü sayılır.
const IDLE_TIMEOUT: Duration = Duration::from_secs(45);
/// Eşleştirilmemişken otomatik müracaat (auto-probe) arasındaki sabit bekleme.
///
/// NetSupport tarzı davranış: öğretmen henüz yetkilendirmemişse bile öğrenci
/// ağda gördüğü öğretmene bu aralıkla yeniden Hello atar. Öğretmen
/// 'Yetkilendir' deyince sonraki bağlantı `Authorized` gelir ve otomatik
/// kabul görülür.
const AUTO_PROBE_INTERVAL: Duration = Duration::from_secs(5);
/// Başlatılamayan ya da duran ekran yakalamanın yeniden deneme aralığı.
const CAPTURE_RETRY_INTERVAL: Duration = Duration::from_secs(4);
/// Giden mesaj kuyruğu. Dolarsa kareler düşürülür; bellek şişmez.
const SEND_QUEUE: usize = 8;

/// Bağlantı döngüsü. Uygulama kapanana kadar çalışır.
pub async fn run(state: Arc<AppState>, cancel: CancellationToken) {
    let mut backoff = BACKOFF_MIN;

    loop {
        if cancel.is_cancelled() {
            return;
        }

        let intent = state.pair_intent.write().take();

        let outcome = if let Some(intent) = intent {
            state.set_status(ConnectionStatus::Pairing);
            let expected = intent
                .expected_fingerprint
                .as_deref()
                .and_then(to_fingerprint);
            connect_once(
                &state,
                &intent.host,
                intent.port,
                expected,
                Some(intent.code.clone()),
                cancel.clone(),
            )
            .await
        } else if let Some(target) = state.connect_target() {
            state.set_status(ConnectionStatus::Connecting);
            let Some(expected) = to_fingerprint(&target.fingerprint) else {
                state.set_status(ConnectionStatus::Disconnected {
                    reason: Some(
                        "Kayıtlı öğretmen parmak izi bozuk. Lütfen yeniden eşleştirin.".into(),
                    ),
                    retry_in_secs: 0,
                });
                wait_for_wake(&state, &cancel).await;
                continue;
            };
            connect_once(
                &state,
                &target.host,
                target.port,
                Some(expected),
                None,
                cancel.clone(),
            )
            .await
        } else {
            state.set_status(ConnectionStatus::NotPaired);
            stop_sharing(&state);

            // Test modunda sabit kodla kendiliğinden eşleş; öğretmen henüz
            // keşfedilmediyse kısa aralıklarla yeniden dene.
            if crate::testing::try_autopair(&state) {
                continue;
            }

            // Eşleştirilmemişken keşifte bir öğretmen görünüyorsa NetSupport
            // tarzı otomatik müracaat başlat: Hello gönderilir, öğretmen henüz
            // yetkilendirmemişse bağlantı sessizce kapanır ve birkaç saniye
            // sonra yeniden denenir. Öğretmen 'Yetkilendir' deyince sonraki
            // bağlantı `Authorized` gelir ve normal AuthChallenge akışı
            // çalışır — elle kod girmeye gerek kalmaz.
            if let Some(target) = discovered_target(&state) {
                auto_probe(&state, target, cancel.clone()).await;
            } else if crate::testing::autopair_code().is_some() {
                // Test modu: öğretmen henüz keşfedilmedi; kısa aralıklarla dene.
                tokio::select! {
                    _ = cancel.cancelled() => return,
                    _ = state.wake.notified() => {}
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {}
                }
            } else {
                // Öğretmen yok. Keşif uyandırma sinyali yalnızca eşleşilmiş
                // öğretmene verilir; eşleşmemiş öğrenci periyodik tarayarak
                // ağda yeni beliren bir öğretmeni yakalar.
                wait_for_wake_or_scan(&state, &cancel).await;
            }
            continue;
        };

        end_session(&state).await;

        if cancel.is_cancelled() {
            return;
        }

        let reason = match outcome {
            Ok(()) => {
                backoff = BACKOFF_MIN;
                None
            }
            Err(err) if is_awaiting_approval(&err) => {
                // Öğretmen henüz yetkilendirmemiş; bir hata değil, otomatik
                // bekleme durumu. Mevcut backoff ile sessizce yeniden denenir.
                None
            }
            Err(err) => {
                let text = format!("{err:#}");
                tracing::warn!(hata = %text, "bağlantı başarısız");
                Some(text)
            }
        };

        state.set_status(ConnectionStatus::Disconnected {
            reason,
            retry_in_secs: backoff.as_secs(),
        });

        tokio::select! {
            _ = cancel.cancelled() => return,
            _ = state.wake.notified() => backoff = BACKOFF_MIN,
            _ = tokio::time::sleep(backoff) => {
                backoff = (backoff * 2).min(BACKOFF_MAX);
            }
        }
    }
}

/// Biten bir bağlantının ardından bilgisayarı güvenli duruma döndürür.
///
/// Bağlantı nasıl kurulmuş olursa olsun (eşleştirme koduyla ya da kapsama
/// girdiği için kendiliğinden) aynı temizlik çalışır: öğretmen yokken
/// bilgisayar kilitli, izlenir ya da kısıtlı kalmaz.
async fn end_session(state: &Arc<AppState>) {
    stop_sharing(state);
    // Kontrol, kilit ve gezgin kendiliğinden kapanır. Multicast alıcısı
    // okuma döngüsünün muhafızıyla durur.
    state.stop_remote_control();
    state.unlock_screen();
    state.stop_browsing();
    // Öğretmen ekranı penceresi öğrenci tarafından kapatılamaz; yayın
    // sürerken bağlantı koptuysa pencere burada kapanır.
    state.end_broadcast();
    // Tuş izlemesi oturuma bağlıdır: bağlantı kopunca kendiliğinden kapanır.
    crate::keymon::stop();
    // USB kısıtlaması ve internet engeli de öyle: öğretmen yokken bilgisayar
    // kısıtlı kalmaz.
    release_restrictions(state).await;
}

async fn wait_for_wake(state: &Arc<AppState>, cancel: &CancellationToken) {
    tokio::select! {
        _ = cancel.cancelled() => {}
        _ = state.wake.notified() => {}
    }
}

/// Eşleştirilmemişken iptali, uyandırma sinyalini ve periyodik taramayı dinler.
///
/// Keşif (`announce.rs`) uyandırma sinyalini yalnızca eşleşilmiş öğretmene
/// verir; eşleşmemiş bir öğrencinin ağda yeni beliren bir öğretmeni fark
/// edebilmesi bu periyodik uyanışa bağlıdır.
async fn wait_for_wake_or_scan(state: &Arc<AppState>, cancel: &CancellationToken) {
    tokio::select! {
        _ = cancel.cancelled() => {}
        _ = state.wake.notified() => {}
        _ = tokio::time::sleep(AUTO_PROBE_INTERVAL) => {}
    }
}

/// Bir konsolun "hâlâ açık" sayılması için son duyurusunun üzerinden
/// geçebilecek azami süre. Konsol 3 saniyede bir duyuru yapar.
const TEACHER_FRESH_SECS: i64 = 15;

/// Keşif listesinden, bu cihazı kapsayan öğretmene bağlantı hedefi üretir.
///
/// Eşleştirilmemişken otomatik müracaat için kullanılır; parmak izi keşiften
/// alındığı için `connect_once`'in mevcut fingerprint handling'i aynen işler.
fn discovered_target(state: &AppState) -> Option<ConnectTarget> {
    let room = state.config.read().room.clone();
    let teachers = state.teachers.read();
    let seen = pick_teacher(
        teachers.values(),
        &state.hostname,
        room.as_deref(),
        unix_now(),
    )?;
    Some(ConnectTarget {
        host: seen.host.clone(),
        port: seen.control_port,
        fingerprint: seen.fingerprint.clone(),
    })
}

/// Ağda açık bir konsol görüldüğü hâlde bu bilgisayar hiçbirinin sınıfına
/// uymuyorsa nedenini açıklar.
///
/// Böyle bir bilgisayar hiçbir konsola başvurmaz ve kurulumu yapan kişi
/// yalnızca "eşleştirilmedi" görür; sorunun ad olduğu buradan anlaşılır.
pub fn scope_hint(state: &AppState) -> Option<String> {
    let room = state.config.read().room.clone();
    let now = unix_now();
    let teachers = state.teachers.read();
    if pick_teacher(teachers.values(), &state.hostname, room.as_deref(), now).is_some() {
        return None;
    }
    let live = teachers
        .values()
        .filter(|t| now - t.last_seen <= TEACHER_FRESH_SECS)
        .max_by_key(|t| t.last_seen)?;
    let class = match (live.prefix.as_deref(), live.room.as_deref()) {
        (Some(prefix), _) => format!("adı {prefix} ile başlayan bilgisayarları"),
        (None, Some(room)) => format!("lab adı {room} olan bilgisayarları"),
        (None, None) => return None,
    };
    Some(format!(
        "Öğretmen konsolu ({}) görülüyor, ama yalnızca {class} yönetiyor. Bu bilgisayarın adı \
         {}. Kendiliğinden bağlanması için lab adına sınıfın adını yazın, Windows bilgisayar \
         adını değiştirip yeniden başlatın ya da eşleştirme kodu girin.",
        live.teacher_name, state.hostname
    ))
}

/// Başvurulacak konsolu seçer.
///
/// Yalnızca kapsamı (oda adı / bilgisayar adı ön eki) bu cihaza uyan
/// konsollara başvurulur: `LAB201`, `LAB1`'i yöneten konsola gitmez ve kendi
/// öğretmeni açılana kadar bekler. Birden çok konsol uyuyorsa en dar kapsamlı
/// olan, eşitlikte **en son duyuru yapan** seçilir.
///
/// Duyurusu kesilmiş konsollar hiç seçilmez. Keşif listesi kapanan konsolları
/// silmez; eskiden eşitlikte en erken görülen seçildiği için kapanmış bir
/// konsol açık olanın önüne geçiyor ve öğrenci ona bağlanmaya çalışıp
/// duruyordu — öğretmen cihazı "ağda görünüyor, bağlı değil" görüyordu.
fn pick_teacher<'a>(
    teachers: impl Iterator<Item = &'a crate::state::DiscoveredTeacher>,
    hostname: &str,
    room: Option<&str>,
    now: i64,
) -> Option<&'a crate::state::DiscoveredTeacher> {
    teachers
        .filter(|t| now - t.last_seen <= TEACHER_FRESH_SECS)
        .filter_map(|t| {
            let score = openclass_protocol::discovery::scope_match(
                t.room.as_deref(),
                t.prefix.as_deref(),
                hostname,
                room,
            )?;
            Some((score, t))
        })
        .max_by_key(|(score, t)| (*score, t.last_seen))
        .map(|(_, t)| t)
}

/// Eşleştirilmemişken keşifteki öğretmene tek bir otomatik müracaat dener ve
/// müracaatlar arası sabit aralık kadar bekler.
async fn auto_probe(state: &Arc<AppState>, target: ConnectTarget, cancel: CancellationToken) {
    let Some(expected) = to_fingerprint(&target.fingerprint) else {
        // Keşiften gelen parmak izi bozuksa öğretmen atlanır, tarama sürer.
        wait_for_wake_or_scan(state, &cancel).await;
        return;
    };
    let outcome = connect_once(
        state,
        &target.host,
        target.port,
        Some(expected),
        None,
        cancel.clone(),
    )
    .await;
    // Yalnızca oturum gerçekten kurulduysa temizlenir: yetki bekleyen bir
    // cihaz birkaç saniyede bir başvurur ve her seferinde disk okumak
    // zayıf makinede boşa yüktür.
    if matches!(*state.status.read(), ConnectionStatus::Connected { .. }) {
        end_session(state).await;
    }
    if matches!(&outcome, Err(err) if is_awaiting_approval(err)) {
        tracing::debug!("öğretmen henüz yetkilendirmemiş, otomatik müracaat sürüyor");
    } else if let Err(err) = &outcome {
        tracing::debug!(hata = %format!("{err:#}"), "otomatik müracaat başarısız, yeniden deneniyor");
    } else {
        tracing::info!("otomatik müracaat bağlantısı kapandı, yeniden deneniyor");
    }
    wait_for_wake_or_scan(state, &cancel).await;
}

/// Bu ajanın uyguladığı USB kısıtlamasını ve internet engelini kaldırır;
/// kaldırdıysa öğrenciye bildirir.
async fn release_restrictions(state: &Arc<AppState>) {
    let (usb, internet) = tokio::task::spawn_blocking(|| {
        let usb = openclass_common::paths::data_dir(openclass_common::paths::App::Student)
            .map(|dir| crate::devblock::release_all(&dir))
            .unwrap_or(false);
        (usb, crate::netblock::release_on_disconnect())
    })
    .await
    .unwrap_or((false, false));
    let what = match (usb, internet) {
        (true, true) => "USB bellek kısıtlaması ve internet engeli kaldırıldı.",
        (true, false) => "USB bellek kısıtlaması kaldırıldı.",
        (false, true) => "İnternet engeli kaldırıldı.",
        (false, false) => return,
    };
    tracing::info!(usb, internet, "bağlantı kapandı, kısıtlamalar kaldırıldı");
    state.show_notice(format!("Öğretmen bağlantısı kapandı.\n{what}"));
}

fn to_fingerprint(bytes: &[u8]) -> Option<[u8; 32]> {
    <[u8; 32]>::try_from(bytes).ok()
}

fn stop_sharing(state: &Arc<AppState>) {
    let current = state.sharing.read().clone();
    if current.active {
        state.set_sharing(SharingState {
            active: false,
            ..SharingState::default()
        });
    }
}

/// Tek bir bağlantı denemesi. Bağlantı kopana kadar döner.
async fn connect_once(
    state: &Arc<AppState>,
    host: &str,
    port: u16,
    expected_fingerprint: Option<[u8; 32]>,
    pairing_code: Option<String>,
    cancel: CancellationToken,
) -> Result<()> {
    let provider = Arc::new(tokio_rustls::rustls::crypto::ring::default_provider());
    let verifier = match expected_fingerprint {
        Some(fp) => PinnedFingerprintVerifier::pinned(fp, Arc::clone(&provider)),
        // Öğrenme modu yalnızca eşleştirme akışında kullanılır; kimliği
        // doğrulayan asıl mekanizma eşleştirme kodudur.
        None => PinnedFingerprintVerifier::learning(Arc::clone(&provider)),
    };

    let tls_config = ClientConfig::builder_with_provider(provider)
        .with_safe_default_protocol_versions()
        .context("TLS sürümleri yapılandırılamadı")?
        .dangerous()
        .with_custom_certificate_verifier(Arc::clone(&verifier) as Arc<_>)
        .with_no_client_auth();

    let server_name = match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ServerName::IpAddress(ip.into()),
        Err(_) => ServerName::try_from(host.to_string())
            .map_err(|_| anyhow!("geçersiz sunucu adı: {host}"))?,
    };

    let tcp = tokio::time::timeout(HANDSHAKE_TIMEOUT, TcpStream::connect((host, port)))
        .await
        .map_err(|_| anyhow!("{host}:{port} adresine bağlanılamadı (zaman aşımı)"))?
        .with_context(|| format!("{host}:{port} adresine bağlanılamadı"))?;
    tcp.set_nodelay(true).ok();
    // Multicast gruba katılırken doğru arayüzü seçmek için öğretmenin
    // gerçek adresi gerekir; ad çözümlemesi sonrası bu adres kesindir.
    let teacher_ip = tcp.peer_addr().map(|a| a.ip()).unwrap_or_else(|_| {
        host.parse()
            .unwrap_or(std::net::IpAddr::V4(std::net::Ipv4Addr::UNSPECIFIED))
    });

    let tls = TlsConnector::from(Arc::new(tls_config))
        .connect(server_name, tcp)
        .await
        .context("TLS el sıkışması başarısız")?;

    let url = format!("wss://{host}:{port}{WS_PATH}");
    let request = url
        .into_client_request()
        .context("WebSocket isteği kurulamadı")?;
    let (ws, _) = tokio_tungstenite::client_async(request, tls)
        .await
        .context("WebSocket el sıkışması başarısız")?;

    let observed = verifier
        .observed()
        .ok_or_else(|| anyhow!("sunucu sertifikası okunamadı"))?;

    let (mut sink, mut source) = ws.split();

    // El sıkışma.
    let teacher_name = tokio::time::timeout(
        HANDSHAKE_TIMEOUT,
        handshake(
            state,
            &mut sink,
            &mut source,
            &observed,
            pairing_code,
            host,
            port,
        ),
    )
    .await
    .map_err(|_| anyhow!("kimlik doğrulama zaman aşımına uğradı"))??;

    state.set_status(ConnectionStatus::Connected { teacher_name });
    // Bu bilgisayar bir konsola bağlanabildi; kurulum tamam sayılır ve
    // yapılandırma penceresi sonraki açılışlarda kendiliğinden açılmaz.
    if !state.config.read().ever_connected {
        state.config.write().ever_connected = true;
        if let Err(err) = state.save_config() {
            tracing::warn!(error = %format!("{err:#}"), "yapılandırma kaydedilemedi");
        }
    }

    // Yazma görevi.
    let (tx, mut rx) = mpsc::channel::<ClientMessage>(SEND_QUEUE);
    let writer = tokio::spawn(async move {
        while let Some(msg) = rx.recv().await {
            let bytes = match openclass_protocol::encode(&msg, MAX_CONTROL_FRAME) {
                Ok(b) => b,
                Err(err) => {
                    tracing::error!(%err, "giden mesaj kodlanamadı");
                    continue;
                }
            };
            if sink.send(Message::Binary(bytes.into())).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });

    // Arayüz komutlarının (yardım talebi gibi) bu bağlantıyı kullanabilmesi için.
    *state.outbox.write() = Some(tx.clone());

    // Önceki çalışmalardan kalan çökme kayıtları öğretmen konsoluna iletilir;
    // konsol bunları saklar ve öğretmene sorar. Kayıtlar, konsol aldığını
    // bildirince silinir (bkz. `CrashReportsAck`).
    let pending = tokio::task::spawn_blocking(|| {
        openclass_common::crash::pending(openclass_common::paths::App::Student)
    })
    .await
    .unwrap_or_default();
    if !pending.is_empty() {
        let reports = pending
            .into_iter()
            .map(|(_, r)| openclass_protocol::CrashRecord {
                version: r.version,
                os: r.os,
                message: r.message,
                location: r.location,
                at: r.at,
            })
            .collect();
        let _ = tx.send(ClientMessage::CrashReports { reports }).await;
    }

    let result = session_loop(state, &mut source, &tx, teacher_ip, cancel).await;

    *state.outbox.write() = None;
    drop(tx);
    writer.abort();
    result
}

type WsSink = futures_util::stream::SplitSink<
    tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>,
    Message,
>;
type WsSource = futures_util::stream::SplitStream<
    tokio_tungstenite::WebSocketStream<tokio_rustls::client::TlsStream<TcpStream>>,
>;

/// Eşleştirilmemiş, kod girilmemiş ve öğretmen bu cihazı kaydetmemişken
/// bağlantı bu hata tipiyle sessizce kapatılır.
///
/// "Otomatik bekliyorum" durumunu taşır: otomatik müracaat döngüsü bunu
/// kullanıcıya hata olarak göstermez, sabit aralıkla yeniden dener. Öğretmen
/// 'Yetkilendir' deyince sonraki bağlantı `Authorized` gelir.
#[derive(Debug)]
struct AwaitingApproval;

impl std::fmt::Display for AwaitingApproval {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "Öğretmen henüz bu cihazı yetkilendirmemiş; otomatik beklemeye devam ediliyor."
        )
    }
}

impl std::error::Error for AwaitingApproval {}

/// Sonucun sessizce beklemeyi gerektiren bir müracaat kesintisi olup olmadığı.
fn is_awaiting_approval(err: &anyhow::Error) -> bool {
    err.downcast_ref::<AwaitingApproval>().is_some()
}

/// Hello → (eşleştirme | challenge) → yetkilendirildi.
/// Başarılıysa öğretmenin adını döner.
#[allow(clippy::too_many_arguments)]
async fn handshake(
    state: &Arc<AppState>,
    sink: &mut WsSink,
    source: &mut WsSource,
    cert_fingerprint: &[u8; 32],
    pairing_code: Option<String>,
    host: &str,
    port: u16,
) -> Result<String> {
    // Kilit `await` üzerinden taşınmasın diye oda adı baştan kopyalanır.
    let room = state.config.read().room.clone();

    send(
        sink,
        &ClientMessage::Hello {
            protocol: PROTOCOL_VERSION,
            device_id: state.identity.device_id,
            hostname: state.hostname.clone(),
            app_version: openclass_common::APP_VERSION.to_string(),
            public_key: state.identity.public_key().to_vec(),
            room,
        },
    )
    .await?;

    let ServerMessage::HelloAck {
        protocol,
        teacher_id,
        teacher_name,
        status,
    } = recv(source).await?
    else {
        bail!("HelloAck bekleniyordu");
    };

    if protocol != PROTOCOL_VERSION {
        bail!(
            "Protokol sürümü uyuşmuyor: öğretmen konsolu v{protocol}, bu uygulama v{PROTOCOL_VERSION}. \
             Her iki uygulamayı da aynı sürüme güncelleyin."
        );
    }

    match status {
        DeviceStatus::Rejected => {
            // Konsol ardından nedenini ve "eşleştirmeni bırak" işaretini
            // gönderir. Bu mesaj okunmazsa kayıtlı eşleştirme silinmez ve
            // ajan geçersiz kimliğiyle sonsuza kadar yeniden dener.
            expect_auth_ok(state, source).await?;
            bail!("Bu cihazın yetkisi öğretmen tarafından kaldırılmış.")
        }

        DeviceStatus::Authorized => {
            if pairing_code.is_some() {
                tracing::info!("cihaz zaten yetkili, eşleştirme adımı atlanıyor");
            }
            let ServerMessage::AuthChallenge { challenge } = recv(source).await? else {
                bail!("AuthChallenge bekleniyordu");
            };
            let challenge: [u8; 32] = challenge
                .as_slice()
                .try_into()
                .map_err(|_| anyhow!("challenge 32 bayt değil"))?;

            let signature = state
                .identity
                .keys
                .sign_challenge(cert_fingerprint, &challenge);
            send(
                sink,
                &ClientMessage::AuthResponse {
                    signature: signature.to_vec(),
                },
            )
            .await?;

            expect_auth_ok(state, source).await?;
            Ok(teacher_name)
        }

        DeviceStatus::PendingPairing => {
            let Some(code) = pairing_code else {
                // Kod girilmemiş: öğretmen bu cihazı henüz kaydetmemiş olabilir
                // ('Yetkilendir' bekleniyor). PairRequest gönderilemez (kod yok);
                // bağlantıyı sessizce kapatır, döngü otomatik müracaata
                // (bekle + yeniden dene) devam eder. Öğretmen yetkilendirdiğinde
                // sonraki bağlantı `Authorized` gelir; elle kod gerekmez.
                return Err(anyhow!(AwaitingApproval));
            };

            let public_key = state.identity.public_key();
            let proof = pairing_proof(
                &code,
                cert_fingerprint,
                &state.identity.device_id,
                &public_key,
            );
            send(
                sink,
                &ClientMessage::PairRequest {
                    public_key: public_key.to_vec(),
                    proof: proof.to_vec(),
                },
            )
            .await?;

            let ServerMessage::PairResult { accepted, reason } = recv(source).await? else {
                bail!("PairResult bekleniyordu");
            };
            if !accepted {
                bail!(
                    "{}",
                    reason.unwrap_or_else(|| "Eşleştirme reddedildi.".into())
                );
            }

            expect_auth_ok(state, source).await?;

            // Eşleştirme başarılı: öğretmeni ve parmak izini kalıcı olarak sabitle.
            {
                let mut cfg = state.config.write();
                cfg.paired_teacher = Some(PairedTeacher {
                    teacher_id,
                    teacher_name: teacher_name.clone(),
                    host: host.to_string(),
                    port,
                    cert_fingerprint: cert_fingerprint.to_vec(),
                });
            }
            state
                .save_config()
                .context("eşleştirme bilgisi kaydedilemedi")?;
            state.emit("paired", ());
            tracing::info!(%teacher_id, %teacher_name, "öğretmenle eşleşildi");

            Ok(teacher_name)
        }
    }
}

async fn expect_auth_ok(state: &Arc<AppState>, source: &mut WsSource) -> Result<()> {
    let ServerMessage::AuthResult {
        ok,
        reason,
        reset_pairing,
    } = recv(source).await?
    else {
        bail!("AuthResult bekleniyordu");
    };
    if !ok {
        if reset_pairing {
            forget_pairing(state);
        }
        bail!(
            "{}",
            reason.unwrap_or_else(|| "Kimlik doğrulama reddedildi.".into())
        );
    }
    Ok(())
}

/// Yetkilendirilmiş oturumun ana döngüsü.
async fn session_loop(
    state: &Arc<AppState>,
    source: &mut WsSource,
    tx: &mpsc::Sender<ClientMessage>,
    // Öğretmenin adresi; multicast arayüzünü seçmek için.
    teacher_ip: std::net::IpAddr,
    cancel: CancellationToken,
) -> Result<()> {
    // Okuma döngüsünden çıkış birden çok yoldan olur (iptal, okuma hatası,
    // kapanan bağlantı). Muhafız `Drop` ile durdurduğu için hiçbir yol
    // multicast alıcısını arkada çalışır hâlde bırakmaz.
    let mut ctx = SessionCtx {
        stream: None,
        wanted: None,
        last_capture_error: None,
        start_now: false,
        transfer: None,
        multicast: MulticastGuard(None),
        teacher_ip,
    };
    // Yayın yokken tetiklenmemesi için uzun aralıkla başlar.
    let mut frame_timer = tokio::time::interval(Duration::from_secs(3600));
    frame_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    let mut retry_timer = tokio::time::interval(CAPTURE_RETRY_INTERVAL);
    retry_timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    // Öğretmenden en son ne zaman mesaj geldi? Konsol 15 saniyede bir yoklar;
    // bu süre aşılırsa bağlantı ölüdür. Okuma zaman aşımı tek başına yetmez:
    // döngü her kare zamanlayıcısında yeniden kurulduğu için yayın sürerken
    // hiç dolmuyor, konsol donduğunda ya da uyuduğunda ajan ölü bağlantıda
    // "bağlı" kalıyor ve yeniden bağlanmayı denemiyordu.
    let mut last_rx = Instant::now();
    let mut idle_check = tokio::time::interval(Duration::from_secs(5));
    idle_check.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);

    // Süren yakalama başlatma denemesi. Yakalamanın kurulması saniyeler
    // sürebilir (arka ucun ilk kareyi beklemesi, yeniden denemeler); ayrı bir
    // iş parçacığında yürür ki bu sırada öğretmenin komutları beklemesin.
    let mut starting: Option<tokio::task::JoinHandle<Result<ScreenStream>>> = None;

    loop {
        if std::mem::take(&mut ctx.start_now) && starting.is_none() && ctx.stream.is_none() {
            if let Some((stream_id, quality)) = ctx.wanted {
                let hostname = state.hostname.clone();
                starting = Some(tokio::task::spawn_blocking(move || {
                    ScreenStream::start(stream_id, quality, &hostname)
                }));
            }
        }

        tokio::select! {
            _ = cancel.cancelled() => {
                if let Some(s) = ctx.stream.take() { s.stop(state); }
                return Ok(());
            }

            _ = idle_check.tick() => {
                if last_rx.elapsed() >= IDLE_TIMEOUT {
                    bail!("Öğretmen konsolundan {}s boyunca yanıt gelmedi.", IDLE_TIMEOUT.as_secs());
                }
            }

            // Öğretmen yayın istiyor ama yakalama çalışmıyor: yeniden dene.
            _ = retry_timer.tick(),
                if ctx.stream.is_none() && ctx.wanted.is_some() && starting.is_none() =>
            {
                ctx.start_now = true;
            }

            started = async { starting.as_mut().expect("koşul denetlendi").await },
                if starting.is_some() =>
            {
                starting = None;
                let started = started
                    .unwrap_or_else(|err| Err(anyhow!("yakalama görevi başarısız: {err}")));
                finish_stream_start(state, tx, &mut ctx, &mut frame_timer, started).await;
                retry_timer.reset();
            }

            _ = frame_timer.tick(), if ctx.stream.is_some() => {
                let Some(s) = ctx.stream.as_mut() else { continue };
                match s.capture_and_send(state, tx).await {
                    Ok(()) => {}
                    Err(err) => {
                        let text = format!("{err:#}");
                        tracing::warn!(hata = %text, "ekran karesi gönderilemedi");
                        let _ = tx.try_send(ClientMessage::ScreenError {
                            stream_id: s.stream_id,
                            reason: text.clone(),
                        });
                        if let Some(s) = ctx.stream.take() { s.stop(state); }
                        state.set_sharing(SharingState {
                            active: false,
                            error: Some(text.clone()),
                            ..SharingState::default()
                        });
                        // Yayın isteği sürüyor; yakalama aralıklarla yeniden denenir.
                        ctx.last_capture_error = Some(text);
                        retry_timer.reset();
                    }
                }
            }

            incoming = tokio::time::timeout(IDLE_TIMEOUT, source.next()) => {
                let frame = match incoming {
                    Err(_) => bail!("Öğretmen konsolundan {}s boyunca yanıt gelmedi.", IDLE_TIMEOUT.as_secs()),
                    Ok(None) => return Ok(()),
                    Ok(Some(Err(err))) => return Err(err).context("WebSocket okuma hatası"),
                    Ok(Some(Ok(f))) => f,
                };
                last_rx = Instant::now();

                let Message::Binary(bytes) = frame else {
                    if matches!(frame, Message::Close(_)) { return Ok(()); }
                    continue;
                };
                // Çözülemeyen mesaj atlanır, bağlantı korunur: daha yeni bir
                // konsol bu ajanın tanımadığı bir komut gönderebilir. Oturumu
                // koparmak yeniden bağlanma döngüsüne ve açık kilit/yayın
                // gibi durumların düşmesine yol açardı.
                let msg: ServerMessage =
                    match openclass_protocol::decode(&bytes, MAX_CONTROL_FRAME) {
                        Ok(msg) => msg,
                        Err(err) => {
                            tracing::warn!(%err, "tanınmayan mesaj atlandı");
                            continue;
                        }
                    };

                handle_server_message(state, msg, tx, &mut ctx, &mut frame_timer).await?;
            }
        }
    }
}

async fn handle_server_message(
    state: &Arc<AppState>,
    msg: ServerMessage,
    tx: &mpsc::Sender<ClientMessage>,
    ctx: &mut SessionCtx,
    frame_timer: &mut tokio::time::Interval,
) -> Result<()> {
    match msg {
        // Yayın zaten sürüyorsa yakalama yeniden kurulmaz, yalnızca kalite
        // güncellenir. Konsol "Ekranları Göster"e her basıldığında bu mesajı
        // gönderir; ikinci bir yakalama başlatmak DXGI yolunda "Parametre
        // hatalı" hatasına, WGC yolunda saniyelerce beklemeye yol açar.
        ServerMessage::StartScreenStream { stream_id, quality } if ctx.stream.is_some() => {
            ctx.wanted = Some((stream_id, quality));
            if let Some(s) = ctx.stream.as_mut() {
                s.stream_id = stream_id;
                s.quality = quality;
                s.encoder.invalidate();
                *frame_timer = fps_timer(quality.fps);
                let mut sharing = state.sharing.read().clone();
                sharing.fps = Some(quality.fps);
                state.set_sharing(sharing);
            }
        }

        ServerMessage::StartScreenStream { stream_id, quality } => {
            ctx.wanted = Some((stream_id, quality));
            ctx.last_capture_error = None;
            ctx.start_now = true;
        }

        ServerMessage::UpdateStreamQuality { quality, .. } => {
            if let Some(wanted) = ctx.wanted.as_mut() {
                wanted.1 = quality;
            }
            if let Some(s) = ctx.stream.as_mut() {
                tracing::debug!(fps = quality.fps, "yayın kalitesi değişti");
                s.quality = quality;
                // Kalite/çözünürlük değişince önceki karo özetleri
                // karşılaştırılabilir değildir; sonraki paket anahtar kare olur.
                s.encoder.invalidate();
                *frame_timer = fps_timer(quality.fps);
                let mut sharing = state.sharing.read().clone();
                sharing.fps = Some(quality.fps);
                state.set_sharing(sharing);
            }
        }

        ServerMessage::FileOffer {
            transfer_id,
            name,
            size,
            sha256,
            destination,
            subpath,
        } => {
            // Yürüyen bir aktarım varsa yenisini kabul etmeyiz: öğretmen
            // dosyaları sırayla gönderir.
            if ctx.transfer.is_some() {
                let _ = tx
                    .send(ClientMessage::FileRejected {
                        transfer_id,
                        reason: "Başka bir dosya aktarımı sürüyor.".into(),
                    })
                    .await;
                return Ok(());
            }

            match crate::transfer::Incoming::open(
                transfer_id,
                &name,
                size,
                sha256,
                destination,
                subpath.as_deref(),
            ) {
                Ok(incoming) => {
                    tracing::info!(%transfer_id, dosya = %incoming.name, size, "dosya alınıyor");
                    // Öğrenciye her zaman haber verilir; sessiz bırakma yok.
                    let yer = match subpath.as_deref() {
                        Some(alt) => format!("{}\\{}", destination.label(), alt),
                        None => destination.label().to_string(),
                    };
                    state.show_notice(format!(
                        "Öğretmeniniz size bir dosya gönderiyor: {} ({:.1} MB) — {yer}",
                        incoming.name,
                        size as f64 / 1_048_576.0,
                    ));
                    ctx.transfer = Some(incoming);
                    let _ = tx.send(ClientMessage::FileAccepted { transfer_id }).await;
                }
                Err(err) => {
                    tracing::warn!(%transfer_id, %err, "dosya teklifi reddedildi");
                    let _ = tx
                        .send(ClientMessage::FileRejected {
                            transfer_id,
                            reason: err.to_string(),
                        })
                        .await;
                }
            }
        }

        ServerMessage::FileChunk {
            transfer_id,
            seq,
            data,
        } => {
            let Some(incoming) = ctx.transfer.as_mut() else {
                return Ok(());
            };
            if incoming.transfer_id != transfer_id {
                return Ok(());
            }
            if let Err(err) = incoming.write_chunk(seq, &data) {
                tracing::error!(%transfer_id, %err, "dosya parçası yazılamadı");
                let detail = err.to_string();
                if let Some(aborted) = ctx.transfer.take() {
                    aborted.abort();
                }
                let _ = tx
                    .send(ClientMessage::FileDone {
                        transfer_id,
                        ok: false,
                        detail,
                    })
                    .await;
            }
        }

        ServerMessage::FileEnd { transfer_id } => {
            let Some(incoming) = ctx.transfer.take() else {
                return Ok(());
            };
            if incoming.transfer_id != transfer_id {
                incoming.abort();
                return Ok(());
            }

            let name = incoming.name.clone();
            match incoming.finish() {
                Ok(path) => {
                    tracing::info!(%transfer_id, yol = %path.display(), "dosya kaydedildi");
                    state.show_notice(format!(
                        "Dosya kaydedildi: {name}\n\nKonum: {}",
                        path.display()
                    ));
                    let _ = tx
                        .send(ClientMessage::FileDone {
                            transfer_id,
                            ok: true,
                            detail: path.display().to_string(),
                        })
                        .await;
                }
                Err(err) => {
                    tracing::error!(%transfer_id, %err, "dosya doğrulanamadı");
                    state.show_notice(format!("Dosya alınamadı: {name}\n\n{err}"));
                    let _ = tx
                        .send(ClientMessage::FileDone {
                            transfer_id,
                            ok: false,
                            detail: err.to_string(),
                        })
                        .await;
                }
            }
        }

        ServerMessage::FileCancel {
            transfer_id,
            reason,
        } => {
            if let Some(incoming) = ctx.transfer.take() {
                if incoming.transfer_id == transfer_id {
                    tracing::info!(%transfer_id, %reason, "dosya aktarımı iptal edildi");
                    incoming.abort();
                } else {
                    ctx.transfer = Some(incoming);
                }
            }
        }

        ServerMessage::BrowseStart { teacher_name } => {
            tracing::info!(%teacher_name, "uzak dosya gezgini açıldı");
            state.start_browsing(teacher_name);
        }

        ServerMessage::BrowseEnd => {
            tracing::info!("uzak dosya gezgini kapandı");
            state.stop_browsing();
        }

        ServerMessage::BrowseList { request_id, path } => {
            // Gezgin açık değilse hiçbir şey listelenmez.
            if state.browsing.read().is_none() {
                let _ = tx
                    .send(ClientMessage::BrowseFailed {
                        request_id,
                        reason: "Dosya gezgini açık değil.".into(),
                    })
                    .await;
                return Ok(());
            }

            // Boş yol: izin verilen köklerin listesi.
            if path.trim().is_empty() {
                let _ = tx
                    .send(ClientMessage::BrowseListing {
                        request_id,
                        path: String::new(),
                        roots: crate::browse::root_views(),
                        entries: Vec::new(),
                    })
                    .await;
                return Ok(());
            }

            let result = crate::browse::resolve(&path).and_then(|real| {
                let entries = crate::browse::list(&real)?;
                Ok((real, entries))
            });

            match result {
                Ok((real, entries)) => {
                    tracing::info!(yol = %real.display(), adet = entries.len(), "klasör listelendi");
                    let _ = tx
                        .send(ClientMessage::BrowseListing {
                            request_id,
                            path: real.to_string_lossy().into_owned(),
                            roots: Vec::new(),
                            entries,
                        })
                        .await;
                }
                Err(err) => {
                    tracing::warn!(%path, %err, "klasör listelenemedi");
                    let _ = tx
                        .send(ClientMessage::BrowseFailed {
                            request_id,
                            reason: err.to_string(),
                        })
                        .await;
                }
            }
        }

        ServerMessage::BrowseFetch { request_id, path } => {
            if state.browsing.read().is_none() {
                let _ = tx
                    .send(ClientMessage::BrowseFailed {
                        request_id,
                        reason: "Dosya gezgini açık değil.".into(),
                    })
                    .await;
                return Ok(());
            }

            let prepared = crate::browse::resolve(&path)
                .and_then(|real| crate::browse::check_fetch(&real).map(|size| (real, size)));

            let (real, size) = match prepared {
                Ok(pair) => pair,
                Err(err) => {
                    tracing::warn!(%path, %err, "dosya indirilemedi");
                    let _ = tx
                        .send(ClientMessage::BrowseFailed {
                            request_id,
                            reason: err.to_string(),
                        })
                        .await;
                    return Ok(());
                }
            };

            let name = real
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| "dosya".to_string());

            // Her indirme öğrenciye ayrıca bildirilir: dosyasının kopyalandığını
            // bilmeden kalmamalı.
            tracing::info!(yol = %real.display(), size, "dosya öğretmene gönderiliyor");
            state.show_notice(format!(
                "Öğretmeniniz bilgisayarınızdan bir dosya aldı:\n{name}"
            ));

            // Okuma bloke eder; gönderim ayrı bir iş parçacığında yürür ki
            // kontrol kanalı tıkanmasın.
            let sender = tx.clone();
            tokio::task::spawn_blocking(move || {
                if let Err(err) = stream_file(&sender, request_id, &real, size) {
                    tracing::error!(%err, "dosya gönderilemedi");
                    let _ = sender.blocking_send(ClientMessage::BrowseFailed {
                        request_id,
                        reason: err.to_string(),
                    });
                }
            });
        }

        ServerMessage::LockStudent { message } => {
            tracing::info!("ekran kilitlendi");
            state.lock_screen(message);
        }

        ServerMessage::UnlockStudent => {
            tracing::info!("ekran kilidi kaldırıldı");
            state.unlock_screen();
        }

        ServerMessage::InternetBlock { block } => {
            // `netsh` ve `hosts` yazımı saniyeler sürebilir; ağ çalıştırıcısını
            // bloklamamak için ayrı iş parçacığında yapılır.
            let applied =
                tokio::task::spawn_blocking(move || crate::netblock::set_internet_blocked(block))
                    .await
                    .unwrap_or_else(|err| Err(format!("engelleme görevi başarısız: {err}")));
            match applied {
                Ok(blocked) => {
                    tracing::info!(blocked, "internet engelleme uygulandı");
                    // Engel sessiz uygulanmaz: değişiklik öğrenciye bildirilir.
                    state.show_notice(
                        if blocked {
                            INTERNET_BLOCKED_NOTICE
                        } else {
                            "Öğretmeniniz internet bağlantısını yeniden açtı."
                        }
                        .to_string(),
                    );
                    if blocked {
                        // Öğrenci bir tarayıcı açtığında sayfa alanı "internet
                        // kesildi" sayfasıyla kaplanır (bkz.
                        // `netblock::watch_browsers`).
                        let st = Arc::clone(state);
                        crate::netblock::watch_browsers(move |cover| st.cover_browser(cover));
                    }
                    let _ = tx
                        .send(ClientMessage::InternetBlockAck {
                            blocked,
                            detail: None,
                        })
                        .await;
                }
                Err(detail) => {
                    tracing::warn!(istek = block, hata = %detail, "internet engelleme uygulanamadı");
                    // Hata durumunda gerçek anlık engel durumunu bildir: kısmen
                    // uygulanmışsa (ör. izin kuralı hazır, profil denemedi) doğru
                    // durum söylensin.
                    let current = crate::netblock::is_internet_blocked().unwrap_or(false);
                    let _ = tx
                        .send(ClientMessage::InternetBlockAck {
                            blocked: current,
                            detail: Some(detail),
                        })
                        .await;
                }
            }
        }

        ServerMessage::CollectRequest {
            pattern,
            destination,
            delete_source,
        } => {
            match crate::collect::find(destination, &pattern) {
                Ok(files) if files.is_empty() => {
                    tracing::info!(desen = %pattern, ?destination, "toplama isteği eşleşme bulamadı");
                    let _ = tx
                        .send(ClientMessage::CollectDone {
                            matched: 0,
                            sent: 0,
                            errors: Vec::new(),
                        })
                        .await;
                    state.show_notice(format!(
                        "Öğretmeniniz dosya toplamak istedi ama \"{}\" deseni {} klasöründe hiçbir dosyayla eşleşmedi.",
                        pattern,
                        destination.label()
                    ));
                }
                Ok(files) => {
                    let adet = files.len();
                    tracing::info!(
                        desen = %pattern,
                        adet,
                        ?destination,
                        sil = delete_source,
                        "dosya toplama başladı"
                    );
                    // Öğrenciye toplama her zaman görünür; arkadan dosya çekilmez.
                    state.show_notice(format!(
                        "Öğretmeniniz {} klasörünüzden {} dosya topluyor (\"{}\"). Hazırlanıyor…",
                        destination.label(),
                        adet,
                        pattern
                    ));
                    let sender = tx.clone();
                    let st = Arc::clone(state);
                    // Okuma ve gönderim bloklar; kontrol kanalı tıkanmaması için
                    // ayrı bir iş parçacığında yürür.
                    tokio::task::spawn_blocking(move || {
                        let mut tamam = 0usize;
                        let mut hatalar: Vec<String> = Vec::new();
                        for path in &files {
                            let boyut = match std::fs::metadata(path).map(|m| m.len()) {
                                Ok(b) => b,
                                Err(err) => {
                                    hatalar.push(format!("{}: {}", path.display(), err));
                                    continue;
                                }
                            };
                            // Her dosya ayrı bir BrowseFile* akışıyla gider; istemci
                            // ad, boyut ve özet sayesinde her akışı tek başına çözer.
                            let request_id = uuid::Uuid::new_v4();
                            match stream_file(&sender, request_id, path, boyut) {
                                Ok(()) => {
                                    tamam += 1;
                                    // Kaynak silme yalnızca aktarım doğrulandıktan
                                    // sonra; yarım kalmış aktarımda dosya kalır.
                                    if delete_source {
                                        crate::collect::delete_source(path);
                                    }
                                }
                                Err(err) => hatalar.push(format!("{}: {}", path.display(), err)),
                            }
                        }

                        let mut mesaj = format!(
                            "Dosya toplama tamamlandı: {} dosya gönderildi{}.",
                            tamam,
                            if delete_source {
                                " ve kaynak dosyalar silindi"
                            } else {
                                ""
                            }
                        );
                        if !hatalar.is_empty() {
                            mesaj.push_str(&format!("\n\nGönderilemeyen {} dosya:", hatalar.len()));
                            for (i, h) in hatalar.iter().take(3).enumerate() {
                                mesaj.push_str(&format!("\n  {} - {}", i + 1, h));
                            }
                            if hatalar.len() > 3 {
                                mesaj.push_str(&format!("\n  … ve {} daha", hatalar.len() - 3));
                            }
                        }
                        st.show_notice(mesaj);
                        let _ = sender.blocking_send(ClientMessage::CollectDone {
                            matched: adet as u32,
                            sent: tamam as u32,
                            errors: hatalar,
                        });
                    });
                }
                Err(err) => {
                    tracing::warn!(
                        desen = %pattern,
                        hata = %format!("{err:#}"),
                        "toplama isteği reddedildi"
                    );
                    state.show_notice(format!(
                        "Dosya toplama isteği reddedildi: \"{}\"\n{}",
                        pattern, err
                    ));
                    let _ = tx
                        .send(ClientMessage::CollectDone {
                            matched: 0,
                            sent: 0,
                            errors: vec![err.to_string()],
                        })
                        .await;
                }
            }
        }

        ServerMessage::ShutdownDevice => {
            tracing::warn!("öğretmen bilgisayarı kapatmak istedi");
            // Kapatmadan önce kısa, görünür bir bildirim: öğrenci işlerini
            // kaydedebilsin. Daha sonra Windows kapatılır (diğer platformlarda
            // işlem yapılmaz — mesaj sessizce kabul edilir).
            state.show_notice(
                "Öğretmeniniz bilgisayarınızı kapatıyor.\nAçık tüm işlerinizi kaydedin."
                    .to_string(),
            );
            #[cfg(windows)]
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(3));
                power_off_windows(false);
            });
        }

        ServerMessage::RestartDevice => {
            tracing::warn!("öğretmen bilgisayarı yeniden başlatmak istedi");
            // Kapatmayla aynı: önce görünür bildirim, sonra işlem. Diğer
            // platformlarda yalnızca bildirim gösterilir.
            state.show_notice(
                "Öğretmeniniz bilgisayarınızı yeniden başlatıyor.\nAçık tüm işlerinizi kaydedin."
                    .to_string(),
            );
            #[cfg(windows)]
            std::thread::spawn(|| {
                std::thread::sleep(std::time::Duration::from_secs(3));
                power_off_windows(true);
            });
        }

        ServerMessage::UsbBlock { block } => {
            let outcome = tokio::task::spawn_blocking(move || {
                let dir = openclass_common::paths::data_dir(openclass_common::paths::App::Student)
                    .map_err(|err| format!("{err:#}"))?;
                Ok::<_, String>(crate::devblock::set_usb_blocked(&dir, block))
            })
            .await;
            let (blocked, detail) = match outcome {
                Ok(Ok(result)) => result,
                Ok(Err(err)) => (false, Some(err)),
                Err(err) => (false, Some(err.to_string())),
            };
            tracing::info!(blocked, hata = ?detail, "USB kısıtlaması uygulandı");

            // Kısıtlama sessiz uygulanmaz: gerçekleşen değişiklik öğrenciye
            // bildirilir.
            if blocked == block {
                state.show_notice(
                    if block {
                        "Öğretmeniniz USB bellek kullanımını kapattı."
                    } else {
                        "Öğretmeniniz USB bellek kullanımını açtı."
                    }
                    .to_string(),
                );
            }

            let _ = tx
                .send(ClientMessage::UsbBlockAck { blocked, detail })
                .await;
        }

        ServerMessage::StartKeyMonitor => {
            if !cfg!(windows) {
                tracing::warn!("klavye izleme bu platformda desteklenmiyor");
                return Ok(());
            }
            // Zaten etkinse tekrar kurma: bir izleme zaten çalışıyor.
            if crate::keymon::is_active() {
                return Ok(());
            }
            let handler: crate::keymon::Handler = {
                let tx = tx.clone();
                Arc::new(move |ev: crate::keymon::KeyEvent| {
                    // hook iş parçacığından çağrılır; `try_send` bloklamaz.
                    let _ = tx.try_send(ClientMessage::KeyEvent {
                        code: ev.code,
                        pressed: ev.pressed,
                        ts: ev.ts,
                    });
                })
            };
            match crate::keymon::start(handler) {
                Ok(()) => tracing::info!("klavye izleme başladı"),
                Err(err) => tracing::warn!(hata = %err.0, "klavye izleme başlatılamadı"),
            }
        }

        ServerMessage::StopKeyMonitor => {
            if crate::keymon::is_active() {
                crate::keymon::stop();
                tracing::info!("klavye izleme durduruldu");
            }
        }

        ServerMessage::TeacherScreenStart {
            broadcast_id,
            teacher_name,
            fullscreen,
            multicast,
        } => {
            tracing::info!(%broadcast_id, %teacher_name, "öğretmen ekranı yayını başladı");
            *state.broadcast.write() = Some(crate::state::ActiveBroadcast {
                broadcast_id,
                teacher_name,
                started_at: unix_now(),
            });
            state.show_broadcast_window(fullscreen);
            state.emit("broadcast-changed", state.broadcast.read().clone());

            // Multicast açıksa gruba katıl. Kurulamazsa öğretmenden TLS
            // yedeği istenir: multicast'in çalışmaması dersi durdurmaz.
            if let Some(info) = multicast {
                let token = CancellationToken::new();
                ctx.multicast.0 = Some(token.clone());
                if let Err(err) = crate::net::multicast::spawn(
                    Arc::clone(state),
                    &info,
                    broadcast_id,
                    ctx.teacher_ip,
                    tx.clone(),
                    token,
                ) {
                    tracing::warn!(
                        error = %format!("{err:#}"),
                        "multicast alıcısı başlatılamadı, TLS yedeği isteniyor"
                    );
                    ctx.multicast.0 = None;
                    let _ = tx
                        .send(ClientMessage::MulticastUnavailable { broadcast_id })
                        .await;
                }
            }
        }

        ServerMessage::TeacherScreenUpdate {
            seq,
            width,
            height,
            keyframe,
            rects,
            ..
        } => {
            let bytes: usize = rects.iter().map(|r| r.data.len()).sum();
            let needs_keyframe = {
                let mut buffer = state.teacher_screen.write();
                buffer.push(
                    openclass_screen::StoredUpdate {
                        seq,
                        keyframe,
                        rects,
                        bytes,
                    },
                    width,
                    height,
                );
                buffer.needs_keyframe()
            };

            if needs_keyframe {
                // Eksik parça kaldı; öğretmenden tam kare iste.
                state.teacher_screen.write().clear_keyframe_request();
                let _ = tx.try_send(ClientMessage::RequestTeacherKeyframe);
            }

            state.emit("broadcast-frame", seq);
        }

        ServerMessage::RemoteControlStart { teacher_name } => {
            if !crate::input::is_supported() {
                tracing::warn!("uzaktan kontrol bu platformda desteklenmiyor");
                return Ok(());
            }
            tracing::info!(%teacher_name, "uzaktan kontrol devralındı");
            state.start_remote_control(teacher_name);
        }

        ServerMessage::RemoteControlStop => {
            tracing::info!("uzaktan kontrol bırakıldı");
            state.stop_remote_control();
        }

        ServerMessage::RemoteInput { events } => {
            // Kontrol açık değilse girdi uygulanmaz. Bu ikinci savunma
            // hattıdır; öğretmen tarafı da kontrol almadan göndermez.
            if state.remote_control.read().is_none() {
                // Uyarı seviyesinde: kontrolün çalışmamasının en olası
                // sebeplerinden biri bu ve sessiz kalırsa fark edilmez.
                tracing::warn!(
                    olay = events.len(),
                    "kontrol açık değilken girdi geldi, yok sayıldı"
                );
                return Ok(());
            }
            crate::input::apply(&events);
        }

        ServerMessage::TeacherScreenStop => {
            // Multicast alıcısı yayınla birlikte kapanır; oturum anahtarı
            // da onunla düşer.
            if let Some(token) = ctx.multicast.0.take() {
                token.cancel();
            }
            tracing::info!("öğretmen ekranı yayını bitti");
            state.end_broadcast();
        }

        ServerMessage::RequestKeyframe { .. } => {
            if let Some(s) = ctx.stream.as_mut() {
                tracing::debug!("öğretmen anahtar kare istedi");
                s.encoder.invalidate();
            }
        }

        ServerMessage::StopScreenStream { .. } => {
            ctx.wanted = None;
            ctx.last_capture_error = None;
            if let Some(s) = ctx.stream.take() {
                tracing::info!("ekran yayını durduruldu");
                s.stop(state);
            }
            *frame_timer = idle_timer();
        }

        ServerMessage::Notice {
            message_id,
            title,
            body,
        } => {
            tracing::info!(%message_id, "öğretmenden mesaj geldi");
            state.push_notice(ReceivedNotice {
                message_id,
                title,
                body,
                received_at: unix_now(),
            });
            let _ = tx.send(ClientMessage::MessageAck { message_id }).await;
        }

        ServerMessage::HelpAcknowledged => {
            *state.help_requested.write() = false;
            state.emit("help-acknowledged", ());
        }

        ServerMessage::CrashReportsAck => {
            // Konsol kayıtları sakladı; buradaki kopyalar silinir.
            tokio::task::spawn_blocking(|| {
                for (path, _) in
                    openclass_common::crash::pending(openclass_common::paths::App::Student)
                {
                    let _ = std::fs::remove_file(path);
                }
            });
        }

        ServerMessage::Ping { token } => {
            let _ = tx.send(ClientMessage::Pong { token }).await;
        }

        ServerMessage::AuthResult {
            ok: false,
            reason,
            reset_pairing,
        } => {
            if reset_pairing {
                forget_pairing(state);
            }
            bail!("{}", reason.unwrap_or_else(|| "Yetki kaldırıldı.".into()));
        }

        // El sıkışmaya ait mesajlar oturum ortasında beklenmez.
        ServerMessage::HelloAck { .. }
        | ServerMessage::PairResult { .. }
        | ServerMessage::AuthChallenge { .. }
        | ServerMessage::AuthResult { ok: true, .. } => {
            tracing::warn!("el sıkışma mesajı oturum ortasında geldi, yok sayıldı");
        }
    }
    Ok(())
}

/// Biten bir yakalama başlatma denemesinin sonucunu uygular.
///
/// Başarısızsa yayın isteği yerinde kalır ve oturum döngüsü
/// [`CAPTURE_RETRY_INTERVAL`] aralığıyla yeniden dener. Hata öğretmene
/// yalnızca değiştiğinde bildirilir.
async fn finish_stream_start(
    state: &Arc<AppState>,
    tx: &mpsc::Sender<ClientMessage>,
    ctx: &mut SessionCtx,
    frame_timer: &mut tokio::time::Interval,
    started: Result<ScreenStream>,
) {
    // Deneme sürerken öğretmen yayını durdurmuş ya da kaliteyi değiştirmiş olabilir.
    let Some((stream_id, quality)) = ctx.wanted else {
        if let Ok(s) = started {
            s.session.stop();
        }
        return;
    };

    match started {
        Ok(mut s) => {
            s.stream_id = stream_id;
            s.quality = quality;
            tracing::info!(stream_id, backend = s.backend, "ekran yayını başladı");
            state.set_sharing(SharingState {
                active: true,
                backend: Some(s.backend.to_string()),
                fps: Some(quality.fps),
                width: None,
                height: None,
                error: None,
            });
            *frame_timer = fps_timer(quality.fps);
            ctx.last_capture_error = None;
            ctx.stream = Some(s);
        }
        Err(err) => {
            let text = format!("{err:#}");
            if ctx.last_capture_error.as_deref() != Some(text.as_str()) {
                tracing::error!(hata = %text, "ekran yakalama başlatılamadı; yeniden denenecek");
                let _ = tx
                    .send(ClientMessage::ScreenError {
                        stream_id,
                        reason: text.clone(),
                    })
                    .await;
                state.set_sharing(SharingState {
                    active: false,
                    error: Some(text.clone()),
                    ..SharingState::default()
                });
                ctx.last_capture_error = Some(text);
            }
        }
    }
}

fn fps_timer(fps: u8) -> tokio::time::Interval {
    let period = Duration::from_millis(1000 / u64::from(fps.max(1)));
    let mut timer = tokio::time::interval(period);
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    timer
}

fn idle_timer() -> tokio::time::Interval {
    let mut timer = tokio::time::interval(Duration::from_secs(3600));
    timer.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    timer
}

fn unix_now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Bilgisayarı kapatır ya da yeniden başlatır (yalnızca Windows).
///
/// İlk olarak Windows'un yerli `shutdown.exe` komutu kullanılır; bu, yönetici
/// oturumunda her zaman çalışan en güvenilir yoldur. Komut yoksa (`shutdown`
/// bulunamazsa) veya başarısız olursa `ExitWindowsEx` API'si yedek olarak
/// denenir. Her ikisi de yetki veya oturum engeliyle sessizce başarısız
/// kalabilir; sonuç loglanır.
#[cfg(windows)]
fn power_off_windows(restart: bool) {
    use std::process::Command;

    // 1) Yerli kapatma komutu: `/s` kapat (`/r` yeniden başlat), `/f`
    //    uygulamaları zorla kapat, `/t 0` gecikmesiz. Bu çağrı admin
    //    oturumunda /s /f ile çalışır.
    let cmd = Command::new("shutdown")
        .args([if restart { "/r" } else { "/s" }, "/f", "/t", "0"])
        .status();
    match cmd {
        Ok(st) if st.success() => {
            tracing::info!("shutdown.exe ile kapatma başlatıldı");
            return;
        }
        Ok(st) => {
            tracing::warn!(kod = ?st.code(), "shutdown.exe başarısız, API deneniyor");
        }
        Err(err) => {
            tracing::warn!(%err, "shutdown.exe çalıştırılamadı, API deneniyor");
        }
    }

    // 2) Yedek: doğrudan Windows API.
    use windows_sys::Win32::System::Shutdown::{
        ExitWindowsEx, EWX_FORCE, EWX_POWEROFF, EWX_REBOOT, EWX_SHUTDOWN,
    };
    let flags = if restart {
        EWX_REBOOT | EWX_FORCE
    } else {
        EWX_SHUTDOWN | EWX_POWEROFF | EWX_FORCE
    };
    let status = unsafe { ExitWindowsEx(flags, 0) };
    if status == 0 {
        tracing::error!(
            restart,
            "bilgisayar kapatılamadı (yetki veya oturum engeli)"
        );
    }
}

/// Anahtar kare aralığı.
///
/// Sonradan bağlanan istemcinin toparlanması, paket kaybında kendini
/// düzeltme ve özet çakışmasıyla atlanmış bir değişikliğin kapanması için
/// belirli aralıklarla tüm kare gönderilir.
const KEYFRAME_INTERVAL: Duration = Duration::from_secs(3);

/// Yayın başladıktan sonra bu süre boyunca hiç kare yakalanmazsa uyarılır.
const STALL_WARNING: Duration = Duration::from_secs(5);

/// Çalışan bir ekran yayını.
struct ScreenStream {
    stream_id: u32,
    quality: StreamQuality,
    session: CaptureSession,
    backend: &'static str,
    seq: u64,
    /// Kareler arası karo durumunu taşır.
    encoder: TileEncoder,
    last_keyframe: Instant,
    /// Tanılama: yakalanan ham kare ve gönderilen güncelleme sayısı.
    ///
    /// Yayın "başladı" deyip hiçbir şey göndermediğinde sorunun yakalamada
    /// mı yoksa aktarımda mı olduğunu ayırt etmek için gerekli.
    captured: u64,
    started_at: Instant,
    stall_warned: bool,
    /// Verim sınırı penceresi.
    window_start: Instant,
    window_bytes: usize,
}

impl ScreenStream {
    fn start(stream_id: u32, quality: StreamQuality, hostname: &str) -> Result<Self> {
        let session = CaptureSession::start_primary_monitor(hostname)?;
        let backend = session.backend_name();
        let now = Instant::now();
        Ok(Self {
            stream_id,
            quality,
            session,
            backend,
            seq: 0,
            encoder: TileEncoder::new(),
            last_keyframe: now,
            captured: 0,
            started_at: now,
            stall_warned: false,
            window_start: now,
            window_bytes: 0,
        })
    }

    /// Saniyelik verim bütçesi doldu mu?
    ///
    /// Dolduysa kare atlanır. Hareketli içerikte ağı boğmak yerine kare
    /// hızını düşürmek, görüntünün akmaya devam etmesini sağlar.
    fn budget_exceeded(&mut self, now: Instant) -> bool {
        if now.duration_since(self.window_start) >= Duration::from_secs(1) {
            self.window_start = now;
            self.window_bytes = 0;
        }
        self.window_bytes >= (self.quality.max_kbps as usize * 1000) / 8
    }

    /// En son kareyi alır, değişen bölgeleri kodlar ve gönderir.
    async fn capture_and_send(
        &mut self,
        state: &Arc<AppState>,
        tx: &mpsc::Sender<ClientMessage>,
    ) -> Result<()> {
        if !self.session.is_running() {
            bail!("Ekran yakalama beklenmedik şekilde durdu.");
        }

        let Some(raw) = self.session.take_latest() else {
            // Yeni kare yok. Durağan ekranda bu normaldir: Windows Graphics
            // Capture yalnızca içerik değiştiğinde kare üretir.
            //
            // Ancak yayın başladıktan sonra hiç kare gelmediyse sorun vardır
            // ve bu, "başladı" deyip susan bir akıştan ayırt edilemez.
            // Bir kez uyarılır.
            if self.captured == 0
                && !self.stall_warned
                && self.started_at.elapsed() >= STALL_WARNING
            {
                self.stall_warned = true;
                tracing::warn!(
                    stream_id = self.stream_id,
                    backend = self.backend,
                    saniye = STALL_WARNING.as_secs(),
                    "yayın başladı ama hiç kare yakalanmadı — ekran tamamen \
                     durağan olabilir, oturum kilitli olabilir veya yakalama \
                     arka ucu kare üretmiyor olabilir"
                );
            }
            return Ok(());
        };

        if self.captured == 0 {
            tracing::info!(
                stream_id = self.stream_id,
                backend = self.backend,
                genislik = raw.width,
                yukseklik = raw.height,
                "ilk ham kare yakalandı"
            );
        }
        self.captured += 1;

        let now = Instant::now();
        if self.budget_exceeded(now) {
            tracing::trace!(stream_id = self.stream_id, "verim sınırı, kare atlandı");
            return Ok(());
        }

        let force_keyframe = now.duration_since(self.last_keyframe) >= KEYFRAME_INTERVAL;
        let quality = self.quality;

        // Kodlama CPU yoğundur; async çalıştırıcıyı bloklamamak için ayrı bir
        // iş parçacığına verilir. Kodlayıcı kareler arası durum taşıdığı için
        // sahipliği geçici olarak devredilir ve geri alınır.
        let mut encoder = std::mem::take(&mut self.encoder);
        let (encoder, encoded) = tokio::task::spawn_blocking(move || {
            let result = encoder.encode(
                &raw,
                quality.max_width,
                quality.max_height,
                quality.jpeg_quality,
                force_keyframe,
            );
            (encoder, result)
        })
        .await
        .context("kodlama görevi başarısız")?;
        self.encoder = encoder;

        let Some(update) = encoded? else {
            // Hiçbir bölge değişmemiş; paket üretilmez.
            return Ok(());
        };

        if self.seq == 0 {
            tracing::info!(
                stream_id = self.stream_id,
                genislik = update.width,
                yukseklik = update.height,
                bolge = update.rects.len(),
                bayt = update.bytes,
                "ilk ekran güncellemesi gönderiliyor"
            );
        }

        if update.keyframe {
            self.last_keyframe = now;
        }
        self.window_bytes += update.bytes;
        self.seq += 1;

        let message = ClientMessage::ScreenUpdate {
            stream_id: self.stream_id,
            seq: self.seq,
            width: update.width,
            height: update.height,
            keyframe: update.keyframe,
            codec: FrameCodec::Jpeg,
            rects: update
                .rects
                .into_iter()
                .map(|r| ScreenRect {
                    x: r.x,
                    y: r.y,
                    width: r.width,
                    height: r.height,
                    data: r.jpeg,
                })
                .collect(),
        };

        // Kuyruk doluysa kare düşürülür: yavaş bağlantıda bellek birikmez.
        // Düşen kare karo durumunu bozar, bu yüzden kodlayıcı geçersizlenir
        // ve bir sonraki paket anahtar kare olur.
        match tx.try_send(message) {
            Ok(()) => {}
            Err(mpsc::error::TrySendError::Full(_)) => {
                tracing::debug!(seq = self.seq, "giden kuyruk dolu, kare düşürüldü");
                self.encoder.invalidate();
                return Ok(());
            }
            Err(mpsc::error::TrySendError::Closed(_)) => {
                bail!("bağlantı kapandı");
            }
        }

        // Arayüzdeki "paylaşılıyor" göstergesini güncel tut.
        let mut sharing = state.sharing.read().clone();
        if sharing.width != Some(update.width) || sharing.height != Some(update.height) {
            sharing.width = Some(update.width);
            sharing.height = Some(update.height);
            state.set_sharing(sharing);
        }
        Ok(())
    }

    fn stop(self, state: &Arc<AppState>) {
        self.session.stop();
        state.set_sharing(SharingState {
            active: false,
            ..SharingState::default()
        });
    }
}

async fn send(sink: &mut WsSink, msg: &ClientMessage) -> Result<()> {
    let bytes = openclass_protocol::encode(msg, MAX_CONTROL_FRAME)?;
    sink.send(Message::Binary(bytes.into()))
        .await
        .context("mesaj gönderilemedi")?;
    Ok(())
}

async fn recv(source: &mut WsSource) -> Result<ServerMessage> {
    loop {
        match source.next().await {
            None => bail!("Bağlantı beklenmedik şekilde kapandı."),
            Some(Err(err)) => return Err(err).context("WebSocket okuma hatası"),
            Some(Ok(Message::Binary(bytes))) => {
                return openclass_protocol::decode(&bytes, MAX_CONTROL_FRAME)
                    .context("gelen mesaj çözülemedi")
            }
            Some(Ok(Message::Close(_))) => bail!("Öğretmen konsolu bağlantıyı kapattı."),
            Some(Ok(_)) => continue,
        }
    }
}

/// Bir dosyayı parçalara bölüp öğretmene gönderir.
///
/// Özet önce hesaplanır (dosya iki kez okunur): alıcı bütünlüğü bununla
/// doğrular ve 512 MB'lık bir dosyayı belleğe almak laboratuvar makinesinde
/// kabul edilemez.
fn stream_file(
    tx: &mpsc::Sender<ClientMessage>,
    request_id: uuid::Uuid,
    path: &std::path::Path,
    size: u64,
) -> Result<()> {
    use sha2::{Digest, Sha256};
    use std::io::Read;

    /// Parça boyutu; gönderici tarafıyla aynı.
    const CHUNK: usize = 64 * 1024;

    let mut hasher = Sha256::new();
    let mut file = std::fs::File::open(path).context("dosya açılamadı")?;
    let mut buf = vec![0u8; CHUNK];
    loop {
        let read = file.read(&mut buf).context("dosya okunamadı")?;
        if read == 0 {
            break;
        }
        hasher.update(&buf[..read]);
    }
    let sha256: [u8; 32] = hasher.finalize().into();

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "dosya".to_string());

    tx.blocking_send(ClientMessage::BrowseFileStart {
        request_id,
        name,
        size,
        sha256,
    })
    .map_err(|_| anyhow::anyhow!("bağlantı kapandı"))?;

    let mut file = std::fs::File::open(path).context("dosya açılamadı")?;
    let mut seq: u32 = 0;
    loop {
        let read = file.read(&mut buf).context("dosya okunamadı")?;
        if read == 0 {
            break;
        }
        tx.blocking_send(ClientMessage::BrowseChunk {
            request_id,
            seq,
            data: buf[..read].to_vec(),
        })
        .map_err(|_| anyhow::anyhow!("bağlantı kapandı"))?;
        seq = seq.wrapping_add(1);
    }

    tx.blocking_send(ClientMessage::BrowseFileEnd { request_id })
        .map_err(|_| anyhow::anyhow!("bağlantı kapandı"))?;
    Ok(())
}

/// Oturum boyunca yaşayan değiştirilebilir durum.
///
/// Ekran akışı, dosya aktarımı ve multicast alıcısı tek bir bağlamda
/// toplanır; bunları mesaj işleyiciye ayrı ayrı parametre olarak taşımak
/// imzayı okunmaz hâle getiriyordu.
struct SessionCtx {
    /// Çalışan ekran paylaşımı.
    stream: Option<ScreenStream>,
    /// Öğretmenin istediği yayın: kimliği ve kalitesi.
    ///
    /// Yakalama başlatılamadığında ya da sonradan durduğunda yayın isteği
    /// kaybolmaz; `stream` boşken bu doluysa yakalama aralıklarla yeniden
    /// denenir. Windows, kilit ekranı ve yönetici izni penceresi gibi
    /// korumalı ekranlar açıkken yakalamayı reddeder ("Erişim engellendi");
    /// ekran normale dönünce yayın kendiliğinden gelmelidir.
    wanted: Option<(u32, StreamQuality)>,
    /// Öğretmene en son bildirilen yakalama hatası; aynı hata her denemede
    /// yeniden gönderilmez.
    last_capture_error: Option<String>,
    /// Yakalamanın bir sonraki döngü turunda başlatılması isteniyor.
    start_now: bool,
    /// Aynı anda tek dosya alınır; aktarım bağlantı boyunca yaşar.
    transfer: Option<crate::transfer::Incoming>,
    /// Multicast alıcısı; muhafız `Drop` ile durdurur.
    multicast: MulticastGuard,
    /// Öğretmenin adresi; multicast arayüzünü seçmek için.
    teacher_ip: std::net::IpAddr,
}

/// Multicast alıcısını kapsam dışına çıkınca durduran muhafız.
///
/// Alıcı ayrı bir iş parçacığında çalışır; durdurulmazsa yayın bittikten
/// sonra da soketi tutmaya devam ederdi.
struct MulticastGuard(Option<CancellationToken>);

impl Drop for MulticastGuard {
    fn drop(&mut self) {
        if let Some(token) = self.0.take() {
            token.cancel();
        }
    }
}

/// Kayıtlı eşleştirmeyi siler ve "eşleştirilmedi" durumuna döner.
///
/// Öğretmen cihazın yetkisini kaldırdığında çağrılır. Eşleştirme
/// silinmezse öğrenci geçersiz kimliğiyle sonsuza kadar yeniden bağlanmayı
/// dener ve yapılandırma penceresi yeni kod istemez — kullanıcı elle
/// "Eşleştirmeyi Kaldır" demeden kurtulamaz.
fn forget_pairing(state: &Arc<AppState>) {
    tracing::warn!("öğretmen yetkiyi kaldırdı, kayıtlı eşleştirme siliniyor");
    if let Err(err) = state.clear_pairing() {
        tracing::error!(error = %format!("{err:#}"), "eşleştirme silinemedi");
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::DiscoveredTeacher;

    fn teacher(host: &str, prefix: Option<&str>, last_seen: i64) -> DiscoveredTeacher {
        DiscoveredTeacher {
            teacher_id: uuid::Uuid::new_v4(),
            teacher_name: "Öğretmen".into(),
            host: host.into(),
            control_port: 7643,
            fingerprint_hex: String::new(),
            fingerprint: vec![0; 32],
            last_seen,
            room: None,
            prefix: prefix.map(str::to_string),
        }
    }

    #[test]
    fn kapanmis_konsol_acik_olanin_onune_gecmez() {
        // Aynı sınıfı yöneten iki konsol görülmüş; ilki çoktan kapanmış.
        let list = [
            teacher("10.0.0.1", Some("BLAB1"), 1_000),
            teacher("10.0.0.2", Some("BLAB1"), 5_000),
        ];
        let picked = pick_teacher(list.iter(), "BLAB1_04", None, 5_002).unwrap();
        assert_eq!(picked.host, "10.0.0.2");
    }

    #[test]
    fn duyurusu_kesilen_konsola_basvurulmaz() {
        let list = [teacher("10.0.0.1", Some("BLAB1"), 1_000)];
        assert!(pick_teacher(
            list.iter(),
            "BLAB1_04",
            None,
            1_000 + TEACHER_FRESH_SECS + 1
        )
        .is_none());
        assert!(pick_teacher(list.iter(), "BLAB1_04", None, 1_000 + TEACHER_FRESH_SECS).is_some());
    }

    #[test]
    fn oda_adi_sinifa_uyan_bilgisayar_konsola_basvurur() {
        // Windows adı değişmemiş, ama ajan penceresine sınıfın adı yazılmış.
        let list = [teacher("10.0.0.2", Some("LAB2"), 5_000)];
        assert!(pick_teacher(list.iter(), "DESKTOP-1QSVN3M", None, 5_000).is_none());
        assert!(pick_teacher(list.iter(), "DESKTOP-1QSVN3M", Some("LAB2"), 5_000).is_some());
    }

    #[test]
    fn dar_kapsamli_konsol_secilir_ve_uymayan_atlanir() {
        let list = [
            teacher("10.0.0.1", None, 5_000),
            teacher("10.0.0.2", Some("BLAB1"), 4_999),
            teacher("10.0.0.3", Some("BLAB2"), 5_000),
        ];
        assert_eq!(
            pick_teacher(list.iter(), "BLAB1_04", None, 5_000)
                .unwrap()
                .host,
            "10.0.0.2"
        );
        assert_eq!(
            pick_teacher(list.iter(), "PC-07", None, 5_000)
                .unwrap()
                .host,
            "10.0.0.1"
        );
    }
}
