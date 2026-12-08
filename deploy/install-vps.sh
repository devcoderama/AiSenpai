#!/usr/bin/env bash
# install-vps.sh — Pemasang AiSenpai di VPS Ubuntu yang SUDAH menjalankan
# proyek lain (SubSenpai dkk). Dirancang TIDAK bentrok (pola
# deploy/install-vps.sh SubSenpai yang sudah terbukti):
#   - PostgreSQL yang sudah ada dipakai bersama (role + database sendiri)
#   - API hanya di-reverse-proxy lewat nginx yang sudah ada (satu vhost
#     baru, tidak menyentuh situs lain); binary mendengarkan 0.0.0.0:3000
#     (lihat CATATAN di bawah soal firewall)
#   - User sistem, folder /opt/aisenpai, unit systemd sendiri
#   - Rahasia HANYA di /etc/aisenpai/backend.env (mode 600), dibuat di VPS
# Idempoten: aman dijalankan ulang untuk memperbarui ke versi terbaru.
#
# Pakai — SATU PERINTAH (di VPS, sebagai root/sudo; repo Private, jadi
# script diambil lewat git clone, bukan curl):
#   sudo git clone --depth 50 https://github.com/devcoderama/AiSenpai.git /opt/aisenpai/src 2>/dev/null; if [ -f /opt/aisenpai/src/deploy/install-vps.sh ]; then sudo bash /opt/aisenpai/src/deploy/install-vps.sh; else echo "GAGAL clone repo AiSenpai — cek akses GitHub di VPS ini (mis. gh auth login), lalu jalankan ulang perintah ini."; fi
# (clone gagal karena folder sudah ada itu normal — script yang lanjut
#  memperbarui repo + memasang semuanya.)
# Variasi domain lain:
#   sudo bash /opt/aisenpai/src/deploy/install-vps.sh
#   sudo DOMAIN_API=aisenpai2api.app-premium.my.id bash /opt/aisenpai/src/deploy/install-vps.sh
#
# Sesudah jalan: isi kredensial di /etc/aisenpai/backend.env
# (MUSE2API_KEY, OAuth Google/GitHub, Tokopay, SMTP Gmail) lalu
# `systemctl restart aisenpai-api`. JANGAN pernah paste secret di chat.
set -euo pipefail

REPO_URL="https://github.com/devcoderama/AiSenpai.git"
SRC_DIR="/opt/aisenpai/src"
APP_DIR="/opt/aisenpai"
ENV_DIR="/etc/aisenpai"
ENV_FILE="$ENV_DIR/backend.env"
# Port API: bisa dipaksa lewat env API_PORT. Bila tidak dipaksa,
# installer memakai PORT dari env lama (bila sudah pernah terpasang)
# atau memilih port kosong pertama dari daftar kandidat — supaya
# tidak bentrok dengan proyek lain di VPS ini.
DOMAIN_API="${DOMAIN_API:-aisenpai2api.app-premium.my.id}"
# Host KHUSUS API key (OpenAI-compatible /v1) untuk agent/router —
# 8 Des 2026: router.app-premium.my.id, backend yang sama dengan API
# utama (proxy ke 127.0.0.1:$API_PORT juga). PEMISAHAN (8 Des 2026,
# perintah Rams): host API utama (aisenpai2api...) TIDAK melayani /v1
# (nginx 403 + arah ke router); host router HANYA melayani /v1 +
# /healthz. Host lama BUKAN lagi jalan untuk API key.
DOMAIN_ROUTER="${DOMAIN_ROUTER:-router.app-premium.my.id}"
APP_BASE_URL="https://app-premium.my.id"

say() { echo "[aisenpai] $*"; }
[ "$(id -u)" = "0" ] || { echo "Jalankan sebagai root (sudo)."; exit 1; }

echo "================ SURVEI SINGKAT ================"
ss -tlnp 2>/dev/null | awk 'NR==1 || /:(80|443|3306|5432|18080|3000|3001|3002) /' || true
free -m | head -2
df -h / | tail -1
echo "================================================"

# --- 0. Pilih port API (cek bentrok dulu) -------------------------------
port_in_use() {
  # 1) ss bila ada; 2) fallback /dev/tcp bawaan bash.
  if command -v ss >/dev/null 2>&1; then
    ss -tln 2>/dev/null | grep -q ":$1[[:space:]]"
  else
    (echo > "/dev/tcp/127.0.0.1/$1") 2>/dev/null
  fi
}
if [ -n "${API_PORT:-}" ]; then
  if port_in_use "$API_PORT"; then
    say "PERINGATAN: port $API_PORT sudah dipakai proyek lain — API akan gagal start bila port itu tidak dibebaskan. Paksa port lain, mis. API_PORT=3001."
  fi
elif [ -f "$ENV_FILE" ]; then
  # Sudah pernah terpasang: pertahankan port lama. Service sedang jalan
  # di port itu — jangan pindah sendiri tiap update.
  API_PORT="$(grep -E '^PORT=' "$ENV_FILE" | cut -d= -f2 | tr -d '[:space:]')"
  say "Mempertahankan port lama dari env: $API_PORT"
else
  API_PORT=""
  for CAND in 3000 3001 3002 3003 3004 3005 3010 3020 3030 3100; do
    if ! port_in_use "$CAND"; then API_PORT="$CAND"; break; fi
  done
  [ -n "$API_PORT" ] || { echo "Tidak ada port kosong dari kandidat 3000-3100 — jalankan dengan API_PORT=<port> manual."; exit 1; }
  [ "$API_PORT" = "3000" ] || say "Port 3000 sudah dipakai — memakai port kosong $API_PORT."
fi
say "Port API: $API_PORT"

# --- 1. Paket dasar + PostgreSQL -------------------------------------
if ! command -v psql >/dev/null 2>&1; then
  say "Memasang PostgreSQL…"
  apt-get update -qq --allow-releaseinfo-change
  DEBIAN_FRONTEND=noninteractive apt-get install -y -qq postgresql git curl ca-certificates openssl pkg-config libssl-dev build-essential >/dev/null
else
  say "PostgreSQL sudah ada — dilewati."
  # pkg-config + libssl-dev + build-essential: WAJIB untuk build Rust
  # (openssl-sys gagal tanpa ini — kejadian 8 Des 03:55 WIB).
  apt-get install -y -qq git curl ca-certificates openssl pkg-config libssl-dev build-essential >/dev/null 2>&1 || true
fi
systemctl enable --now postgresql >/dev/null 2>&1 || service postgresql start

# --- 1b. Chromium untuk Modul 10 native upstream (Fase 2) -------------
# Client native mengendalikan Chromium headless lewat CDP — tanpa
# browser ini, UPSTREAM_MODE=native tidak bisa chat (mode muse2api
# tetap jalan). Ubuntu 24.04 TIDAK menyediakan chromium sebagai .deb
# (paketnya dialihkan ke snap — tidak cocok untuk server), jadi pasang
# Google Chrome resmi (.deb). Langkah ini TIDAK PERNAH menggagalkan
# installer: bila unduhan/install gagal, hanya peringatan yang tampil
# dan mode muse2api tetap bisa dipakai.
if command -v google-chrome chromium chromium-browser >/dev/null 2>&1; then
  say "Chrome/Chromium sudah ada — dilewati."
else
  say "Memasang Google Chrome (untuk client native Modul 10)…"
  if curl -fsSL https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb -o /tmp/google-chrome.deb 2>/dev/null; then
    DEBIAN_FRONTEND=noninteractive apt-get install -y -qq /tmp/google-chrome.deb >/dev/null 2>&1 \
      || { DEBIAN_FRONTEND=noninteractive apt-get install -f -y -qq >/dev/null 2>&1 || true; dpkg -i /tmp/google-chrome.deb >/dev/null 2>&1 || true; }
    rm -f /tmp/google-chrome.deb
  fi
  if command -v google-chrome >/dev/null 2>&1; then
    say "Chrome terpasang: $(google-chrome --version 2>/dev/null || echo '?')"
  else
    say "PERINGATAN: Google Chrome gagal dipasang — UPSTREAM_MODE=native belum bisa dipakai (tetap jalan dengan muse2api). Coba lagi nanti: curl -fsSL https://dl.google.com/linux/direct/google-chrome-stable_current_amd64.deb -o /tmp/gc.deb && apt-get install -y /tmp/gc.deb"
  fi
fi

# --- 2. User sistem ----------------------------------------------------
id aisenpai >/dev/null 2>&1 || useradd --system --home "$APP_DIR" --shell /usr/sbin/nologin aisenpai
# Lampiran chat (foto/video/file): direktori penyimpanan backend
# (env UPLOAD_DIR, bawaan /opt/aisenpai/uploads). Pemilik diatur di bawah
# oleh chown -R aisenpai:aisenpai "$APP_DIR".
mkdir -p "$APP_DIR" "$ENV_DIR" "$APP_DIR/backups" "$APP_DIR/uploads"

# --- 3. Database + env (rahasia dibuat DI VPS ini, hanya sekali) -------
FRESH_INSTALL=0
if [ ! -f "$ENV_FILE" ]; then
  FRESH_INSTALL=1
  DBPASS="$(openssl rand -hex 24)"
  JWTSECRET="$(openssl rand -hex 32)"
  OTPPEPPER="$(openssl rand -hex 32)"
  # Modul 10: kunci enkripsi header cookie (AES-256-GCM, 32 byte base64).
  COOKIEENCKEY="$(openssl rand -base64 32)"
  sudo -u postgres psql -v ON_ERROR_STOP=1 <<SQL
do \$\$ begin
  if not exists (select from pg_roles where rolname = 'aisenpai') then
    create role aisenpai login password '$DBPASS';
  else
    alter role aisenpai password '$DBPASS';
  end if;
end \$\$;
SQL
  sudo -u postgres psql -tAc "select 1 from pg_database where datname='aisenpai'" | grep -q 1 \
    || sudo -u postgres createdb --owner=aisenpai aisenpai
  cat > "$ENV_FILE" <<EOF
# AiSenpai backend env — HANYA di server ini (mode 600). JANGAN commit.
PORT=$API_PORT
DATABASE_URL=postgres://aisenpai:$DBPASS@127.0.0.1:5432/aisenpai?sslmode=disable
APP_BASE_URL=$APP_BASE_URL
ADMIN_BASE_URL=https://aisenpai-teal.vercel.app
COOKIE_DOMAIN=.app-premium.my.id
API_BASE_URL=https://$DOMAIN_API
MUSE2API_BASE_URL=https://muse2api.app-premium.my.id
MUSE2API_KEY=
UPSTREAM_MODE=muse2api
COOKIE_ENC_KEY=$COOKIEENCKEY
NATIVE_CONCURRENCY=4
JWT_SECRET=$JWTSECRET
OTP_PEPPER=$OTPPEPPER
GOOGLE_CLIENT_ID=
GOOGLE_CLIENT_SECRET=
GITHUB_CLIENT_ID=
GITHUB_CLIENT_SECRET=
TOKOPAY_MERCHANT_ID=
TOKOPAY_SECRET_KEY=
TOKOPAY_API_URL=https://api.tokopay.id
SMTP_HOST=smtp.gmail.com
SMTP_PORT=587
SMTP_USER=
SMTP_PASS=
EOF
  chmod 600 "$ENV_FILE"
  say "Database + env dibuat (rahasia hanya tersimpan di $ENV_FILE)."
else
  say "Env sudah ada — database & rahasia lama dipertahankan."
fi
# Modul 10: instalasi lama belum punya COOKIE_ENC_KEY / UPSTREAM_MODE —
# tambahkan sekali tanpa mengubah nilai lain. Bila barisnya ada tapi
# kosong, baris baru ditambahkan di akhir (saat di-source, nilai
# terakhir yang menang). Kunci ini dipakai endpoint admin cookie +
# health check; tanpa kunci, endpoint cookie menolak dengan pesan jelas.
if ! grep -qs '^COOKIE_ENC_KEY=..' "$ENV_FILE"; then
  echo "COOKIE_ENC_KEY=$(openssl rand -base64 32)" >> "$ENV_FILE"
  say "COOKIE_ENC_KEY ditambahkan ke $ENV_FILE (Modul 10)."
fi
# OAuth target=admin (Opsi B): instalasi lama belum punya ADMIN_BASE_URL —
# tambahkan sekali tanpa mengubah nilai lain.
if ! grep -qs '^ADMIN_BASE_URL=' "$ENV_FILE"; then
  echo "ADMIN_BASE_URL=https://aisenpai-teal.vercel.app" >> "$ENV_FILE"
  say "ADMIN_BASE_URL ditambahkan ke $ENV_FILE (OAuth admin)."
fi
# Cookie auth (dual auth): instalasi lama belum punya COOKIE_DOMAIN —
# tambahkan sekali tanpa mengubah nilai lain. Domain ini membuat cookie
# sesi login dibagi antar-subdomain web + API di produksi.
if ! grep -qs '^COOKIE_DOMAIN=' "$ENV_FILE"; then
  echo "COOKIE_DOMAIN=.app-premium.my.id" >> "$ENV_FILE"
  say "COOKIE_DOMAIN ditambahkan ke $ENV_FILE (cookie auth)."
fi
if ! grep -qs '^UPSTREAM_MODE=' "$ENV_FILE"; then
  echo "UPSTREAM_MODE=muse2api" >> "$ENV_FILE"
fi
if ! grep -qs '^NATIVE_CONCURRENCY=' "$ENV_FILE"; then
  echo "NATIVE_CONCURRENCY=4" >> "$ENV_FILE"
fi

# --- 4. Rust toolchain --------------------------------------------------
# Profil minimal (rustc + cargo saja). Build release butuh ~2 GB RAM
# dan beberapa menit di VPS kecil — itu normal.
if [ ! -x "$HOME/.cargo/bin/cargo" ] && ! command -v cargo >/dev/null 2>&1; then
  say "Memasang Rust (rustup, profil minimal)…"
  curl -fsSL https://sh.rustup.rs -o /tmp/rustup-init.sh
  sh /tmp/rustup-init.sh -y --profile minimal --default-toolchain stable >/dev/null
  rm -f /tmp/rustup-init.sh
fi
export PATH="$HOME/.cargo/bin:$PATH"
say "cargo: $(cargo --version)"

# --- 5. Sumber + build ---------------------------------------------------
if [ -d "$SRC_DIR/.git" ]; then
  say "Memperbarui sumber…"
  git config --global --add safe.directory "$SRC_DIR" 2>/dev/null || true
  # fetch + reset --hard (bukan pull): klon dangkal terbukti bisa
  # menjawab "Already up to date" padahal origin/main sudah maju.
  git -C "$SRC_DIR" fetch --depth 200 origin main
  git -C "$SRC_DIR" checkout -f main 2>/dev/null || git -C "$SRC_DIR" checkout -f -b main origin/main
  git -C "$SRC_DIR" reset --hard origin/main
  say "Sumber kini di commit: $(git -C "$SRC_DIR" log --oneline -1)"
else
  say "Mengkloning repo (PRIVATE — VPS harus sudah punya akses GitHub)…"
  if ! git clone --depth 50 "$REPO_URL" "$SRC_DIR"; then
    echo "GAGAL clone. Repo AiSenpai Private — pastikan VPS ini bisa git clone"
    echo "(mis. 'gh auth login' sudah jalan, atau deploy key terpasang), lalu"
    echo "jalankan ulang installer ini."
    exit 1
  fi
fi
say "Membangun binary release (bisa beberapa menit)…"
# Pastikan dependensi build ada SEBELUM cargo jalan (menutup celah
# bila script versi lama yang jalan duluan sebelum repo diperbarui).
DEBIAN_FRONTEND=noninteractive apt-get install -y -qq pkg-config libssl-dev build-essential >/dev/null 2>&1 \
  || say "PERINGATAN: gagal memasang pkg-config/libssl-dev — build mungkin gagal."
(cd "$SRC_DIR/backend" && cargo build --release --locked)
# Hentikan service DULU sebelum menimpa binary: binary yang sedang
# jalan tidak bisa ditimpa (cp gagal "Text file busy" — kejadian
# 8 Des 04:30 WIB). Service dinyalakan lagi di bagian systemd.
systemctl stop aisenpai-api 2>/dev/null || true
cp "$SRC_DIR/backend/target/release/aisenpai-server" "$APP_DIR/aisenpai-server"
chown -R aisenpai:aisenpai "$APP_DIR"

# --- 6. Skema database (idempoten — aman diulang) ------------------------
say "Menerapkan skema database…"
set -a; . "$ENV_FILE"; set +a
# Log installer hanya menampilkan yang berubah (8 Des 2026, permintaan Rams):
# psql -q saja TIDAK membungkam NOTICE server ("already exists, skipping"
# membanjiri log ~40 baris tiap jalan). SET client_min_messages TO WARNING
# membuat server hanya mengirim WARNING ke atas — error tetap tampil dan
# ON_ERROR_STOP tetap menggagalkan jalan bila ada SQL yang gagal.
psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -q -c "SET client_min_messages TO WARNING" -f "$SRC_DIR/backend/schema.sql"
say "Skema OK (19 tabel + seed muse-spark & paket VIP)."
# --- 6b. Migrasi berurutan (idempoten — aman diulang) ----------------------
# schema.sql di atas HANYA membuat tabel yang belum ada (CREATE TABLE IF
# NOT EXISTS) — perubahan pada tabel yang SUDAH ada (kolom baru, dsb.)
# hidup di backend/migrations/*.sql dan TIDAK ikut diterapkan schema.sql.
# Sebelum langkah ini ada (8 Des 2026), kolom migrasi 0003
# (upstream_cookies.expiry_warned_at + last_rotation_names) tidak pernah
# sampai ke DB produksi yang sudah ada — harus dijalankan manual via psql.
# Semua file migrasi diverifikasi idempotent (IF NOT EXISTS / DO-guard
# duplicate_object / ON CONFLICT DO NOTHING), jadi loop ini aman diulang
# dan mencakup 0001 juga; urutan nama file = urutan kronologis.
for mig in "$SRC_DIR"/backend/migrations/*.sql; do
  say "Menerapkan migrasi $(basename "$mig")…"
  psql "$DATABASE_URL" -v ON_ERROR_STOP=1 -q -c "SET client_min_messages TO WARNING" -f "$mig"
done
say "Migrasi OK."

# --- 7. systemd -----------------------------------------------------------
cp "$SRC_DIR/deploy/systemd/aisenpai-api.service" /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now aisenpai-api >/dev/null 2>&1 || true
systemctl restart aisenpai-api

# --- 8. Backup harian (pg_dump lokal, simpan 7 hari) ----------------------
cat > /etc/cron.daily/aisenpai-backup <<'EOF'
#!/bin/sh
# Backup harian AiSenpai (pg_dump + gzip, simpan 7 hari).
# Naik ke R2/S3 masih TODO — untuk sekarang lokal di /opt/aisenpai/backups.
set -e
OUT="/opt/aisenpai/backups/aisenpai-$(date +%F).sql.gz"
sudo -u postgres pg_dump aisenpai | gzip > "$OUT"
chmod 600 "$OUT"
find /opt/aisenpai/backups -name 'aisenpai-*.sql.gz' -mtime +7 -delete
EOF
chmod +x /etc/cron.daily/aisenpai-backup
chown -R aisenpai:aisenpai "$APP_DIR/backups"

# --- 9. Vhost nginx + HTTPS (hanya menambah — tidak mengubah situs lain) --
if [ -n "$DOMAIN_API" ]; then
  if command -v nginx >/dev/null 2>&1 && [ -d /etc/nginx/sites-available ]; then
    if grep -qs "aisenpai-vhost-v2" /etc/nginx/sites-available/aisenpai-api 2>/dev/null; then
      say "Vhost $DOMAIN_API (v2) sudah ada — dilewati."
    else
      mkdir -p /var/www/html
      cat > /etc/nginx/sites-available/aisenpai-api <<EOF
# aisenpai-vhost-v2
server {
    listen 80;
    server_name $DOMAIN_API;
    location /.well-known/acme-challenge/ {
        root /var/www/html;
    }
    # API key (/v1) TIDAK dilayani di host ini — host ini khusus
    # backend web + aplikasi Android (auth JWT/cookie, /api/*).
    # Client API key harus ke https://router.app-premium.my.id/v1
    # (8 Des 2026, perintah Rams).
    location /v1/ {
        default_type application/json;
        return 403 '{"error":{"code":"api_key_host_moved","message":"API key hanya dilayani di https://router.app-premium.my.id/v1"}}';
    }
    location / {
        proxy_pass http://127.0.0.1:$API_PORT;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_set_header Upgrade \$http_upgrade;
        proxy_set_header Connection "upgrade";
        # SSE streaming chat bisa lama.
        proxy_read_timeout 300s;
    }
}
EOF
      ln -sf /etc/nginx/sites-available/aisenpai-api /etc/nginx/sites-enabled/aisenpai-api
      nginx -t && systemctl reload nginx
      say "Vhost nginx (v2) untuk $DOMAIN_API ditulis & nginx dimuat ulang."
    fi
    # Sertifikat HTTPS (Let's Encrypt) via webroot — certbot TIDAK
    # mengutak-atik blok nginx; blok 443 ditulis installer sendiri.
    # TANPA redirect paksa HTTP→HTTPS di origin: kombinasi redirect +
    # Cloudflare Flexible = putaran redirect tak berujung (pelajaran
    # SubSenpai 23 Nov 2026).
    if [ ! -d "/etc/letsencrypt/live/$DOMAIN_API" ]; then
      say "Menerbitkan sertifikat HTTPS untuk $DOMAIN_API (Let's Encrypt)…"
      if ! command -v certbot >/dev/null 2>&1; then
        apt-get update -qq >/dev/null 2>&1 || true
        DEBIAN_FRONTEND=noninteractive apt-get install -y -qq certbot >/dev/null 2>&1 || true
      fi
      if command -v certbot >/dev/null 2>&1; then
        certbot certonly --webroot -w /var/www/html -d "$DOMAIN_API" --non-interactive --agree-tos --register-unsafely-without-email \
          || say "PERINGATAN: penerbitan sertifikat gagal (DNS belum mengarah ke VPS ini?). Jalankan ulang installer setelah DNS aktif."
      else
        say "PERINGATAN: certbot tidak tersedia — HTTPS untuk $DOMAIN_API belum aktif."
      fi
    fi
    if [ -d "/etc/letsencrypt/live/$DOMAIN_API" ]; then
      if grep -qs "aisenpai-vhost-v2" /etc/nginx/sites-available/aisenpai-api-ssl 2>/dev/null; then
        say "Vhost HTTPS $DOMAIN_API (v2) sudah ada — dilewati."
      else
        cat > /etc/nginx/sites-available/aisenpai-api-ssl <<EOF
# aisenpai-vhost-v2
server {
    listen 443 ssl;
    server_name $DOMAIN_API;
    ssl_certificate /etc/letsencrypt/live/$DOMAIN_API/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/$DOMAIN_API/privkey.pem;
    # API key (/v1) TIDAK dilayani di host ini — host ini khusus
    # backend web + aplikasi Android (auth JWT/cookie, /api/*).
    # Client API key harus ke https://router.app-premium.my.id/v1
    # (8 Des 2026, perintah Rams).
    location /v1/ {
        default_type application/json;
        return 403 '{"error":{"code":"api_key_host_moved","message":"API key hanya dilayani di https://router.app-premium.my.id/v1"}}';
    }
    location / {
        proxy_pass http://127.0.0.1:$API_PORT;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_set_header Upgrade \$http_upgrade;
        proxy_set_header Connection "upgrade";
        proxy_read_timeout 300s;
    }
}
EOF
        ln -sf /etc/nginx/sites-available/aisenpai-api-ssl /etc/nginx/sites-enabled/aisenpai-api-ssl
        nginx -t && systemctl reload nginx
        say "Vhost HTTPS (v2) untuk $DOMAIN_API ditulis & nginx dimuat ulang."
      fi
      mkdir -p /etc/letsencrypt/renewal-hooks/deploy
      printf '#!/bin/sh\nsystemctl reload nginx\n' > /etc/letsencrypt/renewal-hooks/deploy/reload-nginx.sh
      chmod +x /etc/letsencrypt/renewal-hooks/deploy/reload-nginx.sh
    fi
  else
    say "nginx tidak terdeteksi — vhost dilewati (atur manual: proxy ke 127.0.0.1:$API_PORT)."
  fi
fi

# --- 9b. Vhost nginx + HTTPS untuk host router API key (/v1) --------------
# Pola sama seperti §9 (vhost API utama), hanya beda domain +
# nama file/marker. Backend-nya SAMA (proxy ke 127.0.0.1:$API_PORT) —
# yang pisah hanya URL-nya, supaya agent/router (9Router, OpenCode,
# Hermes) mengarah ke router.app-premium.my.id/v1. PEMISAHAN
# (8 Des 2026): vhost ini HANYA melayani /v1 + /healthz, dan vhost
# API utama (§9, marker v2) menolak /v1 dengan 403 + pesan arah.
if [ -n "$DOMAIN_ROUTER" ] && [ "$DOMAIN_ROUTER" != "$DOMAIN_API" ]; then
  if command -v nginx >/dev/null 2>&1 && [ -d /etc/nginx/sites-available ]; then
    if grep -qs "aisenpai-router-v1" /etc/nginx/sites-available/aisenpai-router 2>/dev/null; then
      say "Vhost $DOMAIN_ROUTER (v1) sudah ada — dilewati."
    else
      mkdir -p /var/www/html
      cat > /etc/nginx/sites-available/aisenpai-router <<EOF
# aisenpai-router-v1
server {
    listen 80;
    server_name $DOMAIN_ROUTER;
    location /.well-known/acme-challenge/ {
        root /var/www/html;
    }
    # Host router HANYA melayani API key (/v1) + healthz —
    # /api/* web/Android TIDAK ada di sini (8 Des 2026).
    location /v1/ {
        proxy_pass http://127.0.0.1:$API_PORT;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_set_header Upgrade \$http_upgrade;
        proxy_set_header Connection "upgrade";
        # SSE streaming chat bisa lama.
        proxy_read_timeout 300s;
    }
    location = /healthz {
        proxy_pass http://127.0.0.1:$API_PORT;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
    }
    location / {
        return 404;
    }
}
EOF
      ln -sf /etc/nginx/sites-available/aisenpai-router /etc/nginx/sites-enabled/aisenpai-router
      nginx -t && systemctl reload nginx
      say "Vhost nginx (v1) untuk $DOMAIN_ROUTER ditulis & nginx dimuat ulang."
    fi
    if [ ! -d "/etc/letsencrypt/live/$DOMAIN_ROUTER" ]; then
      say "Menerbitkan sertifikat HTTPS untuk $DOMAIN_ROUTER (Let's Encrypt)…"
      if ! command -v certbot >/dev/null 2>&1; then
        apt-get update -qq >/dev/null 2>&1 || true
        DEBIAN_FRONTEND=noninteractive apt-get install -y -qq certbot >/dev/null 2>&1 || true
      fi
      if command -v certbot >/dev/null 2>&1; then
        certbot certonly --webroot -w /var/www/html -d "$DOMAIN_ROUTER" --non-interactive --agree-tos --register-unsafely-without-email \
          || say "PERINGATAN: penerbitan sertifikat gagal (DNS belum mengarah ke VPS ini?). Jalankan ulang installer setelah DNS aktif."
      else
        say "PERINGATAN: certbot tidak tersedia — HTTPS untuk $DOMAIN_ROUTER belum aktif."
      fi
    fi
    if [ -d "/etc/letsencrypt/live/$DOMAIN_ROUTER" ]; then
      if grep -qs "aisenpai-router-v1" /etc/nginx/sites-available/aisenpai-router-ssl 2>/dev/null; then
        say "Vhost HTTPS $DOMAIN_ROUTER (v1) sudah ada — dilewati."
      else
        cat > /etc/nginx/sites-available/aisenpai-router-ssl <<EOF
# aisenpai-router-v1
server {
    listen 443 ssl;
    server_name $DOMAIN_ROUTER;
    ssl_certificate /etc/letsencrypt/live/$DOMAIN_ROUTER/fullchain.pem;
    ssl_certificate_key /etc/letsencrypt/live/$DOMAIN_ROUTER/privkey.pem;
    # Host router HANYA melayani API key (/v1) + healthz —
    # /api/* web/Android TIDAK ada di sini (8 Des 2026).
    location /v1/ {
        proxy_pass http://127.0.0.1:$API_PORT;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
        proxy_set_header Upgrade \$http_upgrade;
        proxy_set_header Connection "upgrade";
        # SSE streaming chat bisa lama.
        proxy_read_timeout 300s;
    }
    location = /healthz {
        proxy_pass http://127.0.0.1:$API_PORT;
        proxy_http_version 1.1;
        proxy_set_header Host \$host;
        proxy_set_header X-Real-IP \$remote_addr;
        proxy_set_header X-Forwarded-For \$proxy_add_x_forwarded_for;
        proxy_set_header X-Forwarded-Proto \$scheme;
    }
    location / {
        return 404;
    }
}
EOF
        ln -sf /etc/nginx/sites-available/aisenpai-router-ssl /etc/nginx/sites-enabled/aisenpai-router-ssl
        nginx -t && systemctl reload nginx
        say "Vhost HTTPS (v1) untuk $DOMAIN_ROUTER ditulis & nginx dimuat ulang."
      fi
    fi
  else
    say "nginx tidak terdeteksi — vhost router dilewati (atur manual: proxy ke 127.0.0.1:$API_PORT)."
  fi
fi

# --- 10. Cek kesehatan -----------------------------------------------------
OK=0
for _ in $(seq 1 15); do
  if curl -fsS "http://127.0.0.1:$API_PORT/healthz" >/dev/null 2>&1; then OK=1; break; fi
  sleep 2
done
echo "================ LAPORAN ================"
systemctl is-active aisenpai-api postgresql || true
ss -tlnp 2>/dev/null | grep -E ':(5432|3000) ' || true
if [ "$OK" = "1" ]; then
  say "API HIDUP: http://127.0.0.1:$API_PORT/healthz menjawab OK."
else
  say "API BELUM MENJAWAB — 20 baris jurnal terakhir:"
  journalctl -u aisenpai-api -n 20 --no-pager || true
fi
echo
echo "LANGKAH BERIKUTNYA (di VPS):"
echo "  1. Isi kredensial di $ENV_FILE (mode 600, JANGAN paste di chat):"
echo "     MUSE2API_KEY, GOOGLE_CLIENT_ID/SECRET, GITHUB_CLIENT_ID/SECRET,"
echo "     TOKOPAY_MERCHANT_ID/SECRET, SMTP_USER + SMTP_PASS (App Password Gmail)."
echo "  2. systemctl restart aisenpai-api"
echo "  3. Promosikan admin pertama (ganti email):"
echo "     sudo -u postgres psql -d aisenpai -c \"UPDATE users SET role='admin' WHERE email='kamu@contoh.id';\""
echo "  4. DNS: A record $DOMAIN_API -> IP VPS ini (bila belum)."
echo "     Lalu jalankan ulang installer ini untuk menerbitkan sertifikat HTTPS."
echo "  5. Uji dari luar: curl https://$DOMAIN_API/healthz  (harus {\"status\":\"ok\"})"
echo "CATATAN: binary mendengarkan 0.0.0.0:3000 — bila firewall VPS"
echo "membuka port itu ke internet, API bisa diakses langsung tanpa TLS."
echo "Disarankan blokir port 3000 dari luar (hanya nginx :80/:443 terbuka)."
echo "Selesai. Tempel seluruh keluaran ini kembali ke Muse."
