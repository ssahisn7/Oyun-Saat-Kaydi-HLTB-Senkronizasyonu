# Oyun Saat

Oyun Saat, Windows’ta oyun sürelerini arka planda kaydeder. Bunun asıl amacı gayri resmi edindiğin oyunların sürelerini kaydetmek. Uygulama sistem tepsisinde çalışır ve süreleri bilgisayarında saklar.

v0.4.0’da pencere açıkken 2,5–2,8 MB, tepsiye küçültülünce (oyun takip ederken de) 2,1–2,4 MB RAM kullanıldığı ölçüldü.

**[Windows için v0.4.2 sürümünü indir](https://github.com/ssahisn7/Oyun-Saat-Kaydi-HLTB-Senkronizasyonu/releases/download/v0.4.2/OyunSaat-0.4.2-windows-x64.zip)**

**[Ubuntu için v0.4.2 sürümünü indir (.deb)](https://github.com/ssahisn7/Oyun-Saat-Kaydi-HLTB-Senkronizasyonu/releases/download/v0.4.2/oyun-saat_0.4.2_amd64.deb)** — `sudo apt install ./oyun-saat_0.4.2_amd64.deb` ile kur.

ZIP’i bir klasöre çıkar, `OyunSaat.exe` ile `WebView2Loader.dll` aynı klasörde kalsın.

## Kullanım

1. `OyunSaat.exe` dosyasını aç ve **+ Oyun ekle** ile oyunun `.exe` dosyasını seç.
2. Oyunu her zamanki kısayolundan başlat. Sayaç oyun açıldığında başlar, kapandığında durur.
3. Pencereyi kapatınca takip sistem tepsisinde sürer ve Windows bildirimi görünür. Uygulamayı tamamen kapatmak için tepsi menüsünden **Çıkış**’ı seç.

Pencereyi serbestçe yeniden boyutlandırabilirsin, uygulama son boyutu ve konumu hatırlar.

Yeni retro arayüzde aktif/seçili oyunun sayacı üst panelde görünür. Toplam kartı tüm oyunların toplam süresini, haftalık grafik ise son yedi günün oynama sürelerini gösterir. Listede kapak görseli olarak özel PNG simge, bağlıysa HowLongToBeat kapağı veya `.exe` simgesi gösterilir. Listeden oyunu seçip **Adı değiştir** ile görünen adı düzenleyebilir, **Simge seç…** ile özel PNG simge atayabilir ya da **Varsayılan kapak** (veya satıra sağ tıklama menüsü) ile varsayılan kapağa dönebilirsin. Adı boş bırakırsan dosya adı görünür.

Kısayol önce bir CMD dosyası veya launcher açıyorsa, oyunun kendisini seç. Oyun açıkken **Görev Yöneticisi → Ayrıntılar** bölümünde oyun işlemine sağ tıkla ve **Dosya konumunu aç** seçeneğini kullan.

Yeni sürüm açılırken eski sürüm sistem tepsisindeyse uygulama geçiş için onay ister. Açık sürümü pencere başlığında görebilirsin.

## HowLongToBeat (isteğe bağlı)

Oyun Saat, eşleştirdiğin profil kaydına bağlantıdan sonraki oynama süreni ekler. Oyun kapanınca otomatik gönderim denenir. **Gönder** düğmesiyle elle gönderim Windows’ta canlı hesapla doğrulandı.

### Geliştirme sürümünde bağlantı

1. Oyun Saat’te oyunu seç ve **HLTB bağla** düğmesine bas.
2. İlk bağlantıda HowLongToBeat’e giriş yap. Profilinde oyunun **Düzenle** sayfasını aç.
3. **Bu kaydı bağla** düğmesine basıp gösterilen oyun adını ve süreyi onayla.

Giriş penceresi Microsoft Edge WebView2 Runtime’ı kullanır. Windows ZIP paketini açıp `OyunSaat.exe` ile `WebView2Loader.dll` dosyalarını aynı klasörde bırak. Oturum sonraki oyunlar için Windows kullanıcı hesabına bağlı olarak saklanır. Süresi dolarsa **Giriş yap / yenile** düğmesini kullan. Seçili oyunun eşleştirmesini kaldırmak için **Bağlantıyı kes** düğmesine bas. Yerel süre kalır. Gönderim başarısız olursa süre bilgisayarında kalır.

## Kaynaktan derleme

Windows’ta Rust ve Visual Studio Build Tools’un C++ masaüstü araçlarıyla `build-windows.cmd` dosyasını çalıştır. Komut, Microsoft yükleyicisini NuGet’ten indirip `dist\OyunSaat-<sürüm>-windows-x64.zip` paketini oluşturur. Elinde derlenmiş bir x64 EXE varsa yalnız paketleme için `package-windows.ps1 -ExePath <dosya>` komutunu çalıştır.
