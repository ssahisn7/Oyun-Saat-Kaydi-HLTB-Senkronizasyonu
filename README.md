# Oyun Saat

Oyun Saat, Windows’ta oyun sürelerini arka planda kaydeder. GOG oyunları dahil, eklediğin oyunları mevcut kısayollarından açabilirsin. Uygulama sistem tepsisinde çalışır ve süreleri bilgisayarında saklar.

**[Windows için OyunSaat.exe’yi indir](https://github.com/ssahisn7/oyun-saat/releases/download/v0.1.0/OyunSaat.exe)**

## Kullanım

1. `OyunSaat.exe` dosyasını aç ve **Oyun ekle…** ile oyunun `.exe` dosyasını seç.
2. Oyunu her zamanki kısayolundan başlat. Sayaç oyun açıldığında başlar, kapandığında durur.
3. Oyun Saat’in penceresini kapatabilirsin. Takip sistem tepsisinde sürer.

Kısayol önce bir CMD dosyası veya launcher açıyorsa, oyunun kendisini seç. Oyun açıkken **Görev Yöneticisi → Ayrıntılar** bölümünde oyun işlemine sağ tıkla ve **Dosya konumunu aç** seçeneğini kullan.

## HowLongToBeat (isteğe bağlı)

Oyun Saat, eşleştirdiğin profil kaydına bağlantıdan sonraki oynama süreni ekler. Oyun kapanınca otomatik gönderim denenir. İlk bağlantı için tarayıcıdan bir ağ kaydı (HAR) gerekir.

1. Edge veya Chrome’da HowLongToBeat’e giriş yap. Profilinde zaten bulunan oyunun **düzenleme** sayfasını aç. Adres `howlongtobeat.com/submit/edit/…` ile başlar.
2. **F12 → Network (Ağ)** sekmesini aç. Geliştirici araçlarının ayarlarında **Allow to generate HAR with sensitive data** seçeneğini aç. Ağ listesini temizle ve **Ctrl+Shift+R** ile sayfayı yenile.
3. **Export HAR (with sensitive data)** ile ağ kaydını kaydet. Oyun Saat’te oyunu seç, **HLTB bağla…** ile dosyayı aç ve gösterilen kayıt numarasını onayla.
4. HAR dosyasını sil. Dosya oturum bilgisi içerir ve paylaşılmamalıdır.

**Gönder** düğmesiyle yapılan güncelleme Windows’ta canlı bir HowLongToBeat hesabında doğrulandı. Otomatik gönderim henüz doğrulanmadı. Gönderim başarısız olursa süre bilgisayarında kalır. Oturumun süresi dolarsa aynı kaydı yeni bir HAR dosyasıyla tekrar bağla.

## Kaynaktan derleme

Windows’ta Rust ve Visual Studio Build Tools’un C++ masaüstü araçlarıyla `build-windows.cmd` dosyasını çalıştır. Uygulama `dist\OyunSaat.exe` konumuna yazılır.
