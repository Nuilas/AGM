# Sistem tepsisi ve çıkış — 0.5.7

## Windows davranışı

- Pencerenin çarpısı veya `Alt+F4`, pencereyi gizler; uygulama çalışmaya devam eder ve görev çubuğundan kalkar.
- Hesap seçimi, açık onay penceresi ve arayüz durumu korunur. Kota yenilemesi ve devam eden işlemler gizleme nedeniyle iptal edilmez.
- Tepsi simgesine birincil tıklama veya sağ tık menüsündeki **Göster**, aynı pencereyi geri açar. Küçültülmüş pencere de geri yüklenir.
- Sağ tık menüsündeki **Çıkış**, uygulamayı tamamen kapatır. İşçi iptal edilir, devam eden işlemin sınırlı backend çağrısı ve gerekiyorsa oturum geri alması beklenir; ardından tepsi simgesi kaldırılır.

Bu, otomatik başlangıç veya başka uygulamaların kapanışını değiştiren bir özellik değildir. AIO’yu tepsiye gizlemek Antigravity’yi kapatmaz veya hesaba geçiş başlatmaz.

## Yaşam döngüsü

Rune’un sabitlenen sürümündeki `App`, `AppHandle` ve `Tray` API’leri kullanılır; yeni bir tepsi bağımlılığı eklenmez. `Tray` nesnesi uygulamanın event loop’u boyunca tutulur. Yalnız Windows’ta, headless olmayan kipte ve tepsi başarıyla oluşturulduğunda `App::keep_running` seçilir. `AppHandle::open` geri açar; `AppHandle::quit` gerçek çıkıştır.

`App::on_quit`, `Model::shutdown` çağırır. Bu yol önce iptal işaretini verir, yeni iş kanalını ve olay alıcısını bırakır, sonra işçiyi `join` ile bekler. Olay alıcısının önce bırakılması, dolu kuyruğa sonuç göndermeye çalışan işçinin kapanışı kilitlemesini önler. `Drop` da aynı idempotent yolu kullanır. Böylece açık çıkış kancası ve daha sonraki state temizliği iki işçi veya iki ayrı kapanış oluşturmaz.

Tepsi oluşturulamazsa pencere gizlenip erişilemez bir süreç bırakılmaz: normal pencere kapatma uygulamadan çıkar. Hata standart hata çıktısına yazılır. Rune’un bu sürümünde macOS tepsisi desteklenmediği, Linux tepsi oluşturması ise görünür bir host olmadan da başarılı olabildiği için bu özellik şimdilik **yalnız Windows’ta** etkinleştirilmiştir. Linux/macOS normal pencere kapatma davranışını korur.

`--demo` aynı tepsi davranışını gerçek hesaplara erişmeden sınar. Headless Rune seçenekleri (`--tree`, `--snap` vb.) tepsi oluşturmaz ve çıktı üretildikten sonra çıkar.

## Doğrulama

- Dört saf test: aktivasyon/Göster eşlemesi, yalnız açık Çıkış kimliğinin kapatması, Türkçe/etkin menü öğeleri ve sınırlı RGBA simge verisi.
- Dolu olay kuyruğunda açık çıkışın işçiyi beklediğini, iptali ilettiğini ve tekrar çağrılabildiğini doğrulayan test. Önceki `Drop` kapanış testi de korunur.
- `crates/aio-desktop/tests/tray-smoke.ps1`, yalnız başlattığı `--demo` PID/HWND’sini kullanır. Windows Shell’e kayıtlı simgeyi denetler, `WM_CLOSE` ile gizler, tepsi callback olaylarını simüle eder, korunan profil/onay durumunu denetler ve küçültülmüş pencereyi geri açar. Yerel sağ tık menüsünün Göster/Çıkış öğelerine pointer girdisi gönderir; tıklama hedefinin test PID’sine ait olduğunu doğrular. Çıkış kodunun 0 olması ve testin tepsi penceresinin kaldırılması zorunludur.
- Menü görüntüsü yalnız test sürecinin popup HWND’sinden `PrintWindow` ile alınır; diğer masaüstü pencereleri yakalanmaz.
- Gerçek Google/token/keyring veya Antigravity süreçleri bu test için kullanılmaz. Gerçek Windows oturum kapatma, yeniden başlatma veya Explorer yeniden başlatma testi yapılmaz.

SIGKILL, Görev Yöneticisi’yle zorla öldürme, sistem çökmesi ve elektrik kesintisi için tam crash-recovery garantisi eklenmemiştir. Kritik işlem sırasında **Çıkış** yolunu kullanın; ağ/OS çağrısının zaman aşımı nedeniyle kapanış anlık olmayabilir.
