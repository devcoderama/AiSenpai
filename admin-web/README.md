# Admin AiSenpai — Dashboard Web Admin

Dashboard admin AiSenpai (SvelteKit + TypeScript + adapter-netlify, tema gelap,
UI Bahasa Indonesia). Hosting terpisah dari web client (`web/`) — sesuai
keputusan Rams 8 Des 2026: dua hosting, client + admin dipisah.

Dashboard ini HANYA memanggil API backend Rust — tidak pernah menyimpan
secret/key di client. Token JWT disimpan di `localStorage` (access 15 menit,
auto-refresh pakai refresh token 30 hari).

## Halaman

- `/masuk` — login email + kode OTP. Login Google/GitHub dialihkan ke web
  client (token dikirim ke sana), jadi untuk dashboard gunakan email+OTP.
  Setelah login, role dicek ke server: bukan admin → tidak bisa masuk.
- `/` — ringkasan: total user, subscription VIP aktif, payment lunas minggu
  ini + pemakaian per role. Section bisa ditampilkan/disembunyikan dengan
  toggle geser (ON = tampil, OFF = sembunyi, reversible).
- `/pengguna` — daftar user (cari email, paginasi). Klik baris → detail user
  + ubah role (admin/vip/free) — tombol dalam SATU baris rata tengah, dengan
  konfirmasi dulu. Perubahan role tercatat di audit log.
- `/pembayaran` — daftar payment (email, channel, nominal, status). Klik
  baris → detail (reference, trx Tokopay, paket, waktu bayar).
- `/audit` — audit log (siapa, aksi apa, kapan; filter aksi). Klik baris →
  detail lengkap (JSON).

## Gaya UI (preferensi Rams)

- Tombol aksi dalam SATU baris rata tengah yang bisa di-scroll ke samping —
  jangan pernah menumpuk vertikal.
- Tampil/sembunyi section pakai toggle geser ala Tokopay.
- Tabel pendek — konten panjang pindah ke halaman detail.

## Menjalankan

```bash
cd admin-web
cp .env.example .env   # isi PUBLIC_API_BASE_URL bila perlu
npm install
npm run dev            # http://localhost:5174
npm run build          # output Netlify di build/
npm run check          # svelte-check (typecheck)
```

Env:

| Variabel | Default | Keterangan |
|---|---|---|
| `PUBLIC_API_BASE_URL` | `https://aisenpai2api.app-premium.my.id` | URL backend Rust. Dev lokal: `http://127.0.0.1:3101` |

## Bootstrap admin pertama

Tidak ada endpoint register admin (sengaja). Setelah user pertama login
sekali (email+OTP), promosikan lewat psql di server/VPS:

```bash
psql -h 127.0.0.1 -p 55433 -U postgres -d aisenpai \
  -c "UPDATE users SET role='admin' WHERE email='admin@contoh.id';"
```

Setelah itu login ulang — dashboard terbuka. Admin tidak bisa mengubah
role dirinya sendiri (backend menolak, cegah lockout).

## Catatan

- VIP hanya aktif lewat webhook Tokopay terverifikasi / cek status
  server-side — tidak bisa diaktifkan dari dashboard.
- Ubah role manual ke VIP TIDAK membuat subscription (tanpa masa berlaku).
- OAuth asli (Google/GitHub) dan Tokopay asli belum dites — butuh
  kredensial asli di env server, jangan pernah paste secret di chat.
