# Antigravity cam arayüzü — 0.5.10

## Tasarım yönü

Arayüz yalnız Antigravity hesaplarına odaklanır: 60 pt hesap rayı, hesap kimliği ile eylemleri ayıran başlık alanı ve seçili hesabın kota paneli. Sağlayıcı seçici yoktur; raydaki her öğe bir Antigravity hesabıdır. Antigravity’nin kendi kota yanıtındaki Claude/GPT adları yalnız model satırı olarak kalır.

0.5.10 sadeleştirmesi: pencere **560×640** sabit boyutlu, üst başlık çubuksuz (`borderless: true`, Windows 11 yuvarlatılmış köşeli `DWMWCP_ROUND`) bir sistem tepsisi (system tray) açılır paneline (flyout) dönüştürüldü; sistem tepsisi simgesine tıklanınca sağ alt görev çubuğu köşesinde açılır, dışarıya tıklanınca veya `Esc` tuşuna basılınca tepsiye gizlenir. Uygulama varsayılan olarak tüm hesapların 5 saatlik ve haftalık limitlerini yan yana özetleyen **Hesaplar** (`overview`) görünümüyle açılır; tek tek hesaplara girmeden birden çok hesabı aynı anda kıyaslamak mümkündür. Hesap detayında da ana liste yalnızca **5 saatlik limit** ve **Haftalık limit** satırlarını (`RetrieveUserQuotaSummary` / pencere fallback) gösterir; model bazlı ayrıntılar istenirse daraltılabilir `› Modeller` (`model-details`) altında açılır. İkincil hesap eylemleri (`Ana hesap yap`, `Yeniden adlandır`, `Profili sil`) daraltılabilir `› Hesap seçenekleri` (`account-options`) başlığı altındadır; alt çubukta yalnız canlı durum göstergesi (`Antigravity açık` / `Antigravity kapalı`), güç düğmesi (`toggle-app`) ve tümünü yenile düğmesi (`refresh-all`) yer alır.

```text
┌──────┬────────────────────────────────────┐
│ Tümü │ Kişisel                            │
│      │ deniz@example.com, Pro             │
│  K   │ Canlı hesap                     ⟳  │
│  S   │ Gemini Pro                    72%  │
│  A   │ ━━━━━━━━━━━━━━░░░░░░ 2 sa 21 dk    │
│      │ Gemini Flash                 >99%  │
│  +   │ ━━━━━━━━━━━━━━━━━━━░ 2 sa 21 dk    │
│  ⚙   │ › Hesap seçenekleri                │
│      │ ─────────────────────────────────  │
│      │ ● Antigravity açık           ⏻  ⟳  │
└──────┴────────────────────────────────────┘
```

Hesap adı ile e-posta/plan tam genişlikte ve gerektiğinde satıra bölünerek gösterilir. Eylemler kimlik alanının 10 pt altında ayrı satırdadır: canlı hesapta “Canlı hesap” metni, diğer hesaplarda genişleyen “Bu hesaba geç” düğmesi; sağda her zaman kotayı okuma simgesi bulunur. Başlık alanındaki yerleşim değişiklikleri anlıktır; hızlı hesap seçiminde kimlik ve eylemler birbirinin üzerinden kaymaz. Windows native başlık kontrolleri, `SetWindowThemeAttribute(WTA_NONCLIENT)` ve pencere stil maskeleriyle gizlenir; bu kontroller içerik alanını paylaşmaz.

## Token sistemi

| Rol | Koyu | Açık |
|---|---|---|
| Ana yüzey | `#191c24` | `#f6f8fc` |
| Ray | `#12151c` | `#ecf0f7` |
| Kontrol yüzeyi | `#232733` | `#ffffff` |
| Seçili yüzey | `#2c3140` | `#e4eaf4` |
| Ana metin | `#f3f5fa` | `#1c212c` |
| İkincil metin | `#b6bfd0` | `#566074` |
| Kota / odak vurgusu | `#5f9cff` | `#2b63be` |

Kota tek mavi seridir; model adları doğrudan yazılıdır. Windows yazı ailesi Segoe UI Variable Text / Segoe UI; bulunmadığında gömülü Inter. Başlık 17 pt, gövde 13 pt, yardımcı metin 12 pt. Tabular rakamlar yalnız hizalı satırlarda kullanılır. İlerleme çubuğu yüksekliği 4 pt, normal düğmeler 28 pt, raydaki ikon hedefleri 36–44 pt’dir.

## Kota gösterimi

Tüm modeller tek düz listede ince 4 pt çubuklarla gösterilir; ayrı model yüzdeleri toplanmaz, hesap başına uydurma toplam kota hesaplanmaz. Bilinmeyen değer sıfır değildir; satırda `—` gösterilir ve “Kota bildirilmedi” yazar. Küçük kısmi değerler `<1%`, tama yakın kısmi değerler `>99%` olur. Kesin oran ve kaynak model kimlikleri satır yardım metninde ve erişilebilirlik etiketinde korunur.

High/Medium/Low varyantları tek ortak kota satırıdır. Farklı aileler, nesiller veya bağımsız modeller eşit yüzde nedeniyle birleştirilmez. Geçici farklı bilinen oranlarda en düşük kalan değer ve o kaydın yenilenme zamanı kullanılır. Ham model ID’leri, cache ve CLI/JSON değişmez. Her satır kaynak ID’leri/kesin değer/yenilenme yardımına ve klavye odağına sahiptir.

Yenilenme zamanı satırın sağında “2 sa 21 dk sonra” biçiminde, durum metni yalnız “Kota doldu”, “Kota azalıyor” veya “Kota bildirilmedi” gerektiğinde solda gösterilir. Kullanılabilir bir satırda ek durum sözcüğü yoktur.

## Cam yüzey ve sınırlar

Windows 11’de belgelenmiş DWM `DWMSBT_TRANSIENTWINDOW` Acrylic istenir ve `DwmExtendFrameIntoClientArea` (`MARGINS { -1, -1, -1, -1 }`) ile istemci alanına yayılır; başlangıçta ve boyut değişiminde GDI yönlendirme yüzeyi (`PatBlt(..., BLACKNESS)`) sıfırlanarak opak beyaz GDI katmanının DWM bulanıklığını örtmesi engellenir.

Saydam GPU yüzeyi DX12 + DirectComposition ile çizilir. 0.5.10’da kabuk dolgusu koyu temada `0.10`, açık temada `0.16` opaklıktadır; ray malzeme açıkken `0.28` opaklık kullanır. Böylece sistem malzemesinin bulanık zemini pencerenin gerçek parçası olarak görünür; metin, kontrol ve veri satırları opaktır. `AIO_MATERIAL=off|none|0|false` saydamlığı ve DWM istemci uzatmasını tamamen kapatır (`1.0` opak fallback).

Uzak oturum, yüksek karşıtlık, kapalı AdvancedEffects veya DWM hatasında opak yüzey kullanılır. Politika ve tema çalışma sırasında en fazla iki saniyelik aralıkla yeniden denetlenir. Native pencere çerçevesi, boyutlandırma, sürükleme ve çarpıyla tepsiye gizleme korunur. Windows dışındaki bu sürüm opak, aynı tasarım dilini kullanan arayüzü korur; macOS/Linux native blur doğrulandığı iddia edilmez.

Ayarlar, giriş, geçiş onayı ve diğer modaller Kit Dialog’un modal odak/klavye korumasını kullanır. Filtre ve arama Tüm hesaplar görünümündedir; `/` buraya geçer. Dar pencerede hesap rayı sabit kalır; ana içerik tek bir alanda kayar. Demo sahneleri gerçek hesaba erişmeden görünüm ve etkileşim doğrulaması sağlar.

Native kontrol varsayılan olarak ekran yakalamaz; DWM isteğini ve `AIO_MATERIAL=off` opak yolunu yalnız kendi `--demo` pencerelerinde sınar:

```bash
powershell.exe -NoProfile -File crates/aio-desktop/tests/material-smoke.ps1 -Executable target/release/aio-desktop.exe
```

İsteğe bağlı `-Capture` seçeneği yalnız testin kendi oluşturduğu arka plan desen penceresi ve `--demo` HWND’si üzerinde `Windows.Graphics.Capture` (`CreateForWindow`) ile iletim ve bulanıklık ölçümü yapar; masaüstü/monitör yakalama (`CreateForMonitor`) kullanılmaz.
