-- Migrasi 0006 — chat tamu ephemeral penuh, 8 Des 2026 (go-ahead Rams 16:24 WIB).
--
-- Keputusan: untuk cookie tamu / chat tamu, backend TIDAK PERNAH
-- menyimpan isi apa pun. Yang berubah:
--
-- 1. PURGE data tamu lama — percakapan tamu (user_id IS NULL) beserta
--    pesannya + kaitan lampirannya + baris uploads milik tamu DIHAPUS
--    dari DB. Percakapan user LOGIN tidak disentuh sama sekali.
--    CATATAN: file fisik lampiran tamu di disk (UPLOAD_DIR) TIDAK bisa
--    dihapus SQL — sesudah migrasi ini jalan, operator VPS WAJIB
--    menghapus file yatim itu: file di UPLOAD_DIR yang id-nya TIDAK
--    ADA lagi di tabel uploads (sebelum migrasi, catat dulu daftar
--    id tamu: SELECT id FROM uploads WHERE user_id IS NULL).
--    `upstream_thread_id` / `upstream_cookie_id` percakapan tamu ikut
--    hilang bersama baris conversations-nya; kolomnya tetap ada untuk
--    percakapan user login (mode native D14 tidak berubah).
-- 2. Tabel baru `cookie_guest_seen` — SATU-SATUNYA catatan tamu yang
--    boleh tersimpan, khusus untuk seksi "Pengguna yang pernah
--    terhubung" di dashboard admin. Isinya HANYA: cookie mana, hash
--    SHA-256 device tamu (tanpa IP mentah, tanpa email, tanpa isi
--    pesan/file/thread), pertama/terakhir terlihat, jumlah chat.
--    Hash dibuat backend (services/guest.rs::hash_device) sebelum
--    simpan — device id mentah tidak pernah masuk DB.
-- 3. Tabel baru `guest_ephemeral_sessions` — kunci jatah tamu
--    ephemeral: satu sesi ephemeral (id acak dari frontend, satu
--    sesi = satu chat) hanya memakan 1 jatah (5/30 mnt) SEKALI per
--    jendela, walau chat itu berlanjut puluhan turn. Tanpa tabel ini
--    server tidak bisa membedakan "turn lanjutan" dari "chat baru".
--    Isinya HANYA metadata jatah (ip_hash, device_id, session_id,
--    window_start) — tanpa isi. Baris lama (>1 hari) dibersihkan
--    dengan job terjadwal yang sama seperti guest_limits.
--
-- Idempotent: aman dijalankan ulang (IF NOT EXISTS / DELETE yang
-- idempotent). Jumlah tabel 19 -> 21.

-- ---------------------------------------------------------------------------
-- 1. Purge data tamu lama (urutan penting: kaitan dulu, baru induk).
-- ---------------------------------------------------------------------------
DELETE FROM message_attachments
 WHERE message_id IN (
   SELECT m.id FROM messages m
   JOIN conversations c ON c.id = m.conversation_id
   WHERE c.user_id IS NULL
 );
DELETE FROM messages
 WHERE conversation_id IN (
   SELECT id FROM conversations WHERE user_id IS NULL
 );
DELETE FROM uploads WHERE user_id IS NULL;
DELETE FROM conversations WHERE user_id IS NULL;

-- ---------------------------------------------------------------------------
-- 2. cookie_guest_seen — jejak anonim pemakai cookie (admin saja).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS cookie_guest_seen (
  cookie_id         UUID NOT NULL REFERENCES upstream_cookies (id) ON DELETE CASCADE,
  guest_device_hash CHAR(64) NOT NULL,
  first_seen        TIMESTAMPTZ NOT NULL DEFAULT now(),
  last_seen         TIMESTAMPTZ NOT NULL DEFAULT now(),
  chat_count        INT NOT NULL DEFAULT 1 CHECK (chat_count >= 1),
  PRIMARY KEY (cookie_id, guest_device_hash)
);
CREATE INDEX IF NOT EXISTS idx_cookie_guest_seen_cookie
  ON cookie_guest_seen (cookie_id, last_seen DESC);

-- ---------------------------------------------------------------------------
-- 3. guest_ephemeral_sessions — sesi ephemeral yang sudah memakan jatah.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS guest_ephemeral_sessions (
  session_id   TEXT NOT NULL,
  ip_hash      CHAR(64) NOT NULL,
  device_id    TEXT NOT NULL,
  window_start TIMESTAMPTZ NOT NULL,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (session_id, window_start)
);
CREATE INDEX IF NOT EXISTS idx_guest_ephemeral_sessions_window
  ON guest_ephemeral_sessions (window_start);
-- Bersihkan sesi lama > 1 hari via job terjadwal (sama seperti guest_limits).
--   DELETE FROM guest_ephemeral_sessions WHERE window_start < now() - interval '1 day';
