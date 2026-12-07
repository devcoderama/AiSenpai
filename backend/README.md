# Backend AiSenpai — Rust

Axum + SQLx + PostgreSQL 16. Kerangka saja — implementasi per modul
menyusul sesuai urutan di `docs/05-code-structure.md` §5.

## Jalanin lokal (buat belajar Rust)

```bash
# 1. Install Rust (rustup) + PostgreSQL 16
# 2. Buat database + jalankan schema (sudah dites di Postgres 16)
createdb aisenpai
psql "dbname=aisenpai" -v ON_ERROR_STOP=1 -f schema.sql

# 3. Env (jangan commit .env)
cp .env.example .env
# isi DATABASE_URL + JWT_SECRET + OTP_PEPPER (minimal untuk jalan)

# 4. Jalanin server (saat ini baru /healthz)
cargo run
curl http://localhost:3000/healthz
```

## Migrasi

`schema.sql` adalah canonical schema. `migrations/0001_init.sql`
isinya sama persis — dipakai `sqlx migrate run` saat sudah ada
database yang dikelola migrasi. Aturan: JANGAN edit `0001_init.sql`
sesudah deploy — buat file migrasi baru `0002_....sql`.

## Struktur `src/`

Lihat `docs/05-code-structure.md` §1. Setiap file `.rs` diawali
komentar TODO yang menjelaskan apa yang harus diisi di modul itu.
