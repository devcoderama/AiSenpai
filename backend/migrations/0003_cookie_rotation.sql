-- Migrasi 0003 — auto-rotasi cookie + pengingat expiry (Modul 10,
-- keputusan Rams 8 Des 07:58 WIB: BALIKKAN aturan "header atomik tanpa
-- auto-merge" — backend kini BOLEH mengikuti rotasi Set-Cookie dari
-- respons /api/session, lihat docs/06-native-upstream.md §6.4/§16).
--
-- Kolom baru di upstream_cookies:
--   expiry_warned_at   — kapan audit "cookie.expiry_soon" pertama kali
--                         ditulis (sekali per pendekatan expiry; NULL
--                         = belum pernah diperingatkan).
--   last_rotation_names — nama cookie yang dirotasi pada merge terakhir
--                         (nama saja, TANPA nilai — aman tampil di UI).
-- rotation_noted_at yang sudah ada dipakai ulang sebagai "kapan rotasi
-- terakhir diterapkan" (diperbarui saat merge diterapkan).
-- Idempotent: aman dijalankan ulang (IF NOT EXISTS).

ALTER TABLE upstream_cookies
  ADD COLUMN IF NOT EXISTS expiry_warned_at TIMESTAMPTZ;

ALTER TABLE upstream_cookies
  ADD COLUMN IF NOT EXISTS last_rotation_names TEXT[] NOT NULL DEFAULT '{}';
