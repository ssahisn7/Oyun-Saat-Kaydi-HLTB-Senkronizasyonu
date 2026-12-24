# Oyun Saat

Oyun Saat, Windows ve Ubuntu’da oyun sürelerini arka planda kaydeder. Bunun asıl amacı gayri resmi edindiğin oyunların sürelerini kaydetmek. Uygulama sistem tepsisinde çalışır ve süreleri bilgisayarında saklar.

Windows’ta (v0.4.0) pencere açıkken 2,5–2,8 MB, tepsiye küçültülünce (oyun takip ederken de) 2,1–2,4 MB RAM kullanıldığı ölçüldü. Ubuntu’da (v0.4.2) pencere açıkken yaklaşık 71 MB, tepsideyken yaklaşık 54 MB kullanır. HowLongToBeat giriş penceresi açıkken bellek geçici olarak artar, pencere kapanınca geri düşer.

**[Windows için v0.4.4 sürümünü indir](https://github.com/ssahisn7/Oyun-Saat-Kaydi-HLTB-Senkronizasyonu/releases/download/v0.4.4/OyunSaat-0.4.4-windows-x64.zip)**

**[Ubuntu için v0.4.4 sürümünü indir (.deb)](https://github.com/ssahisn7/Oyun-Saat-Kaydi-HLTB-Senkronizasyonu/releases/download/v0.4.4/oyun-saat_0.4.4_amd64.deb)** — `sudo apt install ./oyun-saat_0.4.4_amd64.deb` ile kur.

ZIP’i bir klasöre çıkar, `OyunSaat.exe` ile `WebView2Loader.dll` aynı klasörde kalsın. Ubuntu’da `.deb` dosyasına çift tıklamak yerine yukarıdaki `apt` komutunu kullan.

## Kullanım

1. `OyunSaat.exe` dosyasını aç ve **+ Oyun ekle** ile oyunun `.exe` dosyasını seç.
2. Oyunu her zamanki kısayolundan başlat. Sayaç oyun açıldığında başlar, kapandığında durur.
3. Pencereyi kapatınca takip sistem tepsisinde sürer ve Windows bildirimi görünür. Uygulamayı tamamen kapatmak için tepsi menüsünden **Çıkış**’ı seç.

Pencereyi serbestçe yeniden boyutlandırabilirsin, uygulama son boyutu ve konumu hatırlar.

Aktif ya da seçili oyunun sayacı üst panelde görünür: o oturumun süresi, oyunun toplam süresi ve HLTB’ye bağlıysa HLTB’deki toplam. **Bu hafta** grafiği son yedi günün oynama sürelerini gösterir; bir günün üstüne gelince ya da tıklayınca o günün süresi yazılır. Listede kapak görseli olarak özel PNG simge, bağlıysa HowLongToBeat kapağı veya `.exe` simgesi gösterilir. Listeden oyunu seçip **Adı değiştir** ile görünen adı düzenleyebilir, **Simge seç…** ile özel PNG simge atayabilir ya da **Varsayılan kapak** (veya satıra sağ tıklama menüsü) ile varsayılan kapağa dönebilirsin. Adı boş bırakırsan dosya adı görünür.

### Takip ayrıntıları

- **AFK algılama:** 5 dakika boyunca klavye, fare veya gamepad kullanılmazsa sayaç durur ve bu 5 dakika süreden düşülür. Windows’ta ve Ubuntu’da (gamepad dahil) çalışıyor.
- **Duraklat / Devam:** Takibi elle durdurur ve sürdürür.
- **Süreden çıkar…:** Oyun satırına sağ tıklayıp yanlış kaydedilen süreyi düşebilirsin. Oyun HLTB’ye bağlıysa düşülen süre oraya da yansır.
- **Bildirimler:** Pencere önde değilken kayıt başladığında, oyun kapanıp süre kaydedildiğinde ve HLTB’ye gönderim yapıldığında ya da yapılamadığında bildirim görünür.
- **Çıkış:** HLTB’ye gönderilmemiş süre varsa uygulama kapatmadan önce gönderilsin mi diye sorar. **Hayır** dersen süre bilgisayarında kalır ve sonra gönderilir.

Kısayol önce bir CMD dosyası veya launcher açıyorsa, oyunun kendisini seç. Oyun açıkken **Görev Yöneticisi → Ayrıntılar** bölümünde oyun işlemine sağ tıkla ve **Dosya konumunu aç** seçeneğini kullan.

Ubuntu’da oyunun çalıştırılabilir dosyasını seç (Windows oyunlarında `.exe`, yerel oyunlarda oyunun kendi dosyası). Başlatıcı güncellenince dosyanın yolu değişebilir (ör. sürüm numaralı bir klasör); o zaman oyun satırına sağ tıklayıp **Bu oyuna başka dosya ekle…** ile yeni yolu ekle. Aynı oyun iki ayrı satırda kaldıysa **Başka oyunla birleştir…** iki kaydı birleştirir ve süreleri toplar.

Yeni sürüm açılırken eski sürüm sistem tepsisindeyse uygulama geçiş için onay ister. Açık sürümü pencere başlığında görebilirsin.

## Windows + Ubuntu ortak kayıt (çift önyükleme)

Aynı bilgisayarda aynı diskte Windows ve Ubuntu kullanıyorsan iki sistem tek bir süre kaydını paylaşabilir: Windows’ta oynadığın süre Ubuntu’da, Ubuntu’da oynadığın süre Windows’ta görünür.

1. İki sistemin de erişebildiği bir klasör seç (ör. ortak NTFS diskte bir klasör).
2. Windows’ta tepsi menüsünden, Ubuntu’da tepsi menüsünden ya da pencerenin boş bir yerine sağ tıklayarak **Ortak kayıt klasörü…** seçeneğini aç ve bu klasörü göster. Aynı şeyi diğer sistemde de yap.
3. İlk birleşmede iki taraftaki süreler toplanır. Aynı oyunun Windows’taki `.exe` yolu ile Ubuntu’daki yolu otomatik eşleşir. Eşleşmezse **Bu oyuna başka dosya ekle…** ya da **Başka oyunla birleştir…** kullan.

Ortak klasöre yazılamazsa (disk bağlı değil ya da salt okunur) süreler yerelde birikir ve klasör yeniden erişilebilir olunca aktarılır. Ubuntu açılışta ortak diski kendisi bağlamayı dener. Ubuntu disk salt okunur diyorsa Windows’ta **Hızlı başlatma**’yı kapat. Ortak kaydı bırakmak için **Ortak kaydı kapat**’ı seç. HLTB oturumu ortak değildir, iki sistemde ayrı ayrı giriş yapılır.

## Güncelleme

Oyun Saat açıldıktan bir dakika sonra ve sonra günde bir kez GitHub’da yeni kararlı sürüm olup olmadığına bakar (önizlemeler sayılmaz). Yeni sürüm varsa bildirim gösterir ve tepsi menüsünde **Güncelle (x.y.z)** çıkar. **Güncellemeleri denetle** ile elle de bakabilir, **Otomatik güncelleme denetimi** ile günlük denetimi kapatabilirsin. Denetim sırasında GitHub yalnız IP adresini görür, başka bilgi gönderilmez.

Her sürümün dosya listesi geliştiricinin anahtarıyla imzalıdır; uygulama imzayı, sürüm numarasını (eski sürüme geri düşmeyi engeller), dosya boyutunu ve SHA-256 özetini doğrulamadan hiçbir şey kurmaz. Oyun takip edilirken ya da HLTB gönderimi sürerken güncelleme yapılmaz.

- **Windows:** Yeni `OyunSaat.exe` (ve gerekirse `WebView2Loader.dll`) indirilir, eskisinin yerine konur ve uygulama kendini yeniden açar. Klasöre yazılamıyorsa indirme sayfası açılır.
- **Ubuntu:** `.deb` ile kuruluysa paket indirilir ve sistemin şifre penceresiyle (`pkexec apt-get install`) kurulur. tar.gz ile kurulduysa indirme sayfası açılır.

## HowLongToBeat (isteğe bağlı)

Oyun Saat, eşleştirdiğin profil kaydına bağlantıdan sonraki oynama süreni ekler. Son açık oyun kapandıktan 10 dakika sonra otomatik gönderim denenir. **Gönder** düğmesiyle elle gönderim Windows’ta canlı hesapla doğrulandı.

### Bağlantı kurma

1. Oyun Saat’te oyunu seç ve **HLTB bağla** düğmesine bas.
2. İlk bağlantıda HowLongToBeat’e giriş yap. Profilinde oyunun **Düzenle** sayfasını aç.
3. **Bu kaydı bağla** düğmesine basıp gösterilen oyun adını ve süreyi onayla.

HLTB’deki süreyi sitede elle değiştirdiysen oyun satırına sağ tıklayıp **HLTB'den süreyi yenile**’yi seç. Henüz gönderilmemiş yerel süre bu işlemde korunur.

Windows’ta giriş penceresi Microsoft Edge WebView2 Runtime’ı kullanır. Windows ZIP paketini açıp `OyunSaat.exe` ile `WebView2Loader.dll` dosyalarını aynı klasörde bırak. Oturum sonraki oyunlar için Windows kullanıcı hesabına bağlı olarak saklanır. Süresi dolarsa **Giriş yap / yenile** düğmesini kullan. Seçili oyunun eşleştirmesini kaldırmak için **Bağlantıyı kes** düğmesine bas. Yerel süre kalır. Gönderim başarısız olursa süre bilgisayarında kalır.

Ubuntu’da giriş penceresi WebKitGTK ile ayrı bir işlem olarak açılır, kapanınca bellekten tamamen çıkar. Oturum diske düz metin olarak yazılmaz, masaüstünün anahtarlığında (GNOME Anahtarlığı) şifreli saklanır; Windows’ta olduğu gibi yalnız senin oturumun açabilir. Eski sürümün bıraktığı oturum dosyası ilk açılışta anahtarlığa taşınıp silinir.

## Kaynaktan derleme

Windows’ta Rust ve Visual Studio Build Tools’un C++ masaüstü araçlarıyla `build-windows.cmd` dosyasını çalıştır. Komut, Microsoft yükleyicisini NuGet’ten indirip `dist\OyunSaat-<sürüm>-windows-x64.zip` paketini oluşturur. Elinde derlenmiş bir x64 EXE varsa yalnız paketleme için `package-windows.ps1 -ExePath <dosya>` komutunu çalıştır.

Ubuntu’da GTK4 ve WebKitGTK 6.0 geliştirme paketleri gerekir (`libgtk-4-dev`, `libwebkitgtk-6.0-dev`, `libsoup-3.0-dev`, `libsecret-1-dev`). Ardından proje kökünde:

```bash
cargo test --locked
bash packaging/linux/package-linux.sh   # dist/ altında .deb ve tar.gz
```

## Lisans

Copyright (C) 2026 ssahisn7

Oyun Saat’in kaynak kodu [GNU Genel Kamu Lisansı sürüm 3](LICENSE) (GPL-3.0-only) ile lisanslanmıştır. Kodu kullanabilir, değiştirebilir ve dağıtabilirsin; dağıttığın sürümün kaynak kodunu da aynı lisansla sunman gerekir. Program hiçbir garanti verilmeden sunulur.

**Görseller bu lisansa dahil değildir.** Üst paneldeki arka plan görseli ve uygulama simgesi GPL-3.0 kapsamı dışındadır, hakları kendi sahiplerine aittir ve bu depo onlar için kullanım ya da dağıtım izni vermez. Kapsam dışı dosyalar:

- `assets/hero-bg.png`
- `assets/app.ico` ile bu simgeyi içeren `assets/app.res` ve `assets/app-res.o`
- `packaging/linux/io.github.ssahisn7.OyunSaat.png`

Kendi sürümünü dağıtacaksan bu görselleri kendi görsellerinle değiştir.

**WebView2 için ek izin:** Oyun Saat’i ya da değiştirilmiş halini Microsoft Edge WebView2 (`WebView2Loader.dll` dahil) ile birlikte dağıtabilirsin; WebView2’nin kaynak kodunu vermen gerekmez. Bağlayıcı metin [NOTICE.txt](NOTICE.txt) dosyasındadır.

Kullanılan kütüphanelerin lisansları [THIRD-PARTY-LICENSES.txt](THIRD-PARTY-LICENSES.txt) dosyasındadır.
