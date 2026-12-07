-- ============================================================================
-- 0002_native_upstream.sql — cookie sesi muse.ai + assignment tetap
-- (Modul 10, desain docs/06-native-upstream.md)
--
-- SATU BARIS upstream_cookies = SATU HEADER COOKIE UTUH (satu akun
-- muse.ai), terenkripsi AES-256-GCM. TIDAK ADA nilai cookie plainteks
-- di tabel mana pun — sama prinsipnya dengan api_keys/email_otps yang
-- hanya menyimpan hash/prefix.
-- Alokasi TETAP (keputusan Rams): admin = semua cookie; VIP = 5 cookie
-- yang sama selamanya; free = 1 cookie yang sama selamanya. Fallback
-- BERURUTAN di dalam set (slot 1->2->3->4->5) bila token habis/sesi
-- mati; set tidak pernah berubah karena fallback.
-- Tamu: pin per-conversation ke cookie yang belum dipakai VIP/free;
-- bila pool unassigned kosong, pakai cookie khusus tamu (is_guest).
-- ============================================================================

-- ---------------------------------------------------------------------------
-- Enum status cookie
-- ---------------------------------------------------------------------------
DO $$ BEGIN
  CREATE TYPE cookie_status AS ENUM (
    'active',       -- sehat, bisa dipakai
    'dead',         -- /api/session 401 / login gagal: sesi mati
    'rate_limited', -- upstream menolak karena kuota/rate limit
    'blocked',      -- 403 / akses ditolak (region/egress)
    'disabled'      -- dinonaktifkan manual oleh admin
  );
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- ---------------------------------------------------------------------------
-- upstream_cookies — SATU BARIS = SATU HEADER COOKIE UTUH (satu akun muse.ai)
-- cookie_header_encrypted: string header `Cookie:` utuh APA ADANYA,
--   terenkripsi AES-256-GCM (lihat services/cookie_crypto.rs).
-- cookie_names: NAMA-NAMA cookie hasil parse header (untuk tampilan
--   dashboard saja, mis. ['hatch_sess','hatch_vml','hatch_gw', ...]).
--   Nilai TIDAK PERNAH disimpan di sini.
-- is_guest: TRUE = cookie khusus public/tamu (jawaban Rams Q2).
--   Cookie tamu TIDAK PERNAH masuk assignment VIP/free; dipakai tamu
--   hanya bila pool unassigned kosong.
-- expires_at: estimasi kedaluwarsa (anchor import + 2 hari untuk hatch_vml
--   bila expiry asli tidak diketahui). Bukan kebenaran mutlak.
-- last_error: pesan error terakhir (tanpa nilai cookie).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS upstream_cookies (
  id                      UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  label                   TEXT NOT NULL,
  is_guest                BOOLEAN NOT NULL DEFAULT FALSE,
  cookie_header_encrypted BYTEA NOT NULL,
  cookie_header_nonce     BYTEA NOT NULL,
  cookie_names            TEXT[] NOT NULL DEFAULT '{}',
  status                  cookie_status NOT NULL DEFAULT 'active',
  expires_at              TIMESTAMPTZ,
  last_checked_at         TIMESTAMPTZ,
  last_used_at            TIMESTAMPTZ,
  use_count               BIGINT NOT NULL DEFAULT 0,
  rotation_noted_at       TIMESTAMPTZ,
  last_error              TEXT,
  created_by              UUID REFERENCES users (id) ON DELETE SET NULL,
  created_at              TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at              TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_upstream_cookies_status
  ON upstream_cookies (status);
CREATE INDEX IF NOT EXISTS idx_upstream_cookies_expires_at
  ON upstream_cookies (expires_at);
DROP TRIGGER IF EXISTS trg_upstream_cookies_updated_at ON upstream_cookies;
CREATE TRIGGER trg_upstream_cookies_updated_at
  BEFORE UPDATE ON upstream_cookies FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- user_cookie_assignments — SET TETAP cookie per user (keputusan Rams).
-- free: 1 baris. VIP: 5 baris. Admin: TIDAK PUNYA baris (pakai semua cookie).
-- Ditulis SEKALI saat user pertama kali chat (pilih cookie sehat yang
-- paling sedikit pemakainya SAAT ITU SAJA), lalu TIDAK BERUBAH kecuali
-- admin mengubah manual. Slot 1..5 adalah URUTAN FALLBACK (1->2->3->4->5)
-- — bukan sekadar penomoran. Fallback TIDAK PERNAH mengganti anggota set;
-- ia hanya memindahkan PIN conversation ke slot berikut.
-- assigned_by: NULL = sistem (first chat); UUID = admin yang mengubah.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS user_cookie_assignments (
  user_id    UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  cookie_id  UUID NOT NULL REFERENCES upstream_cookies (id) ON DELETE RESTRICT,
  slot       INT NOT NULL,
  assigned_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  assigned_by UUID REFERENCES users (id) ON DELETE SET NULL,
  PRIMARY KEY (user_id, cookie_id),
  CONSTRAINT user_cookie_slot_unique UNIQUE (user_id, slot),
  CONSTRAINT user_cookie_slot_range CHECK (slot >= 1 AND slot <= 5)
);
CREATE INDEX IF NOT EXISTS idx_user_cookie_assignments_cookie
  ON user_cookie_assignments (cookie_id);
-- NOTE: ON DELETE RESTRICT pada cookie_id disengaja — cookie tidak bisa
-- dihapus selama masih ada assignment. Admin harus re-assign dulu.

-- ---------------------------------------------------------------------------
-- conversations.upstream_cookie_id — PIN per-conversation (keputusan D4).
-- Diisi saat conversation dibuat: free = satu-satunya cookie user;
-- VIP = satu dari 5 cookie user (least-loaded di antara kelimanya saat itu);
-- admin = satu dari seluruh pool yang sehat; tamu = satu dari pool
-- UNASSIGNED yang sehat, atau cookie khusus tamu bila pool unassigned
-- kosong.
-- NULL hanya untuk conversation yang dibuat sebelum migrasi ini / bila
-- tidak ada cookie sehat sama sekali (chat akan gagal dengan pesan jelas).
-- ON DELETE SET NULL: bila cookie dihapus paksa (setelah assignment
-- dilepas), conversation lama tetap kebaca, tapi chat baru di conversation
-- itu tidak bisa jalan sampai admin me-reassign user-nya.
-- ---------------------------------------------------------------------------
ALTER TABLE conversations
  ADD COLUMN IF NOT EXISTS upstream_cookie_id UUID
  REFERENCES upstream_cookies (id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_conversations_upstream_cookie
  ON conversations (upstream_cookie_id);
