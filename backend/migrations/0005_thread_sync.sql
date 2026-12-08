-- Migrasi 0005 — sinkron thread upstream (D14), 8 Des 2026.
--
-- Satu conversation web AiSenpai = SATU thread muse.ai yang dipakai
-- ulang (dulu: D11 membuka /thread/new di tiap request, sehingga satu
-- percakapan web bisa melahirkan banyak thread upstream — dilaporkan
-- Rams 8 Des 10:38 WIB: chat f963d10e melahirkan thread a10fce69
-- lalu 62297d81). Kolom ini menyimpan id thread muse.ai
-- (segmen sesudah /thread/ di URL) yang dikunci saat pesan pertama
-- terkirim; request berikutnya menavigasi ke /thread/<id> itu.
--
-- Percakapan lama (NULL): pesan pertama pasca-migrasi membuka thread
-- baru lalu menguncinya; tidak ada backfill (thread lama tidak bisa
-- ditebak dari riwayat).
--
-- Idempotent: aman dijalankan ulang (IF NOT EXISTS). TIDAK menambah
-- tabel — jumlah tabel tetap 19.

ALTER TABLE conversations
  ADD COLUMN IF NOT EXISTS upstream_thread_id TEXT;
