# Süreç ayrımı ve kapanış — 0.5.4

## Sorunun kaynağı

Windows’ta Electron uygulama dosyası hem IDE’yi hem de Node çalışma zamanını barındırabilir. Antigravity’nin penceresi kapalıyken aynı `Antigravity.exe` dosyasıyla çalışan Node yardımcıları kalabilir. Önceki sınıflandırma, doğrulanmış kurulum exe’sini kullanan her süreci IDE sayıyordu.

Bildirilen durumda dört penceresiz süreç vardı; komut satırlarında `--import` bulunuyordu. **Bu bayrak veya penceresizlik tek başına Node modu kanıtı değildir.** Windows’taki normal kapatma pencerelere `WM_CLOSE` gönderdiği için penceresiz süreçler bu yöntemle bitmiyordu. Kalan PID listesi boşalmayınca uygulama kota okumasını güvenli biçimde reddediyor, ancak genel hata mesajı bu ayrımı açıklamıyordu.

## Sınırlı muafiyet

Sessionless Node yardımcıları yalnız işletim sistemi kullanıcısı ve kurulum exe yolu doğrulanarak ayırt edilir. Gerekli runtime kanıtı `ELECTRON_RUN_AS_NODE=1` değeridir; okunabilir komut satırı gerekir ve Electron `--type` rolü bulunan süreçler bu muafiyete alınmaz. Bilgi okunamıyorsa veya kesin değilse önceki kapatma/oturum koruması devam eder.

- Gerçek IDE ve renderer/GPU/utility süreçleri korunur; pencere bulunmaması bunları güvenli saydırmaz.
- Language server tanıma önceliklidir; Node işareti LS korumasını devre dışı bırakmaz.
- Başka kullanıcıya veya doğrulanmamış exe yoluna ait süreçlere muafiyet verilmez.
- Yalnız gereken, önceden doğrulanmış PID’lerin environment metadatası incelenir. Ham environment ve argv dışarı yazılmaz; yalnız non-secret runtime kararı kullanılır.
- Runtime kanıtı PID, başlangıç zamanı, kullanıcı ve exe kimliğiyle ilişkilendirilir; PID yeniden kullanımı güvenilir yardımcı kararı oluşturamaz.

Bu ayrım hem uygulama keşfinde hem başlatma/kapatma seçiminde kullanılır. Doğrulanmış Node yardımcıları bilinmeyen Antigravity süreci fallback’ine düşmez ve bir IDE’nin alt süreci oldukları için yeniden kapatma hedefi yapılmaz. Bağımsız gerçek IDE/LS kökleri ve ilgili güvenlik kontrolleri korunur.

## Kalan süreç mesajı

Gerçek bir oturum süreci kapanmazsa kota okumasına devam edilmez. Mesaj artık **son kapatma denemesinin sonucu** olduğunu, kalan PID’leri ve yapılmayan işlemi bildirir. Böylece önceki hata metni güncel pencere durumu gibi yorumlanmaz.

UI otomatik zorla sonlandırma istemez. Korumayı kaldırmak, bütün `Antigravity.exe` süreçlerini körlemesine öldürmek veya yalnız pencere varlığına güvenmek bu düzeltmenin parçası değildir.

## Güvenli doğrulama

Saf süreç fixture’ları Node kanıtı olan/olmayan durumları, erişilemeyen metadatayı, gerçek IDE/renderer/LS’yi, kullanıcı/yol ayrımını, fallback’i ve descendant seçimini kapsar. Desktop sahte backend testleri kalan PID mesajını ve bu durumda kimlik kasasına veya kota sorgusuna gidilmediğini denetler.

`process_discovery_check` örneği yalnız native backend keşfi ve `app_info` kullanır. Bootstrap, Storage hazırlığı, hesap/token okuması, IDE/LS başlatma veya kapatma yapmaz. Gerçek makinedeki süreçlerin durumu değiştirilmeden yeni sınıflandırma kontrol edilir. Gerçek koşuların sonuçları [VALIDATION.md](VALIDATION.md) içinde kaydedilir.
