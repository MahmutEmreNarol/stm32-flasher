# Gerçek LED yazma ve çalıştırma testi tamamlandı

5 Kasım 2026: Kullanıcının dört renkli LED'li kartına Rust yeşil LED çift-yanma programı, bu flasher'ın ST-Link yazma akışıyla gerçekten yüklendi. 1392 bayt BIN, yalnızca sektör 0 (16 KiB) üzerinde yazıldı; tam sektör geri okuma doğrulaması başarılı. Öncesinde tam 1 MiB yedek alındı ve doğrulandı. Koruma/option register 0x0FFFAAED olarak aynı kaldı. Reset sonrası RAM sayacı 0'dan 2'ye ilerledi, PD12 açık/kapalı durumları okundu; kullanıcı yeşil LED'in çift yanıp beklediğini görerek onayladı. Demo çalışır halde bırakıldı. Ayrıntılar komşu `stm32-led-demo` klasöründeki `README.md`, `flash-result.txt` ve `run-result.txt` dosyalarında.

Bu testte bulunan yavaş ST-Link byte okuması, hizalanmış 32-bit toplu okumaya geçirildi. Hizalanmamış aralıklar ve flash son sınırı ayrıca test edildi. Yeni okuma yolunun aldığı sektör yedeği, önceki tam yedeğin ilk sektörüyle gerçek donanımda birebir karşılaştırıldı. Aşağıdaki eski “henüz yazma yapılmadı” notları, LED testinden önceki tarihi kayıtlarıdır.

---

# v0.3 — ST-Link bağlantı düzeltmesi

5 Kasım 2026. Önceki sürüm USB bağlantısını DFU varsaydığı için, gerçekte ST-LINK/V2.1 üzerinden takılı kartı göstermiyordu. Bu varsayım düzeltilmiştir.

- Takılı gerçek cihaz: **0483:374b ST-LINK/V2.1**, seri **[seri numarası çıkarıldı]**. Hem sistem USB listesi hem yeni uygulama cihaz taramasıyla görüldü.
- İşletim sistemi cihaz düğümünü `root:root`, `0664` izinleriyle sunuyor; normal kullanıcıya yazma/açma izni yok. İzin reddi artık cihazın bulunamamasından ayrı gösteriliyor.
- **USB erişimini aç**, Polkit'in kendi yönetici doğrulamasıyla yalnızca `0483:374b` ve STM32 DFU `0483:df11` erişim kurallarını kurup yeniler. Uygulama root olarak çalışmaz.
- ST-Link/SWD desteği `probe-rs 0.32.0` ile eklendi. **Bağlantıyı denetle** firmware seçmeden hedefe bağlanıp flash'tan okur; programlama yapmaz. SWD bağlantısı çalışan yazılımın debug durumunu etkileyebilir.
- Hedefe bağlanınca `DBGMCU_IDCODE` içindeki aile kimliği `0x413` ve flash boyutu **1024 KiB** kontrol edilir. Bu kontroller tam paket/model işaretini elektriksel olarak kanıtlamaz; fiziksel STM32F407VG işareti ayrıca kontrol edilir.
- Yazma mevcut tam sektör yedekleme akışını kullanır; yedek kaydedilmeden silme başlamaz. Sadece tek tam sektör silinir; yazma tam sektör boyutuyla ve önceki silme adresiyle eşleşmek zorundadır. Mass erase/unprotect izni verilmez. Kitaplık doğrulamasından sonra tam sektör yeniden okunup karşılaştırılır.
- **31 yazılım testi geçti**: 25 protokol/bellek/cihaz modeli/STM32 imza ve sektör sınırı; 2 masaüstü hata ayrımı; 4 CLI testi. Clippy uyarısız geçti.
- Gerçek pencere ST-Link'in varlığını ve izin gereksinimini gösterirken görüntülendi. Arayüz testine erişimi olmayan ST-Link'in görünür kalması ve yazma/denetleme düğmelerinin kapalı olması; erişim açılınca doğru etkinleşmeleri eklendi.

**Donanım durumu:** Kullanıcı yönetici doğrulamasını tamamladı. Takılı ST-LINK/V2.1 üzerinden hedefe bağlanıldı; **DEV_ID=0x413, REV_ID=0x101f, flash=1024 KiB** ve **8 bayt flash okuması başarıyla doğrulandı** (komut çıkışı 0). Firmware yazılmadı, flash silinmedi, koruma veya option byte değiştirilmedi. Daha sonraki LED yazma testi bu raporun başında kayıtlıdır. Gerçek firmware programlama testi yapılmadı.

Gemini 4 ilk ST-Link modülünü ve üç saf kontrol testini üretti. Codex gerçek 0.32 API'lerini yerel kaynakta kontrol etti, tür hatalarını düzeltti, birleşik cihaz seçimini, GTK bağlantı/izin durumlarını, kurulum işlemini, CLI denetimini ve testleri bütünleştirdi.

Aşağıdaki v0.2 bölümü önceki geliştirme kaydıdır; yukarıdaki v0.3 sonuçları günceldir.

---

# v0.2 — Masaüstü uygulaması test ve ekip raporu

5 Kasım 2026 · STM32F407VG · USB DFU · Linux x86_64

## Teslim edilen uygulama

Rust/GTK4 masaüstü penceresi, gerçek dosya seçici, sürükleyip bırakma, cihaz seçimi, başlangıç adresi, sektör planı, yedek klasörü, yükleme/doğrulama, ilerleme, bağlantı yardımı ve canlı işlem kaydı içerir. Electron veya tarayıcı kullanılmaz. Terminal sürümü ayrıca korunmuştur.

Ana pencere 1100×890 ve küçük pencere 940×720 boyutlarında açılarak incelendi. Küçük pencerede içerik kaydırılır, işlem düğmeleri görünür kalır. `preview.png` gerçek GTK penceresinden alınmıştır; çizilmiş bir arayüz maketi değildir.

## İş paylaşımı ve sorumluluk

| Katılımcı | Katkı |
| --- | --- |
| Codex — sorumlu yönetici | Görevler, mimari kararlar, GUI kodu, arka plan işçisi, dosya/adres planlama, yedekleme, bütünleştirme, tasarım düzeltmeleri, gerçek pencere görüntülerinin incelenmesi, test, derleme ve kurulum. |
| Gemini 4 Argon Medium — Antigravity CLI | İlk USB DFU uygulaması ve dokuz protokol testi; masaüstü iş akışı önerisi, yerel GTK dosya/iptal/durum akışı incelemesi ve son tasarım eleştirisi. |
| Gemini 3.8 Flash Medium — Antigravity CLI | İlk bellek/yedekleme akışı incelemesi, kullanım taslağı, GTK bileşen stillerinin başlangıç sürümü. Stiller Codex tarafından GTK uyumluluğu ve gerçek pencere görünümüne göre düzenlendi. |

Geniş kapsamlı Gemini web araştırması süre sınırında sonuç üretmedi. API imzaları indirilen resmi gtk-rs kaynaklarından ve derleyiciyle kontrol edildi; bu doğrulanmış imzalar Gemini'ye verilerek hedefli kullanım incelemesi alındı. Araştırmanın doğrulanamayan kısmı başarılı internet taraması olarak raporlanmadı.

## Geçen kontroller

Rust 1.99.1 ve GTK 4.24.1 üzerinde:

| Kontrol | Sonuç |
| --- | --- |
| `cargo test --offline --locked` | **28 test geçti:** 22 protokol/bellek/cihaz modeli, 2 masaüstü hata ayrımı, 4 komut satırı testi. |
| `cargo clippy --offline --locked --all-targets -- -D warnings` | Başarılı. |
| `cargo fmt --check` | Başarılı. |
| `cargo build --offline --release --locked` | Linux masaüstü ve CLI çalıştırılabilir dosyaları üretildi. |
| Ayrı Cargo önbelleği ile `vendor/` kaynaklarından çevrimdışı test ve Clippy | Başarılı. |
| Yerel menü kısayolu | `.desktop` girdisi `desktop-file-validate` ile doğrulandı. |
| Gerçek masaüstü arayüz testi | Dosya kontrolü, seçimi iptal etme, tek onay, adres değişikliği, meşgul kontroller, kapanma koruması, salt okunur doğrulama hatası, cihaz yok durumu, yardım ve kayıt pencereleri geçti. |
| Gerçek USB taraması | Başarılı; kontrol sırasında `0483:df11` kartı bulunmadı. |

Ham çıktılar: yerel test arşivinde saklanır.

## Sınanan davranışlar

- Bellek taşıyan sahte DFU cihazı gerçek durum geçişlerini uygular; GETSTATUS olmadan işlem başlamaz ve silmeden 0'dan 1'e programlama reddedilir.
- 16/64/128 KiB sektörlerini aşan dosya, kısa son okuma, flash sonundaki okuma ve 1 MiB / 12 sektörün tamamı sınanır.
- Kısa USB aktarımı, cihaz hata durumu, aşırı bekleme, eksik okuma ve adres sınırları reddedilir.
- Bütün sektörler okunup yedek diske kaydedilmeden silme başlamaz. Firmware dışındaki baytlar korunur ve tam sektör doğrulanır.
- Masaüstünde USB işi ayrı iş parçacığında yürür. Dosya içeriği yükleme tıklamasında alınır; işçi bu görüntüyü kullanır. Meşgulken dosya, kart, adres ve yedek klasörü değiştirilemez.
- Adres, dosya ve cihaz değişiklikleri yükleme onayını kaldırır. Dosya seçiciyi iptal etmek geçerli dosyayı silmez. Yerel olmayan dosyalar ve birden çok dosya bırakma açık mesajla reddedilir.
- DFU functional descriptor, son alternate setting altında da aranır. İşlem yalnızca beklenen dahili flash üzerinde yapılır; geometri USB arayüzü sahiplenilmeden kontrol edilir.

## Henüz fiziksel kartta doğrulanmayanlar

Gerçek STM32F407VG'ye silme/yazma uygulanmadı; kullanıcı firmware'i verilmedi ve DFU kartı bağlı değildi. Testler fiziksel USB zamanlamasını, güç kesilmesini, kartın saat/USB tasarımını veya yazılan uygulamanın çalışmasını kanıtlamaz.

Kart hazır olduğunda bilinen bir firmware ile yazma/geri okuma, BOOT0=0/reset sonrası çalışma, USB kesilmesi ve korumalı flash davranışı doğrulanmalı. Güncelleme atomik değildir; kesilirse yedekten kurtarma gerekebilir. Windows/macOS masaüstü derlemesi yapılmadı.
