# 01 — Kebutuhan AiSenpai (v2 — diputuskan Rams 8 Des 00:21 WIB)

> Dokumen ini diisi bareng Rams sebelum kode ditulis.
> Bagian bertanda **TODO (Rams)** = belum diputuskan.
> Bagian bertanda **USULAN** = usulan FufUkAfa — bukan keputusan.
> Bagian tanpa tanda = sudah disepakati / sudah terverifikasi.

## 1. Tujuan

Chat AI yang bisa dibuka dari web, aplikasi Android, dan lewat API
khusus client (API key) — jawabannya dari Muse via muse2api.
Backend ditulis **Rust** (Rams mau belajar Rust).

## 2. Bahasa & stack

- **Backend: Rust** — Axum + SQLx + PostgreSQL 16 (lihat `05-code-structure.md`).
- **Database: PostgreSQL** — schema di `backend/schema.sql` (sudah dites
  di Postgres 16: jalan 2x, 15 tabel, seed benar).
- **Web: SvelteKit + Netlify** (preferensi Rams 29 Nov: Netlify, bukan Vercel).
- **Android: Kotlin native + Jetpack Compose** (rencana).
- **Pembayaran: Tokopay** — https://docs.tokopay.id/

## 3. Model

- Sekarang: hanya **`muse-spark`** (upstream `muse-chat`) yang tersedia.
- Model lain: **`coming_soon` dulu** — tidak ada nama model palsu di-seed.
  Tambah baris baru di tabel `models` dengan status `coming_soon`
  saat modelnya benar-benar sudah dites ke upstream.

## 4. Role & limit token (per minggu, Senin–Minggu UTC)

| Role | Limit token / minggu | Keterangan |
|------|----------------------|------------|
| admin | tanpa limit | `users.role='admin'` |
| vip | 500.000.000 (500 jt) | dari subscription aktif, bayar via Tokopay |
| free | 50.000.000 (50 jt) | default saat daftar |

- Limit disimpan di tabel `plans` (`weekly_token_limit`), bukan hardcode.
- Token yang dihitung adalah **ESTIMASI** (upstream `usage` selalu 0):
  1 token per karakter CJK, 1 token per 4 karakter lain. Jangan klaim
  ini token asli dari Meta/Muse.
- Kuota dicek SEBELUM upstream dipanggil; penambahan kuota terjadi
  dalam transaksi yang sama dengan penyimpanan jawaban.

### Batas panjang chat (diputuskan Rams 8 Des 00:34 WIB — "yang normal aja")

- **Free:** max **4.000 karakter per pesan**, max **50 pesan per
  conversation**. Angka normal untuk chat app.
- **VIP:** **tanpa batas panjang chat di sisi kita** (NULL di `plans`)
  — batasnya hanya dari backend muse2api / upstream, kalau ada.
- **Admin:** sama seperti VIP (tanpa batas di sisi kita).
- Batas ini disimpan di `plans` (`max_message_chars`,
  `max_messages_per_conversation`), bukan hardcode.

## 5. Pembayaran (Tokopay)

- Gateway: Tokopay. Signature MD5 `md5(merchant_id:secret:ref_id)`.
- Channel: QRIS, BRIVA, BCAVA, BNIVA, MANDIRIVA, DANA, GOPAY,
  SHOPEEPAY, ALFAMART, INDOMARET (sesuai yang aktif di merchant Rams).
- Alur: buat order dari backend (harga diambil dari tabel `plans`,
  bukan dari client) → webhook terverifikasi + cek-ulang status ke
  Tokopay → baru aktifkan VIP (subscription 30 hari).
- **Harga VIP (diputuskan Rams 8 Des 00:34 WIB): Rp50.000 diskon 50%
  → bayar Rp25.000 / 30 hari.** Di `plans`: `price_idr=25000`,
  `original_price_idr=50000`, `discount_percent=50`.

## 6. Login (tanpa password)

- **Google OAuth** — login Google.
- **GitHub OAuth** — login GitHub.
- **Email + OTP** — kode 6 digit ke email, 10 menit, max 5 percobaan,
  tanpa password. Tidak ada kolom password di database.
- **Provider kirim OTP: SMTP Gmail** (diputuskan Rams 8 Des 00:34 WIB)
  — `smtp.gmail.com:587`, pakai **App Password Gmail 16 karakter**
  (bukan password biasa, Gmail wajib 2FA + App Password).
  Batas Gmail: ~500 email/hari untuk akun biasa — cukup untuk awal.
- Satu email = satu user, walau login lewat provider berbeda
  (identities terhubung ke `users` yang sama).
- Sesi: access JWT 15 menit + refresh token 30 hari (hash saja di DB).

## 7. Tamu (tanpa login)

- Max **5 chat per 30 menit**, dibatasi per **(IP + device_id)**.
- IP mentah tidak disimpan — hanya SHA-256 hash-nya.
- History tamu hanya bisa dibuka dari device yang sama.
- **History tamu BOLEH pindah ke akun login** (diputuskan Rams 8 Des
  00:34 WIB) — setelah login, client memanggil
  `POST /api/auth/migrate-guest` dengan `X-Device-Id` yang sama;
  backend memindahkan conversation tamu (`guest_device_id` cocok)
  ke `user_id` itu. Lihat `03-api-contract.md` §1.

## 8. Akses client

- **Web** (SvelteKit) dan **Android** (Kotlin) — login JWT seperti di §6,
  atau tamu seperti di §7.
- **API khusus client (API key)** — untuk AI agent lain seperti Hermes:
  - Key format `sk-aisenpai-...`, hanya hash + prefix yang disimpan,
    key lengkap hanya tampil sekali saat dibuat.
  - Struktur chat **OpenAI-compatible** (`POST /v1/chat/completions`,
    `GET /v1/models`) supaya langsung jalan di agent yang sudah
    mendukung OpenAI.
  - Limit token = limit pemilik key (role user itu).

## 9. Fitur MVP (chat)

- [x] Chat multi-turn (riwayat nyambung, tersimpan di server)
- [x] Streaming jawaban (SSE, efek ketik)
- [x] Buat chat baru, ganti chat, hapus chat (soft delete)
- [x] Markdown + tombol salin + regenerate
- [x] System prompt yang bisa diubah pengguna
- [x] Pilih model (hanya `muse-spark` untuk sekarang)
- [x] Hitung + tampilkan pemakaian token mingguan (estimasi)

## 10. Fitur fase 2 (belum disetujui)

- [ ] Gambar: `/v1/images/generations` (`muse-image`)
- [ ] Video: `/v1/videos` (async, polling task)
- [ ] Upload gambar/file sebagai referensi

## 11. Bukan fitur

- Tool-call / function calling — upstream tidak mendukung beneran.
- Hitung token akurat — upstream `usage` selalu 0.

## 12. Batasan yang sudah diketahui

- muse2api adalah reverse-engineer muse.ai web (bukan API resmi) —
  bisa rusak kalau Meta mengubah web-nya, sesi akun perlu renewal 48 jam.
- Satu akun upstream = serial (concurrency > 1 tidak menambah
  kecepatan kalau cuma 1 akun).
- Backend Rust butuh server always-on (VPS, systemd) — bukan Netlify
  Function (limit 60 detik, tanpa DB/state). Web tetap di Netlify.

## 13. Domain (diputuskan Rams 8 Des 00:34 WIB)

- **API Rust:** `https://aisenpai2api.app-premium.my.id`
- **Web:** `https://chat.app-premium.my.id`
- Backend Rust + web dipisah domain (API di subdomain sendiri,
  web di Netlify dengan custom domain di atas).

## 14. Pertanyaan yang masih terbuka untuk Rams

Tidak ada lagi yang menghalangi implementasi modul 1 (healthz +
models + auth OTP). Yang masih bisa berubah nanti: durasi VIP
(saat ini 30 hari), channel Tokopay yang aktif, dan apakah Room
offline dipakai di Android.
