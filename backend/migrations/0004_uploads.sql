-- Migrasi 0004 — lampiran chat (foto/video/file), 8 Des 2026.
--
-- Dua tahap (lihat docs/03 §2): file diunggah dulu lewat
-- POST /api/uploads, lalu dikaitkan ke pesan user lewat
-- POST /api/chat {"attachments": ["<uuid-upload>", ...]}.
--
-- uploads: jejak pemilik tiap file (untuk otorisasi serve).
--   user_id ATAU guest_device_id wajib terisi (salah satu).
--   Isi file TIDAK disimpan di DB — hanya metadata; file hidup di
--   disk (UPLOAD_DIR), nama acak UUID.
-- message_attachments: kaitan lampiran ke pesan user.
--   Satu upload hanya boleh dikaitkan ke SATU pesan
--   (UNIQUE upload_id) — mencegah lampiran dipakai ulang di
--   pesan/conversation lain. Metadata didenormalisasi dari uploads
--   supaya GET conversation tidak perlu JOIN ke uploads.
-- Idempotent: aman dijalankan ulang (IF NOT EXISTS / UNIQUE sudah ada).

CREATE TABLE IF NOT EXISTS uploads (
  id               UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id          UUID REFERENCES users (id) ON DELETE CASCADE,
  guest_device_id  TEXT,
  filename         TEXT NOT NULL,
  mime             TEXT NOT NULL,
  size             BIGINT NOT NULL CHECK (size > 0),
  kind             TEXT NOT NULL CHECK (kind IN ('image', 'video', 'file')),
  created_at       TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT uploads_owner CHECK (user_id IS NOT NULL OR guest_device_id IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_uploads_user_created
  ON uploads (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_uploads_guest_created
  ON uploads (guest_device_id, created_at DESC);

CREATE TABLE IF NOT EXISTS message_attachments (
  id          UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  message_id  UUID NOT NULL REFERENCES messages (id) ON DELETE CASCADE,
  upload_id   UUID NOT NULL REFERENCES uploads (id) ON DELETE CASCADE,
  filename    TEXT NOT NULL,
  mime        TEXT NOT NULL,
  size        BIGINT NOT NULL CHECK (size > 0),
  kind        TEXT NOT NULL CHECK (kind IN ('image', 'video', 'file')),
  created_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT message_attachments_upload_unique UNIQUE (upload_id)
);
CREATE INDEX IF NOT EXISTS idx_message_attachments_message
  ON message_attachments (message_id, created_at ASC);
