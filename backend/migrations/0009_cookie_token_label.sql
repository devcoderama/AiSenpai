-- Migrasi 0009 — label upstream di kolom token cookie, 8 Des 2026.
--
-- Label upstream (mis. "0% used (1B tokens left)" dari baris topup
-- muse.ai, fallback nama tier) sebelumnya HANYA ada di hasil probe
-- mentah (`GET /api/admin/cookies/:id/usage`) dan TIDAK disimpan —
-- jadi daftar cookie hanya menampilkan "% dipakai" tanpa tahu label
-- akun upstream-nya. Sekarang label ikut disimpan ke
-- `upstream_cookies.token_label` tiap probe (manual maupun
-- usage-refresh) dan ditampilkan di daftar + detail cookie.
--
-- Idempotent: aman dijalankan ulang (IF NOT EXISTS).

ALTER TABLE upstream_cookies ADD COLUMN IF NOT EXISTS token_label TEXT;
