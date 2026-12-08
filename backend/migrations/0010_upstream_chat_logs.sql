-- Migrasi 0010 — log upstream chat native, 8 Des 2026.
--
-- Satu baris per percobaan chat native yang selesai (Done / Timeout /
-- SessionDead / PageNotReady / Onboarding / Quota / error): prompt yang
-- BENAR-BENAR dikirim (prompt_new atau prompt_continue) + respons yang
-- dikembalikan (full_text), untuk diagnosis admin (permintaan Rams
-- 19:56 WIB: "tambahkan log di admin-web buat liat log prompt yang di
-- input client dan response yang di berikan ai nya").
--
-- Tamu ephemeral TETAP dicatat (tanpa conversation_id) — ini log
-- operasional admin, bukan penyimpanan konten tamu (tamu tidak punya
-- conversation di DB, tapi attempt-nya tetap perlu terlihat supaya
-- jawaban ngaco dari halaman onboarding ketahuan dari admin).
--
-- TIDAK PERNAH menyimpan nilai cookie mentah — hanya cookie_id (UUID)
-- yang merujuk upstream_cookies; label cookie dibaca lewat JOIN saat
-- list/detail.
--
-- Idempotent: aman dijalankan ulang (IF NOT EXISTS).
-- JANGAN referensikan tabel ini dari schema.sql (schema.sql jalan
-- SEBELUM migrasi — pelajaran 17:29).

CREATE TABLE IF NOT EXISTS upstream_chat_logs (
    id              UUID PRIMARY KEY DEFAULT gen_random_uuid(),
    conversation_id UUID REFERENCES conversations(id) ON DELETE SET NULL,
    user_id         UUID REFERENCES users(id) ON DELETE SET NULL,
    cookie_id       UUID REFERENCES upstream_cookies(id) ON DELETE SET NULL,
    thread_id       TEXT,
    prompt_text     TEXT NOT NULL DEFAULT '',
    response_text   TEXT NOT NULL DEFAULT '',
    outcome         TEXT NOT NULL DEFAULT 'done',
    first_token_ms  BIGINT,
    duration_ms     BIGINT,
    created_at      TIMESTAMPTZ NOT NULL DEFAULT now()
);

CREATE INDEX IF NOT EXISTS idx_upstream_chat_logs_created
    ON upstream_chat_logs (created_at DESC);
CREATE INDEX IF NOT EXISTS idx_upstream_chat_logs_conversation
    ON upstream_chat_logs (conversation_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_upstream_chat_logs_cookie
    ON upstream_chat_logs (cookie_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_upstream_chat_logs_user
    ON upstream_chat_logs (user_id, created_at DESC);
CREATE INDEX IF NOT EXISTS idx_upstream_chat_logs_outcome
    ON upstream_chat_logs (outcome, created_at DESC);
