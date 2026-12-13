# Oyun Saat

Windows 10 ve 11 için Rust ile yazılmış oyun süresi takipçisi. Oyunları bir kez .exe dosyalarından ekle. Sonra oyunları mevcut kısayollarından aç. Uygulama penceresi kapatıldığında takip sistem tepsisinde sürer. Tepsi menüsünden Windows açılışında başlamasını ayarlayabilir veya uygulamadan çıkabilirsin.

## Windows derlemesi

Derlemek için Rust, x64 MSVC hedefi ve Visual Studio Build Tools'un C++ masaüstü araçları gerekir. Kaynak klasöründe `build-windows.cmd` dosyasını çalıştır. Sonuç `dist\OyunSaat.exe`. Derlenen uygulama için Rust ve derleme araçları gerekmez.

İlk açılışta **Oyun ekle…** düğmesinden oyunun kendi .exe dosyasını seç. Kısayol bir başlatıcıyı açıyorsa oyunun asıl çalışan .exe dosyasını ekle.

Uygulama üç saniyede bir süreç listesine bakar ve yalnızca seçilen tam yürütülebilir dosya yollarını eşleştirir. Aynı oyunun birden çok kopyası aynı anda açılırsa tek süre sayılır. Oyun açık kaldığı sürece sayar. Windows uyku süresi sayılmaz. Süre örnekleme aralığına göre birkaç saniye eksik kalabilir. Uygulama, süreleri yaklaşık 30 saniyede bir ve oyun kapanınca `%LOCALAPPDATA%\OyunSaat\games.json` dosyasına kaydeder.

## HowLongToBeat bağlantısı

Bu sürüm HowLongToBeat’in belgelenmemiş web uçlarını kullanır. Bağlantı mevcut bir kişisel oyun kaydına yapılır. Uygulama profildeki başlangıç süresine daha sonra takip ettiği süreyi ekler. Gönderimden önce kaydı okur ve güncellemenin sonucunu tekrar okuyarak doğrular. Bir ağ kesintisi olursa hedef toplam yerelde kalır ve aynı toplamla yeniden denenir.

1. Edge veya Chrome’dan HowLongToBeat’e giriş yap. Oyunun profilindeki düzenleme sayfasını aç. Adres `https://howlongtobeat.com/submit/edit/…` şeklindedir.
2. Geliştirici araçlarının **Network** sekmesini aç. Geliştirici araçları ayarlarında **Allow to generate HAR with sensitive data** seçeneğini etkinleştir. Ağ listesini temizle ve düzenleme sayfasını yeniden yükle.
3. Ağ kaydını **Export HAR (with sensitive data)** ile yerel bir dosyaya aktar. Oyun Saat’te oyunu seç, **HLTB bağla…** düğmesine bas ve dosyayı seç. Gösterilen kayıt numarasını kontrol et.
4. İşlem bitince HAR dosyasını sil. Dosya oturum çerezleri içerir. Uygulama gerekli HowLongToBeat oturum bilgisini Windows kullanıcı hesabına bağlı şifrelemeyle saklar.

Oyunlar kapandıktan sonra gönderim otomatik denenir. **Gönder** düğmesi hemen yeniden dener. Oturum süresi dolarsa aynı oyun kaydı için bağlantıyı yeni bir HAR dosyasıyla yenile. Sitedeki sürenin başka bir yerden değiştiği görülürse uygulama yazmayı durdurur. Yeni bir başlangıç tutarı belirlemek için bağlantıyı kaldırıp yeniden bağlayabilirsin. Yerel oynama süresi korunur.

HowLongToBeat kapalıyken veya bağlantı eklenmemişken yerel takip çalışır. Windows’ta canlı hesapla senkronizasyon ve RAM/CPU ölçümü henüz yapılmadı.

## Geliştirme kontrolleri

```text
cargo test --locked
cargo check --locked --features check-win
```

İkinci komut, Linux’ta da Win32 çağrılarının tiplerini kontrol eder. Windows derlemesi ve çalıştırma testleri ayrıca gerekir.
