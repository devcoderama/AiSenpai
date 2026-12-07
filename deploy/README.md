# Deploy AiSenpai

## 1. Backend (VPS, Rust + PostgreSQL + nginx)

Satu script idempoten (pola `deploy/install-vps.sh` SubSenpai):

```bash
# Di VPS, sebagai root/sudo. Repo AiSenpai Private — VPS harus sudah
# punya akses GitHub (mis. `gh auth login`).
sudo bash deploy/install-vps.sh
```

Yang dilakukan script (aman diulang untuk update ke versi terbaru):

1. Pasang PostgreSQL (bila belum ada) + buat role/database `aisenpai`.
2. Buat env `/etc/aisenpai/backend.env` (mode 600) — `DBPASS`,
   `JWT_SECRET`, `OTP_PEPPER` dibuat acak di VPS; sisanya placeholder.
3. Pasang Rust (rustup, profil minimal) bila belum ada.
4. Clone/update repo ke `/opt/aisenpai/src`, `cargo build --release`,
   salin binary ke `/opt/aisenpai/aisenpai-server`.
5. Terapkan `backend/schema.sql` (idempoten).
6. Pasang + jalankan unit systemd `aisenpai-api`.
7. Backup harian `pg_dump` ke `/opt/aisenpai/backups` (simpan 7 hari).
8. Vhost nginx `aisenpai2api.app-premium.my.id` + sertifikat Let's Encrypt
   (webroot; **tanpa** redirect paksa HTTP→HTTPS di origin — lihat
   `install-vps.sh` soal Cloudflare Flexible).
9. Cek `/healthz` dan laporkan status.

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
- `chat.app-premium.my.id` → Netlify (web client, §2).
- `admin.app-premium.my.id` → Netlify (dashboard admin, §2).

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

## 2. Web client + dashboard admin (Netlify)

Keduanya SvelteKit + `adapter-netlify`, `netlify.toml` sudah ada di
`web/` dan `admin-web/`. Di dashboard Netlify, buat dua site dari repo
yang sama:

| Site | Base directory | Build command | Publish directory |
|---|---|---|---|
| Web client | `web` | `npm run build` | `build` |
| Dashboard admin | `admin-web` | `npm run build` | `build` |

Env var di masing-masing site (bila bukan default):

- `PUBLIC_API_BASE_URL=https://aisenpai2api.app-premium.my.id`

Lalu pasang custom domain: `chat.app-premium.my.id` (client) dan
`admin.app-premium.my.id` (admin). Badge "Powered by Netlify"
dimatikan (preferensi Rams).

## 3. Android

Modul Android dihentikan sementara (lihat `docs/05-code-structure.md`).
APK dirilis dari GitHub Releases — bukan Play Store (keputusan Rams
untuk SubSenpai; berlaku juga di sini sampai diputuskan lain).
