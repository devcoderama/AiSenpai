# AiSenpai

Chat AI untuk web, aplikasi Android, dan API key client — memakai
API dari [muse2api](https://github.com/devcoderama/muse2api)
(OpenAI-compatible, model `muse-chat` / `muse-spark`).

> **Status: FASE DESAIN + KERANGKA BACKEND — belum ada fitur jalan.**
> Repo GitHub **Private** (hanya Rams + yang diundang).
> Backend **Rust** (Axum + SQLx + PostgreSQL). Schema sudah dites
> di Postgres 16. Kode di `backend/src/` baru kerangka (TODO).

## Yang sudah diputuskan Rams (8 Des 00:21 WIB)

- **Model:** hanya `muse-spark` sekarang, model lain `coming_soon`.
- **Role:** admin tanpa limit, VIP 500 jt token/minggu, free 50 jt
  token/minggu (estimasi — upstream `usage` selalu 0).
- **Pembayaran:** Tokopay (https://docs.tokopay.id/). VIP Rp50.000
  diskon 50% → Rp25.000 / 30 hari.
- **Login tanpa password:** Google, GitHub, email + OTP (SMTP Gmail).
- **Tamu:** max 5 chat per 30 menit (IP + device_id); history tamu
  boleh pindah ke akun login.
- **Domain:** API `aisenpai2api.app-premium.my.id`, web
  `chat.app-premium.my.id`.
- **Batas chat:** free 4.000 karakter/pesan + 50 pesan/conversation;
  VIP tanpa batas di sisi kita.
- **API key client:** `sk-aisenpai-...`, OpenAI-compatible
  (`/v1/chat/completions`) untuk agent lain seperti Hermes.

## Struktur

```
AiSenpai/
├── docs/
│   ├── 01-requirements.md   # kebutuhan v2 (Rust + role + Tokopay + auth + tamu + API key)
│   ├── 02-architecture.md   # arsitektur Rust + VPS
│   ├── 03-api-contract.md   # kontrak API lengkap
│   ├── 04-decisions.md      # ADR-001 s.d. 015
│   └── 05-code-structure.md # rancangan struktur kode Rust
├── backend/                 # Rust — Axum + SQLx + PostgreSQL
│   ├── Cargo.toml
│   ├── .env.example
│   ├── README.md            # cara jalanin lokal (untuk belajar Rust)
│   ├── schema.sql           # canonical schema (15 tabel, sudah dites)
│   ├── migrations/0001_init.sql  # = schema.sql
│   └── src/                 # kerangka modul (main/config/db/routes/services)
├── web/                     # SvelteKit + Netlify (rencana, belum dibuat)
└── android/                 # Kotlin + Jetpack Compose (rencana, belum dibuat)
```

## Upstream API (sudah terverifikasi hidup)

- `POST https://muse2api.app-premium.my.id/v1/chat/completions`
- Request: `{"model":"muse-chat","messages":[{"role":"user","content":"..."}]}`
- Response: OpenAI-compatible `chat.completion`, `model: "muse-spark"`, `usage` selalu 0.
- Streaming: `stream: true` (SSE), first token 2–3 detik.

## Aturan keamanan (tidak bisa ditawar)

- API key muse2api (`MUSE2API_KEY`) adalah **key admin** — JANGAN
  pernah taruh di web JS atau APK. Hanya backend Rust yang pegang,
  dari env server.
- Tidak ada kolom password / IP mentah / API key mentah / kode OTP
  mentah di database — hanya hash.
- VIP hanya aktif lewat webhook Tokopay terverifikasi + cek-ulang
  status dari server. Jangan pernah dari redirect browser.
- Detail lengkap: `docs/02-architecture.md` + `backend/schema.sql`.

## Cara pakai repo ini

1. Baca `docs/01-requirements.md` (kebutuhan) + `docs/05-code-structure.md`
   (urutan implementasi buat belajar Rust).
2. Jalankan schema: `psql dbname=aisenpai -f backend/schema.sql`
   (atau `sqlx migrate run` — lihat `backend/README.md`).
3. Isi TODO Rams di `docs/01-requirements.md` §13 (harga VIP,
   provider email OTP, domain, batas pesan) sebelum implementasi
   pembayaran.
