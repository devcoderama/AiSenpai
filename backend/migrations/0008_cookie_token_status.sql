-- Migrasi 0008 — status token cookie + jejak pemakaian per user, 8 Des 2026.
--
-- 1. Kolom status token di `upstream_cookies` — hasil probe RSC
--    (`services/native/token_probe.rs`) yang SEBELUMNYA hanya tampil
--    mentah di `GET /api/admin/cookies/:id/usage` tanpa pernah disimpan.
--    Kini disimpan supaya dashboard admin bisa menampilkan sisa token
--    tanpa mem-probe ulang tiap buka halaman:
--      token_percent_used INT NULL — persen kuota terpakai (0..100),
--        dari `usage.percentUsed` probe; bila tidak ada, dihitung dari
--        topupBalance/topupTotal (100 * (1 - balance/total)); NULL bila
--        keduanya tidak tersedia.
--      token_status TEXT NULL — 'sufficient' | 'exhausted' | 'unknown'
--        (mapping yang sama dengan `get_cookie_usage`).
--      token_checked_at TIMESTAMPTZ NULL — kapan probe terakhir yang
--        mengisi kedua kolom di atas jalan.
--    PERINGATAN: nilai ini tampilan admin saja. "Token habis" yang
--    memicu fallback pemakaian adalah kegagalan saat cookie DIPAKAI
--    (kuota habis / sesi mati di browser), BUKAN kolom ini — probe RSC
--    rapuh (next-action / x-deployment-id bisa berubah tiap deploy
--    muse.ai) dan tidak pernah dipakai untuk alokasi/fallback.
-- 2. Tabel baru `cookie_user_usage` — jejak pemakaian cookie oleh user
--    LOGIN (satu baris per (cookie, user)): berapa chat + terakhir
--    dipakai kapan. Ditulis `client.rs` sesudah chat native Done
--    (di titik yang sama dengan `touch_cookie_usage`). Dipakai
--    `GET /api/admin/cookies/:id/guest-users` sebagai sumber kedua
--    `login_users` (digabung dengan pinned conversations — jadi user
--    tampil juga bila conversation-nya sudah dihapus tapi ia pernah
--    chat lewat cookie ini, mis. jalur /v1 tanpa conversation).
--    Mode muse2api tidak memakai cookie — tabel ini hanya terisi dari
--    chat mode native. Tamu TIDAK masuk sini (jejak tamu tetap
--    `cookie_guest_seen`, migrasi 0006).
--
-- Idempotent: aman dijalankan ulang (IF NOT EXISTS).

ALTER TABLE upstream_cookies
  ADD COLUMN IF NOT EXISTS token_percent_used INT NULL,
  ADD COLUMN IF NOT EXISTS token_status TEXT NULL,
  ADD COLUMN IF NOT EXISTS token_checked_at TIMESTAMPTZ NULL;

CREATE TABLE IF NOT EXISTS cookie_user_usage (
  cookie_id    UUID NOT NULL REFERENCES upstream_cookies (id) ON DELETE CASCADE,
  user_id      UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  last_used_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  chat_count   BIGINT NOT NULL DEFAULT 1,
  PRIMARY KEY (cookie_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_cookie_user_usage_cookie
  ON cookie_user_usage (cookie_id, last_used_at DESC);
