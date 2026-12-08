# Deploy AiSenpai

## 0. Satu perintah (backend VPS)

Jalankan ini di VPS, sekali jalan langsung jadi:

```bash
sudo git clone --depth 50 https://github.com/devcoderama/AiSenpai.git /opt/aisenpai/src 2>/dev/null; if [ -f /opt/aisenpai/src/deploy/install-vps.sh ]; then sudo bash /opt/aisenpai/src/deploy/install-vps.sh; else echo "GAGAL clone repo AiSenpai — cek akses GitHub di VPS ini (mis. gh auth login), lalu jalankan ulang perintah ini."; fi
```

Repo AiSenpai Private, jadi script diambil lewat `git clone` (bukan
`curl`). VPS harus sudah punya akses GitHub — sama seperti waktu
deploy SubSenpai. Clone yang gagal karena folder sudah ada itu normal:
script yang lanjut memperbarui repo + memasang semuanya. Setelah itu
masih ada 4 langkah manual di §1 (isi kredensial, restart, promosi
admin, DNS) — itu tidak bisa diotomatiskan karena butuh secret Rams.

**Port API dipilih otomatis:** installer mengecek dulu port 3000 —
bila sudah dipakai proyek lain, ia memakai port kosong pertama dari
`3001, 3002, 3003, 3004, 3005, 3010, 3020, 3030, 3100`, lalu menulis
port itu ke env + vhost nginx. Bila sudah pernah terpasang, port lama
dipertahankan (tidak pindah sendiri tiap update). Paksa port tertentu:

```bash
sudo API_PORT=3005 bash /opt/aisenpai/src/deploy/install-vps.sh
```

## 1. Backend (VPS, Rust + PostgreSQL + nginx)

Satu script idempoten (pola `deploy/install-vps.sh` SubSenpai).
Perintahnya sama dengan §0 di atas; cara lama (bila repo sudah
ter-clone di VPS):

```bash
sudo bash /opt/aisenpai/src/deploy/install-vps.sh
```

Yang dilakukan script (aman diulang untuk update ke versi terbaru):

1. Pasang PostgreSQL (bila belum ada) + buat role/database `aisenpai`.
2. Pasang Google Chrome (.deb resmi) bila belum ada — dipakai client
   native Modul 10 Fase 2 (Chromium headless via CDP). Bila install
   Chrome gagal, installer tetap lanjut (peringatan saja); mode
   `muse2api` tetap jalan, mode `native` belum bisa dipakai.
3. Buat env `/etc/aisenpai/backend.env` (mode 600) — `DBPASS`,
   `JWT_SECRET`, `OTP_PEPPER`, `COOKIE_ENC_KEY` dibuat acak di VPS;
   sisanya placeholder. Instalasi lama yang di-update otomatis
   mendapat `COOKIE_ENC_KEY` + `UPSTREAM_MODE=muse2api` +
   `NATIVE_CONCURRENCY=4` bila belum ada (Modul 10).
   `COOKIE_ENC_KEY` = kunci enkripsi header cookie upstream
   (AES-256-GCM, base64 32 byte); tanpa kunci ini endpoint admin
   cookie menolak dengan pesan jelas, tapi server tetap jalan
   (chat lewat muse2api tidak butuh kunci ini).
3. Pasang Rust (rustup, profil minimal) bila belum ada, plus
   dependensi build `pkg-config`, `libssl-dev`, `build-essential`
   (wajib — tanpa ini build gagal di `openssl-sys`).
4. Clone/update repo ke `/opt/aisenpai/src`, `cargo build --release`,
   salin binary ke `/opt/aisenpai/aisenpai-server`.
5. Terapkan `backend/schema.sql` (idempoten) + jalankan
   `backend/migrations/*.sql` berurutan nama file (idempoten —
   `IF NOT EXISTS` / `ON CONFLICT DO NOTHING`). Langkah migrasi ini
   penting: `schema.sql` hanya membuat tabel yang belum ada, jadi
   perubahan pada tabel yang sudah ada (mis. kolom baru migrasi 0003
   `upstream_cookies.expiry_warned_at` + `last_rotation_names`) hanya
   masuk lewat migrasi — sebelum langkah ini ada (8 Des 2026), kolom
   0003 tidak sampai ke DB produksi dan harus dijalankan manual.
   Log installer sengaja dipersingkat: psql dijalankan dengan
   `client_min_messages=WARNING` sehingga baris NOTICE "already exists,
   skipping" tidak membanjiri log (8 Des 2026, permintaan Rams); error
   tetap tampil dan menggagalkan jalan via `ON_ERROR_STOP=1`.
6. Pasang + jalankan unit systemd `aisenpai-api`.
7. Backup harian `pg_dump` ke `/opt/aisenpai/backups` (simpan 7 hari).
8. Vhost nginx `aisenpai2api.app-premium.my.id` + sertifikat Let's Encrypt
   (webroot; **tanpa** redirect paksa HTTP→HTTPS di origin — lihat
   `install-vps.sh` soal Cloudflare Flexible).
8b. Vhost nginx `router.app-premium.my.id` + sertifikat Let's Encrypt —
   host KHUSUS API key OpenAI-compatible (`/v1/*`) untuk agent/router
   (9Router, OpenCode, Hermes); backend yang sama. PEMISAHAN (8 Des 2026):
   vhost router HANYA melayani `/v1` + `/healthz`; vhost API utama
   (marker v2) menolak `/v1` dengan 403 `api_key_host_moved`.
9. Cek `/healthz` dan laporkan status.

Lampiran chat (foto/video/file) disimpan di disk VPS
`/opt/aisenpai/uploads` (env `UPLOAD_DIR` bila diubah; installer membuat
direktori itu dengan pemilik `aisenpai`). Batas: gambar ≤10 MB, video
≤100 MB, file lain ≤25 MB, maks 5 lampiran/pesan. Video besar tergantung
ruang disk VPS — pantau `df -h /opt/aisenpai`.

### Sesudah installer jalan

```bash
# 1. Isi kredensial di server (JANGAN pernah paste di chat):
sudo nano /etc/aisenpai/backend.env
#    MUSE2API_KEY, GOOGLE_CLIENT_ID/SECRET, GITHUB_CLIENT_ID/SECRET,
#    TOKOPAY_MERCHANT_ID/SECRET, SMTP_USER + SMTP_PASS (App Password Gmail)

# 2. Restart:
sudo systemctl restart aisenpai-api

# 3. Promosikan admin pertama (ganti email):
sudo -u postgres psql -d aisenpai -c "UPDATE users SET role='admin' WHERE email='kamu@contoh.id';"

# 4. Uji dari luar:
curl https://aisenpai2api.app-premium.my.id/healthz
# {"status":"ok"}
```

### Update ke versi terbaru

Jalankan ulang installer yang sama — ia `fetch + reset --hard` ke
`origin/main`, rebuild, restart. Database + env dipertahankan.

### DNS

- `aisenpai2api.app-premium.my.id` → A record ke IP VPS (sebelum
  sertifikat HTTPS bisa terbit).
- `router.app-premium.my.id` → A record ke IP VPS (host khusus API key
  `/v1/*`; sertifikat diterbitkan installer §9b — bila DNS belum aktif,
  certbot gagal dan installer minta jalankan ulang setelah DNS aktif).
- `app-premium.my.id` → Vercel (web client, §2).

### Catatan keamanan

- Binary mendengarkan `0.0.0.0:3000` — blokir port 3000 dari luar di
  firewall VPS (hanya nginx `:80`/`:443` yang terbuka). Perbaikan
  permanen (opsi `BIND_ADDR`) masih TODO di backend.
- OAuth: daftarkan redirect URI di Google Cloud + GitHub OAuth app:
  `https://aisenpai2api.app-premium.my.id/api/auth/google/callback`
  dan `.../github/callback`.
- Tokopay: atur URL callback di dashboard Tokopay ke
  `https://aisenpai2api.app-premium.my.id/api/payments/webhook/tokopay`.
- Gmail OTP: pakai App Password 16 karakter (bukan password biasa).

## 2. Web client + dashboard admin (Vercel)

Keputusan Rams 8 Des 04:12 WIB: deploy ke **Vercel**, bukan Netlify
(usage Hobby masih longgar: bandwidth 1,26 GB/100 GB). Keduanya
SvelteKit + `@sveltejs/adapter-vercel` (runtime `nodejs22.x` —
adapter menolak build di Node 24 bila runtime tidak disebut
eksplisit). Dua project di tim `smilans' projects`, dari repo yang
sama:

| Project | Root Directory | Framework | Env var |
|---|---|---|---|
| `aisenpai-web` | `web` | SvelteKit | `PUBLIC_API_BASE_URL=https://aisenpai2api.app-premium.my.id` |
| `aisenpai-admin` | `admin-web` | SvelteKit | `PUBLIC_API_BASE_URL=https://aisenpai2api.app-premium.my.id` |

URL sementara (Vercel Authentication aktif di `*.vercel.app` —
butuh login Vercel; custom domain dikecualikan):

- Web client: `https://aisenpai.vercel.app`
- Dashboard admin: `https://aisenpai-teal.vercel.app`

Custom domain (sudah ditambahkan ke project, tinggal arahkan DNS):

| Domain | Project | CNAME target (di Cloudflare) |
|---|---|---|
| `app-premium.my.id` | `aisenpai-web` | `cname.vercel-dns.com` |

Di Cloudflare, pasang CNAME di atas sebagai **DNS-only (awan abu-abu)**
dulu sampai Vercel menerbitkan sertifikat; setelah itu boleh
diaktifkan lagi proxynya bila mau. Deploy otomatis tiap push ke
`main` (GitHub integration).

## 3. Android

Modul Android dihentikan sementara (lihat `docs/05-code-structure.md`).
APK dirilis dari GitHub Releases — bukan Play Store (keputusan Rams
untuk SubSenpai; berlaku juga di sini sampai diputuskan lain).
