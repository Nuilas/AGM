# Windows başlangıç ve sahiplik düzeltmesi — 0.5.2

## Doğrulanan sorun

Windows’ta AIO veri dizini `BUILTIN\Administrators` sahibiyle oluşturulmuş, mevcut kullanıcıya ayrıca miras alınan **FullControl** verilmişti. 0.5.1 yalnız bireysel kullanıcı SID’sini dosya sahibi olarak kabul ettiğinden veri deposu daha kilit dosyası oluşturulmadan reddediliyordu.

Bunun ardından native Service kurulamadı ve actor döndü; UI’nin gönderici kanalı kopuk kaldı. Google giriş düğmesi kullanılabilir göründü ve asıl dosya hatasının yerine “Giriş işçisi henüz hazır değil” mesajı gösterildi. Bu bir Google OAuth/istemci yapılandırması sorunu değildi.

## Dar kapsamlı güvenlik politikası

| Mevcut sahiplik | İşlem |
|---|---|
| Bireysel mevcut kullanıcı | Önceki gibi yalnız kullanıcıya özel DACL uygulanır. |
| Built-in Administrators ve bireysel kullanıcı SID’sine zaten FullControl verilmiş | Mevcut erişim haklarıyla sahiplik kullanıcı SID’sine alınır ve korumalı owner-only DACL uygulanır. |
| Administrators fakat yalnız grup erişimi, sınırlı kullanıcı erişimi veya belirsiz ACE biçimi | İşlem reddedilir. |
| Başka kullanıcı veya diğer sahip SID’si | Sahiplik değiştirilmeden reddedilir. |
| Sembolik bağlantı/reparse point | Takip edilmeden reddedilir. |

İşlem `MAXIMUM_ALLOWED` ile alınan **mevcut yetkilerle** yapılır. Uygulama `SeTakeOwnershipPrivilege`/`SeRestorePrivilege` etkinleştirmez, yönetici yükseltme penceresi açmaz, `Everyone` veya `Users` grubuna izin vermez. Sahiplik ve ACL, yol yeniden açılmadan aynı dosya tanıtıcısı üzerinde incelenir ve uygulanır. Sonuç tekrar kullanıcı sahipliği/owner-only DACL bakımından doğrulanır. Dosya içerikleri değiştirilmez.

`oauth-client.local.json` gibi özel istemci dosyalarının salt okunur güvenlik denetimi hâlâ katıdır; daha önce açık izinlerle oluşturulmuş sır dosyaları sessizce güvenliymiş gibi kabul edilmez. Normal OAuth bu dosyayı gerektirmez.

## İşçi yaşam döngüsü

- Native kurulum başarısızlığı artık ayrı `StartupFailed` olayıdır; normal işlem veya bootstrap hatalarıyla karıştırılmaz.
- UI kopuk sender/control bağlantısını kaldırır; bekleyen giriş isteğini iptal eder, pending/busy durumunu temizler ve gerçek nedeni modalda da gösterir.
- Hizmet hazır olmadan Google ve diğer backend eylemleri etkinleştirilmez. Başlangıç hatasında yanlış “Giriş hazır” açıklaması gösterilmez.
- “Hizmeti yeniden dene” eski receiver’ı kapatıp bitmiş başlangıç işçisini join eder, yeni kanallarla tek bir işçi oluşturur. Başarılı Ready olayında istenen giriş devam edebilir. Sadece native kurulumun terminal hatası bu dar yeniden deneme yolunu kullanır.
- Full ve Disconnected kuyruk sonuçları ayrıdır. Kapanmış bir actor için sürekli giriş kuyruğa atılmaz; önceki temel hata genel kuyruk mesajıyla ezilmez.
- Snapshot sıra numaraları, girişe özel cancellation ve kapanıştaki receiver-kapat → join sırası korunur.

## Kontroller

Sahiplik politika testleri; başka sahip SID’si, sınırlı/grup erişimi ve içerik korunmasını kapsar. Yönetici grup sahipliği atanabilen yerel Windows test oturumunda ayrıca dosya ve tüm Storage başlangıcı yeniden üretildi. Bu iki ayrıcalıklı fixture normal testte açıkça işaretlenir; Windows CI’da ayrıca çalıştırılır.

Kullanıcının gerçek AIO veri kökünde `storage_startup_check` çalıştırıldı: sahiplik/DACL düzeltildi ve native Service nesnesi oluşturuldu. Klasör kullanıcının SID’sine ait, DACL mirası kapalı ve yalnız kullanıcı için tek FullControl ACE içeriyor. Bu kontrol **bootstrap, giriş, gerçek hesap/token okuması, Antigravity başlatma/durdurma veya state dosyası oluşturma yapmadı**.

UI testleri başlangıç başarısızlığının görünmesini, pending login temizliğini, dolu/kopuk kanal ayrımını, tek işçiyle başarılı yeniden denemeyi ve tekrar başarısızlığın görünür kalmasını denetler. Tam sonuçlar [VALIDATION.md](VALIDATION.md) içindedir.
