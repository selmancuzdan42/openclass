/**
 * Rust komutlarının tip güvenli sarmalayıcıları.
 *
 * Her çağrı hata durumunda Rust tarafından gelen **Türkçe** metni fırlatır;
 * arayüz bu metni doğrudan kullanıcıya gösterebilir.
 */
import { invoke } from "@tauri-apps/api/core";

import type {
  CrashReport,
  AuditEntry,
  BroadcastInfo,
  DeviceGroup,
  DeviceView,
  CollectionView,
  FileDestination,
  UpdateInfo,
  BrowseView,
  InputEvent,
  TransferView,
  PairingInfo,
  Quality,
  ServerInfo,
} from "./types";

/**
 * Adları karşılaştırma için tek biçime indirger (Rust'taki `fold_name` ile
 * aynı kural): büyük/küçük harf ayrımı kalkar ve Türkçe'nin dört "i" harfi
 * tek harf sayılır. `Bilişim` ile `BİLİŞİM` aynı ad olur.
 */
export function foldName(text: string | null | undefined): string {
  return (text ?? "").trim().replace(/[İIı]/g, "i").toLowerCase();
}

/** `invoke` hatalarını her zaman `Error` nesnesine çevirir. */
async function call<T>(cmd: string, args?: Record<string, unknown>): Promise<T> {
  try {
    return await invoke<T>(cmd, args);
  } catch (err) {
    throw new Error(typeof err === "string" ? err : `Beklenmeyen hata: ${String(err)}`);
  }
}

export const api = {
  searchDevices: (query: string) => call<DeviceView[]>("search_devices", { query }),
  setDisplayName: (deviceId: string, name: string | null) =>
    call<void>("set_display_name", { deviceId, name }),
  revokeDevice: (deviceId: string) => call<void>("revoke_device", { deviceId }),
  authorizeDevice: (deviceId: string) => call<void>("authorize_device", { deviceId }),

  startPairing: () => call<PairingInfo>("start_pairing"),
  cancelPairing: () => call<void>("cancel_pairing"),
  getPairing: () => call<PairingInfo | null>("get_pairing"),


  startScreenStreams: (deviceIds: string[], quality: Quality) =>
    call<number>("start_screen_streams", { deviceIds, quality }),
  stopScreenStreams: (deviceIds: string[]) =>
    call<void>("stop_screen_streams", { deviceIds }),
  focusDevice: (deviceId: string) => call<void>("focus_device", { deviceId }),
  unfocusDevices: () => call<void>("unfocus_devices"),

  sendNotice: (deviceIds: string[], title: string, body: string) =>
    call<number>("send_notice", { deviceIds, title, body }),
  blockInternet: (deviceIds: string[], block: boolean) =>
    call<number>("block_internet", { deviceIds, block }),
  clearHelpRequest: (deviceId: string) => call<void>("clear_help_request", { deviceId }),

  startKeyMonitor: (deviceId: string) =>
    call<void>("start_key_monitor", { deviceId }),
  stopKeyMonitor: (deviceId: string) =>
    call<void>("stop_key_monitor", { deviceId }),

  getServerInfo: () => call<ServerInfo>("get_server_info"),
  updateSettings: (settings: {
    teacherName?: string;
    className?: string;
    extraDiscoveryHosts?: string[];
    setupCompleted?: boolean;
    /** Boş metin "bütün laboratuvarlar" demektir. */
    activeRoom?: string;
    /** Boş metin "ön ek süzmesi yok" demektir. */
    activePrefix?: string;
    askAtStartup?: boolean;
  }) => call<void>("update_settings", settings),
  getAuditLog: (limit?: number) => call<AuditEntry[]>("get_audit_log", { limit }),

  listGroups: () => call<DeviceGroup[]>("list_groups"),
  saveGroup: (name: string, prefix: string) => call<void>("save_group", { name, prefix }),
  deleteGroup: (name: string) => call<void>("delete_group", { name }),

  frameBaseUrl: () => call<string>("frame_base_url"),

  startRemoteControl: (deviceId: string) =>
    call<void>("start_remote_control", { deviceId }),
  stopRemoteControl: () => call<void>("stop_remote_control"),
  sendRemoteInput: (events: InputEvent[]) => call<void>("send_remote_input", { events }),

  startBroadcast: (fullscreen: boolean) =>
    call<BroadcastInfo>("start_broadcast", { fullscreen }),
  openBrowser: (deviceId: string) => call<void>("open_browser", { deviceId }),
  closeBrowser: () => call<void>("close_browser"),
  browseList: (path: string) => call<void>("browse_list", { path }),
  browseFetch: (path: string, targetDir: string | null) =>
    call<void>("browse_fetch", { path, targetDir }),
  getBrowse: () => call<BrowseView | null>("get_browse"),
  openDownloadsDir: () => call<void>("open_downloads_dir"),
  getDownloadRoot: () => call<string>("get_download_root"),
  /** `null` varsayılan klasöre döner. Dönen değer yürürlükteki klasördür. */
  setDownloadRoot: (path: string | null) => call<string>("set_download_root", { path }),

  /** Dosyaları sırayla bütün hedeflere gönderir; kuyruğa alınan dosya sayısını döner. */
  sendFiles: (
    deviceIds: string[],
    paths: string[],
    destination: FileDestination,
    subpath: string | null,
  ) => call<number>("send_files", { deviceIds, paths, destination, subpath }),
  collectFiles: (
    deviceIds: string[],
    pattern: string,
    destination: FileDestination,
    deleteSource: boolean,
  ) => call<number>("collect_files", { deviceIds, pattern, destination, deleteSource }),
  /** Son dosya toplama işleminin durumu. */
  getCollection: () => call<CollectionView | null>("get_collection"),
  /** Sürüm sayfasını tarayıcıda açar. */
  openReleasePage: () => call<void>("open_release_page"),
  shutdownDevice: (deviceId: string) => call<void>("shutdown_device", { deviceId }),
  getTransfers: () => call<TransferView[]>("get_transfers"),
  clearFinishedTransfers: () => call<void>("clear_finished_transfers"),

  lockDevices: (deviceIds: string[], message: string) =>
    call<number>("lock_devices", { deviceIds, message }),
  unlockDevices: (deviceIds: string[]) => call<number>("unlock_devices", { deviceIds }),
  stopBroadcast: () => call<void>("stop_broadcast"),
  /** Seçili öğrencinin ekranını sınıfın geri kalanına gösterir. */
  showStudentScreen: (deviceId: string, fullscreen: boolean) =>
    call<BroadcastInfo>("show_student_screen", { deviceId, fullscreen }),
  restartDevice: (deviceId: string) => call<void>("restart_device", { deviceId }),
  /** USB bellekleri kısıtlar (`true`) ya da açar (`false`). */
  blockUsb: (deviceIds: string[], block: boolean) =>
    call<number>("block_usb", { deviceIds, block }),
  /** PNG'yi `Resimler/OpenClass` altına kaydeder; kaydedilen yolu döner. */
  saveScreenshot: (deviceId: string, hostname: string, stamp: string, png: number[]) =>
    call<string>("save_screenshot", { deviceId, hostname, stamp, png }),
  openScreenshotsDir: () => call<void>("open_screenshots_dir"),
  getCrashReports: () => call<CrashReport[]>("get_crash_reports"),
  clearCrashReports: () => call<void>("clear_crash_reports"),
  getBroadcast: () => call<BroadcastInfo | null>("get_broadcast"),
};

/** Hata raporlarının gönderildiği Google Formu ve alan kimlikleri. */
const CRASH_FORM =
  "https://docs.google.com/forms/d/e/1FAIpQLSdqyvw5wbnXxoVRntr1lOZjDdb4GrQKgQvxYoUYYqiRWu_MDQ/formResponse";
const CRASH_FIELDS = {
  app: "entry.385931088",
  version: "entry.1231105771",
  os: "entry.221690634",
  message: "entry.1997693040",
  location: "entry.1559326142",
  at: "entry.1842019925",
};

/**
 * Bir çökme kaydını gönderir. Yalnızca öğretmen onay verdikten sonra çağrılır.
 *
 * Form başka bir kökende olduğu için yanıt okunamaz (`no-cors`); ağ hatası
 * dışında başarılı sayılır.
 */
export async function sendCrashReport(report: CrashReport): Promise<void> {
  const body = new URLSearchParams({
    [CRASH_FIELDS.app]: report.app,
    [CRASH_FIELDS.version]: report.version,
    [CRASH_FIELDS.os]: report.os,
    [CRASH_FIELDS.message]: report.message,
    [CRASH_FIELDS.location]: report.location,
    [CRASH_FIELDS.at]: new Date(report.at * 1000).toISOString(),
  });
  await fetch(CRASH_FORM, { method: "POST", mode: "no-cors", body });
}

/** Denetim kaydı türlerinin Türkçe karşılıkları. */
export const AUDIT_LABELS: Record<string, string> = {
  device_paired: "Cihaz eşleştirildi",
  remote_control_started: "Uzaktan kontrol başladı",
  remote_control_stopped: "Uzaktan kontrol bitti",
  screen_locked: "Ekran kilitlendi",
  screen_unlocked: "Ekran kilidi kaldırıldı",
  file_sent: "Dosya gönderildi",
  browse_opened: "Dosya gezgini açıldı",
  browse_listed: "Klasör listelendi",
  file_downloaded: "Dosya indirildi",
  internet_blocked: "İnternet engellendi",
  internet_unblocked: "İnternet açıldı",
  device_rejected: "Eşleştirme reddedildi",
  device_revoked: "Cihaz yetkisi kaldırıldı",
  device_connected: "Cihaz bağlandı",
  device_disconnected: "Cihaz ayrıldı",
  auth_failed: "Kimlik doğrulama başarısız",
  screen_stream_started: "Ekran yayını başladı",
  screen_stream_stopped: "Ekran yayını durdu",
  notice_sent: "Mesaj gönderildi",
  help_requested: "Yardım talebi",
  file_collection_requested: "Dosya toplama istendi",
  device_shutdown: "Bilgisayar kapatıldı",
  device_restarted: "Bilgisayar yeniden başlatıldı",
  screenshot_saved: "Ekran görüntüsü kaydedildi",
  student_screen_shown: "Öğrenci ekranı sınıfa gösterildi",
  usb_blocked: "USB kısıtlandı",
  usb_unblocked: "USB açıldı",
};

export function formatTime(unixSeconds: number): string {
  if (!unixSeconds) return "—";
  return new Date(unixSeconds * 1000).toLocaleTimeString("tr-TR", {
    hour: "2-digit",
    minute: "2-digit",
    second: "2-digit",
  });
}

export function formatDuration(sinceUnixSeconds: number): string {
  if (!sinceUnixSeconds) return "—";
  const total = Math.max(0, Math.floor(Date.now() / 1000) - sinceUnixSeconds);
  const h = Math.floor(total / 3600);
  const m = Math.floor((total % 3600) / 60);
  const s = total % 60;
  if (h > 0) return `${h} sa ${m} dk`;
  if (m > 0) return `${m} dk ${s} sn`;
  return `${s} sn`;
}

// ------------------------------------------------------------ güncelleme

const LATEST_RELEASE = "https://api.github.com/repos/selmancuzdan42/openclass/releases/latest";

/** `v0.5.3` → `[0, 5, 3]`; sayı olmayan parçalar sıfır sayılır. */
function versionParts(text: string): number[] {
  return text
    .trim()
    .replace(/^v/i, "")
    .split(/[.+-]/)
    .slice(0, 3)
    .map((p) => Number.parseInt(p, 10) || 0);
}

/** `a`, `b`'den yeni mi? */
export function isNewerVersion(a: string, b: string): boolean {
  const [x, y] = [versionParts(a), versionParts(b)];
  for (let i = 0; i < 3; i++) {
    if ((x[i] ?? 0) !== (y[i] ?? 0)) return (x[i] ?? 0) > (y[i] ?? 0);
  }
  return false;
}

/**
 * GitHub'da kurulu olandan yeni bir sürüm var mı?
 *
 * Yalnızca sürüm bilgisi okunur; hiçbir şey indirilmez ve kurulmaz. İnternet
 * yoksa ya da yanıt beklenen biçimde değilse hata fırlatır.
 */
export async function checkForUpdate(current: string): Promise<UpdateInfo | null> {
  const response = await fetch(LATEST_RELEASE, {
    headers: { Accept: "application/vnd.github+json" },
  });
  if (!response.ok) throw new Error(`Sürüm bilgisi alınamadı (HTTP ${response.status}).`);
  const data = (await response.json()) as { tag_name?: unknown; body?: unknown };
  if (typeof data.tag_name !== "string") throw new Error("Sürüm bilgisi okunamadı.");
  if (!isNewerVersion(data.tag_name, current)) return null;
  return {
    version: data.tag_name.replace(/^v/i, ""),
    // Notlar Markdown yazılır; düz metin gösterildiği için işaretler ayıklanır.
    notes:
      typeof data.body === "string"
        ? data.body
            .slice(0, 4000)
            .replace(/^#+\s*/gm, "")
            .replace(/\*\*/g, "")
            .trim()
        : "",
  };
}
