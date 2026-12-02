//! Windows Güvenlik Duvarı'nda ajanın kendi iznini ekleme.
//!
//! Öğretmen konsolu öğrencileri bir UDP yayınıyla arar; ajan bu yayını
//! duyabilmek için gelen bağlantı iznine ihtiyaç duyar. Windows bu izni ilk
//! çalıştırmada bir pencereyle sorar, ama pencere her bilgisayarda çıkmaz:
//! bildirimler kapalı olabilir ya da biri daha önce "İptal" demiş olabilir —
//! o durumda Windows programa bir **engelleme** kuralı yazar ve bir daha
//! sormaz. Böyle bir bilgisayar konsolda hiç görünmez ve nedeni anlaşılmaz.
//!
//! Ajan zaten yönetici olarak çalıştığı için iznini kendisi ekler. Kural
//! yalnızca bu programın dosyasına aittir, standart adla (`OpenClass
//! Student`) görünür ve Windows'un kendi arayüzünden kaldırılabilir.

/// Kuralın Windows Güvenlik Duvarı'ndaki adı.
#[cfg_attr(not(windows), allow(dead_code))]
const RULE_NAME: &str = "OpenClass Student";

/// İzin yoksa ekler. Açılışta bir kez, arka planda çağrılır.
///
/// `netsh` çağrıları birkaç yüz milisaniye sürer; açılışı bekletmemek için
/// çağıran taraf ayrı bir iş parçacığı kullanır.
pub fn ensure_allowed() {
    #[cfg(windows)]
    {
        let Ok(exe) = std::env::current_exe() else {
            return;
        };
        let exe = exe.to_string_lossy().into_owned();

        // Kural bu dosya için zaten varsa dokunulmaz.
        if let Ok(listing) = netsh(&[
            "advfirewall",
            "firewall",
            "show",
            "rule",
            &format!("name={RULE_NAME}"),
            "verbose",
        ]) {
            if rule_covers(&listing, &exe) {
                return;
            }
        }

        // Bu dosyaya ait eski kurallar silinir: Windows'un "İptal" sonrası
        // yazdığı engelleme kuralı izin kuralından üstündür ve durdukça ajan
        // konsolun aramasını duyamaz. Kural yoksa komut hata döner; önemsizdir.
        let _ = netsh(&[
            "advfirewall",
            "firewall",
            "delete",
            "rule",
            "name=all",
            &format!("program={exe}"),
        ]);
        let _ = netsh(&[
            "advfirewall",
            "firewall",
            "delete",
            "rule",
            &format!("name={RULE_NAME}"),
        ]);

        match netsh(&[
            "advfirewall",
            "firewall",
            "add",
            "rule",
            &format!("name={RULE_NAME}"),
            "dir=in",
            "action=allow",
            &format!("program={exe}"),
            "enable=yes",
            "profile=any",
        ]) {
            Ok(_) => tracing::info!("güvenlik duvarı izni eklendi"),
            // Yönetici yetkisi alınamadıysa eklenemez; Windows'un kendi
            // sorusuna kalır.
            Err(err) => tracing::warn!(hata = %err, "güvenlik duvarı izni eklenemedi"),
        }
    }
}

/// `netsh ... show rule verbose` çıktısı, kuralın bu dosyayı kapsadığını
/// gösteriyor mu?
///
/// Çıktı Windows'un diline göre değişir; dile bağlı başlıklara değil,
/// dosya yolunun kendisine bakılır. Karşılaştırma büyük/küçük harfe
/// duyarsızdır: Windows yolları öyledir.
#[cfg_attr(not(windows), allow(dead_code))]
fn rule_covers(listing: &str, exe: &str) -> bool {
    !exe.is_empty() && listing.to_lowercase().contains(&exe.to_lowercase())
}

#[cfg(windows)]
fn netsh(args: &[&str]) -> Result<String, String> {
    match std::process::Command::new("netsh").args(args).output() {
        Ok(out) if out.status.success() => Ok(String::from_utf8_lossy(&out.stdout).into_owned()),
        Ok(out) => Err(format!(
            "netsh başarısız (kod: {:?}): {}",
            out.status.code(),
            String::from_utf8_lossy(&out.stdout).trim()
        )),
        Err(err) => Err(format!("netsh çalıştırılamadı: {err}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kural_dosya_yoluna_gore_taninir() {
        let exe = r"C:\Program Files\OpenClass Student\OpenClass-Student.exe";
        let listing = "Rule Name: OpenClass Student\r\nProgram: c:\\program files\\openclass student\\openclass-student.exe\r\n";
        assert!(rule_covers(listing, exe));
        // Program taşınmış: eski kural yeni dosyayı kapsamaz, yenisi eklenir.
        assert!(!rule_covers(listing, r"D:\OpenClass-Student.exe"));
        assert!(!rule_covers("", exe));
    }
}
