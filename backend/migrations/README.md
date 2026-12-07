# Migrasi

- `0001_init.sql` = isi `backend/schema.sql` (canonical). Sudah dites
  di PostgreSQL 16 bersih: jalan 2x (exit 0, idempotent), 15 tabel.
- JANGAN edit file migrasi yang sudah di-deploy ke produksi.
  Perubahan schema berikutnya = file baru `0002_<nama>.sql`,
  lalu `sqlx migrate run`.
- Untuk review schema, baca `backend/schema.sql` (komentarnya lengkap).
