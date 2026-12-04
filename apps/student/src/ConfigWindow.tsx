import { useCallback, useEffect, useState } from "react";
import { listen } from "@tauri-apps/api/event";
import {
  ArrowLeft,
  Cast,
  KeyRound,
  Link2,
  Monitor,
  Moon,
  RefreshCw,
  ShieldCheck,
  Sun,
  Unlink,
} from "lucide-react";

import { api } from "./api";
import { Button, Card, Field, IconButton, TextInput, useToast } from "./components";
import { useTheme } from "./useTheme";
import type {
  AutostartState,
  ConnectionStatus,
  DiscoveredTeacher,
  StatusSnapshot,
} from "./types";

/**
 * Yapılandırma penceresi — **öğretmen/yönetici içindir**.
 *
 * Öğrenci bu pencereyi normal kullanımda görmez: ajan tepside çalışır, pencere
 * gizlidir. Burada yalnızca kurulum ayarları bulunur; durum göstergeleri de
 * ayarın işe yarayıp yaramadığını doğrulamak için vardır.
 *
 * Ekran paylaşımı göstergesi ve yardım talebi bilinçli olarak burada **değil**,
 * sistem tepsisindedir (bkz. `src-tauri/src/tray.rs`).
 */
export function ConfigWindow() {
  const { theme, toggle } = useTheme();
  const { guard, show } = useToast();
  const [snapshot, setSnapshot] = useState<StatusSnapshot | null>(null);

  const refresh = useCallback(async () => {
    try {
      setSnapshot(await api.getStatus());
    } catch {
      /* açılışta kısa süre başarısız olabilir */
    }
  }, []);

  useEffect(() => {
    void refresh();
    const id = window.setInterval(() => void refresh(), 1000);
    return () => window.clearInterval(id);
  }, [refresh]);

  useEffect(() => {
    const unlisten = [
      listen("status-changed", () => void refresh()),
      listen("sharing-changed", () => void refresh()),
      listen("paired", () => {
        show("success", "Öğretmenle eşleşildi.");
        void refresh();
      }),
      listen<string>("network-warning", (e) => show("error", e.payload)),
    ];
    return () => {
      void Promise.all(unlisten).then((fns) => fns.forEach((f) => f()));
    };
  }, [refresh, show]);

  if (!snapshot) {
    return (
      <div className="flex h-full items-center justify-center text-[12px] text-[var(--color-text-3)]">
        Başlatılıyor…
      </div>
    );
  }

  const paired = snapshot.status.kind !== "notPaired";

  // İlk kurulum: oda adı da eşleştirme de yoksa sihirbaz gösterilir.
  if (!snapshot.room && !paired) {
    return <SetupWizard snapshot={snapshot} onChanged={refresh} />;
  }

  return (
    <div className="flex h-full flex-col bg-[var(--color-canvas)]">
      <header className="flex h-[40px] shrink-0 items-center gap-2 border-b
        border-[var(--color-stroke)] bg-[var(--color-chrome)] px-3">
        <Cast size={16} className="text-[var(--color-accent)]" />
        <div className="min-w-0">
          <p className="truncate text-[12.5px] font-semibold leading-tight">
            OpenClass Öğrenci — Yapılandırma
          </p>
          <p className="truncate text-[11px] leading-tight text-[var(--color-text-2)]">
            Bu pencere öğretmen/yönetici içindir.
          </p>
        </div>
        <IconButton label="Temayı değiştir" onClick={toggle} className="ml-auto">
          {theme === "dark" ? <Sun size={15} /> : <Moon size={15} />}
        </IconButton>
      </header>

      <main className="min-h-0 flex-1 space-y-2 overflow-auto p-2.5">
        <DeviceCard snapshot={snapshot} />
        <RoomCard snapshot={snapshot} onChanged={refresh} />
        <AutostartCard />
        <StatusCard snapshot={snapshot} onRefresh={refresh} />
        {paired ? (
          <PairedCard snapshot={snapshot} onChanged={refresh} />
        ) : (
          <PairingCard onPaired={refresh} />
        )}
      </main>

      <footer className="flex shrink-0 flex-col gap-2 border-t border-[var(--color-stroke)]
        bg-[var(--color-surface)] px-3 py-2">
        <p className="text-[10.5px] leading-snug text-[var(--color-text-3)]">
          Bu pencere kapatıldığında ajan sistem tepsisinde çalışmaya devam eder.
          Öğrenci durumu ve yardım talebini oradan görür.
        </p>
        <div className="flex items-center gap-2">
          <Button
            tone="accent"
            className="ml-auto"
            onClick={() => void guard(api.hideConfigWindow())}
          >
            Kapat
          </Button>
        </div>
      </footer>
    </div>
  );
}


// -------------------------------------------------------------- ilk açılış

/**
 * İlk açılış sihirbazı.
 *
 * Yalnızca **hem** oda adı **hem** eşleştirme yokken açılır. Koşul bilerek bu
 * kadar dar: 0.1.0'dan yükselen ve zaten eşleşmiş bir ajanda oda alanı boştur,
 * daha geniş bir koşul bütün sınıfı yükseltme sonrası sihirbaz ekranına
 * düşürürdü. O cihazlarda oda `null` kalır ve öğretmen listesinde "—" görünür;
 * oda adı yapılandırma penceresinden sonradan girilebilir.
 *
 * Tek soru sorar: lab adı. Öğretmen o sınıfı açtığında bilgisayar kendiliğinden
 * bağlanır; ağda görülen konsolların sınıfları öneri olarak sunulur. Lab adı
 * yerine eşleştirme koduyla bağlanmak da buradan yapılır (`PairingCard`).
 */
function SetupWizard({
  snapshot,
  onChanged,
}: {
  snapshot: StatusSnapshot;
  onChanged: () => void;
}) {
  const { theme, toggle } = useTheme();
  const { guard } = useToast();
  const [room, setRoom] = useState("");
  const [busy, setBusy] = useState(false);
  const [withCode, setWithCode] = useState(false);
  const [teachers, setTeachers] = useState<DiscoveredTeacher[]>([]);

  // Ağdaki konsolların yönettiği sınıflar öneri olarak gösterilir.
  useEffect(() => {
    const load = () =>
      void api
        .listTeachers()
        .then(setTeachers)
        .catch(() => undefined);
    load();
    const id = window.setInterval(load, 2000);
    return () => window.clearInterval(id);
  }, []);

  const classes = teachers
    .map((t) => ({ name: (t.room || t.prefix || "").trim(), teacher: t.teacherName }))
    .filter((c) => c.name);

  async function saveRoom() {
    const temiz = room.trim();
    if (!temiz) return;
    setBusy(true);
    const ok = await guard(api.setRoom(temiz), `Lab adı kaydedildi: ${temiz}`);
    setBusy(false);
    if (ok !== undefined) onChanged();
  }

  return (
    <div className="flex h-full flex-col bg-[var(--color-canvas)]">
      <header
        className="relative flex shrink-0 items-center gap-3 border-b border-[var(--color-stroke)]
          bg-gradient-to-br from-[var(--color-accent-soft)] to-[var(--color-surface)] px-4 py-4"
      >
        <span
          className="flex size-[42px] shrink-0 items-center justify-center rounded-[10px]
            bg-[var(--color-accent)] text-white shadow-sm"
        >
          <Cast size={22} />
        </span>
        <div className="min-w-0 flex-1">
          <p className="truncate text-[16px] font-semibold leading-tight tracking-tight">
            OpenClass'a hoş geldiniz
          </p>
          <p className="truncate text-[12px] text-[var(--color-text-2)]">
            Bu bilgisayarı sınıfa bağlayalım.
          </p>
        </div>
        <IconButton label="Temayı değiştir" onClick={toggle} className="self-start">
          {theme === "dark" ? <Sun size={15} /> : <Moon size={15} />}
        </IconButton>
      </header>

      <main className="min-h-0 flex-1 space-y-3 overflow-auto p-4">
        <div
          className="flex items-center gap-2 rounded-lg border border-[var(--color-stroke)]
            bg-[var(--color-surface)] px-3 py-2"
        >
          <Monitor size={15} className="shrink-0 text-[var(--color-text-3)]" />
          <span className="text-[11.5px] text-[var(--color-text-2)]">Bu bilgisayarın adı</span>
          <span className="ml-auto truncate font-mono text-[12px] font-semibold">
            {snapshot.hostname}
          </span>
        </div>

        {!withCode ? (
          <section
            className="space-y-3 rounded-lg border border-[var(--color-stroke)]
              bg-[var(--color-surface)] p-3.5"
          >
            <div>
              <h2 className="text-[14px] font-semibold tracking-tight">
                Bu bilgisayar hangi laboratuvarda?
              </h2>
              <p className="mt-1 text-[11.5px] leading-relaxed text-[var(--color-text-2)]">
                Aynı laboratuvardaki bütün bilgisayarlara <strong>aynı adı</strong> yazın. Öğretmen
                o sınıfı açtığında bu bilgisayar kendiliğinden bağlanır.
              </p>
            </div>

            <TextInput
              className="!h-[42px] w-full !text-[15px]"
              value={room}
              maxLength={64}
              autoFocus
              aria-label="Lab adı"
              placeholder="Örnek: LAB1"
              onChange={(e) => setRoom(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === "Enter") void saveRoom();
              }}
            />

            {classes.length > 0 && (
              <div>
                <p className="mb-1.5 text-[11px] text-[var(--color-text-3)]">
                  Ağda şu an açık olan sınıflar — biri sizinkiyse tıklayın:
                </p>
                <div className="flex flex-wrap gap-1.5">
                  {classes.map((c) => {
                    const active = room.trim().toLocaleUpperCase("tr") === c.name.toLocaleUpperCase("tr");
                    return (
                      <button
                        key={`${c.name}/${c.teacher}`}
                        type="button"
                        onClick={() => setRoom(c.name)}
                        className={`flex items-center gap-1.5 rounded-full border px-2.5 py-1
                          text-[11.5px] transition-colors ${
                            active
                              ? "border-[var(--color-accent)] bg-[var(--color-accent-soft)] text-[var(--color-accent)]"
                              : `border-[var(--color-stroke-strong)] hover:border-[var(--color-accent)]
                                 hover:text-[var(--color-accent)]`
                          }`}
                      >
                        <strong className="font-semibold">{c.name}</strong>
                        <span className="text-[var(--color-text-3)]">{c.teacher}</span>
                      </button>
                    );
                  })}
                </div>
              </div>
            )}

            <Button
              tone="accent"
              className="!h-[36px] w-full"
              disabled={!room.trim() || busy}
              onClick={() => void saveRoom()}
            >
              {busy ? "Kaydediliyor…" : "Kaydet ve bağlan"}
            </Button>
          </section>
        ) : (
          <PairingCard onPaired={onChanged} />
        )}

        <div className="flex items-center justify-between gap-2 px-0.5">
          <button
            type="button"
            onClick={() => setWithCode(!withCode)}
            className="flex items-center gap-1.5 text-[11.5px] font-medium text-[var(--color-accent)]
              hover:underline"
          >
            {withCode ? (
              <>
                <ArrowLeft size={13} /> Lab adıyla bağla
              </>
            ) : (
              <>
                <KeyRound size={13} /> Bunun yerine eşleştirme koduyla bağla
              </>
            )}
          </button>
          <button
            type="button"
            title="Lab adı sonradan tepsi simgesinden açılan bu pencereden girilebilir"
            onClick={() => void guard(api.hideConfigWindow())}
            className="text-[11.5px] text-[var(--color-text-3)] hover:text-[var(--color-text)]
              hover:underline"
          >
            Sonra ayarla
          </button>
        </div>
      </main>

      <footer className="shrink-0 border-t border-[var(--color-stroke)]
        bg-[var(--color-surface)] px-4 py-2.5">
        <p className="text-[10.5px] leading-snug text-[var(--color-text-3)]">
          Kurulum bitince bu pencere kapanabilir; program saatin yanındaki simgede çalışmaya
          devam eder. Ekran paylaşımı her zaman öğrenciye gösterilir.
        </p>
      </footer>
    </div>
  );
}

// ------------------------------------------------------------ otomatik başlatma

function AutostartCard() {
  const { guard } = useToast();
  const [autostart, setAutostart] = useState<AutostartState | null>(null);

  const load = useCallback(async () => {
    try {
      setAutostart(await api.getAutostart());
    } catch {
      /* yok sayılır */
    }
  }, []);

  useEffect(() => {
    void load();
  }, [load]);

  if (!autostart?.supported) return null;

  return (
    <Card title="Otomatik başlatma">
      <label className="flex cursor-pointer items-start gap-2.5 px-3 py-2.5">
        <input
          type="checkbox"
          checked={autostart.enabled}
          onChange={async (e) => {
            const ok = await guard(
              api.setAutostart(e.target.checked),
              e.target.checked
                ? "Windows açılışında başlayacak."
                : "Otomatik başlatma kapatıldı.",
            );
            if (ok !== undefined) await load();
          }}
          className="mt-0.5 accent-[var(--color-accent)]"
        />
        <span className="min-w-0">
          <span className="block text-[12px] font-medium">
            Windows açılışında ajanı başlat
          </span>
          <span className="block text-[11px] text-[var(--color-text-3)]">
            İlk kurulumda kendiliğinden açılır. Windows Görev Zamanlayıcı'ya
            “OpenClass Student” adıyla kaydedilir; gizlenmez. Kapatırsanız
            kapalı kalır.
          </span>
        </span>
      </label>
    </Card>
  );
}

// -------------------------------------------------------------------- cihaz

function DeviceCard({ snapshot }: { snapshot: StatusSnapshot }) {
  return (
    <Card title="Bu bilgisayar">
      <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 px-3 py-2.5 text-[11.5px]">
        <dt className="text-[var(--color-text-3)]">Bilgisayar adı</dt>
        <dd data-selectable className="font-medium">
          {snapshot.hostname}
        </dd>
        <dt className="text-[var(--color-text-3)]">Cihaz kimliği</dt>
        <dd data-selectable className="truncate font-mono text-[10.5px]">
          {snapshot.deviceId}
        </dd>
        <dt className="text-[var(--color-text-3)]">Sürüm</dt>
        <dd className="tabular-nums">{snapshot.appVersion}</dd>
        <dt className="text-[var(--color-text-3)]">Ekran yakalama</dt>
        <dd className={snapshot.captureSupported ? "" : "text-[var(--color-warn)]"}>
          {snapshot.captureSupported ? "Destekleniyor" : "Bu sistemde desteklenmiyor"}
        </dd>
      </dl>
    </Card>
  );
}

// ----------------------------------------------------------------------- oda

/**
 * Laboratuvar/oda adı — sihirbaz atlandıysa veya oda değiştiyse buradan girilir.
 *
 * 0.1.0'dan yükselen cihazlarda bu alan boş gelir; öğretmen listesinde "—"
 * görünür. Değer burada girilince bir sonraki bağlantıda öğretmene bildirilir.
 */
function RoomCard({
  snapshot,
  onChanged,
}: {
  snapshot: StatusSnapshot;
  onChanged: () => void;
}) {
  const { guard } = useToast();
  const [room, setRoom] = useState(snapshot.room ?? "");
  const [busy, setBusy] = useState(false);

  // Dışarıdan değişirse (sihirbaz, başka pencere) alan tazelensin.
  useEffect(() => {
    setRoom(snapshot.room ?? "");
  }, [snapshot.room]);

  const degisti = room.trim() !== (snapshot.room ?? "");

  async function kaydet() {
    setBusy(true);
    const ok = await guard(
      api.setRoom(room.trim()),
      room.trim() ? `Lab adı kaydedildi: ${room.trim()}` : "Lab adı temizlendi.",
    );
    setBusy(false);
    if (ok !== undefined) onChanged();
  }

  return (
    <Card title="Lab adı">
      <div className="space-y-2 px-3 py-2.5">
        <p className="text-[11px] leading-relaxed text-[var(--color-text-2)]">
          Öğretmen konsolu bilgisayarları bu ada göre gruplar. Aynı
          laboratuvardaki bütün bilgisayarlara aynı adı yazın.
        </p>
        <div className="flex items-end gap-2">
          <div className="flex-1">
            <Field label="Lab adı">
              <TextInput
                className="w-full"
                value={room}
                maxLength={64}
                placeholder="Lab 1"
                onChange={(e) => setRoom(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === "Enter" && degisti) void kaydet();
                }}
              />
            </Field>
          </div>
          <Button tone="accent" disabled={!degisti || busy} onClick={() => void kaydet()}>
            Kaydet
          </Button>
        </div>
      </div>
    </Card>
  );
}

// -------------------------------------------------------------------- durum

function StatusCard({
  snapshot,
  onRefresh,
}: {
  snapshot: StatusSnapshot;
  onRefresh: () => void;
}) {
  const { guard } = useToast();
  const { text, dot } = describeStatus(snapshot.status);

  return (
    <Card title="Bağlantı durumu">
      <div className="flex items-start gap-2.5 px-3 py-2.5">
        <span className={`mt-1 size-[9px] shrink-0 rounded-full ${dot}`} />
        <div className="min-w-0 flex-1">
          <p className="text-[12.5px] font-medium leading-tight">{text}</p>
          {snapshot.scopeHint && (
            // Konsol ağda ama bu bilgisayar sınıfına uymuyor: nedeni açıkça yazılır.
            <p className="mt-1 rounded bg-[var(--color-warn)]/10 px-2 py-1.5 text-[11.5px]
              leading-relaxed text-[var(--color-text)]">
              {snapshot.scopeHint}
            </p>
          )}
          <p className="mt-0.5 flex items-center gap-1.5 text-[11px] text-[var(--color-text-3)]">
            <Monitor size={11} />
            {snapshot.sharing.active
              ? `Ekran paylaşılıyor · ${snapshot.sharing.backend ?? ""}`
              : snapshot.sharing.error
                ? snapshot.sharing.error
                : "Ekran paylaşımı kapalı"}
          </p>
        </div>
        <IconButton
          label="Yeniden bağlan"
          onClick={async () => {
            await guard(api.reconnectNow());
            onRefresh();
          }}
        >
          <RefreshCw size={14} />
        </IconButton>
      </div>
    </Card>
  );
}

function describeStatus(status: ConnectionStatus): { text: string; dot: string } {
  switch (status.kind) {
    case "notPaired":
      return { text: "Eşleştirilmedi", dot: "bg-[var(--color-text-3)]" };
    case "connecting":
      return { text: "Bağlanıyor…", dot: "bg-[var(--color-warn)]" };
    case "pairing":
      return { text: "Eşleştiriliyor…", dot: "bg-[var(--color-warn)]" };
    case "connected":
      return { text: `Bağlı — ${status.teacherName}`, dot: "bg-[var(--color-ok)]" };
    case "disconnected":
      return {
        text: status.reason ?? `Bağlantı yok · ${status.retryInSecs} sn sonra denenecek`,
        dot: "bg-[var(--color-danger)]",
      };
  }
}

// --------------------------------------------------------------- eşleşmişse

function PairedCard({
  snapshot,
  onChanged,
}: {
  snapshot: StatusSnapshot;
  onChanged: () => void;
}) {
  const { guard } = useToast();
  const [manual, setManual] = useState(snapshot.manualAddress ?? "");

  return (
    <Card title="Eşleşilen öğretmen">
      <div className="space-y-3 px-3 py-2.5">
        <dl className="grid grid-cols-[auto_1fr] gap-x-3 gap-y-1 text-[11.5px]">
          <dt className="text-[var(--color-text-3)]">Öğretmen</dt>
          <dd className="font-medium">{snapshot.pairedTeacherName ?? "—"}</dd>
          <dt className="text-[var(--color-text-3)]">Adres</dt>
          <dd data-selectable className="font-mono text-[10.5px]">
            {snapshot.pairedTeacherAddress ?? "—"}
          </dd>
        </dl>

        <Field
          label="Sabit öğretmen adresi"
          hint="Ağ keşfi çalışmıyorsa öğretmenin IP adresini buraya yazın."
        >
          <TextInput
            className="w-full"
            value={manual}
            onChange={(e) => setManual(e.target.value)}
            placeholder="192.168.1.10:7643"
          />
        </Field>

        <div className="flex gap-2">
          <Button
            onClick={async () => {
              await guard(api.setManualAddress(manual.trim() || null), "Adres kaydedildi.");
              onChanged();
            }}
          >
            Kaydet
          </Button>
          <Button
            tone="danger"
            className="ml-auto"
            onClick={async () => {
              await guard(api.unpair(), "Eşleştirme kaldırıldı.");
              onChanged();
            }}
          >
            <Unlink size={13} /> Eşleştirmeyi kaldır
          </Button>
        </div>
      </div>
    </Card>
  );
}

// ------------------------------------------------------------- eşleştirme

function PairingCard({ onPaired }: { onPaired: () => void }) {
  const { guard } = useToast();
  const [teachers, setTeachers] = useState<DiscoveredTeacher[]>([]);
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [manual, setManual] = useState("");
  const [code, setCode] = useState("");
  const [busy, setBusy] = useState(false);

  const load = useCallback(async () => {
    try {
      const list = await api.listTeachers();
      setTeachers(list);
      setSelectedId((current) => current ?? list[0]?.teacherId ?? null);
    } catch {
      /* yok sayılır */
    }
  }, []);

  useEffect(() => {
    void load();
    const id = window.setInterval(() => void load(), 2000);
    return () => window.clearInterval(id);
  }, [load]);

  async function submit() {
    setBusy(true);
    const ok = await guard(
      api.pairWithTeacher({
        teacherId: manual.trim() ? undefined : (selectedId ?? undefined),
        address: manual.trim() || undefined,
        code,
      }),
    );
    setBusy(false);
    if (ok !== undefined) {
      setCode("");
      onPaired();
    }
  }

  return (
    <Card title="Öğretmen konsoluyla eşleştir">
      <div className="space-y-3 px-3 py-2.5">
        <p className="text-[11.5px] text-[var(--color-text-2)]">
          Öğretmen konsolunda <strong>Cihaz Eşleştir</strong>'e basın ve ekranda beliren
          6 haneli kodu buraya girin. Bu işlem bilgisayar başına bir kez yapılır.
        </p>

        <div>
          <p className="mb-1.5 text-[11px] font-medium text-[var(--color-text-2)]">
            Ağda bulunan öğretmenler {teachers.length === 0 && "(aranıyor…)"}
          </p>
          {teachers.length === 0 ? (
            <p className="rounded border border-dashed border-[var(--color-stroke-strong)] px-3 py-3
              text-center text-[11px] text-[var(--color-text-3)]">
              Henüz öğretmen konsolu görünmüyor. Aşağıdan adresi elle girebilirsiniz.
            </p>
          ) : (
            <div className="space-y-1">
              {teachers.map((t) => {
                const active = selectedId === t.teacherId && !manual.trim();
                return (
                  <label
                    key={t.teacherId}
                    className={`flex cursor-pointer items-start gap-2 rounded border px-2.5 py-2
                      ${
                        active
                          ? "border-[var(--color-accent-border)] bg-[var(--color-accent-soft)]"
                          : "border-[var(--color-stroke)] hover:bg-[var(--color-surface-2)]"
                      }`}
                  >
                    <input
                      type="radio"
                      name="teacher"
                      checked={active}
                      onChange={() => {
                        setSelectedId(t.teacherId);
                        setManual("");
                      }}
                      className="mt-0.5 accent-[var(--color-accent)]"
                    />
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-[12px] font-medium">{t.teacherName}</span>
                      <span className="block truncate font-mono text-[10.5px] text-[var(--color-text-3)]">
                        {t.host}:{t.controlPort}
                      </span>
                      <span className="mt-0.5 flex items-center gap-1 truncate font-mono text-[10px]
                        text-[var(--color-text-3)]">
                        <ShieldCheck size={10} />
                        {t.fingerprintHex.slice(0, 23)}…
                      </span>
                    </span>
                  </label>
                );
              })}
            </div>
          )}
        </div>

        <Field label="Veya öğretmen adresini elle girin">
          <TextInput
            className="w-full"
            value={manual}
            onChange={(e) => setManual(e.target.value)}
            placeholder="192.168.1.10"
          />
        </Field>

        <Field label="Eşleştirme kodu">
          <TextInput
            className="!h-[44px] w-full text-center font-mono !text-[24px] tracking-[0.3em]"
            value={code}
            onChange={(e) => setCode(e.target.value.replace(/\D/g, "").slice(0, 6))}
            inputMode="numeric"
            placeholder="123456"
          />
        </Field>

        <Button
          tone="accent"
          className="w-full"
          disabled={busy || code.length < 6 || (!selectedId && !manual.trim())}
          onClick={submit}
        >
          <Link2 size={14} /> {busy ? "Eşleştiriliyor…" : "Eşleştir ve Bağlan"}
        </Button>
      </div>
    </Card>
  );
}
