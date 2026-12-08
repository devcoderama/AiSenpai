-- ============================================================================
-- AiSenpai — schema.sql
-- PostgreSQL 16. Canonical schema. JANGAN edit hasil migrasi manual di
-- produksi tanpa membuat file migrasi baru di backend/migrations/.
--
-- Cara pakai (dev, database kosong):
--   createdb aisenpai
--   psql "dbname=aisenpai" -v ON_ERROR_STOP=1 -f backend/schema.sql
--
-- Di produksi, file ini DIPECah menjadi migrasi bernomor di
-- backend/migrations/ (0001_init.sql = isi file ini s.d. audit_logs;
-- 0002_native_upstream.sql = bagian Modul 10 di akhir file ini;
-- 0003_cookie_rotation.sql = kolom rotasi/expiry di upstream_cookies;
-- 0007_plans_methods_polling.sql = kolom baru plans + payment_methods).
-- Jangan jalankan schema.sql dua kali ke database yang sama — semua
-- CREATE memakai IF NOT EXISTS / ON CONFLICT DO NOTHING agar aman
-- diulang, tapi migrasi tetap sumber kebenaran untuk perubahan
-- berikutnya.
--
-- Keputusan desain yang dibekukan di sini (lihat docs/04-decisions.md):
--   * Backend Rust (Axum + SQLx + PostgreSQL). Bukan Netlify Function:
--     butuh DB, sesi, pembayaran, dan rate-limit stateful.
--   * Role: admin / vip / free. Admin tanpa limit. VIP 500.000.000
--     token/minggu. Free 50.000.000 token/minggu. Limit disimpan di
--     tabel plans (data, bukan hardcode) — lihat plans.weekly_token_limit.
--   * Token upstream (muse2api) TIDAK PERNAH akurat: field `usage`
--     upstream selalu 0. Semua token di AiSenpai adalah ESTIMASI
--     (1 token per karakter CJK, 1 token per 4 karakter lain — sama
--     dengan estimasi MUSE2API_ESTIMATE_USAGE=1). Simpan estimasi di
--     messages.*_tokens_estimated dan agregasikan ke
--     user_token_usage_weekly. Jangan pernah klaim angka ini token
--     asli dari Meta/Muse.
--   * Pembayaran: Tokopay (https://docs.tokopay.id/). Signature MD5
--     `md5(merchant_id:secret:ref_id)` — pola yang sudah terbukti di
--     SubSenpai. Webhook TIDAK dipercaya mentah-mentah: verifikasi
--     signature, lalu cek ulang status ke Tokopay sebelum aktivasi.
--   * Login tanpa password: Google OAuth, GitHub OAuth, email + OTP
--     (kode 6 digit, 10 menit, max 5 percobaan). Tidak ada kolom
--     password di database ini — sengaja.
--   * Tamu (tanpa login): max 5 chat per 30 menit, dibatasi per
--     (ip_hash + device_id). IP mentah TIDAK disimpan — hanya
--     SHA-256 hex-nya. Sama untuk IP di sessions (ip_hash).
--   * API key client (OpenAI-compatible, untuk agent lain seperti
--     Hermes): format `sk-aisenpai-...`, yang disimpan hanya
--     SHA-256 + prefix tampil. Key lengkap hanya ditampilkan SEKALI
--     saat dibuat.
-- ============================================================================

CREATE EXTENSION IF NOT EXISTS pgcrypto;

-- ---------------------------------------------------------------------------
-- Helper: updated_at otomatis + awal minggu (Senin) untuk kuota mingguan
-- ---------------------------------------------------------------------------
CREATE OR REPLACE FUNCTION set_updated_at() RETURNS trigger AS $$
BEGIN
  NEW.updated_at = now();
  RETURN NEW;
END;
$$ LANGUAGE plpgsql;

-- Awal minggu (Senin, 00:00 UTC) dari sebuah timestamp. Kuota mingguan
-- dihitung per Senin–Minggu. Pakai UTC supaya konsisten di semua server.
CREATE OR REPLACE FUNCTION week_monday(t timestamptz) RETURNS date AS $$
  SELECT (date_trunc('week', t AT TIME ZONE 'UTC'))::date;
$$ LANGUAGE sql IMMUTABLE;

-- ---------------------------------------------------------------------------
-- Enum
-- ---------------------------------------------------------------------------
DO $$ BEGIN
  CREATE TYPE user_role AS ENUM ('admin', 'vip', 'free');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
  CREATE TYPE auth_provider AS ENUM ('google', 'github', 'email');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
  CREATE TYPE model_status AS ENUM ('available', 'coming_soon', 'disabled');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
  CREATE TYPE payment_status AS ENUM ('pending', 'paid', 'failed', 'expired', 'cancelled');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

DO $$ BEGIN
  CREATE TYPE subscription_status AS ENUM ('active', 'expired', 'cancelled');
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- ---------------------------------------------------------------------------
-- users — satu baris per manusia. Role adalah sumber kebenaran limit,
-- KECUALI vip yang didapat dari subscription aktif (lihat subscriptions).
-- Efektif: admin -> tanpa limit; ada subscription vip aktif -> vip;
-- selain itu -> free. Logika ini ada di Rust (services/limits.rs),
-- BUKAN di database, supaya mudah dites.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS users (
  id            UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  email         TEXT NOT NULL,
  name          TEXT,
  avatar_url    TEXT,
  role          user_role NOT NULL DEFAULT 'free',
  is_banned     BOOLEAN NOT NULL DEFAULT FALSE,
  banned_reason TEXT,
  last_login_at TIMESTAMPTZ,
  created_at    TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at    TIMESTAMPTZ NOT NULL DEFAULT now()
);
-- Email unik tanpa peduli huruf besar/kecil. Satu email = satu user,
-- walau login lewat Google / GitHub / email-OTP yang berbeda.
-- (UNIQUE INDEX, bukan CONSTRAINT — Postgres tidak mengizinkan
-- ekspresi lower() di dalam UNIQUE constraint tabel.)
CREATE UNIQUE INDEX IF NOT EXISTS idx_users_email_unique
  ON users (lower(email));
CREATE INDEX IF NOT EXISTS idx_users_role ON users (role);
CREATE INDEX IF NOT EXISTS idx_users_created_at ON users (created_at DESC);
DROP TRIGGER IF EXISTS trg_users_updated_at ON users;
CREATE TRIGGER trg_users_updated_at
  BEFORE UPDATE ON users FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- identities — cara login yang terhubung ke satu user.
-- google/github: provider_sub = sub/id dari provider.
-- email: provider_sub = email (lowercase).
-- Satu provider+sub hanya boleh milik satu user.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS identities (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id      UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  provider     auth_provider NOT NULL,
  provider_sub TEXT NOT NULL,
  email        TEXT,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT identities_provider_sub_unique UNIQUE (provider, provider_sub)
);
CREATE INDEX IF NOT EXISTS idx_identities_user_id ON identities (user_id);
CREATE INDEX IF NOT EXISTS idx_identities_email ON identities (lower(email));

-- ---------------------------------------------------------------------------
-- email_otps — kode OTP login email (passwordless).
-- HANYA hash yang disimpan (SHA-256 hex dari kode + pepper server).
-- Kode asli 6 digit, tidak pernah ditulis ke log / database mentah.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS email_otps (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  email      TEXT NOT NULL,
  code_hash  CHAR(64) NOT NULL,
  expires_at TIMESTAMPTZ NOT NULL,
  attempts   INT NOT NULL DEFAULT 0,
  used_at    TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT email_otps_attempts_max CHECK (attempts <= 5)
);
CREATE INDEX IF NOT EXISTS idx_email_otps_email_created
  ON email_otps (lower(email), created_at DESC);
-- Bersihkan OTP kedaluwarsa > 1 hari via job terjadwal (bukan trigger).
--   DELETE FROM email_otps WHERE expires_at < now() - interval '1 day';

-- ---------------------------------------------------------------------------
-- sessions — refresh token login (JWT access token TIDAK disimpan di DB).
-- Access token: JWT, 15 menit, dibawa di header Authorization.
-- Refresh token: 30 hari, yang disimpan hanya SHA-256 hash-nya.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS sessions (
  id                 UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id            UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  refresh_token_hash CHAR(64) NOT NULL UNIQUE,
  device_id          TEXT,
  ip_hash            CHAR(64),
  user_agent         TEXT,
  expires_at         TIMESTAMPTZ NOT NULL,
  revoked_at         TIMESTAMPTZ,
  created_at         TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_sessions_user_id ON sessions (user_id);
CREATE INDEX IF NOT EXISTS idx_sessions_expires_at ON sessions (expires_at);

-- ---------------------------------------------------------------------------
-- models — model chat yang ditawarkan.
-- Seed: hanya muse-spark yang available. Model lain statusnya
-- coming_soon dan TIDAK BOLEH dipilih client sampai diaktifkan.
-- upstream_model = nama model yang dikirim ke muse2api.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS models (
  slug            TEXT PRIMARY KEY,
  display_name    TEXT NOT NULL,
  provider        TEXT NOT NULL DEFAULT 'muse',
  upstream_model  TEXT NOT NULL,
  status          model_status NOT NULL DEFAULT 'coming_soon',
  context_window  INT,
  sort_order      INT NOT NULL DEFAULT 100,
  created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);
DROP TRIGGER IF EXISTS trg_models_updated_at ON models;
CREATE TRIGGER trg_models_updated_at
  BEFORE UPDATE ON models FOR EACH ROW EXECUTE FUNCTION set_updated_at();

INSERT INTO models (slug, display_name, provider, upstream_model, status, context_window, sort_order)
VALUES ('muse-spark', 'Muse Spark', 'muse', 'muse-chat', 'available', NULL, 10)
ON CONFLICT (slug) DO NOTHING;
-- Model lain: JANGAN seed nama palsu. Tambah baris baru dengan
-- status='coming_soon' saat modelnya benar-benar sudah dites ke upstream,
-- contoh:
--   INSERT INTO models (slug, display_name, upstream_model, status, sort_order)
--   VALUES ('muse-reasoning', 'Muse Reasoning', 'muse-reasoning', 'coming_soon', 20);

-- ---------------------------------------------------------------------------
-- plans — paket + limit token mingguan (data, bukan hardcode).
-- weekly_token_limit NULL = tanpa limit (dipakai admin secara logika;
-- tidak ada baris plan admin — admin dipegang users.role='admin').
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS plans (
  slug               TEXT PRIMARY KEY,
  display_name       TEXT NOT NULL,
  -- Kolom tampilan halaman premium (migrasi 0007, 8 Des 2026).
  description        TEXT,
  features           TEXT[] NOT NULL DEFAULT '{}',
  is_highlighted     BOOLEAN NOT NULL DEFAULT FALSE,
  sort_order         INT NOT NULL DEFAULT 0,
  weekly_token_limit BIGINT, -- NULL = unlimited
  price_idr          BIGINT NOT NULL DEFAULT 0, -- harga bayar (setelah diskon)
  original_price_idr BIGINT NOT NULL DEFAULT 0, -- harga coret sebelum diskon
  discount_percent   INT NOT NULL DEFAULT 0, -- 0-100
  duration_days      INT NOT NULL DEFAULT 30,
  -- Batas panjang chat (data, bukan hardcode). NULL = tanpa batas.
  max_message_chars  INT, -- karakter maks per pesan user
  max_messages_per_conversation INT, -- pesan maks per conversation
  is_active          BOOLEAN NOT NULL DEFAULT TRUE,
  created_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at         TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT plans_price_nonneg CHECK (price_idr >= 0),
  CONSTRAINT plans_original_price_nonneg CHECK (original_price_idr >= 0),
  CONSTRAINT plans_discount_range CHECK (discount_percent >= 0 AND discount_percent <= 100),
  CONSTRAINT plans_limit_nonneg CHECK (weekly_token_limit IS NULL OR weekly_token_limit > 0),
  CONSTRAINT plans_message_chars_nonneg CHECK (max_message_chars IS NULL OR max_message_chars > 0),
  CONSTRAINT plans_messages_per_conv_nonneg CHECK (max_messages_per_conversation IS NULL OR max_messages_per_conversation > 0)
);
DROP TRIGGER IF EXISTS trg_plans_updated_at ON plans;
CREATE TRIGGER trg_plans_updated_at
  BEFORE UPDATE ON plans FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- HARGA VIP (diputuskan Rams 8 Des 00:34 WIB): Rp50.000 diskon 50% -> bayar Rp25.000 / 30 hari.
-- Free: 4.000 karakter per pesan, max 50 pesan per conversation (angka "normal").
-- VIP: tanpa batas panjang chat di sisi kita (NULL) — batasnya hanya dari upstream muse2api.
-- PENTING: INSERT ini SENGAJA hanya pakai kolom pra-0007. Installer
-- menjalankan schema.sql DULU baru migrasi 0001-0007, jadi di DB yang
-- sudah ada kolom description/features/is_highlighted/sort_order BELUM
-- ada saat file ini jalan (installer mati di sini, 8 Des 17:29 WIB:
-- "column description of relation plans does not exist"). Kolom +
-- isi tampilan VIP diisi migrasi 0007 (UPDATE berjaga description IS
-- NULL, tidak menimpa edit admin). Di DB baru pun aman: CREATE TABLE
-- di atas sudah membawa kolom-kolom itu, migrasi 0007 tinggal no-op.
INSERT INTO plans (slug, display_name, weekly_token_limit, price_idr, original_price_idr, discount_percent, duration_days, max_message_chars, max_messages_per_conversation)
VALUES
  ('free', 'Free', 50000000, 0, 0, 0, 30, 4000, 50),
  ('vip',  'VIP', 500000000, 25000, 50000, 50, 30, NULL, NULL)
ON CONFLICT (slug) DO NOTHING;

-- ---------------------------------------------------------------------------
-- payment_methods — metode pembayaran yang diizinkan (migrasi 0007).
-- Channel `POST /api/payments/create` HARUS ada di sini dan is_active —
-- bukan konstanta Rust lagi. Kategori 'pulsa' hanya di CHECK; TIDAK ada
-- channel pulsa yang di-seed (kode Tokopay pulsa belum terverifikasi).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS payment_methods (
  code       TEXT PRIMARY KEY,
  label      TEXT NOT NULL,
  category   TEXT NOT NULL CHECK (category IN ('qris', 'ewallet', 'virtual_account', 'pulsa', 'retail')),
  is_active  BOOLEAN NOT NULL DEFAULT TRUE,
  sort_order INT NOT NULL DEFAULT 0,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
DROP TRIGGER IF EXISTS trg_payment_methods_updated_at ON payment_methods;
CREATE TRIGGER trg_payment_methods_updated_at
  BEFORE UPDATE ON payment_methods FOR EACH ROW EXECUTE FUNCTION set_updated_at();

INSERT INTO payment_methods (code, label, category, sort_order) VALUES
  ('QRIS',      'QRIS',      'qris',            1),
  ('DANA',      'DANA',      'ewallet',         2),
  ('GOPAY',     'GOPAY',     'ewallet',         3),
  ('SHOPEEPAY', 'SHOPEEPAY', 'ewallet',         4),
  ('BRIVA',     'BRIVA',     'virtual_account', 5),
  ('BCAVA',     'BCAVA',     'virtual_account', 6),
  ('BNIVA',     'BNIVA',     'virtual_account', 7),
  ('MANDIRIVA', 'MANDIRIVA', 'virtual_account', 8),
  ('ALFAMART',  'ALFAMART',  'retail',          9),
  ('INDOMARET', 'INDOMARET', 'retail',         10)
ON CONFLICT (code) DO NOTHING;

-- ---------------------------------------------------------------------------
-- payments — order Tokopay.
-- reference: unik, dibuat backend, format 'AIS-<tanggal>-<acak>'.
--            Dipakai sebagai ref_id Tokopay (id payment tanpa tanda hubung).
-- tokopay_trx_id: dari Tokopay, unik bila sudah ada (NULL saat pending).
-- raw_callback: payload webhook mentah (JSONB) untuk audit/rekonsiliasi —
--            TIDAK dipakai lagi sejak webhook dihapus (migrasi 0007);
--            kolom dibiarkan untuk jejak lama.
-- ATURAN: status hanya boleh jadi 'paid' lewat poller 1 menit
-- (services/payment_poller.rs) ATAU cek-ulang status ke Tokopay dari
-- server (tombol "Cek Pembayaran"). Jangan pernah aktifkan VIP dari
-- redirect browser / parameter URL.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS payments (
  id           UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id      UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  reference    TEXT NOT NULL UNIQUE,
  tokopay_trx_id TEXT UNIQUE,
  channel      TEXT NOT NULL, -- QRIS, BRIVA, BCAVA, BNIVA, MANDIRIVA, DANA, GOPAY, SHOPEEPAY, ALFAMART, INDOMARET
  amount_idr   BIGINT NOT NULL,
  plan_slug    TEXT NOT NULL REFERENCES plans (slug),
  duration_days INT NOT NULL DEFAULT 30,
  status       payment_status NOT NULL DEFAULT 'pending',
  checkout_url TEXT,
  qr_url       TEXT,
  va_number    TEXT,
  expires_at   TIMESTAMPTZ,
  paid_at      TIMESTAMPTZ,
  raw_callback JSONB,
  created_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at   TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT payments_amount_positive CHECK (amount_idr > 0),
  CONSTRAINT payments_duration_positive CHECK (duration_days > 0)
);
CREATE INDEX IF NOT EXISTS idx_payments_user_created
  ON payments (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_payments_status_created
  ON payments (status, created_at DESC);
DROP TRIGGER IF EXISTS trg_payments_updated_at ON payments;
CREATE TRIGGER trg_payments_updated_at
  BEFORE UPDATE ON payments FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- subscriptions — VIP aktif dari satu pembayaran.
-- Satu user bisa punya banyak riwayat; yang berlaku = baris status='active'
-- dengan ends_at > now(). Saat pembayaran lunas, backend membuat baris
-- ini + mengubah users.role menjadi 'vip' (dan sebaliknya saat habis).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS subscriptions (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  plan_slug  TEXT NOT NULL REFERENCES plans (slug),
  payment_id UUID REFERENCES payments (id) ON DELETE SET NULL,
  status     subscription_status NOT NULL DEFAULT 'active',
  starts_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
  ends_at    TIMESTAMPTZ NOT NULL,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT subscriptions_ends_after_starts CHECK (ends_at > starts_at)
);
CREATE INDEX IF NOT EXISTS idx_subscriptions_user_active
  ON subscriptions (user_id, ends_at DESC) WHERE status = 'active';
DROP TRIGGER IF EXISTS trg_subscriptions_updated_at ON subscriptions;
CREATE TRIGGER trg_subscriptions_updated_at
  BEFORE UPDATE ON subscriptions FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- conversations — satu thread chat.
-- user_id NULL = tamu. Untuk tamu, guest_device_id WAJIB ada.
-- model_slug menunjuk ke models.slug (validasi status di Rust, bukan FK
-- ke status — supaya riwayat lama tetap kebaca walau model dimatikan).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS conversations (
  id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id         UUID REFERENCES users (id) ON DELETE CASCADE,
  guest_device_id TEXT,
  guest_ip_hash   CHAR(64),
  title           TEXT,
  model_slug      TEXT NOT NULL REFERENCES models (slug),
  -- D14 (8 Des 2026): id thread muse.ai yang dikunci ke conversation
  -- ini (satu conversation web = satu thread upstream, dipakai ulang).
  -- NULL = belum ada pesan yang terkirim pasca-migrasi 0005.
  upstream_thread_id TEXT,
  created_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at      TIMESTAMPTZ NOT NULL DEFAULT now(),
  deleted_at      TIMESTAMPTZ,
  CONSTRAINT conversations_owner_present
    CHECK (user_id IS NOT NULL OR guest_device_id IS NOT NULL)
);
CREATE INDEX IF NOT EXISTS idx_conversations_user_updated
  ON conversations (user_id, updated_at DESC) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_conversations_guest_updated
  ON conversations (guest_device_id, updated_at DESC) WHERE deleted_at IS NULL;
DROP TRIGGER IF EXISTS trg_conversations_updated_at ON conversations;
CREATE TRIGGER trg_conversations_updated_at
  BEFORE UPDATE ON conversations FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- messages — satu pesan dalam conversation.
-- role: system / user / assistant (assistant = jawaban AI).
-- *_tokens_estimated: ESTIMASI (lihat header file). prompt = input yang
-- dikirim ke upstream, completion = jawaban. Keduanya 0 bila belum
-- dihitung / gagal — jangan pakai 0 sebagai "gratis".
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS messages (
  id                       UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  conversation_id          UUID NOT NULL REFERENCES conversations (id) ON DELETE CASCADE,
  role                     TEXT NOT NULL CHECK (role IN ('system', 'user', 'assistant')),
  content                  TEXT NOT NULL,
  model_slug               TEXT REFERENCES models (slug),
  prompt_tokens_estimated     BIGINT NOT NULL DEFAULT 0,
  completion_tokens_estimated BIGINT NOT NULL DEFAULT 0,
  created_at               TIMESTAMPTZ NOT NULL DEFAULT now(),
  CONSTRAINT messages_tokens_nonneg
    CHECK (prompt_tokens_estimated >= 0 AND completion_tokens_estimated >= 0)
);
CREATE INDEX IF NOT EXISTS idx_messages_conversation_created
  ON messages (conversation_id, created_at ASC);

-- ---------------------------------------------------------------------------
-- uploads — jejak pemilik tiap file yang diunggah (Modul lampiran, 8 Des 2026).
-- Isi file TIDAK disimpan di DB — hanya metadata; file hidup di disk
-- (UPLOAD_DIR), nama acak UUID. user_id ATAU guest_device_id wajib terisi.
-- ---------------------------------------------------------------------------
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

-- ---------------------------------------------------------------------------
-- message_attachments — kaitan lampiran ke pesan user.
-- Satu upload hanya boleh dikaitkan ke SATU pesan (UNIQUE upload_id).
-- Metadata didenormalisasi dari uploads supaya GET conversation tidak
-- perlu JOIN ke uploads.
-- ---------------------------------------------------------------------------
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

-- ---------------------------------------------------------------------------
-- user_token_usage_weekly — agregat kuota mingguan per user.
-- PK (user_id, week_start). week_start = Senin (UTC), lihat week_monday().
-- total_tokens = SUM(prompt+completion estimasi) minggu itu.
-- Update dilakukan aplikasi dalam transaksi yang sama dengan INSERT
-- messages (SELECT ... FOR UPDATE pada baris ini), BUKAN trigger —
-- supaya limit bisa dicek SEBELUM upstream dipanggil.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS user_token_usage_weekly (
  user_id     UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  week_start  DATE NOT NULL,
  total_tokens BIGINT NOT NULL DEFAULT 0,
  updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (user_id, week_start),
  CONSTRAINT usage_total_nonneg CHECK (total_tokens >= 0)
);

-- ---------------------------------------------------------------------------
-- api_keys — key client untuk akses OpenAI-compatible (/v1/*).
-- Format tampil: sk-aisenpai-<acak>. Yang disimpan: prefix (12 char
-- setelah 'sk-aisenpai-') + SHA-256 hash. Key lengkap HANYA tampil
-- sekali saat dibuat. Revoke = is_active=false (bukan DELETE).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS api_keys (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  user_id    UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  name       TEXT NOT NULL,
  key_prefix CHAR(12) NOT NULL,
  key_hash   CHAR(64) NOT NULL UNIQUE,
  is_active  BOOLEAN NOT NULL DEFAULT TRUE,
  last_used_at TIMESTAMPTZ,
  expires_at TIMESTAMPTZ,
  created_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  updated_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_api_keys_user_created
  ON api_keys (user_id, created_at DESC);
DROP TRIGGER IF EXISTS trg_api_keys_updated_at ON api_keys;
CREATE TRIGGER trg_api_keys_updated_at
  BEFORE UPDATE ON api_keys FOR EACH ROW EXECUTE FUNCTION set_updated_at();

-- ---------------------------------------------------------------------------
-- guest_limits — jatah tamu: max 5 chat per 30 menit per (ip_hash, device).
-- window_start = awal jendela 30 menit (TIMESTAMPTZ, dibulatkan ke bawah
-- per 30 menit oleh aplikasi). Satu baris per jendela. chat_count
-- di-increment di transaksi yang sama dengan pembuatan conversation tamu.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS guest_limits (
  ip_hash     CHAR(64) NOT NULL,
  device_id   TEXT NOT NULL,
  window_start TIMESTAMPTZ NOT NULL,
  chat_count  INT NOT NULL DEFAULT 0,
  updated_at  TIMESTAMPTZ NOT NULL DEFAULT now(),
  PRIMARY KEY (ip_hash, device_id, window_start),
  CONSTRAINT guest_chat_count_range CHECK (chat_count >= 0 AND chat_count <= 5)
);
-- Bersihkan jendela lama > 1 hari via job terjadwal.
--   DELETE FROM guest_limits WHERE window_start < now() - interval '1 day';

-- ---------------------------------------------------------------------------
-- webhook_events — idempotensi webhook Tokopay (LEGACY).
-- Webhook DIHAPUS 8 Des 2026 (migrasi 0007, polling 1 menit gantinya).
-- Tabel DIBIARKAN di DB — tidak dipakai lagi, jangan hapus (jejak audit
-- lama). Dulu: event_id = reference + status; INSERT ON CONFLICT
-- DO NOTHING; baris yang sudah ada = webhook duplikat.
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS webhook_events (
  event_id   TEXT PRIMARY KEY,
  payment_id UUID REFERENCES payments (id) ON DELETE SET NULL,
  payload    JSONB NOT NULL,
  received_at TIMESTAMPTZ NOT NULL DEFAULT now()
);

-- ---------------------------------------------------------------------------
-- audit_logs — jejak admin & aksi sensitif (opsional tapi disarankan).
-- Jangan simpan token/key/password di sini — hanya "siapa, apa, kapan".
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS audit_logs (
  id         UUID PRIMARY KEY DEFAULT gen_random_uuid(),
  actor_id   UUID REFERENCES users (id) ON DELETE SET NULL,
  action     TEXT NOT NULL,
  target_type TEXT,
  target_id  TEXT,
  detail     JSONB,
  ip_hash    CHAR(64),
  created_at TIMESTAMPTZ NOT NULL DEFAULT now()
);
CREATE INDEX IF NOT EXISTS idx_audit_logs_created
  ON audit_logs (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_audit_logs_actor
  ON audit_logs (actor_id, created_at DESC);

-- ============================================================================
-- Migrasi 0002 — Modul 10, Native Upstream (docs/06-native-upstream.md).
-- Isi ini SAMA dengan backend/migrations/0002_native_upstream.sql.
-- Cookie sesi muse.ai disimpan sebagai SATU HEADER UTUH terenkripsi
-- AES-256-GCM; TIDAK ADA nilai cookie plainteks di tabel mana pun.
-- ============================================================================

DO $$ BEGIN
  CREATE TYPE cookie_status AS ENUM (
    'active',
    'dead',
    'rate_limited',
    'blocked',
    'disabled'
  );
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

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
  last_rotation_names     TEXT[] NOT NULL DEFAULT '{}',
  expiry_warned_at        TIMESTAMPTZ,
  last_error              TEXT,
  -- Status token hasil probe RSC (migrasi 0008, 8 Des 2026): tampilan
  -- admin saja — TIDAK dipakai alokasi/fallback (lihat 0008).
  token_percent_used      INT,
  token_status            TEXT,
  token_checked_at        TIMESTAMPTZ,
  -- Label upstream dari probe (migrasi 0009, 8 Des 2026): mis.
  -- "0% used (1B tokens left)" / nama tier — tampil di daftar cookie.
  token_label             TEXT,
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
-- cookie_guest_seen — jejak ANONIM pemakai cookie (migrasi 0006, chat
-- tamu ephemeral). HANYA hash SHA-256 device tamu + pertama/terakhir
-- terlihat + jumlah chat — tanpa IP mentah, email, isi pesan/file/thread.
-- (DIPINDAH ke sini 8 Des 2026: blok ini tadinya SEBELUM upstream_cookies
-- dan schema.sql GAGAL di fresh install — "relation upstream_cookies
-- does not exist". Tabel ini REFERENCES upstream_cookies, jadi harus
-- dibuat sesudahnya.)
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
-- cookie_user_usage — jejak pemakaian cookie oleh user LOGIN (migrasi
-- 0008, 8 Des 2026). Satu baris per (cookie, user): jumlah chat +
-- terakhir dipakai. Ditulis client native sesudah Done; sumber kedua
-- `login_users` di GET /api/admin/cookies/:id/guest-users. Tamu tidak
-- masuk sini (jejak tamu = cookie_guest_seen, migrasi 0006).
-- ---------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS cookie_user_usage (
  cookie_id    UUID NOT NULL REFERENCES upstream_cookies (id) ON DELETE CASCADE,
  user_id      UUID NOT NULL REFERENCES users (id) ON DELETE CASCADE,
  last_used_at TIMESTAMPTZ NOT NULL DEFAULT now(),
  chat_count   BIGINT NOT NULL DEFAULT 1,
  PRIMARY KEY (cookie_id, user_id)
);
CREATE INDEX IF NOT EXISTS idx_cookie_user_usage_cookie
  ON cookie_user_usage (cookie_id, last_used_at DESC);

-- ---------------------------------------------------------------------------
-- guest_ephemeral_sessions — sesi ephemeral yang sudah memakan 1 jatah
-- tamu (migrasi 0006). Satu sesi = satu chat; turn lanjutan dalam sesi
-- yang sama tidak memakan jatah lagi. Hanya metadata jatah, tanpa isi.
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

ALTER TABLE conversations
  ADD COLUMN IF NOT EXISTS upstream_cookie_id UUID
  REFERENCES upstream_cookies (id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_conversations_upstream_cookie
  ON conversations (upstream_cookie_id);

-- ============================================================================
-- CATATAN AKHIR — yang TIDAK ada di schema ini (sengaja):
--   * Tidak ada kolom password. Login tanpa password (OAuth + OTP).
--   * Tidak ada kolom IP mentah. Hanya hash SHA-256.
--   * Tidak ada kolom API key mentah. Hanya hash + prefix.
--   * Tidak ada kolom kode OTP mentah. Hanya hash.
--   * Harga VIP: Rp50.000 diskon 50% -> Rp25.000 / 30 hari
--     (diputuskan Rams 8 Des 00:34 WIB). Tetap tes end-to-end dengan
--     nominal kecil sebelum pembayaran diaktifkan.
-- ============================================================================
