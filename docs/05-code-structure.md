# 05 — Rancangan Struktur Kode (Rust)

> Status: RANCANGAN + MODUL 1–2 SELESAI 8 Des 00:53 WIB.
> Modul 2 (auth email-OTP) SUDAH JALAN dan dites live end-to-end:
> start → email OTP ditangkap dummy SMTP → finish kode benar dapat
> JWT + refresh token (user free) → refresh jalan → migrate-guest
> memindahkan 2 conversation tamu → logout mencabut session →
> refresh sesudah logout 401. Kode salah 400 (attempts tercatat),
> kode reuse 400, rate-limit 5 OTP/jam (ke-6 ditolak). Gmail asli
> BELUM dites (butuh App Password Rams) — mailer sudah mendukung
> STARTTLS Gmail, tes di atas memakai SMTP dummy lokal tanpa TLS.
> Modul 1 SELESAI 8 Des 00:44 WIB.
> Modul 3 (chat + limit + upstream) SELESAI 8 Des 01:18 WIB, dites
> live end-to-end lawan upstream DUMMY (bukan muse2api asli — key
> asli tidak dipakai di tes): SSE stream jalan (event meta
> conversation_id + chunk diteruskan + [DONE]), jawaban assistant
> tersimpan utuh di DB, kuota mingguan tercatat (free 50 jt, admin
> bypass saat total 50 jt), tamu 5 conversation/30 mnt (ke-6 429),
> model coming_soon 400, pesan 5000 karakter free 400, delete +
> GET sesudahnya 404. Bug yang ketemu: prefix "data:" ganda di SSE
> (Event::data nambah prefix sendiri) — sudah diperbaiki + retest.
> Upstream ASLI belum dites (butuh key + server muse2api hidup).
> Modul 5 (API key + /v1/chat/completions) SELESAI 8 Des 01:23 WIB,
> dites live end-to-end lawan upstream DUMMY: POST /api/keys (JWT)
> mengembalikan key `sk-aisenpai-...` 44 karakter SEKALI, GET
> /api/keys hanya menampilkan prefix, DB hanya menyimpan prefix
> 12 char + hash SHA-256. POST /v1/chat/completions stream=false
> dan stream=true jalan dengan API key (usage estimasi tercatat,
> last_used_at terisi), JWT di /v1 ditolak 401, key salah 401,
> pesan 5000 karakter 400, kuota habis 429, DELETE /api/keys/:id
> mencabut (is_active=false) dan key yang dicabut ditolak 401.
> /v1/* stateless (tanpa conversation), limit mengikuti role pemilik.
> Modul 6 (OAuth Google + GitHub) SELESAI 8 Des 01:30 WIB, dites
> live end-to-end lawan provider OAuth DUMMY: GET /api/auth/google
> dan /github -> 302 ke provider dengan state HMAC-SHA256 (10
> menit, verifikasi constant-time) + redirect internal; callback
> tukar code -> profil -> user dibuat + JWT/refresh diterbitkan ->
> 302 ke web dengan token di FRAGMENT (#). GitHub dengan email
> sama menempel ke user yang sama (identity ke-2; email diambil
> dari /user/emails karena /user mengembalikan null). Tanpa
> kredensial di env -> 500 "belum dikonfigurasi" (server tetap
> jalan). State palsu 400, redirect eksternal 400, redirect=/chat
> dihormati. Bug ketemu: kolom identities.provider enum
> auth_provider menolak parameter text — diperbaiki dengan cast
> ::auth_provider; jalur email-OTP dites ulang sesudah perbaikan
> (identity email tetap terbentuk). OAuth ASLI (Google/GitHub
> beneran) belum dites — butuh client ID/secret Rams di env VPS.
> Disetujui Rams 8 Des 00:21 WIB (Rust, role + limit, Tokopay, auth
> Google/GitHub/email-OTP, tamu 5 chat/30 mnt, API key OpenAI-compatible).
> Modul 1 (`/healthz` + `GET /v1/models` + `GET /api/models`) SUDAH
> JALAN dan dites live: `cargo check` lolos, server jalan, `/healthz`
> 200 `{"status":"ok"}`, `/v1/models` 200 berisi `muse-spark`
> `available`, `/healthz` 503 saat DB mati (3 detik setelah
> `acquire_timeout` ditambah — sebelumnya menggantung ~30 detik).
> Bug yang ketemu saat tes: enum Postgres (`model_status`) tidak bisa
> di-decode sqlx ke String — diperbaiki dengan `status::text` di query
> (lihat `models/mod.rs`). Kode sudah `cargo fmt`.
> Modul 2+ masih TODO — implementasi per modul menyusul satu per satu.

## 0. Ringkasan keputusan (detail di `04-decisions.md` ADR-009 s.d. 014)

- Bahasa backend: **Rust** (Rams mau belajar Rust).
- Framework: **Axum** (Tokio) + **SQLx** (PostgreSQL) + **serde**.
- Database: **PostgreSQL 16** — `backend/schema.sql` (canonical) =
  `backend/migrations/0001_init.sql`. Sudah dites: jalan 2x di
  Postgres 16 bersih (exit 0, idempotent), 15 tabel, seed benar,
  3 negative-check ditolak DB (email duplikat beda huruf, conversation
  tanpa owner, guest count 6).
- Hosting backend: **VPS always-on** (systemd + reverse proxy), BUKAN
  Netlify Function — butuh DB, sesi, pembayaran, dan state rate-limit.
  Web tetap SvelteKit + Netlify, Android tetap Kotlin — keduanya
  manggil API Rust ini, bukan muse2api langsung.
- Model: hanya `muse-spark` yang `available`. Model lain
  `coming_soon` — JANGAN seed nama palsu.

## 1. Peta repo

```
AiSenpai/
├── docs/
│   ├── 01-requirements.md   # kebutuhan (v2: Rust + role + Tokopay + auth + tamu + API key)
│   ├── 02-architecture.md   # arsitektur Rust + VPS (pengganti proxy Netlify)
│   ├── 03-api-contract.md   # kontrak API lengkap (auth/chat/models/keys/payments)
│   ├── 04-decisions.md      # ADR-001 s.d. 014
│   └── 05-code-structure.md # file ini
├── backend/                 # Rust — Axum + SQLx + PostgreSQL
│   ├── Cargo.toml           # workspace + dependensi (lihat §2)
│   ├── .env.example         # daftar env, TANPA nilai asli
│   ├── README.md            # cara jalanin lokal (untuk belajar Rust)
│   ├── schema.sql           # canonical schema (baca + review di sini)
│   ├── migrations/
│   │   ├── 0001_init.sql    # = schema.sql, dipakai sqlx migrate
│   │   ├── 0002_native_upstream.sql … 0006_guest_ephemeral.sql
│   │   ├── 0007_plans_methods_polling.sql # plans kolom baru + payment_methods + webhook dihapus
│   │   └── README.md        # aturan migrasi (jangan edit 0001 sesudah deploy)
│   └── src/
│       ├── main.rs          # entrypoint: baca env, konek DB, pasang router, serve
│       ├── config.rs        # struct Config dari env (semua secret dari env)
│       ├── db.rs            # PgPool SQLx
│       ├── error.rs         # AppError -> status HTTP + JSON {error:{code,message}}
│       ├── auth.rs          # JWT (access 15 mnt) + hash refresh/OTP/API-key (SHA-256)
│       ├── tokens.rs        # estimasi token (CJK=1, lain=1/4 karakter)
│       ├── middleware/
│       │   ├── auth.rs      # Bearer JWT -> user, atau Bearer API key -> user
│       │   └── guest.rs     # identifikasi tamu (ip_hash + device_id dari header)
│       ├── models/          # struct serde <-> tabel (users, conversations, ...)
│       │   └── mod.rs
│       ├── routes/
│       │   ├── mod.rs       # gabung semua router + /healthz
│       │   ├── auth.rs      # Google/GitHub/email-OTP/sessions
│       │   ├── chat.rs      # /api/chat + /api/conversations + /api/messages
│       │   ├── openai.rs    # /v1/chat/completions + /v1/models (API key)
│       │   ├── keys.rs      # /api/keys (buat/list/revoke API key)
│       │   ├── payments.rs  # /api/payments/* (poller 1 mnt, tanpa webhook)
│       │   ├── admin.rs     # /api/admin/* (role admin saja)
│       │   └── admin_plans.rs # /api/admin/plans + /api/admin/payment-methods + GET /api/plans + GET /api/payment-methods
│       └── services/
│           ├── mod.rs
│           ├── limits.rs    # role efektif + cek kuota mingguan (FOR UPDATE)
│           ├── upstream.rs  # client muse2api (reqwest, SSE passthrough)
│           ├── guest.rs     # jatah tamu 5 chat / 30 menit
│           ├── tokopay.rs   # create order + cek status (is_paid)
│           ├── payment_poller.rs # poller Tokopay 1 menit (ganti webhook)
│           ├── billing.rs   # paid -> subscription + role vip (idempotent)
│           └── mail.rs      # kirim OTP email (provider menyusul)
├── web/                     # SvelteKit + Vercel — web client (app-premium.my.id)
├── admin-web/               # SvelteKit + Vercel — dashboard admin (aisenpai-teal.vercel.app)
└── android/                 # Kotlin + Jetpack Compose (rencana, belum dibuat)
```

## 2. `backend/Cargo.toml` — dependensi inti

```toml
[package]
name = "aisenpai-server"
version = "0.1.0"
edition = "2021"

[dependencies]
axum = "0.8"
tokio = { version = "1", features = ["full"] }
sqlx = { version = "0.8", features = ["postgres", "runtime-tokio", "uuid", "chrono", "json"] }
serde = { version = "1", features = ["derive"] }
serde_json = "1"
uuid = { version = "1", features = ["v4", "serde"] }
chrono = { version = "0.4", features = ["serde"] }
jsonwebtoken = "9"
reqwest = { version = "0.12", features = ["json", "stream"] }
sha2 = "0.10"
md5 = "0.7"          # HANYA untuk signature Tokopay (MD5), bukan untuk password/hash rahasia
rand = "0.8"
tower-http = { version = "0.6", features = ["cors", "trace"] }
tracing = "0.1"
tracing-subscriber = "0.3"
dotenvy = "0.15"
```

Catatan belajar Rust (buat Rams):
- `axum` = framework HTTP-nya (kayak Express/chi, tapi Rust).
- `sqlx` = query SQL langsung (tanpa ORM berat) — schema.sql yang
  jadi sumber kebenaran, bukan model Rust-nya.
- `md5` di sini BUKAN untuk keamanan password — Tokopay memang
  memakai MD5 untuk signature (`md5(merchant:secret:ref)`). Password
  tidak ada di proyek ini (login tanpa password).

## 3. Alur utama (baca ini sebelum nulis kode)

### 3.1 Chat user login — `POST /api/chat`
1. Middleware auth: Bearer JWT -> `users.id` + `role`.
2. `services/limits.rs`: hitung role efektif (admin / vip aktif /
   free), ambil `weekly_token_limit` dari `plans`, kunci baris
   `user_token_usage_weekly` (`SELECT ... FOR UPDATE`), tolak 429
   bila kuota minggu ini habis. Admin dilewati (limit NULL).
3. Validasi: model `status='available'`, messages tidak kosong,
   panjang total dibatasi (mis. 100k karakter — TODO tentukan angka).
4. Simpan pesan user ke `messages` (estimasi prompt dihitung dulu).
5. `services/upstream.rs`: POST ke muse2api
   `/v1/chat/completions` dengan `stream=true`, teruskan SSE ke
   client sambil merangkai jawaban lengkap.
6. Setelah selesai: simpan pesan assistant + estimasi completion,
   tambah `total_tokens` ke `user_token_usage_weekly` dalam transaksi
   yang sama. Kalau upstream gagal di tengah, jangan tambah kuota
   untuk jawaban yang tidak lengkap.

### 3.2 Chat tamu ephemeral — `POST /api/chat` tanpa JWT (migrasi 0006, 8 Des 2026)
1. Middleware guest: baca `X-Device-Id` + IP -> `ip_hash` (SHA-256).
2. `services/guest.rs`: bulatkan waktu ke jendela 30 menit.
   `consume_guest_ephemeral_chat()`: bila `ephemeral_session_id`
   sudah dikenal dalam jendela ini, turn lanjutan TIDAK memakan
   jatah; bila baru, `consume_guest_chat()` mengunci baris
   `guest_limits`, tolak 429 bila `chat_count` sudah 5. Tanpa id
   sesi yang dikenal, tiap request dihitung chat baru.
3. Tamu TIDAK membuat baris `conversations`, TIDAK `insert_message`,
   TIDAK menyimpan jawaban. History disusun dari `req.messages`
   (client-held, boleh role `assistant`); `conversation_id` di
   request tamu ditolak 400. Pin cookie + thread upstream TIDAK
   ditulis ke DB — thread hanya in-memory (`NativeClient.thread_ids`)
   dan dikirim ke client (`event: thread` / JSON `upstream_thread_id`)
   untuk dilanjutkan di turn berikut. Lampiran tamu ditolak 400
   (upload + chat); media generate dilewati untuk tamu.
4. Satu-satunya catatan tamu: `guest_limits` (jatah),
   `guest_ephemeral_sessions` (penanda sesi/jatah), dan
   `cookie_guest_seen` (upsert anonim per cookie+hash device, hanya
   mode native, saat chat `Done`). `GET /api/conversations` tamu
   → `[]`; `GET`/`DELETE /api/conversations/:id` tamu → 404;
   `migrate-guest` → 0.

### 3.3 Login email + OTP — `POST /api/auth/email/start` + `/finish`
1. Start: buat kode 6 digit acak, simpan HANYA `code_hash`
   (SHA-256 + pepper env) ke `email_otps`, kirim via `services/mail.rs`.
   Expires 10 menit. Rate-limit: max 3 OTP/jam per email (TODO).
2. Finish: cek hash (constant-time), cek `attempts < 5`,
   `expires_at > now()`, `used_at IS NULL`. Kalau lolos: tandai
   `used_at`, cari/buat user + identity `email`, buat session
   (refresh hash), balas access JWT (15 mnt) + refresh token.
3. Google/GitHub: alur OAuth standar (authorization code ->
   token -> userinfo -> cari/buat user + identity). Detail
   client-id/secret di env, callback URL didaftarkan di provider.

### 3.4 API key client (Hermes / agent lain) — `POST /v1/chat/completions`
1. Middleware auth: header `Authorization: Bearer sk-aisenpai-...`
   -> SHA-256 -> cari di `api_keys` (`is_active`, belum expired).
2. Update `last_used_at` (best-effort, jangan gagalkan request).
3. Limit token = limit pemilik key (role user itu), sama seperti
   3.1. Bedanya: tidak ada session/JWT, dan response HARUS
   OpenAI-compatible persis (lihat `03-api-contract.md` §5).
4. `GET /v1/models`: daftar model dari tabel `models` — hanya
   yang `status='available'`, plus yang `coming_soon` dengan
   penanda (client tidak boleh memilihnya).
5. Tool calling (emulasi, 8 Des 2026 — butir 30): request boleh
   membawa `tools` + `tool_choice` (maks 32); route menyuntik
   blok instruksi ke prompt upstream, mem-parse balasan JSON model
   jadi `tool_calls` OpenAI-compatible, dan menerjemahkan pesan
   role `"tool"` lanjutan jadi teks upstream. Backend TIDAK
   mengeksekusi tool. Bila tools aktif, upstream dipanggil SEKALI
   tanpa streaming (parse butuh teks lengkap); stream=true tetap
   dibalas SSE dari teks yang sudah lengkap.

### 3.5 Bayar VIP — Tokopay (webhook DIHAPUS 8 Des 2026, migrasi 0007)
1. `POST /api/payments/create`: user login, pilih plan (slug apa
   pun yang `is_active` + `price_idr > 0`) + channel (harus ada di
   tabel `payment_methods` dan `is_active` — data, bukan konstanta;
   plan `free`/harga 0 → 400). Backend hitung harga dari tabel
   `plans` (JANGAN percaya harga dari client), buat `reference`
   unik `AIS-<yyyymmdd>-<acak>`, simpan payment `pending`,
   panggil Tokopay `GET https://api.tokopay.id/v1/order`
   dengan signature `md5(merchant_id:secret:reference)`.
2. Balas `checkout_url` / `qr_url` / `va_number` + `expires_at` (+ `plan_slug`).
3. Poller `services/payment_poller.rs` (spawn di `main.rs`, tiap
   60 detik, tick pertama langsung): sweep payment pending yang
   sudah lewat `expires_at` → `expired`, lalu ambil maks 20
   pending tertua (sekuensial) dan `check_order` ke Tokopay.
   Hanya bila status benar `Success`/`Completed`: `billing.rs`
   tandai payment `paid`, buat `subscriptions` 30 hari, ubah
   `users.role='vip'` — semua dalam satu transaksi (FOR UPDATE,
   idempotent). Status `Failed`/`Expired`/`Cancelled` dicerminkan
   ke `payments.status`; `Unpaid` dibiarkan pending. Error jaringan
   hanya di-log warn, loop tidak crash. Bila Tokopay belum
   dikonfigurasi, poller log warn SEKALI lalu skip tiap tick.
   Webhook `POST /api/payments/webhook/tokopay` DIHAPUS beserta
   `verify_callback` / `reff_to_uuid` / `signature` /
   `constant_time_eq` di `tokopay.rs` (dan dependensi `md5`);
   tabel `webhook_events` dibiarkan di DB sebagai jejak audit lama.
   URL callback di merchant Tokopay boleh dikosongkan.
4. Jalur aktivasi kedua: `POST /api/payments/:id/check`
   (tombol "Cek Pembayaran" di client) — alur cek-ulang yang sama
   (`recheck_and_activate`, SATU-SATUNYA jalur aktivasi bersama
   poller). JANGAN aktifkan VIP dari redirect browser.
5. Paket + metode dikelola admin dari DB: tabel `plans` tambah
   `description` / `features` / `is_highlighted` / `sort_order`,
   tabel baru `payment_methods` (seed 10 channel; kategori
   `pulsa` hanya di CHECK — tidak ada channel pulsa yang di-seed).
   Endpoint: `GET /api/plans` + `GET /api/payment-methods`
   (publik, hanya yang aktif) dan CRUD admin di
   `routes/admin_plans.rs` (audit log `plan.*` /
   `payment_method.*`).

## 4. Env yang dibutuhkan (lihat `backend/.env.example`)

```
DATABASE_URL=postgres://user:pass@localhost:5432/aisenpai
MUSE2API_BASE_URL=https://muse2api.app-premium.my.id
MUSE2API_KEY=<key admin upstream — JANGAN commit>
# Modul 10 — Native Upstream (Fase 1): UPSTREAM_MODE=muse2api (default) |
# native; COOKIE_ENC_KEY = base64 32 byte (openssl rand -base64 32),
# wajib bila mode native; NATIVE_CONCURRENCY=4 (default).
# Fase 2: NATIVE_CHROMIUM_PATH (kosong = auto-detect, installer VPS
# pasang Google Chrome), NATIVE_FIRST_TOKEN_TIMEOUT_SECS=40,
# NATIVE_CHAT_TIMEOUT_SECS=300.
UPSTREAM_MODE=muse2api
COOKIE_ENC_KEY=<base64 32 byte — JANGAN commit>
NATIVE_CONCURRENCY=4
JWT_SECRET=<acak panjang — JANGAN commit>
OTP_PEPPER=<acak panjang — JANGAN commit>
GOOGLE_CLIENT_ID= / GOOGLE_CLIENT_SECRET=
GITHUB_CLIENT_ID= / GITHUB_CLIENT_SECRET=
TOKOPAY_MERCHANT_ID= / TOKOPAY_SECRET_KEY=
TOKOPAY_API_URL=https://api.tokopay.id
APP_BASE_URL=https://app-premium.my.id
API_BASE_URL=https://aisenpai2api.app-premium.my.id
# SMTP Gmail untuk OTP (App Password 16 karakter, bukan password biasa)
SMTP_HOST=smtp.gmail.com
SMTP_PORT=587
SMTP_USER=<alamat gmail pengirim>
SMTP_PASS=<App Password Gmail>
```

Semua secret hanya di env server / VPS — tidak ada di repo, tidak ada
di `schema.sql`, tidak ada di log.

## 5. Urutan implementasi yang disarankan (buat belajar Rust)

1. ✅ `main.rs` + `/healthz` + koneksi DB (Modul 1, selesai 00:44).
2. ✅ `models` + `GET /v1/models` (Modul 1, selesai 00:44).
3. ✅ Auth email-OTP (Modul 2, selesai 00:53 — dites end-to-end).
4. ✅ Chat login + limit mingguan + upstream SSE (Modul 3, selesai 01:18).
5. ✅ Tamu + API key (`/v1/chat/completions`) (Modul 5, selesai 01:23).
   Chat tamu sudah jalan di Modul 3; Modul 5 menambah API key +
   `/v1/chat/completions`.
6. ✅ Google/GitHub OAuth (Modul 6, selesai 01:30).
7. ✅ Tokopay (Modul 7, selesai 01:37).
   Dites live lawan Tokopay DUMMY (GET /v1/order + /v1/check-order,
   kontrak DIVERIFIKASI dari SubSenpai yang sudah jalan — POST JSON
   "Order Advanced" di docs TIDAK dipakai karena selalu balas
   "JSON not valid" untuk merchant ini). Harga dari plans (VIP
   Rp25.000/30 hari; client kirim amount sendiri diabaikan),
   channel divalidasi dari daftar docs. Cek pembayaran (gateway
   Unpaid -> pending; Success -> paid + role vip + subscription
   30 hari) jalan; webhook signature md5 diverifikasi waktu-konstan
   (salah -> 403 {"status":false}); webhook Success mengaktifkan
   + MEMPERPANJANG subscription (30 hari lagi, tetap 1 baris);
   webhook yang sama dikirim ulang TIDAK memperpanjang lagi
   (idempotensi via webhook_events + FOR UPDATE di billing).
   Tanpa kredensial di env -> 500 "belum dikonfigurasi". Tokopay
   ASLI belum dites — butuh merchant ID + secret Rams di env VPS
   (jangan pernah paste di chat).
   Perbaikan sesudah push cfc91bae (8 Des ~01:45 WIB, belum di-push):
   route duplikat di mod.rs dihapus, error compile di payments.rs
   (closure async) diperbaiki, + `GET /api/payments` (daftar payment
   milik user) — dites ulang live lawan dummy, semua skenario lolos.
   Perubahan 8 Des 2026 (migrasi 0007, belum di-deploy): webhook
   DIHAPUS, diganti poller 1 menit (`payment_poller.rs`); create
   terima plan aktif berbayar apa pun + channel dari tabel
   `payment_methods`; CRUD plan/metode di `admin_plans.rs`.
8. ✅ Admin endpoints + audit log (Modul 8, selesai 01:42).
   `GET /api/admin/users` (cari email + paginasi), `POST
   /api/admin/users/:id/role` (admin/vip/free, dicatat audit log;
   admin tidak bisa ubah role sendiri), `GET /api/admin/payments`,
   `GET /api/admin/usage` (agregat per role minggu ini), `GET
   /api/admin/audit-logs` (tambahan modul 8). Tanpa token -> 401,
   bukan admin -> 403 (variant Forbidden baru). Bootstrap admin
   pertama lewat psql (`UPDATE users SET role='admin'`). Bug
   ketemu saat tes: kolom pemakaian bernama `total_tokens` (bukan
   `total_tokens_estimated`); `SUM(bigint)` di Postgres hasilnya
   NUMERIC -> harus `::bigint`; `#[serde(flatten)]` di query
   pagination gagal parse `limit=1` (string) -> field ditulis
   eksplisit. Catatan: ubah role ke vip secara manual TIDAK
   membuat subscription (tanpa masa berlaku) — VIP dari pembayaran
   yang punya subscription 30 hari; job penurunan VIP saat
   subscription habis masih TODO.
9. ✅ Web frontend (Modul 9, selesai 02:02) — DIPISAH DUA HOSTING
   (keputusan Rams 8 Des 01:42 WIB): `web/` = web client
   (app-premium.my.id), `admin-web/` = dashboard admin
   (aisenpai-teal.vercel.app). Keduanya SvelteKit + adapter-netlify,
   tema gelap, UI Indonesia. Backend ditambah CORS untuk kedua
   domain + localhost:5173/5174 (sebelumnya tower-http cors ada di
   Cargo.toml tapi layer-nya belum dipasang — browser bakal blokir).
   Web client: landing, login Google/GitHub/email-OTP, callback
   fragment + migrate-guest, chat SSE streaming (fallback non-stream
   bila stream kosong; perbaikan bug remount goto() saat streaming),
   pengaturan (usage + API keys), premium (VIP Rp25.000, 10 channel,
   checkout QR/VA + Cek Pembayaran). Dashboard admin: ringkasan
   usage, pengguna + ubah role (audit log), pembayaran, audit log —
   gaya Rams (tombol sebaris, toggle Tokopay, tabel pendek + detail).
   Dites live lawan backend dummy (Playwright): web 21/21 cek lolos,
   admin 23/24 (1 asersi tes kedaluwarsa, bukan bug). Yang belum:
   OAuth asli, Tokopay asli, deploy Netlify (netlify.toml siap;
   domain admin masih perlu diputuskan Rams), markdown rendering
   pesan (sengaja belum).
10. Android app (Kotlin/Compose) — DIHENTIKAN SEMENTARA (8 Des 02:06
    WIB: hasil kerja agen pembangun ke-flag sistem, tidak bisa
    dilanjutkan dari sini). Bila Rams minta lagi nanti, mulai fresh
    dengan brief yang sama (lihat `docs/02-architecture.md` §3).
11. ✅ Deploy VPS (8 Des 02:11 WIB): `deploy/install-vps.sh`
    (idempoten, pola SubSenpai) + `deploy/systemd/aisenpai-api.service`
    + `deploy/README.md`. Script: Postgres + role/db aisenpai, env
    /etc/aisenpai/backend.env (mode 600, rahasia dibuat di VPS),
    rustup minimal, cargo build --release, schema idempoten, systemd,
    backup harian pg_dump (7 hari), vhost nginx + Let's Encrypt
    (tanpa redirect paksa — pelajaran Cloudflare Flexible).
    Port API dipilih otomatis saat install (cek bentrok dulu, kandidat
    3000–3100; port lama dipertahankan saat update; bisa dipaksa lewat
    env API_PORT).
    **LIVE 8 Des ~04:00 WIB (Rams jalanin installer):** build release
    2m02s (16 warning dead-code, bukan error), skema 15 tabel OK,
    sertifikat Let's Encrypt terbit (kedaluwarsa 2027-03-07), port
    3000 kosong & dipakai, `systemctl is-active aisenpai-api` =
    active, `/healthz` OK. Diverifikasi dari luar VM:
    `https://aisenpai2api.app-premium.my.id/healthz` 200
    `{"status":"ok"}` + `/api/models` 200 muse-spark available.
    Yang masih harus Rams lakukan di VPS: isi kredensial di env
    (MUSE2API_KEY, OAuth, Tokopay, SMTP), restart service, promosi
    admin pertama via psql.
12. ✅ Deploy web ke Vercel (8 Des 04:12–04:27 WIB, keputusan Rams):
    `web/` + `admin-web/` pindah `adapter-netlify` ->
    `@sveltejs/adapter-vercel` (runtime `nodejs22.x`; adapter menolak
    build di Node 24 tanpa runtime eksplisit). Project Vercel di tim
    `smilans' projects`: `aisenpai-web` (root `web`) +
    `aisenpai-admin` (root `admin-web`), env `PUBLIC_API_BASE_URL`,
    domain custom `chat.app-premium.my.id` +
    `admin.app-premium.my.id` (CNAME `cname.vercel-dns.com`).
    **Pindah domain client 8 Des ~04:51 WIB (keputusan Rams): web
    client pindah dari `chat.app-premium.my.id` ke apex
    `app-premium.my.id`** — Rams sudah pasang apex di project
    Vercel `aisenpai-web` (verified) + DNS-nya; apex terverifikasi
    live menyajikan web client. Yang diubah di repo: default
    `APP_BASE_URL` di `backend/src/config.rs` + `APP_BASE_URL` di
    `deploy/install-vps.sh` -> `https://app-premium.my.id`, CORS
    tambah `https://app-premium.my.id` (chat. tetap diizinkan),
    dokumen diperbarui. **Rams masih harus:** ubah `APP_BASE_URL`
    di `/etc/aisenpai/backend.env` (installer mempertahankan env
    lama — tidak ikut berubah) + restart service. `chat.` sudah
    tidak terpasang di project Vercel — mati bila dibuka.
    **Domain admin 8 Des ~06:34 WIB (keputusan Rams, "biar aman"):
    `admin.app-premium.my.id` dilepas dari project Vercel
    `aisenpai-admin` — admin hanya lewat URL bawaan Vercel
    `https://aisenpai-teal.vercel.app`.**
    **Redesign UI web client ala ChatGPT 8 Des ~05:20 WIB
    (permintaan Rams, "semirip mungkin"):** acuan diambil dari
    chatgpt.com langsung — halaman publik, login Google
    `youtube.lynk@gmail.com` (sesi sudah aktif, tanpa password),
    dan halaman Pengaturan. Hasil: app shell sidebar 260px
    (Obrolan baru, Cari chat, Terbaru, profil + Upgrade ke VIP),
    top bar tenang (label kecil "Muse Spark", judul percakapan),
    kolom chat max-w-3xl, sapaan "Dari mana kita harus mulai?"
    (tamu) / "Siap saat Anda siap." (login), composer pil,
    pesan user bubble abu-abu kanan, asisten teks polos +
    markdown dasar (baru — menutup catatan lama "markdown
    rendering belum ada"), baris aksi Salin/Bagikan/Bagus/Buruk/
    Baca dengan lantang/Buat ulang, modal login 440px ("Selamat
    datang kembali", Google + GitHub + email OTP), Pengaturan
    nav-kiri (Umum/Tampilan/Personalisasi/Kelola akses/Akun),
    **tema System/Gelap/Terang sebagai 3 kartu pratinjau**
    (+ font + warna hex kustom), **bahasa Indonesia/English**
    (Deteksi otomatis, localStorage, struktur siap tambah
    bahasa), halaman Ketentuan/Privasi/Bantuan baru. Responsif:
    rail ikon 48px saat collapse, drawer <768px, tanpa
    overflow di 344–1920 (terverifikasi screenshot Playwright
    lokal atas aplikasi sendiri). Logika API/auth/chat/
    pembayaran TIDAK diubah. Yang sengaja tidak dibuat:
    tombol Berpikir/Dikte/Suara (tidak ada dukungan backend),
    Obrolan sementara (guest chat sudah mencakup), ganti nama
    chat (tidak ada endpoint backend). Verifikasi: `npm run
    check` 0 error 0 warning + `npm run build` lolos; end-to-
    end produksi (chat nyata/OAuth/OTP/Tokopay) + cek visual
    HP nyata masih menunggu.
    URL sementara: `aisenpai.vercel.app` (web, READY) +
    `aisenpai-teal.vercel.app` (admin, READY). Perhatian: Vercel
    Authentication aktif di `*.vercel.app` (butuh login Vercel);
    custom domain dikecualikan. **Fix CORS 8 Des 04:27 WIB:**
    backend semula hanya mengizinkan domain custom + localhost —
    request dari `*.vercel.app` kena blokir. Sekarang CORS pakai
    predikat: domain custom + localhost + semua `*.vercel.app`
    (dites live: preflight dari aisenpai.vercel.app +
    chat.app-premium.my.id lolos, origin asing ditolak). **Agar
    fix ini hidup di VPS, Rams harus jalanin ulang one-liner
    install (rebuild + restart).**
13. ✅ Modul 10 Fase 1 — Fondasi Native Upstream (8 Des ~06:00 WIB,
    desain di `docs/06-native-upstream.md`): migrasi 0002
    (`upstream_cookies` + `user_cookie_assignments` + kolom
    `conversations.upstream_cookie_id`; 17 tabel total) digabung ke
    `schema.sql` seperti pola 0001; enkripsi header cookie AES-256-GCM
    (`services/cookie_crypto.rs` + parse/validasi
    `services/cookie_header.rs`, 12 unit test baru); config
    `UPSTREAM_MODE` (default `muse2api`) + `COOKIE_ENC_KEY` +
    `NATIVE_CONCURRENCY=4` (mode native menolak start tanpa kunci;
    mode muse2api tetap jalan); dispatch `UpstreamClient` enum di
    `services/upstream.rs` (muse2api dipindah ke belakang trait tanpa
    ubah perilaku; native = stub "belum diimplementasikan");
    endpoint admin cookie (§7: tambah/list/detail/patch/ganti header/
    hapus 409/test/refresh + assignment user, semua AdminUser +
    audit log `cookie.*`); health check observe-only tiap 15 menit
    (`GET /api/session` + wake bila perlu, tidak pernah menaikkan
    `expires_at`); dashboard admin halaman `/cookie` + detail
    (tambah header utuh, status + user terdampak, ganti header, uji/
    refresh) + blok assignment di detail pengguna; installer
    menghasilkan `COOKIE_ENC_KEY` saat fresh install dan menambahkannya
    ke env lama saat update; CORS tambah PATCH. Chat TIDAK berubah:
    default muse2api, dibuktikan live lawan upstream dummy
    (404 dari dummy, bukan stub). Verifikasi: `cargo check` +
    `cargo test` 14/14 lolos; smoke SQL 10/10 lolos di schema penuh
    DAN jalur migrasi 0001→0002; tes API live 26/26 lolos (tambah/
    test/ganti header/assignment/409/401/403/404); health check loop
    terbukti (cookie dead dipaksa hidup lagi, cookie dead tetap mati);
    mode native tanpa kunci menolak start; 0 nilai cookie di log
    server + audit log; admin-web `npm run check` 0 + `npm run build`
    lolos. Bug ketemu saat tes live: binding status enum butuh cast
    `::cookie_status`, `u.role` butuh `::text` — sudah diperbaiki.
    Yang BELUM (Fase 2): client native Chromium/CDP, alokasi set
    tetap saat first chat, pin per-conversation, fallback berurutan
    1→5, antrean per cookie, top-up. Fase 2 butuh 1 cookie akun tes
    dari Rams (jangan diminta sekarang — hanya dicatat).

BACKEND SELESAI (Modul 1-8 + Modul 10 Fase 1): healthz, models, auth
email-OTP, chat + limit + upstream, API key + /v1/chat/completions,
OAuth Google + GitHub, Tokopay, admin + audit log, cookie upstream
(fondasi: migrasi + enkripsi + endpoint admin + health check
observe-only, chat masih muse2api). Sisa: web, Android, deploy VPS,
Modul 10 Fase 2 (client native).

14. ✅ Restyle dashboard admin ala ChatGPT (8 Des ~06:30 WIB, belum
    di-push): shell sidebar 260px (collapse → rail 48px, HP → drawer +
    backdrop), top bar tenang + tombol ganti tema, tema
    Sistem/Terang/Gelap + bahasa ID/EN (kamus `src/lib/i18n/`,
    pola sama seperti web client), halaman login kartu 440px
    (Google/GitHub + divider ATAU + email/OTP, alur auth tidak
    berubah), halaman Pengaturan admin (`/pengaturan`: Umum bahasa,
    Tampilan 3 kartu pratinjau tema, Akun profil/role/pemakaian),
    dashboard + kartu Aktivitas terbaru (5 audit log terakhir),
    semua halaman list/detail (Pengguna, Pembayaran, Audit, Cookie)
    tabel minimal + badge lembut + tombol pil hitam/putih.
    Preferensi Rams tetap: tombol aksi satu baris rata tengah bisa
    di-scroll, toggle ala Tokopay (ON biru = tampil), tabel pendek +
    detail di halaman detail. LOGIKA/API TIDAK BERUBAH — murni
    restyle. Verifikasi: `npm run check` 0 + `npm run build` lolos;
    screenshot Playwright lokal (mock API + seed login) di 1920/1125/
    390: login, dashboard, daftar pengguna, detail cookie —
    overflowX=false, sidebar 260px desktop / drawer mobile, kartu
    login 440px, tema + bahasa berfungsi.

15. ✅ OAuth `target=admin` — login Google/GitHub dari dashboard admin
    kembali ke dashboard (8 Des ~06:40 WIB, DI-PUSH + admin-web DEPLOY
    LIVE 8 Des ~06:55 WIB, commit `1eb35657`, deployment `dpl_K9qv5o6U`
    READY, `/auth/callback` live 200; backend VPS DEPLOY LIVE 8 Des
    ~06:58 WIB (binary baru, healthz 200, `target=evil` -> 400,
    Google/GitHub -> 303, CORS admin OK): backend
    `routes/oauth.rs` terima `?target=web|admin` di start (default
    `web`, nilai lain 400); target diikat ke `state` HMAC (format baru
    `{ts}.{random}.{target}.{redirect}.{hmac}`, format lama tanpa target
    masih diterima sebagai `web` bila HMAC valid; menukar target
    sesudah start membuat verifikasi gagal); callback redirect token
    (fragment `#`) ke origin target — `web` ke `APP_BASE_URL`,
    `admin` ke `ADMIN_BASE_URL` (default
    `https://aisenpai-teal.vercel.app`, dari env, ditambahkan installer
    ke env lama bila belum ada); error OAuth (`ditolak` /
    `akun_diblokir`) juga ke `/masuk` origin target. Admin-web:
    halaman callback baru `/auth/callback` (baca fragment -> simpan
    sesi -> cek role admin ke server -> `/`), tombol OAuth login
    memakai `?target=admin`, halaman login menampilkan error
    `?oauth=`; `login.oauthNote` diperbarui (ID+EN). CORS: entri
    `https://admin.app-premium.my.id` (domain dilepas 8 Des 06:34 WIB)
    dihapus dari allowlist `main.rs`; origin admin Vercel tetap
    diizinkan via predikat `*.vercel.app`. Login web client (semua
    metode) + email+OTP admin tidak berubah. Verifikasi: `cargo test`
    25/25 (11 unit test OAuth baru); e2e dummy OAuth (alur admin +
    web + error + target tidak valid + state diubah); admin-web
    `npm run check` 0 + `npm run build` lolos; Playwright callback
    admin (fragment -> dashboard). Deploy: push commit `1eb35657` sudah
    (admin-web auto-deploy `dpl_K9qv5o6U` READY, `/auth/callback` live
    200); installer VPS sudah dijalankan ulang 8 Des ~06:58 WIB (binary
    baru live; baris `ADMIN_BASE_URL` belum tertulis di env karena
    script yang jalan masih versi lama — backend pakai default yang
    benar, baris env ditambah di run berikutnya). Terverifikasi
    end-to-end live 8 Des ~07:00 WIB: Rams login Google dari dashboard
    admin kembali ke dashboard (role admin lolos).
16. ✅ Fix menu sidebar web client (8 Des ~06:45 WIB, laporan Rams,
    DI-PUSH + DEPLOY LIVE 8 Des ~06:50 WIB, commit `f688abba`,
    + menu "..." riwayat (Pin chat/Copy link/Delete chat) tidak bisa
    diklik, dan email panjang keluar dari kotak popover profil.
    Penyebab: `.menu-backdrop` (z-index 40) menutupi seluruh sidebar
    (stacking context z-index 35) sehingga semua klik di popover
    sidebar jatuh ke backdrop yang cuma menutup menu; email keluar
    karena `.profile-head > div` tidak punya `min-width: 0` (flex item
    tidak mau mengecil). Perbaikan di `web/src/lib/ChatRoom.svelte`:
    `.menu-backdrop` z-index 40 -> 20 (di bawah sidebar, di atas konten
    utama) + `.profile-head > div { min-width: 0 }`. Verifikasi:
    `npm run check` 0 + `npm run build` lolos; Playwright (mock API +
    login admin dummy, skrip
    `~/workspace/tools/playwright-check/aisenpai-menu-check.js`)
    12/12: keempat tombol profil navigasi benar, Pin/Copy link/Delete
    berfungsi (clipboard + dialog confirm), email terpotong ellipsis
    di dalam kotak. Deploy: push commit `f688abba` -> Vercel
    `dpl_3VMJ8Z6L` READY; live terverifikasi di apex (CSS baru
    `ChatRoom.CmgrOnSF.css` memuat kedua aturan fix).
17. ✅ Modul 10 Fase 2 — Client Native Chromium/CDP + probe sisa token
    (8 Des ~07:30 WIB, desain di `docs/06-native-upstream.md` §15;
    DI-PUSH 8 Des ~07:45 WIB, commit `2311dcba`, deployment admin
    `dpl_2H9Nx9mE` READY, `/masuk` + `/cookie` live 200; backend VPS
    DEPLOY LIVE 8 Des ~07:49 WIB (binary 2311dcb, ADMIN_BASE_URL kini
    di env); run installer ke-2 8 Des ~07:54 WIB: Chrome/Chromium
    ternyata sudah ada di VPS (dilewati), service PID 2297897,
    healthz 200 — siap tes dashboard): client
    native `services/native/browser.rs` (chromiumoxide 0.9.1, satu
    browser per request demi isolasi cookie antar user; injeksi cookie
    via `Network.setCookie` untuk `.muse.ai`/`muse.ai`, secure, path
    `/`; isi prompt lewat React setter + fallback `type_str`; klik
    Send CDP → JS → Enter; polling DOM 60 ms — bubble asisten terakhir
    `hatch-agent-bubble-bg`, selesai = tombol Stop hilang + 3 polling
    tanpa teks baru; token pertama 40 dtk, chat 300 dtk; deteksi kuota
    dari teks + deteksi stuck) + `services/native/client.rs`
    (resolve pin → lock cookie 60 dtk + semaphore global → probe sesi
    bila `last_checked_at` > 10 menit → browser → SSE; fallback
    berurutan DALAM set VIP 1→5 saat kuota habis/sesi mati; `test_chat`
    60 dtk) + `services/native/pool.rs` (alokasi set tetap: admin =
    semua cookie, VIP = 5 terkunci, free = 1; pin per-conversation;
    tamu = cookie belum dipakai lalu `is_guest`; top-up otomatis di
    chat berikut) + `services/native/token_probe.rs` (probe Server
    Action RSC: `POST https://muse.ai/` + header `next-action` +
    `x-deployment-id` — keduanya RAPUH, bisa berubah tiap deploy
    muse.ai — + referer generik `/thread/new` TANPA state tree —
    TERBUKTI live 8 Des ~07:56 WIB (FREE, 87% dipakai, SUFFICIENT,
    reset 8 Des 13.30, topup 40 jt 0% used); parse baris `1:{subscription...}`; habis
    bila `quotaStatus != SUFFICIENT` atau `percentUsed >= 100`;
    bentuk tak dikenal → `Unknown`, tidak pernah gagalkan chat /
    tandai cookie mati / naikkan `expires_at`) + endpoint admin baru
    `GET /api/admin/cookies/{id}/usage` (angka mentah) dan
    `POST /api/admin/cookies/{id}/test-chat` (60 dtk, snippet 200
    karakter) + health check kini memanggil probe token (observe-only:
    habis → `rate_limited`, unknown → status tetap) + env baru
    `NATIVE_CHROMIUM_PATH`, `NATIVE_FIRST_TOKEN_TIMEOUT_SECS=40`,
    `NATIVE_CHAT_TIMEOUT_SECS=300`, `MUSE_TOKEN_PROBE_URL` (override
    tes saja) + installer VPS pasang Google Chrome `.deb` resmi
    (non-fatal: gagal → peringatan, mode muse2api tetap jalan) +
    dashboard admin: kartu "Sisa token upstream" + tombol "Uji chat"
    di detail cookie. Interface berubah: `UpstreamStream` kini
    `Pin<Box<dyn Stream<Item = Result<Bytes, UpstreamError>>>>`
    (bukan lagi `reqwest::Response`) — `routes/chat.rs` +
    `routes/openai.rs` menyesuaikan + `ChatContext` (user/role/
    conversation) + `UpstreamError::to_app_error()` (§9.4: kuota
    429, sesi mati 502, tanpa cookie/antre 503, timeout 504).
    Verifikasi lokal: `cargo check` 0 error (16 warning dead-code
    lama); `cargo test` 37/37 lolos (36 unit + 1 e2e
    `native_e2e_mock`: mock muse.ai + Chromium Playwright + temp
    cluster PG 16 — health check: A aktif / B `rate_limited` / C
    tetap aktif; probe: sufficient/exhausted/unknown; chat tamu
    streaming "Halo dari mock!" + `[DONE]`); `bash -n
    deploy/install-vps.sh` OK; admin-web `npm run check` 0 +
    `npm run build` lolos. Yang BELUM (butuh deploy VPS + cookie tes
    Rams di DB produksi): chat native live, probe token live (apakah
    action bekerja tanpa state tree?), uji `test-chat` live, lalu
    Fase 3 (paralel terbatas) / Fase 4 (cutover).

18. ✅ Modul 10 — Auto-rotasi cookie + pengingat expiry (8 Des
    ~08:00–08:30 WIB, lokal saja, BELUM di-push/deploy):
    Keputusan Rams 8 Des 07:58 WIB: BALIKKAN aturan "header atomik,
    tanpa auto-merge" (§6.4 docs/06) — backend kini BOLEH mengikuti
    rotasi `Set-Cookie` dari respons `GET /api/session` (pola
    `renew_session_http` muse2api; riset kode muse2api terbaru 8 Des
    08:03 WIB: TIDAK ADA endpoint `/refresh` terpisah — renewal-nya
    ya `/api/session` itu sendiri).
    Implementasi (`backend/src/services/native/rotation.rs`, baru;
    `health.rs`, `admin.rs`, `models/cookies.rs`, `models/mod.rs`,
    migrasi `0003_cookie_rotation.sql` —
    `upstream_cookies.expiry_warned_at` +
    `last_rotation_names TEXT[]`): parse `Set-Cookie`
    (`Expires`/HTTP-date, `Max-Age` menang atas `Expires`, hapus
    eksplisit bila value kosong + expiry lampau/`Max-Age <= 0`),
    merge (ganti nama sama, tambah nama baru, nama lain utuh),
    enkripsi ulang `COOKIE_ENC_KEY`, simpan. Panen SEBELUM menilai
    status workspace: merge untuk SEMUA respons HTTP 200 (200
    non-"assigned" pun rotasinya disimpan); respons non-2xx (401/403)
    TIDAK PERNAH di-merge (bisa membawa `Set-Cookie` penghapus yang
    merusak header tersimpan). Throttle: cookie `active` yang baru
    di-renew <10 menit lalu tidak di-renew lagi (jam =
    `rotation_noted_at`). `expires_at` HANYA digeser oleh expiry
    `hatch_vml` yang lebih lambat — expiry `hatch_gw` (+1 tahun)
    TIDAK menggelembungkan estimasi umur; nilai +48j/+30h/+1th adalah
    atribut `Expires` dari server, bukan konstanta hardcode. Log/audit
    hanya nama cookie + delta expiry, tanpa nilai cookie. Dipakai dari
    health check tiap 15 menit + endpoint uji sesi/refresh sesi.
    Pengingat expiry: flag `expires_soon` (sisa umur <6 jam — dihitung
    SQL di `COOKIE_COLS` + backend `rotation.rs`; desain awal §10
    memakai 12 jam, diubah 6 jam), lencana kuning
    (`badge-rate_limited`) di daftar + detail dashboard admin (ID+EN),
    audit log `cookie.expiry_soon` sekali saat pertama masuk jendela
    <6 jam (dijaga `expiry_warned_at`) + `cookie.dead` sekali saat
    transisi ke mati — tanpa kanal notifikasi baru (follow-up opsional:
    Telegram/email bila Rams mau).
    Verifikasi lokal: `cargo check` 0 error (16 warning lama);
    `cargo test` 49/49 lolos (37 lama + 12 unit rotasi baru +
    `native_e2e_mock` diperluas ke 7 cookie dummy: A rotasi gw —
    header berubah, `expires_at` tetap; D rotasi vml ber-Expires
    2027-01-01 — `expires_at` geser ke tanggal itu; E <6 jam — flag +
    tepat 1 audit `expiry_soon`; F 401 — `dead` + tepat 1 audit
    `cookie.dead` + `Set-Cookie` dari 401 TIDAK di-merge; G 200
    non-"assigned" — `blocked` tapi rotasi tetap disimpan; siklus
    health check ke-2 tidak menambah audit); admin-web `npm run
    check` 0 + `npm run build` lolos.
    Yang BELUM: deploy VPS + bukti live Q3 — `expires_at` cookie
    muse1 harus geser maju dari 10 Des 07.01 bila server memberi vml
    baru; bila tidak geser, laporkan apa adanya (di akun itu
    `/api/session` tidak memperpanjang vml).
    Tambahan 8 Des ~08:15 WIB — fingerprint header diseragamkan
    (`backend/src/services/native/browser_headers.rs`, baru):
    semua panggilan HTTP langsung → muse.ai (probe sesi + wake,
    probe token RSC) memakai satu pembangun `browser_headers()` —
    Brave di macOS dari tangkapan Rams (UA Chrome 155 Mac,
    `sec-ch-ua` Brave v155, `sec-ch-ua-platform "macOS"`,
    `accept-language en-US,en;q=0.9`, `sec-fetch-*`, `sec-gpc 1`,
    `priority u=1, i`). Sebelumnya probe sesi memakai UA Chrome 135
    Linux + sebagian header saja, probe token `accept-language
    q=0.8`. Header spesifik per endpoint (`Accept`,
    `Content-Type`, `Origin`, `Referer`, `Cookie`, `next-action`,
    `x-deployment-id`) tetap per endpoint; tanpa `Authorization`,
    tanpa `x-device-id`; alur CDP/browser tidak disentuh.
    Verifikasi: `cargo test` 51/51 (49 + 2 unit test header baru;
    mock e2e kini mengasersi UA Brave/macOS benar-benar terkirim di
    kedua probe).

19. ✅ Cookie auth (dual auth) (8 Des ~08:20–08:50 WIB, lokal saja,
    BELUM di-push/deploy): keputusan Rams 8 Des 08:18 WIB ("Gas,
    bangun cookie auth") — sesi login AiSenpai tidak lagi hanya
    Bearer JWT di localStorage; backend menerima access JWT dari
    header `Authorization: Bearer` (didahulukan) ATAU cookie HttpOnly
    `aisenpai_access`, refresh dari body ATAU cookie
    `aisenpai_refresh`.
    Implementasi (`backend/src/middleware/cookies.rs`, baru;
    `middleware/auth.rs`, `routes/auth.rs`, `routes/oauth.rs`,
    `routes/chat.rs`, `config.rs`, `main.rs`): cookie
    `aisenpai_access` (Max-Age 900) + `aisenpai_refresh` (Max-Age
    2592000), atribut HttpOnly + Secure + SameSite=Lax + Path=/,
    Domain dari env COOKIE_DOMAIN (kosong = host-only untuk dev;
    produksi `.app-premium.my.id`, ditulis installer). `email/finish`
    + OAuth target=web menyetel kedua cookie (JSON tetap mengembalikan
    token — admin cross-site butuh itu); `refresh` menyetel ulang
    access cookie saja (refresh tidak rotasi, Max-Age tidak
    diperpanjang); `logout` revoke + clear cookie Max-Age=0 (tetap 200
    tanpa token). Endpoint baru `GET /api/auth/me` (dipakai callback
    web + pemulihan sesi). CSRF: mutasi (POST/PUT/PATCH/DELETE) via
    cookie WAJIB Origin/Referer di allowlist CORS
    (`config::is_allowed_origin` — satu sumber kebenaran, dipakai CORS
    + CSRF); GET read-only tidak perlu; Bearer tidak kena cek ini.
    CORS kini `allow_credentials(true)` (origin eksplisit, bukan `*`).
    OAuth target=web: cookie + redirect TANPA token di fragment;
    target=admin: tetap fragment, tidak berubah. Web client
    (`web/src/lib/api.ts` + callback): semua fetch
    `credentials: 'include'`, tanpa header Authorization, tanpa simpan
    token baru di localStorage; token legacy dibersihkan saat login;
    callback verifikasi via `/api/auth/me`; `isLoggedIn` dari info
    user tersimpan (server tetap sumber kebenaran — 401 membersihkan).
    Admin dashboard TIDAK DIUBAH (tetap Bearer + localStorage —
    cross-site Vercel tidak bisa pakai cookie); API key `sk-aisenpai`
    tetap header saja (/v1/*); skema DB tidak berubah.
    Verifikasi lokal: `cargo check` 0 error (16 warning lama);
    `cargo test` 57/57 (51 + 6 unit test cookie baru); web `npm run
    check` 0 + `npm run build` lolos; admin-web `npm run check` 0
    (tanpa perubahan); `bash -n deploy/install-vps.sh` OK; e2e server
    beneran 30/30 lolos (Postgres sementara + SMTP dummy + upstream
    dummy — login -> Set-Cookie benar, /api/usage + /me via cookie,
    Bearer tetap jalan, chat via cookie + Origin sendiri 200, Origin
    asing 403, Bearer tanpa Origin 200, refresh/logout via cookie,
    preflight credentials: true).
    Yang BELUM: deploy VPS — cookie cross-subdomain produksi
    (`Domain=.app-premium.my.id`) baru terbukti sesudah deploy;
    localhost tidak membuktikannya. Satu catatan dari e2e: CSRF check
    di `resolve_caller` awalnya berlaku juga untuk GET (mis. /usage
    via cookie tanpa Origin -> 403); diperbaiki — hanya mutasi (chat
    POST, delete conversation) yang dicek, GET read-only tidak.

20. ✅ Bersih-bersih warning dead-code + installer jalankan migrasi
    (8 Des ~08:35 WIB, lokal saja, BELUM di-push/deploy):
    `cargo check` 16 warning dead-code -> 0, tanpa `#[allow(dead_code)]`
    (semua dihapus, bukan disembunyikan): `models/mod.rs` —
    `EmailOtp.attempts` + `ModelRow.slug` (field + kolom SELECT-nya;
    batas percobaan OTP tetap dicek di SQL `attempts < 5`, batas 50
    pesan tetap dicek via `list_messages` + `history.len()`),
    `count_messages`, dan seluruh blok Modul 7 yang ternyata tidak
    pernah dipanggil (`PlanPrice`, `get_plan_price`, struct `Payment`,
    `create_payment`, `find_payment_for_user`,
    `find_payment_by_reference`, `update_payment_order`,
    `mark_payment_failed`, `record_webhook_event` — rute payment +
    billing memakai SQL inline, bukan helper ini);
    `services/guest.rs::hash_ip` (duplikat dari
    `middleware/guest.rs::hash_ip` yang dipakai `chat.rs`);
    `services/limits.rs::now_utc`; `services/tokopay.rs::CHANNELS` +
    `valid_channel` (rute payment memakai `CONTRACT_CHANNELS` sendiri).
    Verifikasi: `cargo check` 0 warning, `cargo test` 57/57.
    Installer (`deploy/install-vps.sh` langkah 6b): sesudah `schema.sql`,
    jalankan `backend/migrations/*.sql` berurutan nama file (psql +
    `ON_ERROR_STOP=1`). Penyebab: installer HANYA menjalankan
    `schema.sql`, yang cuma membuat tabel yang belum ada — kolom migrasi
    0003 (`expiry_warned_at`, `last_rotation_names`) tidak sampai ke DB
    produksi 8 Des 2026 dan harus dijalankan manual via psql. Ketiga
    file migrasi diverifikasi idempotent (0001: `IF NOT EXISTS` +
    DO-guard `duplicate_object` + `ON CONFLICT DO NOTHING`; 0002/0003:
    `IF NOT EXISTS`), jadi loop aman diulang dan mencakup 0001. Klaim
    agen auto-rotasi "skema 0003 ikut diterapkan installer" dicek:
    TIDAK ADA di docs/05 butir 18 maupun docs/06 §16 (hanya di laporan
    lisan agen) — tidak ada yang perlu dikoreksi di docs.
    Yang BELUM: deploy VPS (installer baru + push).
    Catatan 8 Des 2026 (migrasi 0007): `CONTRACT_CHANNELS` di
    `routes/payments.rs` SUDAH DIHAPUS — channel kini data di tabel
    `payment_methods`; `record_webhook_event` tidak ada lagi
    (webhook dihapus, ganti poller).

21. ✅ Perbaiki login GitHub — User-Agent OAuth + cek status sebelum
    `.json()` (8 Des ~08:47 WIB, lokal saja, BELUM di-push/deploy):
    akar masalah: `http_client()` di `routes/oauth.rs` tidak menyetel
    User-Agent dan reqwest 0.12 tidak mengirim UA bawaan, sementara
    `api.github.com` menolak request tanpa UA dengan 403 + body HTML
    — `.json()` ke body HTML itu menghasilkan "error decoding
    response body" yang Rams lihat live 8 Des ~08:43 WIB di callback
    GitHub (login Google tidak kena: googleapis.com tidak mewajibkan
    UA). Perbaikan: konstanta `OAUTH_USER_AGENT`
    `AiSenpai/1.0 (+https://app-premium.my.id)` disetel di
    `http_client()` (dipakai semua panggilan Google + GitHub: tukar
    kode, profil, email); helper baru `baca_json_provider()` memeriksa
    status HTTP dulu — bila bukan sukses, log status + cuplikan body
    (maks 500 karakter) via tracing lalu kembalikan error yang
    menyebut provider + status (mis. "GitHub menolak profil: HTTP
    403"), tanpa membocorkan isi body ke user; logika pilih email
    `/user/emails` (primary + verified, lalu verified saja) dipindah
    ke fungsi murni `pilih_email_terverifikasi()`. Verifikasi:
    `cargo check` 0 error 0 warning, `cargo test` 63/63 (57 lama + 6
    baru: UA terkirim di POST token + GET profil + GET email dummy,
    403 HTML dilaporkan dengan status 403, 200 JSON tetap dibaca,
    3 kasus pilih email). Yang BELUM: bukti live — login GitHub
    dengan akun Rams sesudah deploy.
22. ✅ Log installer dipersingkat — psql NOTICE dibungkam (8 Des
    ~08:53 WIB, lokal saja, BELUM di-push/deploy; permintaan Rams:
    "tampilin nya di log yang di update aja biar gak kepanjangan"):
    `psql -q` ternyata TIDAK membungkam NOTICE server — jalan
    installer 8 Des 08:53 WIB tetap menampilkan ~40 baris "already
    exists, skipping". Perbaikan: kedua pemanggilan psql di
    `deploy/install-vps.sh` (skema + loop migrasi) kini memakai
    `-c "SET client_min_messages TO WARNING"` sehingga hanya WARNING
    ke atas yang tampil; error tetap tampil dan `ON_ERROR_STOP=1`
    tetap menggagalkan jalan. Verifikasi lokal (PostgreSQL 16
    sementara): schema di DB yang sudah ada 40 baris NOTICE -> 0
    baris; SQL salah tetap error + exit non-zero; migrasi 0003 dari
    0 kolom -> 2 kolom, tanpa output, idempotent 2x. Baris `say`
    (ringkasan update) tetap tampil. Catatan deploy: jalan installer
    8 Des 08:53 WIB masih memakai inode lama (e323c32: ada
    COOKIE_DOMAIN, belum ada loop 6b) — kolom 0003 BELUM masuk
    produksi; jalan berikutnya (inode 377dda7, ada loop 6b) akan
    menerapkannya, dan log pendek baru terasa di jalan sesudahnya.
23. ✅ UI: animasi mengetik + tema kaca + 4 bahasa baru (8 Des
    ~09:15–09:30 WIB, lokal saja, BELUM di-push/deploy; permintaan
    Rams — dikerjakan 2 subagent paralel web/admin, digabung +
    diverifikasi koordinator):
    (a) Indikator mengetik (web, `ChatRoom.svelte` ~baris 926):
    teks polos diganti 3 titik memantul berurutan (delay 0/0,15/0,3
    dtk, `typing-bounce` 1,2 dtk) + teks `chat.typing` shimmer halus
    (`typing-shimmer` 2,4 dtk); logika tampil tetap `{#if
    streaming}`, key tetap dipakai; `prefers-reduced-motion: reduce`
    mematikan semua animasi (titik statis, teks solid).
    (b) Tema kaca (web + admin, di atas layout ChatGPT yang sudah
    ada — layout/struktur TIDAK berubah): token `--glass-*` per
    tema, `backdrop-filter: blur(16px) saturate(1.4)`, background
    translusen (sidebar web 0,78 terang / 0,72 gelap, composer
    0,82, kartu admin 0,72), border 1px opasitas rendah, gradasi
    ambient monokrom sangat halus; tombol utama + teks bodi tetap
    solid demi kontras; fallback `@supports not
    (backdrop-filter: blur(1px))` kembali ke permukaan solid.
    Kaca diterapkan ke sidebar, top bar, composer, kartu/stat,
    tabel, modal, dropdown/menu, tombol (web: + LoginModal,
    Premium; admin: + kartu login, pratinjau tema).
    (c) Bahasa baru — total 6 di KEDUA app (id, en, ja, ko, zh,
    es): file `ja.ts`/`ko.ts`/`zh.ts`/`es.ts` per app (`Dict`
    lengkap, kelengkapan key ditegakkan compiler), `index.ts`
    diperluas (`LangPref`/`Lang`, `LANG_OPTIONS` label asli
    日本語/한국어/简体中文/Español, deteksi prefix ja/ko/zh/es/id,
    fallback en, `LOCALES` id-ID/en-US/ja-JP/ko-KR/zh-CN/es-ES
    untuk `fmtNum`/`fmtDate`, `<html lang>` mengikuti bahasa
    aktif), dropdown Pengaturan menampilkan semua 6 bahasa;
    bonus web: baca-lantang (`u.lang`) kini memakai `LOCALES`
    agar TTS berbahasa benar.
    Verifikasi koordinator (mandiri, bukan klaim subagent): web
    `npm run check` 0 error 0 warning + build lolos; admin sama;
    Playwright 24/25 (mock API + SSE lambat, dev server lokal) —
    1 FAIL adalah ekspektasi cek yang salah (konteks locale en-US
    mendeteksi Inggris dengan benar, bukan bug); indikator 3 titik
    + animasi `typing-bounce` terukur + jawaban stream muncul;
    reduced-motion mematikan animasi; kaca terukur
    (`backdrop-filter` blur di sidebar/composer/kartu, terang +
    gelap); `overflowX=false` di 390px + 1280px kedua app; ja/zh
    render CJK + `html lang` benar di beranda/pengaturan/dashboard
    admin. Screenshot di `/tmp/aisenpai-ui-check/` (ephemeral):
    `web-typing-indicator.png`, `web-home-{light,dark}-1280.png`,
    `web-home-light-390.png`, `web-{home,settings}-ja-1280.png`,
    `web-settings-zh-1280.png`, `admin-dashboard-{light,dark}-1280.png`,
    `admin-dashboard-light-390.png`, `admin-dashboard-ja-1280.png`.
    Keterbatasan: terjemahan ja/ko/zh/es buatan agen (bukan native
    — perlu review penutur asli sebelum dianggap final);
    `backdrop-filter` blur 16px bisa berat di HP lama (bila lag,
    turunkan `--glass-blur` ke 8–10px / matikan di mobile);
    satu string `loadError` sempat muncul di dump `innerText`
    saat cek zh, tapi re-check langsung (`/pengaturan` cold,
    zh + id) menunjukkan tidak ada elemen `.error`, tidak ada
    pageerror, tidak ada respons API gagal — artefak rig, bukan
    bug aplikasi. Yang BELUM: bukti visual di HP nyata +
    deploy (Vercel auto-deploy setelah push).

24. ✅ Lampiran chat: foto/video/file (8 Des ~09:33 WIB, lokal
    saja, BELUM di-push/deploy; permintaan Rams "tambahkan input
    foto, vidio, dan file di chat nya"):
    Kontrak (`docs/03` §2): `POST /api/uploads` multipart
    (satu file per request, field `file`; auth sama seperti chat —
    JWT cookie/Bearer ATAU tamu `X-Device-Id`) → 201
    `{id, filename, mime, size, kind: image|video|file,
    url: /api/uploads/{id}}`. `POST /api/chat` menerima
    `attachments: [uuid]` (maks 5) — dikaitkan ke pesan user
    TERAKHIR yang tersimpan; pesan itu boleh kosong (kirim foto
    saja); satu upload hanya bisa dipakai sekali (UNIQUE
    upload_id). `GET /api/conversations/{id}` mengembalikan tiap
    pesan dengan `attachments: [{id, filename, mime, size, kind,
    url}]`. `GET /api/uploads/{id}` hanya untuk pemilik (user yang
    sama / device tamu yang sama; tamu lewat `?device=` karena
    `<img>`/`<video>` tidak bisa kirim header) — bukan pemilik →
    404 (sengaja, bukan 403); gambar/video `inline` + Range →
    206, file lain `attachment` (unduh).
    Batas: gambar ≤10 MB, video ≤100 MB, file lain ≤25 MB (lebih
    → 400); MIME dideteksi dari ISI file (magic bytes), bukan
    ekstensi; executable/script ditolak (exe/ELF/shebang/HTML/SVG/
    JS + denylist ekstensi lapis kedua). Penyimpanan: disk VPS
    `UPLOAD_DIR` (bawaan `/opt/aisenpai/uploads`, installer membuat
    + `chown aisenpai`), nama file UUID acak; isi file TIDAK di
    DB. DB: migrasi 0004 (idempoten, ikut loop installer) — tabel
    `uploads` (id, user_id NULL FK cascade, guest_device_id,
    filename, mime, size, kind, created_at; CHECK user_id OR
    guest_device_id) + `message_attachments` (id, message_id FK
    cascade, upload_id FK cascade UNIQUE, filename, mime, size,
    kind, created_at); `schema.sql` diperbarui (total 19 tabel).
    Backend (`services/uploads.rs` + `routes/uploads.rs`,
    `routes/chat.rs`, `models/mod.rs`): `axum` fitur `multipart`
    (multer); streaming upload cap keras 100 MB; handler upload
    menurunkan batas efektif setelah sniff magic bytes awal;
    `insert_message` kini mengembalikan Uuid; deskriptor
    `[Lampiran: foto "kucing.jpg" (1,2 MB)]` ditempel ke pesan
    user sebelum dikirim ke upstream (riwayat + pesan baru).
    Web (`api.ts`: `Attachment`, `uploadAttachment` via XHR
    — progres upload, 401 → refresh sekali lalu ulang,
    `formatFileSize`, `attachmentSrc`, `ATTACH_LIMITS`,
    `MAX_ATTACHMENTS=5`; `streamChat`/`fetchNonStream` menerima
    `attachments?`; `ChatRoom.svelte`: popover `+` jadi 3 pilihan
    Foto/Video/File — input native tersembunyi
    (`accept="image/*"` + `capture="environment"` untuk foto,
    `accept="video/*"`, tanpa filter untuk file), chip pratinjau
    di atas composer (thumbnail object URL, progres %, tombol
    hapus, status error), tombol kirim aktif bila ada teks ATAU
    lampiran siap, bubble user menampilkan galeri lampiran
    (gambar → ketuk = lightbox layar penuh; video inline
    controls; file = kartu unduh), pesan tanpa teks hanya
    menampilkan lampiran; gaya kaca mengikuti tema baru.
    i18n: key `attachPhoto/attachVideo/attachFile/attachRemove/
    attachUploading/attachTooBig/attachTypeNotAllowed/
    attachTooMany/attachFailed/attachDownload/attachViewFull`
    di ke-6 bahasa; `attachSoon` dihapus.
    PERILAKU AI — BATASAN JUJUR: upstream text-only (muse2api +
    native CDP hanya mengetik teks). AI TIDAK BISA melihat isi
    foto/video/file — ia hanya menerima baris deskriptor (nama +
    jenis + ukuran) sehingga bisa mengakui file itu dan merespons
    dari nama + deskripsi user. Copy UI tidak menjanjikan vision.
    Vision (AI benar-benar melihat foto) = Q9 / follow-up.
    Edge case yang ditangani: bila stream kosong lalu fallback
    non-stream jalan, lampiran sudah diklaim conversation yatim —
    fallback dilewati (pesan lampiran tersimpan, user bisa
    "Buat ulang" teks saja); `regenerate()` mengirim teks saja
    (lampiran tetap di pesan aslinya).
    Verifikasi: `cargo check` 0 error 0 warning; `cargo test`
    71/71 (7 unit baru `services/uploads.rs` + 1 e2e
    `routes::uploads::tests::uploads_e2e_guest` — upload PNG 201,
    exe 400, JPEG 11 MB 400, chat lampiran-saja 200, serve pemilik
    200 byte persis, device lain 404, `?device=` 200, Range
    0-3 → 206, pakai-ulang 400); web `npm run check` 0 error
    0 warning + build lolos; Playwright 21/21
    (`~/workspace/tools/playwright-check/aisenpai-upload-check.js`
    — mock API + dev server lokal): popover 3 pilihan, chip
    pratinjau foto (thumbnail termuat), tombol kirim aktif dengan
    lampiran saja, gambar tampil di bubble, mock menerima
    — CATATAN (migrasi 0006, 8 Des 2026): tes e2e tamu itu
    DIGANTI `uploads_e2e_guest_ephemeral` — upload tamu kini 400,
    chat tamu + lampiran 400, chat teks tamu 200 tanpa simpan
    (conversation_id null, daftar kosong, GET 404, jatah tetap 1
    untuk 2 turn satu sesi). Alur lampiran LOGIN tidak berubah.
    attachments=[upl-1], balasan asisten muncul, lightbox buka
    (gambar termuat) + tutup dengan Escape, reload menampilkan
    gambar + video inline + kartu file (pesan tanpa teks hanya
    menampilkan lampiran), 390px + 1280px, terang + gelap,
    overflowX=false di semua viewport; screenshot di
    `/tmp/aisenpai-upload-check/` (ephemeral);
    `bash -n` installer OK + migrasi 0004 diuji idempoten 2x di
    PG sementara (schema + 0004 2x → 19 tabel, kedua tabel baru
    ada).
    Yang BELUM / TODO: cleanup upload yatim (diunggah tapi tak
    pernah dilampirkan — belum ada job); video besar tergantung
    disk VPS (~33G kosong); `POST /v1/chat/completions` tetap
    text-only (tanpa lampiran untuk client API); bukti visual di
    HP nyata + deploy (push lalu installer VPS).
25. ⚠️ Insiden deploy lampiran — `Cargo.lock` ketinggalan
    (8 Des ~09:58 WIB): push `1e38f784` mengubah `Cargo.toml`
    (`axum` + `multipart` → `multer`) TANPA `Cargo.lock` yang
    sudah diregenerasi — lockfile remote basi (terakhir dari
    `2311dcba`), installer build `--locked` mati "cannot update
    the lock file" sebelum migrasi/restart; produksi tetap di
    binary lama (PID 2300733, `44be3c86`). Perbaikan: push
    `Cargo.lock` lokal (sudah sinkron — `cargo check --locked`
    lolos, `multer` ada) sebagai commit lanjutan. Pelajaran:
    perubahan `Cargo.toml` wajib ikut `Cargo.lock` dalam push
    yang sama (lihat `~/AGENTS.md`).
    Miss kedua, ketahuan di jalan installer berikutnya (8 Des
    ~10:04 WIB): build mati `error[E0609]: no field
    'upload_dir' on type 'Arc<config::Config>'` di
    `routes/uploads.rs` (3 titik) — `backend/src/config.rs`
    lokal SUDAH punya field `upload_dir` (ditambah subagent
    lampiran) tapi tidak masuk daftar file laporannya sehingga
    tidak ikut ke-push `1e38f784`. Diff remote-vs-lokal
    membuktikan hanya config.rs yang ketinggalan (`main.rs`
    identik — mtime-nya menipu). Perbaikan: push config.rs
    sebagai commit lanjutan. Pelajaran kedua: manifest push
    JANGAN disusun dari daftar laporan agen saja — verifikasi
    dengan grep identifier baru di seluruh tree dan pastikan
    tiap file pendefinisinya ada di manifest (lihat
    `~/AGENTS.md`).
26. ✅ Fix menu/popover tidak bisa diklik — stacking context
    kaca (8 Des ~10:17 WIB; DI-PUSH 8 Des ~10:28 WIB commit `99793dd5`, Vercel web READY, CSS baru terverifikasi live di apex;
    dibuktikan live di browser 10:14–10:16 WIB, login GitHub:
    menu attach terbuka tapi Foto/Video/File tidak bereaksi,
    dropdown model juga tidak bisa diklik — klik malah menutup
    menu seperti kena backdrop). Akar masalah: tema kaca
    (butir 23) memberi `.composer` + `.topbar`
    `backdrop-filter`, yang membuat stacking context baru di
    level 0 — popover di dalamnya (`z-index: 50`) ter-render
    DI BAWAH `.menu-backdrop` (`position: fixed; z-index: 20`),
    jadi semua klik di popover mengenai backdrop →
    `closeAllMenus()`. Popover sidebar selamat karena
    `.sidebar` punya stacking context sendiri z-35 > 20
    (butir 21). Perbaikan (hanya `web/src/lib/ChatRoom.svelte`,
    2 aturan CSS): `.topbar` + `.composer` diberi
    `position` + `z-index: 25` — di atas backdrop 20, di
    bawah sidebar 35 dan backdrop drawer mobile 30. Audit
    semua menu: profil + "..." riwayat aman (sidebar z-35);
    "more" aman (`.suggestions` tanpa stacking context,
    popover z-50 di root); judul + model + attach yang
    diperbaiki. Drawer mobile tetap benar: backdrop z-30
    menutupi composer/topbar z-25 saat drawer terbuka.
    Verifikasi (`~/workspace/tools/playwright-check/aisenpai-menu-zindex-check.js`,
    mock API + dev server, HANYA klik mouse asli
    `page.mouse.click` + event `filechooser` — bukan
    `locator.click`/`set_input_files`): **18/18 lolos** —
    hit-test butir Foto/judul/model mengenai butir menu
    (bukan backdrop); Foto/Video/File (mouse) memicu
    filechooser + chip pratinjau muncul (test.png/mp4/pdf);
    Salin tautan menulis clipboard (spy + readText cocok,
    `.../chat/conv-1`); Pengaturan menu profil → /pengaturan;
    Pin chat menu "..." → aria-label jadi "Unpin chat";
    klik muse-video → model berubah; Capabilities menu
    "more" → kartu muncul; 390px gelap Foto → filechooser +
    chip; drawer terbuka → titik composer mengenai backdrop,
    klik tidak memfokuskan textarea; overflowX=false di
    1280 terang + 390 gelap/terang; `npm run check` 0 error
    0 warning + build lolos; screenshot di
    `/tmp/aisenpai-menu-zindex/` (ephemeral). Dua jebakan
    rig yang diperbaiki saat verifikasi: (1) server dev basi
    di port yang sama (kill npm tidak mematikan vite anaknya)
    membuat halaman kosong — script kini `fuser -k` port
    sebelum jalan + kill process group sesudahnya; (2) cek
    clipboard pertama gagal karena halaman basi itu —
    dibuktikan ulang dengan spy writeText + readText, keduanya
    cocok. Yang BELUM: bukti di HP nyata (tes ini di
    Chromium lokal + mock).

27. ✅ Persistensi thread + gambar balasan asisten (D14, 8 Des
    ~10:39–11:00 WIB, lokal saja, BELUM di-push/deploy; produksi
    masih mode muse2api — efeknya baru terlihat setelah trial
    mode native + "Uji chat" lolos). Laporan Rams 10:38 WIB
    (2 screenshot): gambar kucing muncul di muse.ai tapi tidak
    sampai ke web; satu chat web membuat DUA thread muse.ai
    (a10fce69 kirim foto, 62297d81 minta gambar) — harusnya satu
    chat web = satu thread. Akar: D11 memang "thread baru per
    request"; client native hanya membaca TEKS bubble asisten.
    Perubahan backend: migrasi 0005
    (`conversations.upstream_thread_id TEXT`, + schema.sql;
    installer sudah me-loop migrasi — tanpa perubahan installer;
    jumlah tabel TETAP 19); `browser.rs` helper
    `thread_id_from_url`/`thread_url_for` + `BrowserChatRequest`
    (`prompt_new`/`prompt_continue`/`stored_thread_id`/
    `capture_images`) + `POLL_JS` kembalikan `images` +
    unduh di konteks browser (fetch https/blob:, parse data:,
    MIME re-sniff, ≤10 MB/gambar, maks 5, dedupe src, gagal/
    oversize di-skip + warn) + event `ThreadResolved` (id
    disimpan ke DB segera, sebelum streaming); `client.rs`
    `ChatPlan` + `drive_chat_inner` (prompt lanjut = turn baru
    verbatim saja; thread hilang → lipatan + id baru) +
    `save_result_images` (lewat service uploads, owner =
    user/tamu chat) + `take_assistant_images`; `routes/chat.rs`
    `attempt_id` + `attach_assistant_images` (tautkan ke pesan
    asisten; non-stream + stream); `/v1` + "Uji chat" tetap
    thread baru. Perubahan web: galeri lampiran
    `ChatRoom.svelte` diekstrak ke snippet `attGallery(atts)`
    dan dirender di pesan user DAN asisten (sebelumnya hanya
    user). Verifikasi: `cargo check` 0 error 0 warning;
    `cargo test` **75/75 paralel** (TMPDIR=/tmp; perbaikan
    flake port temp-PG: basis port tes uploads 15432 →
    15832, karena dua e2e menghitung port yang sama dari
    PID); e2e bagian 4 (mock thread + `<img>`): pesan ke-2
    pakai ulang thread yang sama, prompt hanya turn baru,
    3 gambar tersimpan + tertaut + muncul di payload,
    thread hilang → fallback + id diperbarui; migrasi PG16
    sementara: fresh = 19 tabel + kolom ada, DB lama +
    0005 2x = kolom kembali + idempoten; web `npm run check`
    0/0 + build lolos; Playwright mock galeri asisten
    (`aisenpai-assistant-gallery-check.js`) **12/12** —
    galeri asisten + src upl-9 + gambar termuat, lightbox +
    Escape, 390px + 1280px overflowX=false. Jebakan saat
    kerja: (1) VM reboot ~03:51 UTC — PostgreSQL apt hilang,
    install ulang ~7 mnt; (2) edit script Python pertama
    memotong `ChatRoom.svelte` (regex `{/if}` menemukan
    penutup yang salah setelah snippet disisip) — dipulihkan
    dari remote HEAD 99793dd5 via `get_file_contents`, lalu
    edit ulang dengan guard `atts` + asersi; (3) klik
    lightbox mock gagal karena PNG 1x1 membuat tombol
    galeri 1px (flex + align-items:flex-end) — diganti PNG
    320x240 realistis. Batasan: hanya path native (muse2api
    tetap text-only); gambar lintas origin tanpa CORS
    di-skip; orphan bila pesan asisten tidak tersimpan;
    gambar sangat kecil merender kecil di galeri (CSS
    `width:100%` pada flex item berukuran konten).

28. ✅ Integrasi media muse2api — generate gambar + video di chat
    (v1, 8 Des ~11:25–12:00 WIB, lokal saja, BELUM di-push/deploy;
    JANGAN push/commit sebelum go-ahead Rams). Go-ahead Rams
    11:24 WIB ("Gas bangun") sesudah ia membuktikan muse2api punya
    API gambar/video penuh (task Shiba cyberpunk 22,9 dtk, 1:1,
    `/v1/media/*.webp` 509 KB) — koreksi klaim lama "muse2api
    text-only": yang text-only hanya endpoint CHAT-nya. Jalan di
    mode muse2api (default produksi) tanpa cutover native.
    Perubahan backend: `services/media_intent.rs` BARU (deteksi
    niat konservatif ID+EN + teks balasan/error lokal 6 bahasa,
    6 unit test); `services/muse2api_media.rs` BARU (client task
    API: `POST /v1/images/tasks` → poll ~2 dtk → unduh
    `/v1/media/{name}` tanpa auth; `POST /v1/videos` → poll →
    `/v1/videos/{id}/content` Bearer, cadangan `/v1/media/`;
    Idempotency-Key = attempt_id D14; timeout gambar 300 dtk,
    video 600 dtk; sniff MIME isi + batas 10 MB gambar /
    100 MB video; simpan via `models::create_upload` pola D14;
    e2e mock); `services/upstream.rs` (`Muse2ApiClient::
    media_client` + `UpstreamClient::media_client` — None di
    mode native → niat media jatuh ke chat teks); `routes/chat.rs`
    (`ChatRequest.locale` + cabang media 8b sesudah simpan pesan
    user + cek kuota: media → JANGAN panggil chat teks;
    `media_chat_response` stream: event `media_progress` tiap
    poll + delta teks balasan/error + `[DONE]`; `media_chat_once`
    non-stream JSON + `attachments`; `attach_generated_media`).
    Perubahan web: `api.ts` (`onMediaProgress` + `locale` di
    `streamChat`); `ChatRoom.svelte` (state `mediaProgress`,
    indikator "Membuat gambar… 45%" + bilah progres gantikan
    typing dots selama generate, `refreshCurrentConversation`
    sesudah stream supaya galeri asisten tampil, `.media-progress`
    CSS); i18n 6 bahasa (`generatingImage`/`generatingVideo`).
    Dokumen: docs/03 (deteksi niat + event progres + balasan
    media + keputusan terbuka) + butir ini. Keputusan agen
    (bisa dikoreksi Rams): gambar default 1:1, video default
    5 dtk 9:16; kata benda desain (logo/poster/…) dipertahankan
    di prompt, kata generik dibuang; teks balasan "Ini
    gambarnya." / "Ini videonya."; timeout 300/600 dtk; media
    ikut limit chat yang ada (kuota media per role = keputusan
    terbuka, TIDAK dibangun); edit dari lampiran = follow-up.
    Verifikasi: `cargo check` 0 error 0 warning; `cargo test`
    **82/82** (75 lama + 6 unit deteksi niat + 1 e2e mock
    `media_e2e_mock`: fake tasks + polling + PNG 1x1 /
    MP4 → tersimpan + tertaut + muncul di payload conversation
    + file tersaji byte-identik; task failed + 429 → pesan
    error, chat 200 + [DONE]; non-media "apa kabar" → mock
    chat "halo", tanpa progres); web `npm run check` 0/0 +
    build lolos; Playwright mock
    (`aisenpai-media-check.js`) **18/18** — progres muncul +
    teks id + persen 30→75% + bilah terisi, "Ini gambarnya."
    + galeri asisten upl-media termuat, video "Membuat
    video…" + "Ini videonya." + elemen video upl-vid, locale
    "id" diterima mock, 390px + 1280px overflowX=false;
    screenshot `/tmp/aisenpai-media-check/` (dilihat:
    media-image-1280.png — gambar merah 320x240 + "Ini
    gambarnya." + aksi Salin/Bagikan/Bagus/Buruk). `bash -n`
    installer OK — TIDAK ada perubahan installer. Jebakan
    saat kerja: (1) `sniff_mime` kembalikan
    `Option<&'static str>` (bukan `&str`) + tidak ada
    `save_assistant_image` di uploads.rs — simpan media
    langsung via `models::create_upload` pola D14 (file
    bernama UUID polos); (2) serde alias `id`/`task_id`
    GAGAL decode karena muse2api mengirim KEDUANYA ("duplicate
    field") — baca keduanya sebagai `Option` lalu pilih yang
    ada; (3) axum 0.8 pakai rute `{capture}`, bukan `:capture`;
    (4) mock video terlalu cepat (700 ms) sehingga indikator
    hilang sebelum assertion — tambah langkah progres.
    Batasan: hanya text-to-image/video; AI tetap tidak bisa
    MELIHAT isi lampiran (Q9 vision belum dibangun); mode
    native belum dukung media; perlu tes live di produksi
    (generate gambar/video beneran — butuh `MUSE2API_KEY`
    yang sudah ada di env VPS).
    Perbaikan 8 Des ~12:02 WIB (go-ahead Rams "Gas perbaiki"):
    detektor kini membuang kata pengisi "lagi"/"dong" sebelum
    pencocokan — tes live curl 12:01 WIB membuktikan "buatkan
    lagi gambar kuda" lolos dari deteksi (0 media_progress,
    balasan teks "Nih bre, kudanya 🐴", attachments []). Unit
    test baru `deteksi_kata_pengisi_lagi_dong`; `cargo test`
    83/83, `cargo check` 0/0. Hanya `media_intent.rs` +
    docs/03 + butir ini yang berubah; BELUM di-push.
    Perbaikan pesan error video 8 Des ~12:12 WIB (go-ahead Rams
    "Perbaiki pesan error video"): penolakan model ("Model
    generated no media, only text" — penanda kanonis
    MuseModelRefusalError di muse2api) kini dipetakan ke
    `MediaFailure::NotAvailable` (baru) — video: "Pembuatan
    video belum tersedia untuk akun ini. Gambar tetap bisa
    dibuat." (6 bahasa, tanpa "coba lagi"); penyebab live:
    log VPS 12:11 WIB membuktikan model muse.ai menolak video
    ("tidak tersedia untuk akun ini di negara/wilayah kamu...
    batasan permanen") — akun upstream tak ada akses video.
    Mock mode "refused" + kasus e2e 6; `cargo test` 83/83,
    `cargo check` 0/0. Hanya `media_intent.rs` +
    `muse2api_media.rs` + docs/03 + butir ini yang berubah;
    DI-PUSH 8 Des ~12:15 WIB (commit `2a86a63b`), DEPLOY LIVE
    ~12:16 WIB (PID 2308237); pesan jujur terverifikasi live
    ~12:17 WIB (curl video: 14 media_progress, balasan baru).
29. **Docs API + host router (8 Des ~12:32 WIB, go-ahead Rams "Gas
    bangun" + "buat url yang pake api key nya pisah jadi
    router.app-premium.my.id").** API OpenAI-compatible SUDAH ada
    sejak Modul 5 (`GET /v1/models`, `POST /v1/chat/completions`,
    key `sk-aisenpai-...`, streaming SSE) — terverifikasi live
    (`/v1/models` 200, `/v1/chat/completions` tanpa key 401
    `{"error":{"code":"unauthorized"}}`). Baru di tahap ini:
    (a) `GET /v1/models/{id}` (handler `openai::get_model` +
    `models::find_model_full`, route di `routes/mod.rs`);
    (b) halaman docs publik `web/src/routes/docs/api/+page.svelte`
    (`/docs/api`, Bahasa Indonesia + contoh kode: base URL, buat
    key di Pengaturan → Kelola akses, curl, Python SDK OpenAI,
    9Router, OpenCode `opencode.json` terverifikasi dari docs
    provider lain + `/connect`, tabel error, batasan);
    (c) link "API" di footer chat + "Lihat dokumentasi API →" di
    Pengaturan → Kelola akses; (d) host KHUSUS API key
    `router.app-premium.my.id` — installer §9b (env
    `DOMAIN_ROUTER`, default router.app-premium.my.id) membuat
    vhost nginx + sertifikat Let's Encrypt dengan pola sama
    seperti vhost API utama; backend SAMA (proxy ke
    127.0.0.1:$API_PORT), host lama
    `aisenpai2api.app-premium.my.id/v1` tetap jalan. **Batasan
    jujur (ditulis di halaman docs + docs/03 §5): TANPA
    tool/function calling** — request berisi `tools` diterima
    tapi diabaikan, model hanya membalas teks; OpenCode =
    chat/tanya-jawab saja, BUKAN agen coding (upstream UI web
    muse.ai tidak punya jalur function call). `cargo check` 0/0,
    `cargo test` 83/83; web `npm run check` 0/0 + build lolos.
    DI-PUSH 8 Des ~12:39 WIB (commit `694b4d23`, 10 file);
    web `dpl_5CzP9Mk2...` READY. DEPLOY LIVE 8 Des ~12:50 WIB
    (installer rerun — run pertama kena inode trap; rerun pakai
    script baru): vhost API v2 + HTTPS v2, vhost router +
    sertifikat Let's Encrypt (s.d. 2027-03-08) + vhost HTTPS
    router, PID 2309775; tes live: router /v1/models 200,
    aisenpai2api /v1/models 403 `api_key_host_moved`, /healthz
    200, apex 200, router /api/chat 404, /docs/api 200 —
    pemisahan host TERVERIFIKASI live. **KOREKSI pemisahan
    8 Des ~12:40 WIB (perintah Rams: "url aisenpai2api... gak bisa
    pake api key, itu cuma url backend web dan aplikasi android"):
    host API utama MENOLAK /v1 (installer §9, marker vhost naik
    v1→v2 biar tulis ulang: `location /v1/` → 403 JSON
    `api_key_host_moved` + arah ke router, HTTP + HTTPS); vhost
    router (§9b) HANYA mem-proxy `/v1/` + `/healthz`, sisanya
    404. Jadi: `aisenpai2api...` = web + Android saja
    (JWT/cookie, /api/*); `router...` = API key saja (/v1).
    Backend TIDAK berubah — pemisahan murni di nginx. Klien yang
    sudah pakai /v1 di host lama (mis. Hermes) WAJIB pindah ke
    router.app-premium.my.id — pesan 403-nya bilang begitu.**
    (Lanjutan 8 Des ~12:51–12:55 WIB: tombol "Salin" di tiap blok
    kode halaman docs — dibuat lewat `onMount`, `navigator.clipboard`
    + fallback `execCommand`, label "Disalin ✓" 1,5 dtk, selektor
    `:global` supaya svelte-check tetap 0 warning; perintah Rams
    "jangan sebut admin di docs" — frasa "admin tanpa limit" di §7
    dihapus. Web check 0/0 + build, Playwright docs 29/29
    termasuk klik tombol salin curl + isi clipboard terverifikasi.
    DI-PUSH 8 Des ~12:57 WIB (commit `17dc380f`, 2 file);
    web `dpl_82a1JUXp...` BUILDING saat dicek.)

30. **Emulasi tool calling (8 Des ~13:50 WIB, go-ahead Rams "token
    boros gapapa").** Upstream text-only (UI web muse.ai via muse2api /
    native) tidak punya `tool_calls` native — backend jadi PENERJEMAH
    (bukan eksekutor) supaya agen (Hermes/Cline/OpenCode) bisa jalan
    lewat `/v1`, bukan cuma chat biasa. Baru: modul
    `backend/src/services/tool_emulation.rs` (fungsi murni + 21 unit
    test) — `parse_tool_choice` ("auto"|"none"|"required"|fungsi
    spesifik), `validate_tools` (maks 32, nama unik, parameters objek),
    `render_tool_instruction` + `parse_command_lines` + `attach_tool_instruction`
    — mekanisme UTAMA konvensi baris (revisi 8 Des 15:46 WIB, sesudah
    6 desain JSON gagal live): instruksi PENDEK ditempel di AWAL pesan
    user terakhir (pesan `system` TIDAK diteruskan muse2api ke model,
    terbukti tes "PISANG" 8 Des 15:22 WIB); model membalas SATU BARIS
    `PERINTAH: <perintah shell>` (tool terminal) atau `BACA: <path>`
    (tool baca file) — dipatuhi persis di tes live, sementara JSON
    `tool_calls` + baris generik `PANGGIL: <tool> <JSON>` TIDAK
    PERNAH dipakai model untuk tugas nyata. Backend merakit JSON
    `arguments` dari skema tool (field string pertama) dan
    mengembalikan `tool_calls` OpenAI-compatible; JSON tetap diparse
    dulu sebagai cadangan + instruksi JSON dipakai bila client tidak
    mendeklarasikan tool terminal/baca. Alasan model menolak JSON:
    upstream adalah agen Muse sendiri (VM /home/hatch, tool native
    muse.*) — ia tidak mengadopsi format tool client; konvensi baris
    bekerja karena model hanya menulis perintah/path mentah. `parse_tool_calls` (kandidat: seluruh teks -> blok ```json ->
    substring '{'...'}'; validasi nama terdaftar + arguments objek +
    field `required`; gagal -> teks biasa, request tidak digagalkan),
    `build_tool_completion` / `build_tool_chunks` (finish_reason
    "tool_calls", id `call_<uuid>`), `translate_history` (assistant
    tool_calls -> `[AI memanggil tool: nama(args)]`, role "tool" ->
    pesan user `[Hasil tool "nama": ...]` via peta id->nama).
    `routes/openai.rs`: terima `tools` + `tool_choice` + role "tool"
    + assistant `tool_calls` (content jadi opsional); bila tools aktif
    panggil upstream SEKALI tanpa streaming (parse butuh teks lengkap)
    lalu petakan — stream=true tetap dibalas SSE (chunk dirakit dari
    teks lengkap); estimasi prompt ikut menghitung blok instruksi;
    tidak ada batas panjang pesan di /v1 — pembatasnya kuota token
    mingguan (batas 4.000 karakter free dihapus dari /v1 8 Des sore,
    karena system prompt agen ribuan karakter; batas itu tetap ada
    di chat web). TIDAK BERUBAH: `/api/chat`, akuntansi token,
    dispatch native/muse2api, installer/nginx. `cargo check` 0/0,
    `cargo test` 104/104 (83 lama + 21 baru); web check 0/0 + build
    lolos; halaman /docs/api diperbarui (§7 baru + contoh Hermes).
    DI-PUSH 8 Des 14:01 (35e40e7); DEPLOY LIVE 14:05; tes live
    Hermes 14:54 gagal 400 karena batas 4.000 karakter free — batas
    itu lalu dihapus dari /v1, DI-PUSH 15:04 (e3bfad0a). Tes Hermes
    15:07 membuktikan fix batas karakter SUDAH live ('halo' dibalas
    pakai key free), TAPI pertanyaan repo lokal dijawab halusinasi
    '/home/hatch' tanpa memanggil tool — repro curl memastikan model
    menjawab teks biasa, bukan JSON tool call. Perbaikan (lokal,
    belum di-push): parser terima bentuk OpenAI
    `{"function":{"name","arguments"}}` di samping bentuk datar
    (system prompt Hermes mengajarkan bentuk OpenAI, parser lama
    menolaknya); instruksi tambah aturan anti-tebak (soal mesin lokal
    WAJIB pakai tool, jangan menebak path/output); +4 unit test baru,
    `cargo test` 108/108.

31. **Tampilan sisa token + token terpakai (8 Des ~15:10 WIB,
    permintaan Rams + referensi layar Penggunaan muse.ai).**
    `GET /api/usage` tambah `remaining_tokens` (limit − terpakai,
    clamp 0, null bila admin), `percent_used` (0–100), `reset_at`
    (Senin berikutnya 00:00 UTC); helper `next_week_start()` di
    `services/limits.rs`. Frontend Pengaturan (seksi Akun): baris
    'Sisa: X token' + 'Batas mingguan diatur ulang pada <tanggal>'
    di bawah progress bar; persen pakai `percent_used` backend
    (fallback hitung lokal bila backend lama); i18n 6 bahasa.
    `cargo check` 0/0, `cargo test` 108/108, web check 0/0 + build
    lolos. Belum di-push; verifikasi live (tampilan di /pengaturan)
    menunggu deploy.

32. **Guest ephemeral penuh (8 Des ~16:24 WIB, keputusan Rams —
    "Gas ephemeral penuh: tanpa simpan isi tamu").** Migrasi 0006:
    purge data tamu lama (`messages`/`conversations`/`uploads`
    `user_id IS NULL`) + tabel baru `cookie_guest_seen`
    (cookie_id, guest_device_hash CHAR(64) SHA-256, first/last_seen,
    chat_count) dan `guest_ephemeral_sessions` (session_id,
    ip_hash, device_id, window_start) — total tabel 19 → 21.
    Backend: `routes/chat.rs` (tamu tanpa conversation/pesan,
    history dari `req.messages`, jatah per sesi, `conversation_id`
    tamu 400, lampiran 400, media dilewati, thread in-memory +
    event `thread`), `routes/uploads.rs` (upload tamu 400),
    `routes/admin.rs` + `GET /api/admin/cookies/:id/guest-users`
    (user login pin + tamu anonim), `services/native/client.rs`
    (pin/thread tanpa DB untuk tamu, `record_guest_seen` saat
    `Done`), `models/cookies.rs` (`record_guest_seen`,
    `list_cookie_guest_seen`, `list_cookie_pinned_users`;
    helper tamu `find/list_conversations_for_guest` DIHAPUS).
    Frontend web: `ChatRoom.svelte` (history di state sesi,
    `ephemeralSessionId` + `guestThreadId`, notice tamu, lampiran
    diblokir di UI, `/chat/:id` tamu → `/chat`), `api.ts`
    (`newEphemeralSessionId`, `onThreadId`); admin-web: seksi
    "Pengguna yang pernah terhubung" di detail cookie + i18n 6
    bahasa. Konsekuensi: refresh = chat tamu hilang, migrate-guest
    = 0, tanpa lampiran/media untuk tamu. Verifikasi: `cargo check`
    0/0, `cargo test` 120/120 (termasuk e2e baru
    `uploads_e2e_guest_ephemeral`), web + admin-web check/build
    lolos. Belum di-push/deploy; deploy butuh jalankan migrasi 0006
    + hapus file upload tamu yatim di `UPLOAD_DIR`.

33. **Status token cookie tersimpan + alokasi nol-pemakai + fallback
    tamu (migrasi 0008 / ADR-017, 8 Des malam WIB, lokal saja, BELUM
    di-push/deploy).** Migrasi `0008_cookie_token_status.sql`
    (idempotent): kolom `token_percent_used INT` /
    `token_status TEXT` (`sufficient`/`exhausted`/`unknown`) /
    `token_checked_at TIMESTAMPTZ` di `upstream_cookies` + tabel baru
    `cookie_user_usage` (PK `(cookie_id, user_id)`, `last_used_at`,
    `chat_count`); `schema.sql` diperbarui sama (fresh install =
    migrasi). Backend: `models/cookies.rs` (field baru di
    `UpstreamCookie` + `COOKIE_COLS`, `update_cookie_token_status`,
    `record_cookie_user_usage`, `list_cookie_user_usage`,
    `list_cookie_login_users` — gabungan pinned + usage, dedupe per
    user_id, `last_used` max, `pinned_conversations` 0 bila hanya
    dari usage), `routes/admin.rs` (`GET .../usage` tetap bentuk lama
    TAPI kini menyimpan hasil probe; `POST
    /api/admin/cookies/usage-refresh` — probe SEQUENSIAL semua cookie,
    gagal satu -> `'unknown'` + lanjut, respons `{total, ok,
    exhausted, unknown, results: [{cookie_id, label, status}]}`;
    `guest-users` kini pakai `list_cookie_login_users`),
    `routes/mod.rs` (route baru), `services/native/pool.rs`
    (ADR-017: `pick_pin_for_new_conversation` dahulukan cookie sehat
    non-tamu tanpa assignment + nol pinned — tambah assignment bila
    ada slot kosong milik user itu, pin saja bila penuh; bila tidak
    ada, set tetap lama; `next_fallback_cookie` user login: set habis
    -> cookie `is_guest` sehat least-loaded yang belum dicoba; pin di
    luar set -> coba slot set yang belum dicoba dulu; admin/tamu
    tidak berubah), `services/native/client.rs` (sesudah Done:
    `record_cookie_user_usage` untuk user LOGIN — tercakup `/api/chat`
    + `/v1` tanpa conversation + admin; tamu tetap `record_guest_seen`;
    error dicatat, chat tidak gagal). "Token habis" = kegagalan saat
    cookie dipakai, BUKAN probe — probe hanya tampilan admin.
    Verifikasi: `cargo check` 0 error; `cargo test` 127/127 lolos
    (126 lama + 1 baru
    `cookie_allocation_zero_user_and_guest_fallback`: D1–D4 + E1–E4 +
    status token + usage/merge, DB temp PG 16 tanpa Chromium);
    migrasi 0001–0008 berurutan lolos di cluster PG 16 kosong +
    rerun 0008 idempotent + `schema.sql` fresh install lolos
    (3 kolom token + tabel `cookie_user_usage` terverifikasi).
    Deploy butuh jalankan migrasi 0008 di VPS (installer).

## 6. Yang sudah diputuskan 8 Des 00:34 WIB

## 6. Yang sudah diputuskan 8 Des 00:34 WIB

- Harga VIP Rp50.000 diskon 50% → Rp25.000 / 30 hari.
- OTP via SMTP Gmail (App Password, `smtp.gmail.com:587`).
- Domain API `aisenpai2api.app-premium.my.id`, web `app-premium.my.id`.
- Batas panjang chat: free 4.000 karakter/pesan + 50 pesan/conversation,
  VIP tanpa batas di sisi kita (hanya batas upstream).
- History tamu BOLEH pindah ke akun login (`POST /api/auth/migrate-guest`)
  — BERUBAH 8 Des 2026 (migrasi 0006, keputusan Rams): chat tamu
  baru bersifat ephemeral dan tidak tersimpan, jadi migrate-guest
  mengembalikan 0; hanya percakapan tamu LAMA (sebelum 0006) yang
  masih bisa dipindah.

## 7. Yang masih bisa berubah nanti

- Durasi VIP (saat ini 30 hari), channel Tokopay yang aktif, dan
  apakah Room offline dipakai di Android.
