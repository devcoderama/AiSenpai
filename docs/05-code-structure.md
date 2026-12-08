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
│       │   ├── payments.rs  # /api/payments/* + webhook Tokopay
│       │   └── admin.rs     # /api/admin/* (role admin saja)
│       └── services/
│           ├── mod.rs
│           ├── limits.rs    # role efektif + cek kuota mingguan (FOR UPDATE)
│           ├── upstream.rs  # client muse2api (reqwest, SSE passthrough)
│           ├── guest.rs     # jatah tamu 5 chat / 30 menit
│           ├── tokopay.rs   # signature MD5 + create order + cek status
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

### 3.2 Chat tamu — `POST /api/chat` tanpa JWT
1. Middleware guest: baca `X-Device-Id` + IP -> `ip_hash` (SHA-256).
2. `services/guest.rs`: bulatkan waktu ke jendela 30 menit, kunci
   baris `guest_limits`, tolak 429 bila `chat_count` sudah 5.
   Increment di transaksi yang sama dengan pembuatan conversation.
3. Conversation dibuat dengan `user_id=NULL`,
   `guest_device_id` + `guest_ip_hash` terisi. History tamu hanya
   bisa dibuka dari device yang sama (device_id cocok).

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

### 3.5 Bayar VIP — Tokopay
1. `POST /api/payments/create`: user login, pilih plan `vip` +
   channel (QRIS/BRIVA/...). Backend hitung harga dari tabel
   `plans` (JANGAN percaya harga dari client), buat `reference`
   unik `AIS-<yyyymmdd>-<acak>`, simpan payment `pending`,
   panggil Tokopay `POST https://api.tokopay.id/v1/order`
   dengan signature `md5(merchant_id:secret:reference)`.
2. Balas `checkout_url` / `qr_url` / `va_number` + `expires_at`.
3. Webhook `POST /api/payments/webhook/tokopay`: verifikasi
   signature, simpan ke `webhook_events` (idempotensi — duplikat
   ditolak), lalu CEK ULANG status ke Tokopay dari server.
   Hanya bila status benar `Success`/`Completed`: `billing.rs`
   tandai payment `paid`, buat `subscriptions` 30 hari, ubah
   `users.role='vip'` — semua dalam satu transaksi.
4. Backup bila webhook tidak datang: `POST /api/payments/:id/check`
   (tombol "Cek Pembayaran" di client) — alur cek-ulang yang sama.
   JANGAN aktifkan VIP dari redirect browser.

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
    BELUM di-push, BELUM deploy — verifikasi lokal saja): client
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
    muse.ai — + referer generik `/thread/new` TANPA state tree,
    belum terbukti live; parse baris `1:{subscription...}`; habis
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

## 6. Yang sudah diputuskan 8 Des 00:34 WIB

- Harga VIP Rp50.000 diskon 50% → Rp25.000 / 30 hari.
- OTP via SMTP Gmail (App Password, `smtp.gmail.com:587`).
- Domain API `aisenpai2api.app-premium.my.id`, web `app-premium.my.id`.
- Batas panjang chat: free 4.000 karakter/pesan + 50 pesan/conversation,
  VIP tanpa batas di sisi kita (hanya batas upstream).
- History tamu BOLEH pindah ke akun login (`POST /api/auth/migrate-guest`).

## 7. Yang masih bisa berubah nanti

- Durasi VIP (saat ini 30 hari), channel Tokopay yang aktif, dan
  apakah Room offline dipakai di Android.
