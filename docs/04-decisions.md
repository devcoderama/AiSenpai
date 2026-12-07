# 04 — Keputusan (ADR log)

Catat setiap keputusan di sini dengan tanggal, biar tidak diulang / tidak lupa.

## ADR-001 — Nama repo: AiSenpai
- Tanggal: 2026-12-08
- Diputuskan oleh: Rams
- Isi: repo GitHub `devcoderama/AiSenpai`, proyek chat AI web + Android.

## ADR-002 — Desain dulu, kode belakangan
- Tanggal: 2026-12-08
- Diputuskan oleh: Rams
- Isi: repo dibuat dulu untuk merancang proyek (`docs/`), kode aplikasi baru ditulis setelah kebutuhan di `01-requirements.md` disepakati.

## ADR-003 — Upstream API: muse2api
- Tanggal: 2026-12-07
- Diputuskan oleh: Rams (repo + contoh curl)
- Isi: pakai `https://github.com/devcoderama/muse2api`, endpoint `POST /v1/chat/completions`, model `muse-chat` → `muse-spark`. Sudah terverifikasi hidup dari contoh curl Rams.

## ADR-004 — Hosting: Netlify, bukan Vercel
- Tanggal: 2026-11-29 (preferensi umum Rams) — diterapkan ke AiSenpai 2026-12-07
- Isi: proyek baru hosting di Netlify, Vercel sudah kebanyakan proyek. Badge 'Powered by Netlify' dimatikan.

## ADR-005 — Backend: proxy server-side, key tidak di client
- Tanggal: 2026-12-07
- Isi: web + Android hanya manggil `/api/chat` milik sendiri. Proxy (Netlify Function / SvelteKit `+server.ts`) yang pegang `MUSE2API_KEY` di env server. Alasan: key upstream = key admin muse2api (README muse2api), kalau taruh di client = sama dengan menyerahkan hak admin.

## ADR-006 — Stack web: SvelteKit
- Tanggal: 2026-12-07 (usulan, belum disetujui final)
- Isi: web pakai SvelteKit + adapter Netlify, sama seperti web SubSenpai. Status: USULAN — tunggu konfirmasi Rams di `01-requirements.md`.

## ADR-007 — Stack Android: Kotlin + Jetpack Compose
- Tanggal: 2026-12-07 (usulan, belum disetujui final)
- Isi: Android native Kotlin, Compose, OkHttp SSE, Room untuk history. Status: USULAN.

## ADR-008 — Repo Private + pemakaian pribadi
- Tanggal: 2026-12-08 00:04 WIB
- Diputuskan oleh: Rams ("private aja bre")
- Isi: repo `devcoderama/AiSenpai` diubah dari Public ke Private. Proyek untuk pemakaian pribadi saja, bukan publik. Catatan: repo sempat dibuat Public oleh browser (00:04 WIB) sebelum perintah ini — diubah ke Private sesudahnya.

## ADR-009 — Backend: Rust (Axum + SQLx + PostgreSQL), ganti proxy Netlify
- Tanggal: 2026-12-08 00:21 WIB
- Diputuskan oleh: Rams ("ane mau belajar rust kalo bisa pake rust")
- Isi: backend ditulis Rust. Axum + SQLx + PostgreSQL 16. Ini
  MENGGANTIKAN ADR-005 (proxy Netlify Function / SvelteKit `+server.ts`)
  sebagai backend — alasannya: butuh DB, sesi, pembayaran, dan
  rate-limit stateful, yang tidak bisa dipenuhi serverless 60 detik.
  Web tetap SvelteKit + Netlify (ADR-004/006 tidak berubah).
- Konsekuensi: backend butuh server always-on (VPS, systemd) —
  pola sama seperti backend Go SubSenpai.

## ADR-010 — Role & limit token mingguan
- Tanggal: 2026-12-08 00:21 WIB
- Diputuskan oleh: Rams
- Isi: role `admin` / `vip` / `free`. Admin tanpa limit. VIP
  500.000.000 token/minggu. Free 50.000.000 token/minggu (Senin–
  Minggu UTC). Limit disimpan di tabel `plans` (data, bukan hardcode).
  Token adalah ESTIMASI (upstream `usage` selalu 0) — 1 token per
  karakter CJK, 1 per 4 karakter lain.

## ADR-011 — Pembayaran: Tokopay
- Tanggal: 2026-12-08 00:21 WIB
- Diputuskan oleh: Rams (docs https://docs.tokopay.id/)
- Isi: gateway Tokopay. Signature MD5 `md5(merchant:secret:ref)`.
  VIP aktif hanya lewat webhook terverifikasi + cek-ulang status ke
  Tokopay. Harga VIP final BELUM diputuskan — `plans.price_idr`
  masih 0 (placeholder).

## ADR-012 — Login tanpa password: Google, GitHub, email + OTP
- Tanggal: 2026-12-08 00:21 WIB
- Diputuskan oleh: Rams
- Isi: login Google OAuth, GitHub OAuth, email + OTP (6 digit,
  10 menit, max 5 percobaan). Tanpa password — tidak ada kolom
  password di database. Satu email = satu user lintas provider.
  Sesi: access JWT 15 menit + refresh 30 hari.

## ADR-013 — Tamu: 5 chat per 30 menit (IP + device_id)
- Tanggal: 2026-12-08 00:21 WIB
- Diputuskan oleh: Rams
- Isi: tanpa login dibatasi 5 chat per 30 menit per (IP + device_id).
  IP mentah tidak disimpan — hanya SHA-256 hash. History tamu hanya
  dari device yang sama. Migrasi history tamu ke akun belum diputuskan.

## ADR-014 — API key client OpenAI-compatible (untuk Hermes dkk)
- Tanggal: 2026-12-08 00:21 WIB
- Diputuskan oleh: Rams
- Isi: client bisa akses lewat API key (`sk-aisenpai-...`) dengan
  struktur chat OpenAI (`POST /v1/chat/completions`, `GET /v1/models`)
  agar kompatibel dengan AI agent lain seperti Hermes. Yang disimpan
  hanya hash + prefix; key lengkap tampil sekali saat dibuat.
  Limit token = limit pemilik key.

## ADR-015 — Model: hanya muse-spark, lainnya coming_soon
- Tanggal: 2026-12-08 00:21 WIB
- Diputuskan oleh: Rams
- Isi: model yang tersedia sekarang hanya `muse-spark`. Model lain
  status `coming_soon` dulu — jangan seed nama model palsu.

## ADR-016 — Harga VIP, SMTP Gmail, domain, batas chat, migrasi tamu
- Tanggal: 2026-12-08 00:34 WIB
- Diputuskan oleh: Rams
- Isi:
  - Harga VIP Rp50.000 diskon 50% → bayar Rp25.000 / 30 hari
    (`plans.price_idr=25000`, `original_price_idr=50000`,
    `discount_percent=50`).
  - OTP dikirim via SMTP Gmail (`smtp.gmail.com:587`, App Password
    16 karakter, batas ~500 email/hari).
  - Domain API Rust `aisenpai2api.app-premium.my.id`, web
    `chat.app-premium.my.id`.
  - Batas panjang chat: free max 4.000 karakter/pesan + max 50 pesan
    per conversation; VIP/admin tanpa batas di sisi kita (hanya batas
    upstream). Disimpan di `plans` (`max_message_chars`,
    `max_messages_per_conversation`).
  - History tamu BOLEH pindah ke akun login via
    `POST /api/auth/migrate-guest` (cocokkan `guest_device_id`).

---
<!-- Tambah ADR baru di bawah dengan nomor berurutan. Jangan hapus ADR lama — kalau keputusan berubah, tulis ADR baru yang membatalkan/mengganti ADR lama. -->
