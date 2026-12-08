-- Migrasi 0007 — paket langganan + metode pembayaran + polling Tokopay, 8 Des 2026.
--
-- 1. Tabel `plans` tambah kolom tampilan halaman premium:
--    description, features (TEXT[]), is_highlighted, sort_order.
--    Seed VIP diisi dari halaman premium (Bahasa Indonesia); free
--    sort_order 0 (sudah default). UPDATE vip dijaga `description IS
--    NULL` supaya migrasi yang dijalankan ulang TIDAK menimpa edit
--    admin yang sudah ada.
-- 2. Tabel baru `payment_methods` — channel yang boleh dipakai
--    `POST /api/payments/create` kini DATA (bukan konstanta Rust).
--    Seed 10 channel yang sudah ada di kontrak. Kategori 'pulsa'
--    HANYA di CHECK — TIDAK ada channel pulsa yang di-seed (kode
--    Tokopay pulsa belum terverifikasi; admin tambah sendiri bila
--    kodenya diketahui).
-- 3. TIDAK ada index payments baru: idx_payments_status_created
--    (0001) sudah cukup untuk poller (status='pending' ORDER BY
--    created_at).
-- 4. Webhook Tokopay DIHAPUS (lihat routes/payments.rs): aktivasi
--    VIP kini hanya lewat poller 1 menit (services/payment_poller.rs)
--    + tombol "Cek Pembayaran". Tabel `webhook_events` DIBIARKAN di
--    DB (tidak dipakai lagi) — jangan hapus, isinya jejak audit lama.
--
-- Idempotent: aman dijalankan ulang (IF NOT EXISTS / ON CONFLICT
-- DO NOTHING / UPDATE berjaga).

-- ---------------------------------------------------------------------------
-- 1. Kolom baru plans + seed VIP
-- ---------------------------------------------------------------------------
ALTER TABLE plans ADD COLUMN IF NOT EXISTS description TEXT;
ALTER TABLE plans ADD COLUMN IF NOT EXISTS features TEXT[] NOT NULL DEFAULT '{}';
ALTER TABLE plans ADD COLUMN IF NOT EXISTS is_highlighted BOOLEAN NOT NULL DEFAULT FALSE;
ALTER TABLE plans ADD COLUMN IF NOT EXISTS sort_order INT NOT NULL DEFAULT 0;

UPDATE plans
   SET description = 'Langganan VIP: 500 juta token per minggu, tanpa batas panjang chat, berlaku 30 hari.',
       features = ARRAY[
         '500 juta token per minggu',
         'Tanpa batas 4.000 karakter per pesan',
         'Tanpa batas 50 pesan per conversation'
       ],
       is_highlighted = TRUE,
       sort_order = 1
 WHERE slug = 'vip' AND description IS NULL;

UPDATE plans SET sort_order = 0 WHERE slug = 'free' AND sort_order <> 0;

-- ---------------------------------------------------------------------------
-- 2. payment_methods — metode pembayaran yang diizinkan (data, bukan hardcode)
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

-- Seed 10 channel yang sudah ada di kontrak (label = kode channel).
-- Urutan tampil: QRIS, e-wallet, virtual account, retail.
-- PULSA TIDAK di-seed: kode Tokopay pulsa belum terverifikasi.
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
