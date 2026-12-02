//! Arayüzün (React) çağırdığı Tauri komutları.
//!
//! Komutlar ince tutulur: doğrulama ve iş mantığı [`crate::state`],
//! [`crate::db`] ve [`crate::net`] katmanlarına aittir. Buradaki her komut
//! kullanıcıya **Türkçe** hata mesajı döndürür.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;

use openclass_protocol::control::{FileDestination, ServerMessage, StreamQuality};
use tauri::State;
use uuid::Uuid;

use crate::db::{AuditEntry, AuditKind};
use crate::state::{ActivePairing, AppState, DeviceView};

/// Komut hatası. Arayüze düz metin olarak iner.
pub type CmdResult<T> = Result<T, String>;

/// `anyhow::Error`'u kullanıcıya gösterilebilir Türkçe metne çevirir.
fn fail(context: &str, err: impl std::fmt::Display) -> String {
    tracing::error!(%err, context, "komut başarısız");
    format!("{context}: {err}")
}

fn parse_id(raw: &str) -> CmdResult<Uuid> {
    Uuid::parse_str(raw).map_err(|_| format!("Geçersiz cihaz kimliği: {raw}"))
}

// ---------------------------------------------------------------- cihazlar

/// Arama kutusundaki metne göre cihazları filtreler.
///
/// Boş sorgu tüm cihazları döndürür. Sorgu hem bilgisayar adında (ön ek,
/// büyük/küçük harf duyarsız: `LAB1` → `LAB101`…) hem IP adresinde aranır;
/// öğretmen hangisini yazdığını belirtmek zorunda değil.
#[tauri::command]
pub fn search_devices(
    state: State<'_, Arc<AppState>>,
    query: String,
) -> CmdResult<Vec<DeviceView>> {
    let all = state
        .registry
        .build_views(&state.db)
        .map_err(|e| fail("Cihaz listesi okunamadı", e))?;
    Ok(all
        .into_iter()
        .filter(|d| {
            openclass_protocol::discovery::matches_device(&query, &d.hostname, d.address.as_deref())
        })
        .collect())
}

/// Cihaza öğretmenin verdiği görünen adı atar.
#[tauri::command]
pub fn set_display_name(
    state: State<'_, Arc<AppState>>,
    device_id: String,
    name: Option<String>,
) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    let trimmed = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty());
    state
        .db
        .set_display_name(id, trimmed.as_deref())
        .map_err(|e| fail("Görünen ad kaydedilemedi", e))?;
    state.notify_devices_changed();
    Ok(())
}

/// Cihazın yetkisini kaldırır ve bağlıysa bağlantısını keser.
#[tauri::command]
pub async fn revoke_device(state: State<'_, Arc<AppState>>, device_id: String) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    state
        .db
        .revoke_device(id)
        .map_err(|e| fail("Yetki kaldırılamadı", e))?;
    state.db.audit(AuditKind::DeviceRevoked, Some(id), None);

    // Bağlıysa yayınını durdur ve oturumunu kapat.
    if let Some(tx) = state.registry.sender(id) {
        let _ = tx
            .send(ServerMessage::StopScreenStream { stream_id: 0 })
            .await;
        let _ = tx
            .send(ServerMessage::AuthResult {
                ok: false,
                reason: Some("Bu cihazın yetkisi kaldırıldı.".into()),
                // Öğrenci kayıtlı eşleştirmesini silsin: geçersiz kimlikle
                // sonsuza kadar yeniden bağlanmayı denemesin.
                reset_pairing: true,
            })
            .await;
    }
    state.registry.detach(id);
    state.registry.clear_wanted(id);
    state.notify_devices_changed();
    Ok(())
}

/// Öğrencinin Hello'da sunduğu anahtarla cihazı tek tıkla yetkilendirir.
///
/// NetSupport tarzı akış: öğrenci keşifte görünüp Hello atarken açık anahtarı
/// bekleyen kuyruğa yazılır; öğretmen 'Yetkilendir'e basınca anahtar buradan
/// alınır, `authorized` olarak DB'ye kaydedilir ve bir sonraki bağlantıda
/// Hello → AuthChallenge otomatik kabul edilir — eşleştirme kodu gerekmez.
///
/// Mevcut kod akışı bozulmaz; bu akış buna **ek** bir yoldur. Anahtar
/// kuyrukta yoksa öğrenci henüz Hello atmamış ya da cihaz zaten kayıtlı
/// demektir; bu durumda işlem başarısız sayılır.
#[tauri::command]
pub fn authorize_device(state: State<'_, Arc<AppState>>, device_id: String) -> CmdResult<()> {
    let id = parse_id(&device_id)?;

    let Some(public_key) = state.registry.take_waiting_key(id) else {
        return Err("Cihaz henüz bağlanmadı veya anahtarı alınamadı.".into());
    };

    let key: [u8; 32] = public_key
        .as_slice()
        .try_into()
        .map_err(|_| "Geçersiz açık anahtar: 32 bayt olmalı.".to_string())?;

    // Hostname'i keşif kaydından bulur; cihaz artık listede yoksa kimlik kullanılır.
    let hostname = state
        .registry
        .discovered_devices()
        .into_iter()
        .find(|d| d.device_id == id)
        .map(|d| d.hostname)
        .unwrap_or_else(|| device_id.clone());

    state
        .db
        .upsert_paired_device(id, &hostname, &key, None)
        .map_err(|e| fail("Cihaz yetkilendirilemedi", e))?;
    state
        .db
        .audit(AuditKind::DevicePaired, Some(id), Some(&hostname));
    state.notify_devices_changed();
    tracing::info!(%id, %hostname, "cihaz tek tıkla yetkilendirildi");
    Ok(())
}

// ------------------------------------------------------------- eşleştirme

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PairingInfo {
    pub code: String,
    pub remaining_secs: u64,
    pub max_attempts: u8,
    pub failed_attempts: u8,
}

/// Yeni bir eşleştirme kodu üretir ve ekranda gösterilmek üzere döndürür.
///
/// Kod tek kullanımlıktır, süresi doludur ve hatalı deneme sayısı sınırlıdır.
#[tauri::command]
pub fn start_pairing(state: State<'_, Arc<AppState>>) -> CmdResult<PairingInfo> {
    let code = openclass_protocol::auth::generate_pairing_code();
    let active = ActivePairing::new(code.clone());
    let info = PairingInfo {
        code,
        remaining_secs: active.remaining_secs(),
        max_attempts: crate::state::PAIRING_MAX_ATTEMPTS,
        failed_attempts: 0,
    };
    *state.pairing.write() = Some(active);
    tracing::info!("eşleştirme kodu üretildi");
    Ok(info)
}

/// Etkin eşleştirme kodunu iptal eder.
#[tauri::command]
pub fn cancel_pairing(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    *state.pairing.write() = None;
    Ok(())
}

/// Etkin eşleştirme kodunun güncel durumu (geri sayım için).
#[tauri::command]
pub fn get_pairing(state: State<'_, Arc<AppState>>) -> CmdResult<Option<PairingInfo>> {
    let mut guard = state.pairing.write();
    let Some(active) = guard.as_ref() else {
        return Ok(None);
    };
    if !active.is_valid() {
        *guard = None;
        return Ok(None);
    }
    Ok(Some(PairingInfo {
        code: active.code.clone(),
        remaining_secs: active.remaining_secs(),
        max_attempts: crate::state::PAIRING_MAX_ATTEMPTS,
        failed_attempts: active.failed_attempts,
    }))
}

// ----------------------------------------------------------- ekran yayını

/// Arayüzden gelen kalite seçimi.
#[derive(serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QualityKind {
    /// Grid önizlemesi.
    Preview,
    /// Büyütülmüş tek ekran.
    Focused,
}

impl From<QualityKind> for StreamQuality {
    fn from(k: QualityKind) -> Self {
        match k {
            QualityKind::Preview => StreamQuality::PREVIEW,
            QualityKind::Focused => StreamQuality::FOCUSED,
        }
    }
}

/// Seçili cihazların ekran yayınını başlatır.
///
/// Yayın öğrencide **her zaman görünür**: tepsi simgesi değişir ve
/// "EKRANINIZ PAYLAŞILIYOR" göstergesi çıkar.
#[tauri::command]
pub async fn start_screen_streams(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
    quality: QualityKind,
) -> CmdResult<u32> {
    let quality: StreamQuality = quality.into();
    let mut started = 0u32;

    for raw in device_ids {
        let id = parse_id(&raw)?;
        let Some(tx) = state.registry.sender(id) else {
            continue;
        };
        if tx
            .send(ServerMessage::StartScreenStream {
                stream_id: 1,
                quality,
            })
            .await
            .is_ok()
        {
            state.registry.update_flags(id, |f| {
                f.streaming = true;
                f.quality = Some(quality);
            });
            state
                .db
                .audit(AuditKind::ScreenStreamStarted, Some(id), None);
            started += 1;
        }
    }

    state.notify_devices_changed();
    Ok(started)
}

/// Seçili cihazların ekran yayınını durdurur.
#[tauri::command]
pub async fn stop_screen_streams(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
) -> CmdResult<()> {
    for raw in device_ids {
        let id = parse_id(&raw)?;
        if let Some(tx) = state.registry.sender(id) {
            let _ = tx
                .send(ServerMessage::StopScreenStream { stream_id: 1 })
                .await;
        }
        state.registry.update_flags(id, |f| {
            f.streaming = false;
            f.quality = None;
        });
        state
            .db
            .audit(AuditKind::ScreenStreamStopped, Some(id), None);
    }
    state.notify_devices_changed();
    Ok(())
}

/// Bir ekranı büyütür: o cihaz yüksek kaliteye, diğerleri önizlemeye geçer.
#[tauri::command]
pub async fn focus_device(state: State<'_, Arc<AppState>>, device_id: String) -> CmdResult<()> {
    let focused = parse_id(&device_id)?;

    // Ekranı sınıfa gösterilen cihaz yayın kalitesinde kalır.
    let relayed = state.broadcast_source();
    for (id, tx) in state.registry.all_senders() {
        if Some(id) == relayed {
            continue;
        }
        let flags = state.registry.flags(id);
        if !flags.streaming && id != focused {
            continue;
        }
        let quality = if id == focused {
            StreamQuality::FOCUSED
        } else {
            StreamQuality::PREVIEW
        };
        let msg = if flags.streaming {
            ServerMessage::UpdateStreamQuality {
                stream_id: 1,
                quality,
            }
        } else {
            ServerMessage::StartScreenStream {
                stream_id: 1,
                quality,
            }
        };
        if tx.send(msg).await.is_ok() {
            state.registry.update_flags(id, |f| {
                f.streaming = true;
                f.quality = Some(quality);
            });
        }
    }

    state.notify_devices_changed();
    Ok(())
}

/// Büyütmeden çıkar: tüm yayınlar önizleme kalitesine döner.
#[tauri::command]
pub async fn unfocus_devices(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let relayed = state.broadcast_source();
    for (id, tx) in state.registry.all_senders() {
        if !state.registry.flags(id).streaming || Some(id) == relayed {
            continue;
        }
        let _ = tx
            .send(ServerMessage::UpdateStreamQuality {
                stream_id: 1,
                quality: StreamQuality::PREVIEW,
            })
            .await;
        state
            .registry
            .update_flags(id, |f| f.quality = Some(StreamQuality::PREVIEW));
    }
    Ok(())
}

// --------------------------------------------------------------- mesajlar

/// Seçili cihazlara mesaj gönderir.
#[tauri::command]
pub async fn send_notice(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
    title: String,
    body: String,
) -> CmdResult<u32> {
    let body = body.trim();
    if body.is_empty() {
        return Err("Mesaj boş olamaz.".into());
    }
    let title = if title.trim().is_empty() {
        state.config.read().teacher_name.clone()
    } else {
        title.trim().to_string()
    };

    let mut sent = 0u32;
    for raw in device_ids {
        let id = parse_id(&raw)?;
        let Some(tx) = state.registry.sender(id) else {
            continue;
        };
        let message_id = Uuid::new_v4();
        if tx
            .send(ServerMessage::Notice {
                message_id,
                title: title.clone(),
                body: body.to_string(),
            })
            .await
            .is_ok()
        {
            state.db.audit(AuditKind::NoticeSent, Some(id), None);
            sent += 1;
        }
    }

    if sent == 0 {
        return Err("Mesaj gönderilecek bağlı cihaz yok.".into());
    }
    Ok(sent)
}

/// Yardım talebini görüldü olarak işaretler.
#[tauri::command]
pub async fn clear_help_request(
    state: State<'_, Arc<AppState>>,
    device_id: String,
) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    state
        .registry
        .update_flags(id, |f| f.help_requested = false);
    if let Some(tx) = state.registry.sender(id) {
        let _ = tx.send(ServerMessage::HelpAcknowledged).await;
    }
    state.notify_devices_changed();
    Ok(())
}

// ------------------------------------------------------- ayarlar / durum

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerInfo {
    /// Konsolun sürümü; güncelleme denetiminde karşılaştırılır.
    pub app_version: String,
    pub teacher_id: String,
    pub teacher_name: String,
    pub class_name: String,
    pub control_port: u16,
    pub discovery_port: u16,
    pub cert_fingerprint: String,
    /// Öğrencilerin elle girebileceği yerel IP adresleri.
    pub local_addresses: Vec<String>,
    pub online_count: usize,
    pub extra_discovery_hosts: Vec<String>,
    pub setup_completed: bool,
    /// Konsolun yönettiği laboratuvar; `None` ise bütün cihazlar listelenir.
    pub active_room: Option<String>,
    /// Konsolun süzdüğü bilgisayar adı ön eki.
    pub active_prefix: Option<String>,
    /// Açılışta sınıf seçim penceresi gösterilsin mi?
    pub ask_at_startup: bool,
    /// Bu (öğretmen) bilgisayarının adı.
    pub hostname: String,
    /// Bilgisayar adından çıkarılan laboratuvar ön eki önerisi (`LAB1-OGR` → `LAB1`).
    pub suggested_prefix: Option<String>,
    /// Ağ servisleri başlatılamadıysa sebebi; arayüz bunu kalıcı gösterir.
    pub network_error: Option<String>,
}

#[tauri::command]
pub fn get_server_info(state: State<'_, Arc<AppState>>) -> CmdResult<ServerInfo> {
    // Bilgisayar adı çalışma boyunca değişmez; arayüz bu komutu sık çağırır.
    static HOSTNAME: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    let hostname = HOSTNAME
        .get_or_init(openclass_common::machine::hostname)
        .clone();
    let cfg = state.config.read();
    Ok(ServerInfo {
        app_version: openclass_common::APP_VERSION.to_string(),
        teacher_id: state.teacher_id.to_string(),
        teacher_name: cfg.teacher_name.clone(),
        class_name: cfg.class_name.clone(),
        control_port: cfg.control_port,
        discovery_port: openclass_protocol::DEFAULT_DISCOVERY_PORT,
        cert_fingerprint: state.tls.fingerprint_hex(),
        local_addresses: local_addresses(),
        online_count: state.registry.online_count(),
        extra_discovery_hosts: cfg.extra_discovery_hosts.clone(),
        setup_completed: cfg.setup_completed,
        active_room: cfg.active_room.clone(),
        active_prefix: cfg.active_prefix.clone(),
        ask_at_startup: cfg.ask_at_startup,
        suggested_prefix: crate::config::suggest_prefix_from_hostname(&hostname),
        hostname,
        network_error: state.network_error.read().clone(),
    })
}

/// Makinenin yerel IPv4 adreslerini listeler.
///
/// Öğrenci tarafında yayın engelliyse öğretmen bu adreslerden birini öğrenciye
/// söyler ve bağlantı doğrudan kurulur.
fn local_addresses() -> Vec<String> {
    match local_ip_address::list_afinet_netifas() {
        Ok(ifaces) => ifaces
            .into_iter()
            .filter_map(|(_, ip)| match ip {
                std::net::IpAddr::V4(v4) if !v4.is_loopback() && !v4.is_link_local() => {
                    Some(v4.to_string())
                }
                _ => None,
            })
            .collect(),
        Err(err) => {
            tracing::warn!(%err, "yerel IP adresleri listelenemedi");
            Vec::new()
        }
    }
}

/// Öğretmen adı, sınıf adı ve ek keşif hedeflerini günceller.
// Arayüz her alanı ayrı ve isteğe bağlı gönderir; tek tek argüman bu yüzden.
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub fn update_settings(
    state: State<'_, Arc<AppState>>,
    teacher_name: Option<String>,
    class_name: Option<String>,
    extra_discovery_hosts: Option<Vec<String>>,
    setup_completed: Option<bool>,
    active_room: Option<String>,
    active_prefix: Option<String>,
    ask_at_startup: Option<bool>,
) -> CmdResult<()> {
    {
        let mut cfg = state.config.write();
        if let Some(name) = teacher_name {
            let name = name.trim();
            if !name.is_empty() {
                cfg.teacher_name = name.to_string();
            }
        }
        if let Some(class) = class_name {
            let class = class.trim();
            if !class.is_empty() {
                cfg.class_name = class.to_string();
            }
        }
        if let Some(hosts) = extra_discovery_hosts {
            cfg.extra_discovery_hosts = hosts
                .into_iter()
                .map(|h| h.trim().to_string())
                .filter(|h| !h.is_empty())
                .collect();
        }
        if let Some(done) = setup_completed {
            cfg.setup_completed = done;
        }
        if let Some(ask) = ask_at_startup {
            cfg.ask_at_startup = ask;
        }
        // Boş metin "bütün laboratuvarlar" demektir; `None` ile aynı sonucu
        // verir ama arayüzün seçimi açıkça temizlemesine izin verir.
        if let Some(room) = active_room {
            let room = room.trim();
            cfg.active_room = if room.is_empty() {
                None
            } else {
                Some(room.to_string())
            };
        }
        if let Some(prefix) = active_prefix {
            let prefix = prefix.trim().to_ascii_uppercase();
            cfg.active_prefix = if prefix.is_empty() {
                None
            } else {
                Some(prefix)
            };
        }
    }
    state
        .save_config()
        .map_err(|e| fail("Ayarlar kaydedilemedi", e))?;
    Ok(())
}

/// Son denetim kayıtları.
#[tauri::command]
pub fn get_audit_log(
    state: State<'_, Arc<AppState>>,
    limit: Option<u32>,
) -> CmdResult<Vec<AuditEntry>> {
    state
        .db
        .recent_audit(limit.unwrap_or(200).min(1000))
        .map_err(|e| fail("Denetim kayıtları okunamadı", e))
}

// ----------------------------------------------------------------- gruplar

/// Kayıtlı laboratuvar grupları.
#[tauri::command]
pub fn list_groups(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<crate::config::DeviceGroup>> {
    Ok(state.config.read().groups.clone())
}

/// Yeni bir grup ekler veya aynı adlı grubu günceller.
#[tauri::command]
pub fn save_group(state: State<'_, Arc<AppState>>, name: String, prefix: String) -> CmdResult<()> {
    let name = name.trim().to_string();
    let prefix = prefix.trim().to_ascii_uppercase();
    if name.is_empty() {
        return Err("Grup adı boş olamaz.".into());
    }
    // Ön ek boş olabilir: o durumda grup yalnızca oda adına göre eşleşir.

    {
        let mut cfg = state.config.write();
        match cfg
            .groups
            .iter_mut()
            .find(|g| g.name.eq_ignore_ascii_case(&name))
        {
            Some(existing) => existing.prefix = prefix,
            None => cfg.groups.push(crate::config::DeviceGroup { name, prefix }),
        }
        cfg.groups.sort_by(|a, b| a.name.cmp(&b.name));
    }
    state
        .save_config()
        .map_err(|e| fail("Grup kaydedilemedi", e))?;
    state.emit("groups-changed", ());
    Ok(())
}

/// Grubu siler. Cihazlar etkilenmez; grup yalnızca bir filtredir.
#[tauri::command]
pub fn delete_group(state: State<'_, Arc<AppState>>, name: String) -> CmdResult<()> {
    state
        .config
        .write()
        .groups
        .retain(|g| !g.name.eq_ignore_ascii_case(name.trim()));
    state
        .save_config()
        .map_err(|e| fail("Grup silinemedi", e))?;
    state.emit("groups-changed", ());
    Ok(())
}

/// Bilinen bilgisayar adlarından olası grup ön eklerini çıkarır.
///
/// Kural: addaki sondaki rakamlar atılır, kalan kısım aday ön ektir. `LAB101`
/// ve `LAB102` → `LAB`. Tek bir aday çıkarsa bu bir ayrım sağlamaz; bu yüzden
/// bir basamak daha korunarak (`LAB1`, `LAB2`) ikinci bir aday kümesi de
/// üretilir ve yalnızca en az iki cihazı kapsayanlar önerilir.
#[tauri::command]
pub fn suggest_groups(state: State<'_, Arc<AppState>>) -> CmdResult<Vec<GroupSuggestion>> {
    let devices = state
        .registry
        .build_views(&state.db)
        .map_err(|e| fail("Cihaz listesi okunamadı", e))?;
    let odalar: Vec<String> = devices.iter().filter_map(|d| d.room.clone()).collect();
    let hostnames: Vec<String> = devices.into_iter().map(|d| d.hostname).collect();

    let mut out = derive_room_suggestions(&odalar);
    out.extend(derive_group_suggestions(&hostnames));
    Ok(out)
}

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct GroupSuggestion {
    /// Bilgisayar adı ön eki. Oda tabanlı öneride boştur.
    pub prefix: String,
    pub device_count: usize,
    /// Öneri bir odadan geliyorsa oda adı.
    ///
    /// Oda önerileri öncelikli: öğrencinin kendi bildirdiği değer, okulun
    /// bilgisayar adı disiplinine bağlı olmayan tek ölçüttür.
    pub room: Option<String>,
}

/// Bildirilen oda adlarından öneri üretir.
///
/// Ön ek tahmininin tersine burada tahmin yok: oda adı öğrencinin kendi
/// girdisidir. Tek cihazlı odalar da önerilir — bir laboratuvarda şu an tek
/// makine açık olabilir, bu onun oda olmadığını göstermez.
fn derive_room_suggestions(rooms: &[String]) -> Vec<GroupSuggestion> {
    use std::collections::BTreeMap;

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for raw in rooms {
        let oda = raw.trim();
        if oda.is_empty() {
            continue;
        }
        *counts.entry(oda.to_string()).or_insert(0) += 1;
    }

    let mut out: Vec<_> = counts
        .into_iter()
        .map(|(oda, device_count)| GroupSuggestion {
            prefix: String::new(),
            device_count,
            room: Some(oda),
        })
        .collect();

    // Çok cihazlı oda önce; eşitlikte ada göre kararlı sıra.
    out.sort_by(|a, b| {
        b.device_count
            .cmp(&a.device_count)
            .then_with(|| a.room.cmp(&b.room))
    });
    out
}

/// [`suggest_groups`] için saf yardımcı — test edilebilir olsun diye ayrı.
fn derive_group_suggestions(hostnames: &[String]) -> Vec<GroupSuggestion> {
    use std::collections::BTreeMap;

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();

    for raw in hostnames {
        let host = raw.trim().to_ascii_uppercase();
        if host.is_empty() {
            continue;
        }
        // Sondaki rakamları say.
        let trailing_digits = host
            .chars()
            .rev()
            .take_while(|c| c.is_ascii_digit())
            .count();
        if trailing_digits == 0 {
            continue;
        }
        let stem_len = host.len() - trailing_digits;

        // `LAB` (tüm rakamlar atılmış) ve `LAB1`, `LAB10` … (birer basamak
        // korunmuş) adaylarının hepsi sayılır.
        for keep in 0..trailing_digits {
            let candidate = &host[..stem_len + keep];
            if candidate.is_empty() {
                continue;
            }
            *counts.entry(candidate.to_string()).or_insert(0) += 1;
        }
    }

    let mut out: Vec<_> = counts
        .into_iter()
        .filter(|(_, n)| *n >= 2)
        .map(|(prefix, device_count)| GroupSuggestion {
            prefix,
            device_count,
            room: None,
        })
        .collect();

    // Önce daha çok cihaz kapsayan, eşitlikte daha uzun (daha özgül) ön ek.
    out.sort_by(|a, b| {
        b.device_count
            .cmp(&a.device_count)
            .then_with(|| b.prefix.len().cmp(&a.prefix.len()))
            .then_with(|| a.prefix.cmp(&b.prefix))
    });
    out.truncate(12);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dosya_adi_parcasi_klasor_disina_cikamaz() {
        assert_eq!(safe_file_part("LAB101"), "LAB101");
        assert_eq!(safe_file_part("../../etc/passwd"), "______etc_passwd");
        assert_eq!(safe_file_part("C:\\Windows"), "C__Windows");
        assert_eq!(safe_file_part("2026-11-25_22-40-05"), "2026-11-25_22-40-05");
        assert_eq!(safe_file_part("   "), "ekran");
    }

    fn hosts(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn iki_laboratuvar_ayri_on_ek_olarak_onerilir() {
        let s =
            derive_group_suggestions(&hosts(&["LAB101", "LAB102", "LAB103", "LAB201", "LAB202"]));
        let prefixes: Vec<&str> = s.iter().map(|g| g.prefix.as_str()).collect();
        assert!(prefixes.contains(&"LAB1"), "LAB1 önerilmeli: {prefixes:?}");
        assert!(prefixes.contains(&"LAB2"), "LAB2 önerilmeli: {prefixes:?}");

        let lab1 = s.iter().find(|g| g.prefix == "LAB1").unwrap();
        assert_eq!(lab1.device_count, 3);
    }

    #[test]
    fn tek_cihazli_on_ek_onerilmez() {
        let s = derive_group_suggestions(&hosts(&["LAB101"]));
        assert!(s.is_empty(), "tek cihaz grup önerisi doğurmamalı: {s:?}");
    }

    #[test]
    fn rakamsiz_adlar_atlanir() {
        let s = derive_group_suggestions(&hosts(&["OGRETMEN-PC", "SUNUCU"]));
        assert!(s.is_empty());
    }

    #[test]
    fn farkli_adlandirma_duzenleri_calisir() {
        let s = derive_group_suggestions(&hosts(&["PC-101", "PC-102", "ATOLYE01", "ATOLYE02"]));
        let prefixes: Vec<&str> = s.iter().map(|g| g.prefix.as_str()).collect();
        assert!(prefixes.contains(&"PC-1"), "{prefixes:?}");
        assert!(prefixes.contains(&"ATOLYE0"), "{prefixes:?}");
    }

    #[test]
    fn oneriler_cihaz_sayisina_gore_siralanir() {
        let s = derive_group_suggestions(&hosts(&[
            "LAB101", "LAB102", "LAB103", "LAB104", "LAB201", "LAB202",
        ]));
        assert!(s[0].device_count >= s[s.len() - 1].device_count);
    }
}

// -------------------------------------------------------- ekran yayını

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BroadcastInfo {
    pub broadcast_id: String,
    pub started_at: i64,
    pub fullscreen: bool,
    /// Multicast açık mı? Arayüz bunu durum çubuğunda gösterir.
    pub multicast: bool,
    /// Multicast ulaşmadığı için TLS yedeğine düşen cihaz sayısı.
    ///
    /// Sıfırdan büyükse laboratuvar anahtarı IGMP'yi süzüyor olabilir;
    /// öğretmenin bunu görmesi sorunu teşhis etmesini sağlar.
    pub fallback_count: usize,
    /// Yayın bir öğrenci ekranının yansıtmasıysa o cihaz.
    pub source_device_id: Option<String>,
    /// Yansıtılan öğrencinin bilgisayar adı.
    pub source_name: Option<String>,
}

impl BroadcastInfo {
    fn of(handle: &crate::broadcast::BroadcastHandle, fallback_count: usize) -> Self {
        Self {
            broadcast_id: handle.broadcast_id.to_string(),
            started_at: handle.started_at,
            fullscreen: handle.fullscreen,
            multicast: handle.multicast.is_some(),
            fallback_count,
            source_device_id: handle.source.as_ref().map(|s| s.device_id.to_string()),
            source_name: handle.source.as_ref().map(|s| s.hostname.clone()),
        }
    }
}

/// Öğretmen ekranını bağlı öğrencilere yayınlamaya başlar.
///
/// `fullscreen` penceresiz modu seçer: öğrencide pencere ekranı kaplar.
/// `false` ise öğrenci Alt+Tab ile başka uygulamalara geçebilir — anlatım
/// sırasında not almasına izin vermek isteyen öğretmen için.
#[tauri::command]
pub fn start_broadcast(
    state: State<'_, Arc<AppState>>,
    fullscreen: bool,
) -> CmdResult<BroadcastInfo> {
    if state.broadcasting() {
        return Err("Ekran yayını zaten açık.".into());
    }
    if state.registry.online_count() == 0 {
        return Err("Yayın yapılacak bağlı cihaz yok.".into());
    }

    let handle = crate::broadcast::start(Arc::clone(&state), fullscreen)
        .map_err(|e| fail("Ekran yayını başlatılamadı", e))?;
    let info = BroadcastInfo::of(&handle, 0);
    *state.broadcast.write() = Some(handle);
    state.emit("broadcast-changed", Some(&info));
    Ok(info)
}

/// Seçili öğrencinin ekranını sınıfın geri kalanına gösterir.
///
/// Öğretmen yayınıyla aynı anda çalışmaz ve aynı komutla
/// ([`stop_broadcast`]) durdurulur.
#[tauri::command]
pub async fn show_student_screen(
    state: State<'_, Arc<AppState>>,
    device_id: String,
    fullscreen: bool,
) -> CmdResult<BroadcastInfo> {
    let id = parse_id(&device_id)?;
    if state.broadcasting() {
        return Err("Zaten açık bir ekran yayını var. Önce onu durdurun.".into());
    }
    if state.registry.online_count() < 2 {
        return Err("Ekranı gösterecek başka bağlı öğrenci yok.".into());
    }

    let handle = crate::broadcast::start_relay(Arc::clone(&state), id, fullscreen)
        .await
        .map_err(|e| fail("Öğrenci ekranı gösterilemedi", e))?;
    let info = BroadcastInfo::of(&handle, 0);
    {
        // Araya başka bir yayın girdiyse bu yansıtma hemen durdurulur.
        let mut slot = state.broadcast.write();
        if slot.is_some() {
            handle.stop();
            return Err("Zaten açık bir ekran yayını var. Önce onu durdurun.".into());
        }
        *slot = Some(handle);
    }
    state.db.audit(
        AuditKind::StudentScreenShown,
        Some(id),
        info.source_name.as_deref(),
    );
    state.emit("broadcast-changed", Some(&info));
    Ok(info)
}

/// Ekran yayınını durdurur.
#[tauri::command]
pub fn stop_broadcast(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let Some(handle) = state.broadcast.read().as_ref().map(|h| h.broadcast_id) else {
        return Err("Açık bir ekran yayını yok.".into());
    };
    if let Some(h) = state.broadcast.read().as_ref() {
        h.stop();
    }
    tracing::info!(%handle, "ekran yayını durduruluyor");
    Ok(())
}

#[tauri::command]
pub fn get_broadcast(state: State<'_, Arc<AppState>>) -> CmdResult<Option<BroadcastInfo>> {
    Ok(state
        .broadcast
        .read()
        .as_ref()
        .map(|h| BroadcastInfo::of(h, state.broadcast_fallback.read().len())))
}

// ----------------------------------------------------- uzaktan kontrol

/// Gönderilen ve düşürülen girdi yığınlarının sayacı.
///
/// Uzaktan kontrol çalışmadığında ilk soru "olaylar hiç gidiyor mu?"
/// oluyor; bu sayaçlar cevabı günlüğe yazar.
static INPUT_SENT: AtomicU64 = AtomicU64::new(0);
static INPUT_DROPPED: AtomicU64 = AtomicU64::new(0);

/// Bir öğrenci bilgisayarının uzaktan kontrolünü devralır.
///
/// Aynı anda yalnızca bir cihaz kontrol edilebilir: iki ekranı birden
/// sürmek öğretmen için anlamsız, öğrenci için kafa karıştırıcı olurdu.
#[tauri::command]
pub async fn start_remote_control(
    state: State<'_, Arc<AppState>>,
    device_id: String,
) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    let Some(tx) = state.registry.sender(id) else {
        return Err("Cihaz bağlı değil.".into());
    };

    // Başka bir cihaz kontrol ediliyorsa önce onu bırak.
    let previous = *state.controlled_device.read();
    if let Some(previous) = previous {
        if previous != id {
            if let Some(old) = state.registry.sender(previous) {
                let _ = old.send(ServerMessage::RemoteControlStop).await;
            }
        }
    }

    let teacher_name = state.config.read().teacher_name.clone();
    tx.send(ServerMessage::RemoteControlStart { teacher_name })
        .await
        .map_err(|_| "Cihazla bağlantı kapandı.".to_string())?;

    *state.controlled_device.write() = Some(id);
    state
        .db
        .audit(AuditKind::RemoteControlStarted, Some(id), None);
    state.emit("control-changed", Some(device_id));
    tracing::info!(%id, "uzaktan kontrol devralındı");
    Ok(())
}

/// Uzaktan kontrolü bırakır.
#[tauri::command]
pub async fn stop_remote_control(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let Some(id) = state.controlled_device.write().take() else {
        return Ok(());
    };
    if let Some(tx) = state.registry.sender(id) {
        let _ = tx.send(ServerMessage::RemoteControlStop).await;
    }
    state
        .db
        .audit(AuditKind::RemoteControlStopped, Some(id), None);
    state.emit("control-changed", Option::<String>::None);
    tracing::info!(%id, "uzaktan kontrol bırakıldı");
    Ok(())
}

/// Girdi olaylarını kontrol edilen cihaza iletir.
///
/// Toplu gelir: fare hareketi saniyede onlarca olay üretir ve her birini
/// ayrı çağrıda göndermek IPC'yi gereksiz doldurur.
#[tauri::command]
pub async fn send_remote_input(
    state: State<'_, Arc<AppState>>,
    events: Vec<openclass_protocol::control::InputEvent>,
) -> CmdResult<()> {
    if events.is_empty() {
        return Ok(());
    }
    let Some(id) = *state.controlled_device.read() else {
        return Err("Uzaktan kontrol açık değil.".into());
    };
    let Some(tx) = state.registry.sender(id) else {
        return Err("Cihaz bağlı değil.".into());
    };

    let count = events.len();

    // Kuyruk doluysa girdi düşürülür: gecikmeli uygulanan fare hareketi
    // birikmiş hâlde uygulanmaktan iyidir. Ama sessizce düşürmek, kontrolün
    // neden çalışmadığını anlaşılmaz kılar — sayaçla görünür tutuluyor.
    match tx.try_send(ServerMessage::RemoteInput { events }) {
        Ok(()) => {
            let n = INPUT_SENT.fetch_add(1, Ordering::Relaxed) + 1;
            if n == 1 {
                tracing::info!(%id, olay = count, "ilk girdi yığını gönderildi");
            }
        }
        Err(_) => {
            let n = INPUT_DROPPED.fetch_add(1, Ordering::Relaxed) + 1;
            // İlk düşüşü ve sonra her 50'de birini bildir; her olayı
            // yazmak günlüğü boğardı.
            if n == 1 || n % 50 == 0 {
                tracing::warn!(
                    %id,
                    dusen = n,
                    "girdi kuyruğu dolu, olay düşürüldü (ekran akışı kanalı dolduruyor olabilir)"
                );
            }
        }
    }
    Ok(())
}

// ------------------------------------------------------------ ekran kilidi

/// Seçili öğrencilerin klavye ve faresini kilitler.
///
/// Kilit **oturuma bağlıdır**: ders bitince, bağlantı kopunca veya öğrenci
/// tarafındaki zaman aşımı dolunca kendiliğinden kalkar. Öğrenci ekranında
/// nedenini açıklayan bir pencere durur; Ctrl+Alt+Del engellenmez.
#[tauri::command]
pub async fn lock_devices(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
    message: String,
) -> CmdResult<usize> {
    let message = message.trim().to_string();
    let mut sent = 0usize;
    for raw in &device_ids {
        let id = parse_id(raw)?;
        if let Some(tx) = state.registry.sender(id) {
            if tx
                .send(ServerMessage::LockStudent {
                    message: message.clone(),
                })
                .await
                .is_ok()
            {
                state.db.audit(AuditKind::ScreenLocked, Some(id), None);
                sent += 1;
            }
        }
    }

    if sent == 0 {
        return Err("Hiçbir cihaza ulaşılamadı.".into());
    }
    tracing::info!(adet = sent, "ekran kilidi gönderildi");
    Ok(sent)
}

/// Seçili öğrencilerin kilidini kaldırır.
///
/// Liste boşsa **bağlı tüm cihazların** kilidi açılır: "hepsini aç" en çok
/// ihtiyaç duyulan hareket ve seçim yapmayı gerektirmemeli.
#[tauri::command]
pub async fn unlock_devices(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
) -> CmdResult<usize> {
    let targets: Vec<Uuid> = if device_ids.is_empty() {
        state
            .registry
            .all_senders()
            .into_iter()
            .map(|(id, _)| id)
            .collect()
    } else {
        device_ids
            .iter()
            .map(|r| parse_id(r))
            .collect::<Result<_, _>>()?
    };

    let mut sent = 0usize;
    for id in targets {
        if let Some(tx) = state.registry.sender(id) {
            if tx.send(ServerMessage::UnlockStudent).await.is_ok() {
                state.db.audit(AuditKind::ScreenUnlocked, Some(id), None);
                sent += 1;
            }
        }
    }
    tracing::info!(adet = sent, "ekran kilidi kaldırıldı");
    Ok(sent)
}

// ------------------------------------------------------- internet engeli

/// Seçili öğrencilerin internete çıkışını keser veya açar.
///
/// NetSupport'un "İnterneti kes" davranışı: öğrencinin internet yönlendirmesi
/// engellenir ama öğretmen bağlantısı (aynı LAN) dokunulmaz. Böylece yönetim
/// kanalı açık kalır ve öğretmen engeli uzaktan geri açabilir.
///
/// `block=true` interneti keser, `false` geri açar.
#[tauri::command]
pub async fn block_internet(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
    block: bool,
) -> CmdResult<usize> {
    if device_ids.is_empty() {
        return Err("Cihaz seçilmedi.".into());
    }

    let mut sent = 0usize;
    for raw in &device_ids {
        let id = parse_id(raw)?;
        // Engel açılırken cihaz o an bağlı olmasa da kayıt silinir; yoksa
        // yeniden bağlandığında engel kendiliğinden geri gelirdi.
        if !block {
            state
                .registry
                .update_wanted(id, |w| w.internet_blocked = false);
        }
        if let Some(tx) = state.registry.sender(id) {
            if tx
                .send(ServerMessage::InternetBlock { block })
                .await
                .is_ok()
            {
                state.db.audit(
                    if block {
                        AuditKind::InternetBlocked
                    } else {
                        AuditKind::InternetUnblocked
                    },
                    Some(id),
                    None,
                );
                sent += 1;
                // Öğrenci yeniden bağlanırsa engel yeniden uygulansın.
                state
                    .registry
                    .update_wanted(id, |w| w.internet_blocked = block);
            }
        }
    }

    if sent == 0 {
        return Err("Hiçbir cihaza ulaşılamadı.".into());
    }
    tracing::info!(adet = sent, block, "internet engeli gönderildi");
    Ok(sent)
}

// -------------------------------------------------------- klavye izleme

/// Seçili öğrencinin klavyesinden tuş basımlarını izlemeye başlar.
///
/// Öğrenci bir klavye kancası kurar ve her tuş olayını `KeyEvent` olarak
/// öğretmene akıtır; arayüz `key-event` olayını dinleyip canlı gösterir.
/// İzleme öğrenci tarafında görünür olmalı — gizli keylogger değildir.
#[tauri::command]
pub async fn start_key_monitor(
    state: State<'_, Arc<AppState>>,
    device_id: String,
) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    let Some(tx) = state.registry.sender(id) else {
        return Err("Cihaz bağlı değil.".into());
    };
    tx.send(ServerMessage::StartKeyMonitor)
        .await
        .map_err(|_| "Cihazla bağlantı kapandı.".to_string())?;
    tracing::info!(%id, "klavye izleme başlatıldı");
    Ok(())
}

/// Seçili öğrencinin klavye izlemesini durdurur.
#[tauri::command]
pub async fn stop_key_monitor(state: State<'_, Arc<AppState>>, device_id: String) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    let Some(tx) = state.registry.sender(id) else {
        return Err("Cihaz bağlı değil.".into());
    };
    tx.send(ServerMessage::StopKeyMonitor)
        .await
        .map_err(|_| "Cihazla bağlantı kapandı.".to_string())?;
    tracing::info!(%id, "klavye izleme durduruldu");
    Ok(())
}

// -------------------------------------------------------- dosya gönderme

/// Seçili öğrencilere bir ya da birden çok dosya gönderir.
///
/// Dosyalar TLS kanalından parçalı, sırayla gönderilir ve alıcı her birini
/// SHA-256 özetiyle doğrular. Öğrenciye her zaman bildirilir — sessiz
/// bırakma yoktur. Dönen değer kuyruğa alınan dosya sayısıdır.
///
/// Öğretmen hedef **kökü** seçer (`documents` · `desktop` · `downloads`) ve
/// isterse altında bir klasör adı verir; serbest yol gönderemez. Klasör
/// verilmezse dosya doğrudan köke yazılır. Tanınmayan kök değeri Masaüstü
/// sayılır.
#[tauri::command]
pub fn send_files(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
    paths: Vec<String>,
    destination: Option<String>,
    subpath: Option<String>,
) -> CmdResult<usize> {
    if device_ids.is_empty() {
        return Err("Dosya gönderilecek cihaz seçilmedi.".into());
    }

    let targets: Vec<Uuid> = device_ids
        .iter()
        .map(|r| parse_id(r))
        .collect::<Result<_, _>>()?;

    // Arayüzden gelen metin kapalı bir kümeye çözülür; bilinmeyen değer
    // hataya değil varsayılana düşer.
    let destination = match destination.as_deref() {
        Some("documents") => FileDestination::Documents,
        Some("downloads") => FileDestination::Downloads,
        _ => FileDestination::Desktop,
    };
    let subpath = subpath
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let count = crate::transfer::send_many(
        Arc::clone(&state),
        paths.into_iter().map(Into::into).collect(),
        targets,
        destination,
        subpath,
    )
    .map_err(|e| format!("{e}"))?;

    tracing::info!(
        adet = count,
        hedef = destination.label(),
        "dosya gönderimi kuyruğa alındı"
    );
    Ok(count)
}

/// Yürüyen ve biten gönderimlerin listesi.
#[tauri::command]
pub fn get_transfers(
    state: State<'_, Arc<AppState>>,
) -> CmdResult<Vec<crate::transfer::TransferView>> {
    Ok(state.transfers.read().values().cloned().collect())
}

/// Bitmiş gönderimleri listeden siler.
#[tauri::command]
pub fn clear_finished_transfers(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    state.transfers.write().retain(|_, t| !t.finished);
    state.emit_transfers();
    Ok(())
}

// ------------------------------------------------------ uzak dosya gezgini

/// Bir öğrencinin dosya gezginini açar.
///
/// Gezgin **yalnızca listeler ve indirir**; yazma, silme ve çalıştırma
/// protokolde tanımlı değildir. Öğrencide gezgin açık olduğu sürece
/// görünür bir gösterge durur. Aynı anda tek öğrenci gezilebilir.
#[tauri::command]
pub async fn open_browser(state: State<'_, Arc<AppState>>, device_id: String) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    let Some(tx) = state.registry.sender(id) else {
        return Err("Cihaz bağlı değil.".into());
    };

    // Başka bir öğrenci geziliyorsa önce onun gezgini kapatılır.
    let previous = {
        let guard = state.browse.read();
        guard.as_ref().map(|s| s.device_id)
    };
    if let Some(previous) = previous {
        if previous != id {
            if let Some(old) = state.registry.sender(previous) {
                let _ = old.send(ServerMessage::BrowseEnd).await;
            }
        }
    }

    let hostname = state
        .registry
        .build_views(&state.db)
        .ok()
        .and_then(|v| {
            v.into_iter()
                .find(|d| d.device_id == id)
                .map(|d| d.hostname)
        })
        .unwrap_or_else(|| device_id.clone());

    let teacher_name = state.config.read().teacher_name.clone();
    tx.send(ServerMessage::BrowseStart { teacher_name })
        .await
        .map_err(|_| "Cihazla bağlantı kapandı.".to_string())?;

    // Oturum kurulur ve kök listesi istenir.
    {
        let mut guard = state.browse.write();
        if let Some(old) = guard.take() {
            if let Some(download) = old.download {
                download.abort();
            }
        }
        *guard = Some(crate::browse::BrowseSession::new(id, hostname));
    }
    state.db.audit(AuditKind::BrowseOpened, Some(id), None);
    emit_browse(&state);

    let request_id = Uuid::new_v4();
    let _ = tx
        .send(ServerMessage::BrowseList {
            request_id,
            path: String::new(),
        })
        .await;
    Ok(())
}

/// Gezgini kapatır ve öğrencideki göstergeyi kaldırır.
#[tauri::command]
pub async fn close_browser(state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    let session = state.browse.write().take();
    let Some(session) = session else {
        return Ok(());
    };
    if let Some(download) = session.download {
        download.abort();
    }
    if let Some(tx) = state.registry.sender(session.device_id) {
        let _ = tx.send(ServerMessage::BrowseEnd).await;
    }
    state.emit("browse-changed", Option::<crate::browse::BrowseView>::None);
    tracing::info!(device = %session.device_id, "dosya gezgini kapatıldı");
    Ok(())
}

/// Bir klasörün içeriğini ister.
///
/// Boş yol izin verilen köklerin listesini döndürür. Yolun kapsam içinde
/// olup olmadığına **öğrenci** karar verir; öğretmenin yazdığı yol kapsamı
/// genişletmez.
#[tauri::command]
pub async fn browse_list(state: State<'_, Arc<AppState>>, path: String) -> CmdResult<()> {
    let device_id = {
        let mut guard = state.browse.write();
        let Some(session) = guard.as_mut() else {
            return Err("Dosya gezgini açık değil.".into());
        };
        session.loading = true;
        session.error = None;
        session.device_id
    };
    emit_browse(&state);

    let Some(tx) = state.registry.sender(device_id) else {
        return Err("Cihaz bağlı değil.".into());
    };

    // Her listeleme denetim kaydına yazılır.
    state.db.audit(
        AuditKind::BrowseListed,
        Some(device_id),
        Some(if path.is_empty() { "(kökler)" } else { &path }),
    );

    tx.send(ServerMessage::BrowseList {
        request_id: Uuid::new_v4(),
        path,
    })
    .await
    .map_err(|_| "Cihazla bağlantı kapandı.".to_string())?;
    Ok(())
}

/// Bir dosyayı öğretmenin makinesine indirir.
///
/// Dosya, `browse_fetch` çağrılırken öğretmenin seçtiği hedef klasöre yazılır
/// (`Belgeler\OpenClass\Toplanan\<bilgisayar adı>` varsayılanı altına);
/// SHA-256 özetiyle doğrulanır. Öğrenciye indirme ayrıca bildirilir.
///
/// `target_dir`: öğretmenin indirmenin gideceği yeri seçmesidir. Geçerli bir
/// klasör değilse açıkça hata verir — yanlış yol indirmenin ortasında değil,
/// seçim anında öğrenilmeli. `None`/boş ise varsayılan indirme klasörü kullanılır.
#[tauri::command]
pub async fn browse_fetch(
    state: State<'_, Arc<AppState>>,
    path: String,
    target_dir: Option<String>,
) -> CmdResult<()> {
    // Seçilen hedef öğretmenin kendi makinesindedir; var olduğu ve klasör
    // olduğu seçim anında doğrulanır. Geçersizse varsayılana değil hataya
    // düşülür: indirme yanlış yere değil, hiç başlamamalı.
    let target = match target_dir.as_deref().map(str::trim) {
        Some(p) if !p.is_empty() => {
            let yol = std::path::PathBuf::from(p);
            if !yol.is_dir() {
                return Err(format!("Hedef klasör bulunamadı: {}", yol.display()));
            }
            Some(yol)
        }
        _ => None,
    };

    let request_id = Uuid::new_v4();
    let device_id = {
        let mut guard = state.browse.write();
        let Some(session) = guard.as_mut() else {
            return Err("Dosya gezgini açık değil.".into());
        };
        if session.download.is_some() {
            return Err("Başka bir indirme sürüyor.".into());
        }
        session.target_dir = target;
        session.pending_fetch = Some(request_id);
        session.device_id
    };

    let Some(tx) = state.registry.sender(device_id) else {
        return Err("Cihaz bağlı değil.".into());
    };

    tx.send(ServerMessage::BrowseFetch { request_id, path })
        .await
        .map_err(|_| "Cihazla bağlantı kapandı.".to_string())?;
    Ok(())
}

/// Gezginin o anki durumu.
#[tauri::command]
pub fn get_browse(state: State<'_, Arc<AppState>>) -> CmdResult<Option<crate::browse::BrowseView>> {
    Ok(state
        .browse
        .read()
        .as_ref()
        .map(crate::browse::BrowseView::from))
}

/// İndirilen dosyaların klasörünü işletim sisteminde açar.
#[tauri::command]
pub fn open_downloads_dir(app: tauri::AppHandle, state: State<'_, Arc<AppState>>) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;

    let kok = state.download_root.read().clone();
    let dir =
        crate::browse::downloads_dir(kok.as_deref()).map_err(|e| fail("Klasör bulunamadı", e))?;
    app.opener()
        .open_path(dir.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| format!("Klasör açılamadı: {e}"))
}

/// Öğretmenin seçtiği indirme klasörünü döner (seçilmemişse varsayılan).
#[tauri::command]
pub fn get_download_root(state: State<'_, Arc<AppState>>) -> CmdResult<String> {
    let kok = state.download_root.read().clone();
    let dir =
        crate::browse::downloads_dir(kok.as_deref()).map_err(|e| fail("Klasör bulunamadı", e))?;
    Ok(dir.to_string_lossy().into_owned())
}

/// İndirme klasörünü ayarlar; `None` varsayılana döner.
///
/// Klasör öğretmenin kendi makinesindedir, bu yüzden serbest yol kabul
/// edilir. Var olduğu ve klasör olduğu burada doğrulanır — yanlış yol
/// aktarımın ortasında değil, seçim anında hata vermeli.
#[tauri::command]
pub fn set_download_root(
    state: State<'_, Arc<AppState>>,
    path: Option<String>,
) -> CmdResult<String> {
    match path {
        Some(p) if !p.trim().is_empty() => {
            let yol = std::path::PathBuf::from(p);
            if !yol.is_dir() {
                return Err(format!("Klasör bulunamadı: {}", yol.display()));
            }
            // Yazılabilirlik sınaması: salt okunur bir klasör seçilirse
            // indirme ilk parçada değil, burada hata verir.
            let deneme = yol.join(".openclass-yazma-denemesi");
            std::fs::write(&deneme, b"").map_err(|e| format!("Bu klasöre yazılamıyor: {e}"))?;
            let _ = std::fs::remove_file(&deneme);

            let gosterim = yol.to_string_lossy().into_owned();
            *state.download_root.write() = Some(yol.clone());
            // Seçim kalıcıdır; konsol yeniden açıldığında da geçerlidir.
            state.config.write().download_root = Some(yol);
            state
                .save_config()
                .map_err(|e| fail("Ayarlar kaydedilemedi", e))?;
            tracing::info!(klasor = %gosterim, "indirme klasörü değişti");
            Ok(gosterim)
        }
        _ => {
            *state.download_root.write() = None;
            state.config.write().download_root = None;
            state
                .save_config()
                .map_err(|e| fail("Ayarlar kaydedilemedi", e))?;
            let dir =
                crate::browse::downloads_dir(None).map_err(|e| fail("Klasör bulunamadı", e))?;
            tracing::info!("indirme klasörü varsayılana döndü");
            Ok(dir.to_string_lossy().into_owned())
        }
    }
}

fn emit_browse(state: &Arc<AppState>) {
    let view = state
        .browse
        .read()
        .as_ref()
        .map(crate::browse::BrowseView::from);
    state.emit("browse-changed", view);
}

// -------------------------------------------------------- dosya toplama

/// Seçili öğrencilerin bilgisayarından dosya(-ları) toplar.
///
/// NetSupport'un "dosya toplama" davranışı: öğretmen bir kök (`desktop` ·
/// `documents` · `downloads`) ve bir desen (`sınav.zip`, `*.zip`) verir;
/// öğrenci o kökte eşleşen dosyaları mevcut `FileOffer` akışından gönderir.
/// `delete_source` açıksa ve gönderim öğrencide doğrulanırsa kaynak dosya
/// silinir.
///
/// `destination` metni kapalı bir kümeye çözülür ve öğrenciye snake_case
/// serileştirilir; tanınmayan değer hataya değil varsayılana (Belgeler) düşer.
#[tauri::command]
pub async fn collect_files(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
    pattern: String,
    destination: String,
    delete_source: bool,
) -> CmdResult<u32> {
    let pattern = pattern.trim();
    if pattern.is_empty() {
        return Err("Desen boş olamaz.".into());
    }

    let destination = match destination.as_str() {
        "desktop" => FileDestination::Desktop,
        "downloads" => FileDestination::Downloads,
        _ => FileDestination::Documents,
    };

    let mut sent = 0u32;
    let mut targets = Vec::with_capacity(device_ids.len());
    for raw in device_ids {
        let id = parse_id(&raw)?;
        let hostname = state.registry.hostname(id).unwrap_or_else(|| raw.clone());
        let delivered = match state.registry.sender(id) {
            Some(tx) => tx
                .send(ServerMessage::CollectRequest {
                    pattern: pattern.to_string(),
                    destination,
                    delete_source,
                })
                .await
                .is_ok(),
            None => false,
        };
        if delivered {
            state
                .db
                .audit(AuditKind::FileCollectionRequested, Some(id), None);
            sent += 1;
        }
        targets.push((id, hostname, delivered));
    }

    if sent == 0 {
        return Err("Dosya toplanacak bağlı cihaz yok.".into());
    }

    // Sonuçlar arayüzde tek tabloda izlenir (bkz. `crate::collect`).
    let kok = state.download_root.read().clone();
    let dir = crate::browse::downloads_dir(kok.as_deref())
        .map(|d| d.to_string_lossy().into_owned())
        .unwrap_or_default();
    crate::collect::start(
        &state,
        pattern.to_string(),
        destination.label().to_string(),
        dir,
        delete_source,
        targets,
    );

    tracing::info!(
        adet = sent,
        desen = %pattern,
        hedef = destination.label(),
        sil = delete_source,
        "dosya toplama isteği gönderildi"
    );
    Ok(sent)
}

/// Son dosya toplama işleminin durumu; hiç toplama yapılmadıysa `None`.
#[tauri::command]
pub fn get_collection(
    state: State<'_, Arc<AppState>>,
) -> CmdResult<Option<crate::collect::Collection>> {
    Ok(state.collection.read().clone())
}

// ------------------------------------------------------- uzaktan kapatma

/// Seçili öğrencinin bilgisayarını kapatır.
///
/// Geri dönüşü olmayan bir komut olduğu için arayüz önce onay alır; toplu
/// kapatmada komut her cihaz için ayrı çağrılır. Öğrenciye kapatmadan önce
/// kısa bir bildirim gösterilir.
#[tauri::command]
pub async fn shutdown_device(state: State<'_, Arc<AppState>>, device_id: String) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    let Some(tx) = state.registry.sender(id) else {
        return Err("Cihaz bağlı değil.".into());
    };
    tx.send(ServerMessage::ShutdownDevice)
        .await
        .map_err(|_| "Cihazla bağlantı kapandı.".to_string())?;
    state.db.audit(AuditKind::DeviceShutdown, Some(id), None);
    tracing::info!(%id, "uzaktan kapatma komutu gönderildi");
    Ok(())
}

/// 0.5.1 ile gelen komutları anlamayan ajanlar için kullanıcıya gösterilen hata.
const OLD_AGENT: &str =
    "Bu bilgisayardaki OpenClass Student sürümü bu komutu desteklemiyor (0.5.1 veya üstü gerekir).";

/// Seçili öğrencinin bilgisayarını yeniden başlatır.
///
/// Kapatma ile aynı kurallar: arayüz onay alır, toplu işlemde her cihaz için ayrı çağrılır ve
/// öğrenciye önce kısa bir bildirim gösterilir.
#[tauri::command]
pub async fn restart_device(state: State<'_, Arc<AppState>>, device_id: String) -> CmdResult<()> {
    let id = parse_id(&device_id)?;
    let Some(tx) = state.registry.sender(id) else {
        return Err("Cihaz bağlı değil.".into());
    };
    if !state
        .registry
        .supports(id, openclass_protocol::MIN_AGENT_FOR_0_5_1_COMMANDS)
    {
        return Err(OLD_AGENT.into());
    }
    tx.send(ServerMessage::RestartDevice)
        .await
        .map_err(|_| "Cihazla bağlantı kapandı.".to_string())?;
    state.db.audit(AuditKind::DeviceRestarted, Some(id), None);
    tracing::info!(%id, "uzaktan yeniden başlatma komutu gönderildi");
    Ok(())
}

/// Seçili öğrencilerde USB depolamayı (bellek, harici disk) kısıtlar ya da açar.
///
/// Dönen değer komutun gönderildiği cihaz sayısıdır; gerçek sonuç öğrencinin
/// `UsbBlockAck` cevabıyla cihaz görünümüne yansır. Kısıtlama oturuma
/// bağlıdır: bağlantı kopunca öğrenci ajanı onu kendiliğinden kaldırır.
#[tauri::command]
pub async fn block_usb(
    state: State<'_, Arc<AppState>>,
    device_ids: Vec<String>,
    block: bool,
) -> CmdResult<usize> {
    if device_ids.is_empty() {
        return Err("Cihaz seçilmedi.".into());
    }

    let mut sent = 0usize;
    let mut unsupported = 0usize;
    for raw in &device_ids {
        let id = parse_id(raw)?;
        // Kısıtlama açılırken cihaz o an bağlı olmasa da kayıt silinir; yoksa
        // yeniden bağlandığında kısıtlama kendiliğinden geri gelirdi.
        if !block {
            state.registry.update_wanted(id, |w| w.usb_blocked = false);
        }
        let Some(tx) = state.registry.sender(id) else {
            continue;
        };
        if !state
            .registry
            .supports(id, openclass_protocol::MIN_AGENT_FOR_0_5_1_COMMANDS)
        {
            unsupported += 1;
            continue;
        }
        if tx.send(ServerMessage::UsbBlock { block }).await.is_err() {
            continue;
        }
        let kind = if block {
            AuditKind::UsbBlocked
        } else {
            AuditKind::UsbUnblocked
        };
        state.db.audit(kind, Some(id), None);
        state.registry.update_wanted(id, |w| w.usb_blocked = block);
        sent += 1;
    }

    if sent == 0 {
        return Err(if unsupported > 0 {
            OLD_AGENT.into()
        } else {
            "Hiçbir cihaza ulaşılamadı.".into()
        });
    }
    tracing::info!(
        adet = sent,
        eski_surum = unsupported,
        block,
        "USB kısıtlaması gönderildi"
    );
    Ok(sent)
}

// ------------------------------------------------------- hata raporları

/// Önceki çalışmalardan kalan, henüz sorulmamış çökme kayıtları.
///
/// Kayıtlar yalnızca çökmenin nedenini taşır (bkz. `openclass_common::crash`);
/// arayüz bunları öğretmene gösterir ve **yalnızca onay verirse** gönderir.
#[tauri::command]
pub fn get_crash_reports() -> Vec<openclass_common::crash::CrashReport> {
    openclass_common::crash::pending(openclass_common::paths::App::Teacher)
        .into_iter()
        .map(|(_, report)| report)
        .collect()
}

/// Bekleyen çökme kayıtlarını siler.
///
/// Öğretmen göndermeyi kabul ettiğinde de reddettiğinde de çağrılır; aynı
/// çökme için ikinci kez sorulmaz.
#[tauri::command]
pub fn clear_crash_reports() {
    for (path, _) in openclass_common::crash::pending(openclass_common::paths::App::Teacher) {
        if let Err(err) = std::fs::remove_file(&path) {
            tracing::warn!(%err, "çökme kaydı silinemedi");
        }
    }
}

// ------------------------------------------------------ ekran görüntüsü

/// Kaydedilebilecek en büyük ekran görüntüsü.
const MAX_SCREENSHOT_BYTES: usize = 32 * 1024 * 1024;

/// Ekran görüntülerinin kaydedildiği klasör: `Resimler/OpenClass`.
fn screenshots_dir() -> anyhow::Result<std::path::PathBuf> {
    use anyhow::Context;
    let dirs = directories::UserDirs::new().context("kullanıcı klasörü belirlenemedi")?;
    let base = dirs
        .picture_dir()
        .map(std::path::Path::to_path_buf)
        .unwrap_or_else(|| dirs.home_dir().join("Pictures"));
    let dir = base.join("OpenClass");
    std::fs::create_dir_all(&dir)
        .with_context(|| format!("klasör oluşturulamadı: {}", dir.display()))?;
    Ok(dir)
}

/// Dosya adında kullanılacak parçayı güvenli hâle getirir.
///
/// Bilgisayar adı öğrencinin beyanıdır; yol ayırıcı ya da `..` içeren bir ad
/// dosyayı klasörün dışına taşıyamamalı.
fn safe_file_part(raw: &str) -> String {
    let cleaned: String = raw
        .trim()
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '-' || c == '_' {
                c
            } else {
                '_'
            }
        })
        .take(64)
        .collect();
    if cleaned.is_empty() {
        "ekran".to_string()
    } else {
        cleaned
    }
}

/// Öğretmenin o an gördüğü öğrenci ekranını PNG olarak diske kaydeder.
///
/// Görüntü arayüzdeki tuvalden gelir (bölgeler orada birleştirilir).
/// Kayıt **yalnızca öğretmenin açık komutuyla** yapılır ve denetim günlüğüne
/// yazılır; ekranlar kendiliğinden hiçbir zaman diske yazılmaz.
///
/// `stamp` dosya adındaki yerel tarih-saat parçasıdır (`2026-11-25_22-40-05`).
#[tauri::command]
pub fn save_screenshot(
    state: State<'_, Arc<AppState>>,
    device_id: String,
    hostname: String,
    stamp: String,
    png: Vec<u8>,
) -> CmdResult<String> {
    let id = parse_id(&device_id)?;
    if png.len() > MAX_SCREENSHOT_BYTES {
        return Err("Ekran görüntüsü çok büyük.".into());
    }
    if !png.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("Ekran görüntüsü geçerli bir PNG değil.".into());
    }

    let dir = screenshots_dir().map_err(|e| fail("Ekran görüntüsü klasörü açılamadı", e))?;
    let stem = format!("{}_{}", safe_file_part(&hostname), safe_file_part(&stamp));
    // Aynı saniyede ikinci kayıt öncekinin üzerine yazmasın.
    let path = (0..100)
        .map(|n| {
            if n == 0 {
                dir.join(format!("{stem}.png"))
            } else {
                dir.join(format!("{stem}_{n}.png"))
            }
        })
        .find(|p| !p.exists())
        .ok_or_else(|| "Ekran görüntüsü için boş dosya adı bulunamadı.".to_string())?;

    std::fs::write(&path, &png).map_err(|e| fail("Ekran görüntüsü kaydedilemedi", e))?;
    let shown = path.to_string_lossy().into_owned();
    state
        .db
        .audit(AuditKind::ScreenshotSaved, Some(id), Some(&hostname));
    tracing::info!(%id, dosya = %shown, "ekran görüntüsü kaydedildi");
    Ok(shown)
}

/// Ekran görüntülerinin kaydedildiği klasörü dosya yöneticisinde açar.
#[tauri::command]
pub fn open_screenshots_dir(app: tauri::AppHandle) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;

    let dir = screenshots_dir().map_err(|e| fail("Klasör bulunamadı", e))?;
    app.opener()
        .open_path(dir.to_string_lossy().to_string(), None::<&str>)
        .map_err(|e| format!("Klasör açılamadı: {e}"))
}

// ------------------------------------------------------------ güncelleme

/// Yeni sürümlerin yayımlandığı sayfa.
const RELEASES_URL: &str = "https://github.com/selmancuzdan42/openclass/releases/latest";

/// Sürüm sayfasını tarayıcıda açar.
///
/// Adres sabittir; arayüzden gelen bir adres açılmaz. Program kendini
/// güncellemez: yeni sürümü indirip kurmak öğretmenin kararıdır.
#[tauri::command]
pub fn open_release_page(app: tauri::AppHandle) -> CmdResult<()> {
    use tauri_plugin_opener::OpenerExt;

    app.opener()
        .open_url(RELEASES_URL, None::<&str>)
        .map_err(|e| format!("Sayfa açılamadı: {e}"))
}
