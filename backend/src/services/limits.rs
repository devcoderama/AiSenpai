// TODO: role efektif (admin / vip aktif / free) + cek kuota mingguan.
// Kunci baris user_token_usage_weekly (SELECT ... FOR UPDATE) SEBELUM upstream dipanggil.
// Admin: limit NULL = tanpa limit. VIP: 500_000_000. Free: 50_000_000.
