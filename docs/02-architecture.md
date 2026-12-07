# 02 — Arsitektur AiSenpai (v2 — Rust + VPS)

> Status: DISETUJUI Rams 8 Des 00:21 WIB (Rust, role + limit, Tokopay,
> auth, tamu, API key). Menggantikan arsitektur proxy Netlify di v1 —
> lihat ADR-009 di `04-decisions.md` untuk alasan perubahannya.

## Gambaran

```
[ Web (SvelteKit, Netlify) ] ─┐
                               ├─► [ Backend Rust — Axum + PostgreSQL (VPS) ] ─► [ muse2api upstream ]
[ Android (Kotlin) ] ──────────┤        (pegang MUSE2API_KEY + TOKOPAY_SECRET di env)
[ Hermes / agent lain ] ───────┘        (API key sk-aisenpai-..., OpenAI-compatible)
```

Client TIDAK PERNAH manggil muse2api langsung dan TIDAK PERNAH
melihat URL/key upstream, key Tokopay, atau JWT secret.

## Komponen

### 1. Backend Rust — `backend/` (inti proyek) — domain `https://aisenpai2api.app-premium.my.id`
- **Axum** (Tokio) + **SQLx** (PostgreSQL 16) + **serde**.
- Satu binary `aisenpai-server`, jalan sebagai systemd service di VPS
  (pola sama seperti backend Go SubSenpai: PostgreSQL localhost,
  reverse proxy Caddy/Nginx, env di file server saja).
- **Email OTP via SMTP Gmail** — `smtp.gmail.com:587`, App Password
  Gmail 16 karakter (bukan password biasa). Batas ~500 email/hari.
- Modul: lihat `05-code-structure.md` §1 (routes/auth/chat/openai/
  keys/payments/admin + services/limits/upstream/guest/tokopay/
  billing/mail).
- Schema: `backend/schema.sql` = `backend/migrations/0001_init.sql`
  (15 tabel, sudah dites di Postgres 16).

### 2. Web — DIPISAH DUA HOSTING (keputusan Rams 8 Des 01:42 WIB)
- **Web client — `web/` — domain `https://app-premium.my.id`:**
  SvelteKit, adapter Netlify, hosting Netlify (preferensi Rams).
  Halaman: login (Google/GitHub/email-OTP), daftar chat, ruang chat,
  pengaturan (system prompt, model, API key, pemakaian mingguan,
  upgrade VIP + bayar Tokopay).
- **Dashboard admin — `admin-web/` — domain
  `https://aisenpai-teal.vercel.app` (URL bawaan Vercel):** SvelteKit, adapter Vercel,
  hosting Vercel terpisah. Halaman: ringkasan usage, pengguna +
  ubah role, pembayaran, audit log. Login email+OTP (OAuth mendarat
  di web client, bukan dashboard). Gaya dashboard Rams: tombol aksi
  satu baris rata tengah (scroll), toggle Tokopay, tabel pendek +
  halaman detail.
- History dari server (bukan localStorage saja) — supaya sama di
  web + Android. History tamu bisa dipindah ke akun setelah login
  (`POST /api/auth/migrate-guest`).
- Panggil backend: `POST /api/chat` + `/v1/chat/completions`
  (keduanya ke `https://aisenpai2api.app-premium.my.id`, bukan
  ke muse2api). Backend mengizinkan CORS untuk kedua domain web +
  localhost:5173/5174 (dev).

### 3. Android — `android/`
- Kotlin native, Jetpack Compose, Material 3.
- HTTP: OkHttp + SSE untuk streaming. History dari server (Room
  sebagai cache offline — TODO diputuskan).
- API client sama persis dengan web (kontrak di `03-api-contract.md`).
- Key upstream TIDAK ada di APK — Android manggil API Rust.

### 4. Database — PostgreSQL 16 (di VPS yang sama dengan backend)
- 15 tabel: users, identities, email_otps, sessions, models, plans,
  subscriptions, payments, conversations, messages,
  user_token_usage_weekly, api_keys, guest_limits, webhook_events,
  audit_logs. Detail kolom + constraint: `backend/schema.sql`.
- Backup: `pg_dump` terjadwal (pola SubSenpai: pg_dump ke R2).

## Alasan pemilihan

| Pilihan | Alasan |
|---|---|
| Rust + Axum | Rams mau belajar Rust. Axum modern, async, ekosistem SQLx/serde matang. |
| PostgreSQL | Sama seperti SubSenpai (sudah terbukti di VPS Rams). Bukan SQLite — butuh concurrency (FOR UPDATE untuk kuota) + JSONB (payload webhook). |
| VPS, bukan Netlify Function | Butuh DB, sesi, pembayaran, rate-limit stateful. Netlify Function limit 60 detik + tanpa state — tidak cukup lagi sejak ada auth + kuota + Tokopay. |
| Monorepo satu repo | Web + Android + backend Rust dalam satu repo `AiSenpai`, satu sumber kebenaran untuk kontrak API + schema. |
| Estimasi token, bukan token asli | Upstream `usage` selalu 0. Satu-satunya angka yang jujur adalah estimasi karakter — ditulis jelas di UI + docs sebagai estimasi. |

## Keamanan (tidak bisa ditawar)

- `MUSE2API_KEY`, `TOKOPAY_SECRET_KEY`, `JWT_SECRET`, `OTP_PEPPER`
  hanya di env server — tidak ada di repo, tidak ada di log.
- Tidak ada kolom password / IP mentah / API key mentah / kode OTP
  mentah di database (hanya hash).
- VIP hanya aktif lewat webhook Tokopay terverifikasi + cek-ulang
  status dari server. Jangan pernah dari redirect browser.
- API key client hanya tampil sekali saat dibuat; revoke =
  `is_active=false`.

## Yang sudah diputuskan 8 Des 00:34 WIB

- Harga VIP Rp50.000 diskon 50% → Rp25.000 / 30 hari.
- OTP via SMTP Gmail (App Password).
- Domain API `aisenpai2api.app-premium.my.id`, web `app-premium.my.id`.
- Batas panjang chat: free 4.000 karakter/pesan + 50 pesan/conversation,
  VIP tanpa batas di sisi kita.
- History tamu boleh pindah ke akun login.
