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
    `app-premium.my.id`.
  - Batas panjang chat: free max 4.000 karakter/pesan + max 50 pesan
    per conversation; VIP/admin tanpa batas di sisi kita (hanya batas
    upstream). Disimpan di `plans` (`max_message_chars`,
    `max_messages_per_conversation`).
  - History tamu BOLEH pindah ke akun login via
    `POST /api/auth/migrate-guest` (cocokkan `guest_device_id`).

---
<!-- Tambah ADR baru di bawah dengan nomor berurutan. Jangan hapus ADR lama — kalau keputusan berubah, tulis ADR baru yang membatalkan/mengganti ADR lama. -->

## ADR-017 — Alokasi cookie: nol-pemakai dulu + fallback tamu sesudah set habis
- Tanggal: 2026-12-08 (malam WIB)
- Diputuskan oleh: Rams (via parent orchestrator — menggantikan sebagian keputusan set-tetap 8 Des 05:42 WIB)
- Isi:
  - MENGGANTIKAN sebagian keputusan "VIP = 5 cookie yang sama
    selamanya / free = 1, set tidak pernah berubah" (8 Des 05:42):
    untuk conversation BARU user login free/VIP, backend DAHULUKAN
    cookie sehat non-tamu yang BELUM punya assignment DAN nol pinned
    conversation. Bila user masih punya slot assignment kosong,
    cookie itu ditambahkan ke set-nya (slot terendah MILIK user itu
    yang kosong — tidak pernah merebut slot orang lain); bila slot
    penuh, cukup pin saja tanpa assignment. Bila tidak ada cookie
    nol-pemakai, logika set tetap lama berlaku tidak berubah.
  - Fallback user login free/VIP: bila set sudah habis dicoba
    (tidak ada slot berikut dalam set), cadangan terakhir = cookie
    `is_guest` yang sehat dan least-loaded yang belum dicoba. Bila
    tidak ada, None (stuck sampai admin bertindak).
  - "Token habis" = cookie gagal/mati SAAT DIPAKAI (kuota habis /
    sesi mati di browser) — itulah yang memicu fallback. BUKAN dari
    probe token RSC: kolom `token_percent_used`/`token_status`
    (migrasi 0008) hanya tampilan admin dan tidak pernah dipakai
    alokasi/fallback (probe rapuh — next-action / x-deployment-id
    bisa berubah tiap deploy muse.ai).
  - Alasan: sesi tidak campur aduk (satu cookie = satu pemakai dulu,
    cookie baru tidak langsung menampung banyak user) + tamu sebagai
    cadangan token (cookie tamu yang selama ini menganggur jadi
    penyelamat saat set user habis, tanpa mengubah alokasi tamu
    sendiri).
  - TIDAK berubah: cabang admin (semua cookie, tanpa assignment),
    alokasi tamu (unassigned dulu lalu `is_guest`), mode muse2api
    (tidak memakai cookie sama sekali).
- Implementasi: migrasi 0008 (`token_*` di `upstream_cookies` +
  tabel `cookie_user_usage`), `pool.rs::pick_pin_for_new_conversation`
  + `next_fallback_cookie`, `cookies::update_cookie_token_status` /
  `record_cookie_user_usage` / `list_cookie_login_users`,
  `POST /api/admin/cookies/usage-refresh`, `client.rs` mencatat
  usage sesudah Done. Tes baru
  `cookie_allocation_zero_user_and_guest_fallback` (e2e_test.rs).
