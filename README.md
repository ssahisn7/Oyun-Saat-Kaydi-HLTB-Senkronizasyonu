# Oyun Saat

Oyun Saat, Windows’ta oyun sürelerini arka planda kaydeder. Bunun asıl amacı gayri resmi edindiğin oyunların sürelerini kaydetmek. Uygulama sistem tepsisinde çalışır ve süreleri bilgisayarında saklar.

Boştayken de arka planda oyun takip ederken de 3,3–3,5 MB RAM kullanır.

**[Windows için v0.2.2 sürümünü indir](https://github.com/ssahisn7/Oyun-Saat-Kaydi-HLTB-Senkronizasyonu/releases/download/v0.2.2/OyunSaat-0.2.2-windows-x64.zip)**

ZIP’i bir klasöre çıkar, `OyunSaat.exe` ile `WebView2Loader.dll` aynı klasörde kalsın.

## Kullanım

1. `OyunSaat.exe` dosyasını aç ve **Oyun ekle…** ile oyunun `.exe` dosyasını seç.
2. Oyunu her zamanki kısayolundan başlat. Sayaç oyun açıldığında başlar, kapandığında durur.
3. Pencereyi kapatınca takip sistem tepsisinde sürer ve Windows bildirimi görünür. Uygulamayı tamamen kapatmak için tepsi menüsünden **Çıkış**’ı seç.

Kısayol önce bir CMD dosyası veya launcher açıyorsa, oyunun kendisini seç. Oyun açıkken **Görev Yöneticisi → Ayrıntılar** bölümünde oyun işlemine sağ tıkla ve **Dosya konumunu aç** seçeneğini kullan.

Yeni sürüm açılırken eski sürüm sistem tepsisindeyse uygulama geçiş için onay ister. Açık sürümü pencere başlığında görebilirsin.

Geliştirme sürümünde listeden oyunu seçip **Adı değiştir…** ile görünen adı düzenleyebilirsin. Adı boş bırakırsan dosya adı görünür.

## HowLongToBeat (isteğe bağlı)

Oyun Saat, eşleştirdiğin profil kaydına bağlantıdan sonraki oynama süreni ekler. Oyun kapanınca otomatik gönderim denenir. **Gönder** düğmesiyle elle gönderim Windows’ta canlı hesapla doğrulandı.

### Geliştirme sürümünde bağlantı

1. Oyun Saat’te oyunu seç ve **HLTB bağla…** düğmesine bas.
2. İlk bağlantıda HowLongToBeat’e giriş yap. Profilinde oyunun **Düzenle** sayfasını aç.
3. **Bu kaydı bağla** düğmesine basıp gösterilen oyun adını ve süreyi onayla.

Giriş penceresi Microsoft Edge WebView2 Runtime’ı kullanır. Windows ZIP paketini açıp `OyunSaat.exe` ile `WebView2Loader.dll` dosyalarını aynı klasörde bırak. Oturum sonraki oyunlar için Windows kullanıcı hesabına bağlı olarak saklanır. Süresi dolarsa **Giriş yap / yenile** düğmesini kullan. Seçili oyunun eşleştirmesini kaldırmak için **HLTB bağlantısını kes** düğmesine bas. Yerel süre kalır. Gönderim başarısız olursa süre bilgisayarında kalır.

<details>
<summary>v0.1.0 için HAR ile bağlantı</summary>

1. Edge veya Chrome’da HowLongToBeat’e giriş yap. Profilindeki oyunun **Düzenle** sayfasını aç.
2. **F12 → Ağ** sekmesini aç. Geliştirici araçlarının ayarlarında **Allow to generate HAR with sensitive data** seçeneğini aç ve sayfayı yenile.
3. **Export HAR (with sensitive data)** ile dosyayı kaydet. Oyun Saat’te oyunu seçip **HLTB bağla…** ile dosyayı aç. Geliştirme sürümünde bu seçenek sistem tepsisi menüsündedir.
4. HAR dosyası oturum bilgisi içerir. Bağlantıdan sonra sil.

</details>

## Kaynaktan derleme

Windows’ta Rust ve Visual Studio Build Tools’un C++ masaüstü araçlarıyla `build-windows.cmd` dosyasını çalıştır. Komut, Microsoft yükleyicisini NuGet’ten indirip `dist\OyunSaat-0.2.2-windows-x64.zip` paketini oluşturur. Elinde derlenmiş bir x64 EXE varsa yalnız paketleme için `package-windows.ps1 -ExePath <dosya>` komutunu çalıştır.
