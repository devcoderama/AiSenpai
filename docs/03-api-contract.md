# 03 — Kontrak API (v2 — Rust backend)

> Kontrak antara client (web / Android / agent lain) dan backend Rust.
> Backend lalu meneruskan chat ke upstream muse2api. Client tidak
> kenal upstream. Semua response error berbentuk
> `{"error":{"code":"...","message":"..."}}`.

## 0. Auth di setiap request

| Cara | Header / Cookie | Dipakai untuk |
|------|-----------------|---------------|
| JWT user (Bearer) | `Authorization: Bearer <access_jwt>` | Admin dashboard (cross-site) + Android + client lama |
| JWT user (cookie) | Cookie `aisenpai_access` (HttpOnly) | Web client (same-site) |
| API key client | `Authorization: Bearer sk-aisenpai-...` | Agent lain (Hermes, dll) — hanya `/v1/*` |
| Tamu | tanpa header + `X-Device-Id: <device_id>` | Chat tamu, 5 chat / 30 menit |

Dual auth (cookie auth, 8 Des 2026): access JWT diterima dari header
`Authorization: Bearer` (didahulukan bila keduanya ada) ATAU cookie
HttpOnly `aisenpai_access`. Cookie refresh: `aisenpai_refresh`.
Atribut cookie: `HttpOnly`, `Secure`, `SameSite=Lax`, `Path=/`,
`Domain` dari env `COOKIE_DOMAIN` (kosong = host-only untuk dev
localhost; produksi `.app-premium.my.id`).
CSRF: request MUTASI (POST/PUT/PATCH/DELETE) yang diautentikasi via
cookie WAJIB membawa `Origin`/`Referer` yang ada di allowlist CORS
— bila tidak ada/dari origin asing -> 403. Request GET (read-only)
tidak perlu; request Bearer tidak kena cek ini (Bearer kebal CSRF).
`GET /api/auth/me` mengembalikan user yang login (dipakai web sesudah
OAuth via cookie).

Access JWT: 15 menit. Refresh: `POST /api/auth/refresh` (refresh
token 30 hari, hash saja di DB).

## 1. Auth — `/api/auth/*`

> ✅ TERIMPLEMENTASI (Modul 2, 8 Des 00:53 WIB, dites live end-to-end
> dengan SMTP dummy). Google/GitHub OAuth sudah — Modul 6, 01:30 WIB,
> dites live lawan provider OAuth dummy.

### `POST /api/auth/email/start`
Request: `{"email":"..."}`
Response: `{"message":"Kode OTP dikirim (bila email terdaftar)."}` —
selalu balas yang sama walau email belum terdaftar (jangan bocorkan
apakah email ada). Kode 6 digit, 10 menit, max 5 percobaan.

### `POST /api/auth/email/finish`
Request: `{"email":"...","code":"123456"}`
Response: `{"access_token":"...","refresh_token":"...","user":{"id":"...","email":"...","role":"free"}}`
— JSON tetap seperti dulu (admin cross-site butuh token di body) +
`Set-Cookie: aisenpai_access=...; HttpOnly; Secure; SameSite=Lax;
Max-Age=900` dan `aisenpai_refresh=...; Max-Age=2592000` (Domain
`.app-premium.my.id` di produksi). Web client memakai cookie dan
mengabaikan token di JSON.

### `GET /api/auth/google` dan `GET /api/auth/github`
Mulai OAuth (redirect ke provider). Query opsional:
- `redirect=/chat` — path internal tujuan sesudah login (default
  `/auth/callback`); URL eksternal ditolak (anti open redirect).
- `target=web|admin` — origin penerima token (default `web`):
  `web` -> cookie HttpOnly disetel + redirect ke
  `{APP_BASE_URL}{redirect}` TANPA token di fragment (halaman callback
  web memverifikasi sesi lewat `GET /api/auth/me`);
  `admin` -> `{ADMIN_BASE_URL}{redirect}#access_token=...`
  (dipakai dashboard admin; default `https://aisenpai-teal.vercel.app`).
  Target diikat ke `state` HMAC — menukar target sesudah start
  membuat verifikasi state gagal. State format lama (tanpa target)
  masih diterima sebagai `web` selama HMAC-nya valid.
Callback: `GET /api/auth/google/callback?code=...` (sama untuk GitHub) —
tukar code -> userinfo -> cari/buat user + identity -> balas
sesuai target (cookie + redirect tanpa fragment untuk web; access +
refresh token di fragment URL untuk admin).
Catatan: semua panggilan server-to-server OAuth mengirim
`User-Agent: AiSenpai/1.0 (+https://app-premium.my.id)` — WAJIB
untuk GitHub: `api.github.com` menolak request tanpa User-Agent
dengan 403 + body HTML (tanpanya login GitHub gagal 8 Des 2026
dengan "error decoding response body"). Respons provider yang
statusnya bukan sukses dilaporkan dengan provider + status HTTP-nya
(mis. "GitHub menolak profil: HTTP 403"); cuplikan body hanya masuk
log server (maks 500 karakter), tidak dibocorkan ke user.
Bila user menolak OAuth di provider: redirect ke
`{origin target}/masuk?oauth=ditolak`; bila akun diblokir:
`{origin target}/masuk?oauth=akun_diblokir`.

### `POST /api/auth/refresh`
Request: `{"refresh_token":"..."}` — atau `{}` bila refresh token
dibaca dari cookie `aisenpai_refresh` (client web). Response: access
token baru (JSON + `Set-Cookie` access baru; refresh cookie TIDAK
di-set ulang — refresh tidak rotasi).

### `POST /api/auth/logout`
Revoke refresh token saat ini (body ATAU cookie) + `Set-Cookie`
Max-Age=0 untuk kedua cookie. Tanpa token pun tetap 200.

### `GET /api/auth/me`
Siapa yang login (Bearer ATAU cookie). Response:
`{"id":"...","email":"...","role":"free"}`. Tanpa sesi -> 401.

### `POST /api/auth/migrate-guest`
Pindahkan history tamu ke akun yang login. Auth: `Authorization:
Bearer <jwt>` ATAU cookie `aisenpai_access` + `X-Device-Id:
<device_id yang sama dengan saat jadi tamu>`. Backend memindahkan conversation yang
`guest_device_id` cocok (dan `user_id IS NULL`) ke `user_id` itu:
`UPDATE conversations SET user_id=?, guest_device_id=NULL,
guest_ip_hash=NULL WHERE guest_device_id=? AND user_id IS NULL`.
Response: `{"migrated_conversations": 3}`.

> **EPHEMERAL (migrasi 0006, 8 Des 2026):** chat tamu baru TIDAK
> lagi tersimpan di server, jadi tidak ada yang dipindah — endpoint
> ini selalu mengembalikan `{"migrated_conversations": 0}` untuk
> tamu ephemeral. Endpoint tetap ada untuk percakapan tamu LAMA
> (sebelum migrasi 0006) yang belum ter-purge.

## 2. Chat (login / tamu) — `/api/chat`

> ✅ TERIMPLEMENTASI (Modul 3, 8 Des 01:18 WIB, dites live lawan
> upstream dummy). `/v1/chat/completions` sudah — Modul 5, 01:23 WIB.

### `POST /api/chat`
Request:
```json
{
  "conversation_id": "uuid-atau-null-untuk-chat-baru",
  "model": "muse-spark",
  "messages": [{"role": "user", "content": "halo"}],
  "stream": true
}
```
- `messages` di sini hanya pesan BARU (bukan seluruh riwayat) —
  riwayat diambil server dari `messages` berdasarkan `conversation_id`.
  **KECUALI tamu ephemeral (migrasi 0006):** tamu mengirim SELURUH
  riwayat tiap turn (user + assistant) di `messages`, server tidak
  membaca/menyimpan apa pun dari DB.
- Batas panjang (dari tabel `plans`): free max 4.000 karakter per
  pesan + max 50 pesan per conversation (lebih dari itu → `400`
  dengan pesan jelas). VIP/admin tanpa batas di sisi kita — batasnya
  hanya dari upstream.
- Response streaming: `Content-Type: text/event-stream`, SSE
  OpenAI-compatible (`data: {...}` per chunk, `data: [DONE]`).
- Response non-streaming: objek `chat.completion` seperti §5.
- Error: `400` input tidak valid / model `coming_soon` / pesan
  terlalu panjang (free), `401` belum login dan bukan tamu,
  `429` kuota mingguan habis (login) atau jatah tamu habis (5/30 mnt),
  `502` upstream gagal.
- **Tamu ephemeral (migrasi 0006, 8 Des 2026)** — chat tamu TIDAK
  PERNAH menyimpan isi apa pun di server:
  - Request tamu: `"conversation_id": null` (diisi → `400`),
    `"ephemeral_session_id": "guest-<uuid>"` (satu id per chat tamu;
    turn lanjutan dalam sesi yang sama tidak memakan jatah baru),
    `"upstream_thread_id"` opsional (thread native dari turn
    sebelumnya, dikirim client; server TIDAK menulisnya ke DB).
  - Server TIDAK membuat baris `conversations`, TIDAK menyimpan
    pesan user/asisten, TIDAK menyimpan pin cookie/thread, TIDAK
    menyimpan lampiran/media hasil generate. Respons non-stream:
    `"conversation_id": null`; stream: event `meta`
    `{"conversation_id":null,"ephemeral":true}` + event `thread`
    `{"upstream_thread_id":"..."}` (mode native) untuk turn berikut.
  - Jatah tetap: 5 chat baru / 30 mnt per `(ip_hash, device_id)`;
    tanpa `ephemeral_session_id` yang dikenal, tiap request dihitung
    chat baru. Batas 4.000 karakter/pesan tetap berlaku.
  - `GET /api/conversations` (tamu) → `{"data":[]}`;
    `GET`/`DELETE /api/conversations/:id` (tamu) → `404`.
    Refresh browser = chat tamu hilang (riwayat hanya di client).
  - Lampiran tamu DITOLAK: `POST /api/uploads` (tamu) → `400`,
    `POST /api/chat` dengan `attachments` (tamu) → `400`.
    Media generate untuk tamu dilewati (chat teks biasa).
  - Yang MASIH tersimpan untuk tamu: jatah di `guest_limits`,
    penanda sesi di `guest_ephemeral_sessions`, dan SATU baris
    anonim per (cookie, hash device) di `cookie_guest_seen` bila chat
    native memakai cookie (lihat § "Cookie — pengguna yang pernah
    terhubung"). Tanpa IP/email/isi pesan/file/thread.
- **Lampiran (`attachments`)**: request boleh menyertakan
  `"attachments": ["<uuid-upload>", ...]` (maks 5, ID dari
  `POST /api/uploads`). Lampiran dikaitkan ke pesan user TERAKHIR
  di `messages`; pesan itu boleh kosong (kirim foto saja tanpa teks)
  asal ada lampiran. Pesan user lain tetap wajib berisi teks.
  Lampiran yang sama tidak bisa dipakai dua kali / di dua pesan.
  `GET /api/conversations/:id` mengembalikan tiap pesan dengan
  `"attachments": [{"id","filename","mime","size","kind","url"}]`
  (kosong bila tidak ada).
- **Perilaku AI terhadap lampiran — BATASAN JUJUR**: upstream
  text-only (muse2api + native CDP hanya mengetik teks). AI TIDAK
  BISA melihat isi foto/video/file. Yang dikirim ke upstream hanyalah
  baris deskriptor yang ditempel ke pesan user, mis.
  `[Lampiran: foto "kucing.jpg" (1,2 MB)]` — supaya AI bisa mengakui
  file itu ada dan merespons berdasarkan NAMA + deskripsi user, bukan
  isinya. Vision (AI benar-benar melihat foto) adalah Q9 / follow-up,
  BUKAN fase ini — UI tidak boleh menjanjikan vision.
- **Lampiran pada pesan ASISTEN — HANYA mode native (D14, 8 Des
  2026)**: bila upstream menghasilkan gambar (mis. AI membuat
  gambar kucing), client native menangkap `<img>` di bubble
  asisten, mengunduhnya, dan menautkannya ke pesan asisten sebagai
  `message_attachments` — jadi `GET /api/conversations/:id` bisa
  mengembalikan `"attachments"` pada pesan asisten juga (maks 5
  gambar/balasan, `kind=image`, ≤10 MB/gambar; gagal/oversize
  di-skip tanpa menggagalkan chat). Web merendernya di galeri
  bubble asisten (snippet `attGallery`). **Mode muse2api — chat teks
  tetap text-only**, TAPI sejak v1 media (di bawah) pesan asisten
  BISA membawa lampiran hasil generate (gambar/video dari task API
  muse2api, bukan dari chat teks).

### Generate media — gambar/video lewat task API muse2api (v1, 8 Des 2026)

> ✅ TERIMPLEMENTASI (lokal, belum push/deploy). Jalan di mode
> muse2api (default produksi) — TANPA cutover native. Endpoint chat
> muse2api memang text-only, tapi muse2api punya task API media penuh
> (diteliti dari repo `devcoderama/muse2api` + bentuk task ASLI Rams
> 8 Des 11:22 WIB: Shiba cyberpunk 22,9 dtk, 1:1,
> `POST /v1/images/tasks` → 202 queued → polling →
> `/v1/media/*.webp` 509 KB).

- **Deteksi niat** — di `POST /api/chat`, SEBELUM upstream text chat,
  dari pesan user TERAKHIR (tanpa lampiran; pesan berlampiran = bukan
  media v1 — edit dari lampiran adalah follow-up). Konservatif:
  ambigu → chat biasa. Pemicu gambar: "buatkan/buat/buatin gambar |
  foto | ilustrasi | lukisan | kartun | poster | logo | sketsa",
  "gambarkan", "generate image", "draw …". Pemicu video (dicek dulu):
  "buatkan/buat/buatin video | klip | film", "generate video". Kata
  pengisi "lagi"/"dong" di antara kata kerja dan kata benda dibuang
  sebelum pencocokan ("buatkan lagi gambar kuda" → gambar "kuda";
  perbaikan 8 Des 2026, tes live curl menemukan "lagi" memutus frasa).
  Negatif
  (bukan media): "jelaskan gambar ini", "deskripsikan…", "apa itu…",
  "ceritakan…", "bagaimana cara…" — membahas media ≠ meminta dibuatkan.
  Pemicu tanpa subjek ("buatkan gambar" saja) → chat biasa. Kata benda
  desain (logo/poster/kartun/ilustrasi/lukisan/sketsa) dipertahankan di
  prompt ("buatkan logo kopi" → prompt "logo kopi sederhana"); kata
  generik (gambar/foto/video) dibuang. Ukuran dari pesan: "16:9" /
  "landscape" → 16:9, "9:16" / "portrait" / "vertikal" → 9:16, default
  gambar 1:1. Video: "5/6/8/10 detik" → durasi itu, default 5 dtk 9:16.
  v1 HANYA text-to-image + text-to-video.
- **Alur** — niat media → JANGAN panggil upstream text chat. Backend
  (`services/muse2api_media.rs`, pakai ulang base_url + `MUSE2API_KEY`
  dari client chat — tanpa config baru): `POST {base}/v1/images/tasks`
  Bearer, body `{prompt, model:"muse-image", n:1, size,
  response_format:"url"}` → 202 task id; polling
  `GET /v1/images/tasks/{id}` tiap ~2 dtk sampai completed/failed
  (timeout gambar 300 dtk); selesai → unduh
  `GET {base}/v1/media/{filename}` (tanpa auth) → sniff MIME harus
  `image/*`, maks 10 MB → simpan via `models::create_upload`
  (`kind=image`, pola D14: file di disk bernama UUID polos). Video:
  `POST /v1/videos` → polling `GET /v1/videos/{task_id}` (timeout
  600 dtk) → `GET /v1/videos/{task_id}/content` (Bearer) atau
  `/v1/media/{filename}` → sniff `video/*`, maks 100 MB →
  `kind=video`. `Idempotency-Key` = `attempt_id` D14 (satu attempt =
  satu generate, retry tidak dobel). Perhatian: jawaban buat task
  muse2api mengirim `id` DAN `task_id` sekaligus — JANGAN pakai alias
  serde (keduanya terisi = error "duplicate field"); baca keduanya
  sebagai `Option` lalu pilih yang ada.
- **Balasan** — pesan asisten berisi teks balasan singkat + lampiran
  media (pesan user tersimpan normal). Teks dari `locale` di
  `ChatRequest` (web kirim `$lang`; kosong → "id"), tabel kecil bawaan
  6 bahasa: "Ini gambarnya." / "Ini videonya." (+ padanan ja/ko/zh/es).
  Gagal → pesan asisten berisi teks error lokal (6 bahasa), tanpa
  lampiran: antrean penuh (429 saat buat task) → "Antrean pembuatan
  gambar sedang penuh. Coba lagi sebentar lagi."; task failed /
  balasan tak terduga / file tidak valid → "Maaf, gambar tidak bisa
  dibuat. Coba lagi."; timeout → "Pembuatan gambar memakan waktu
  terlalu lama. Coba lagi."; 401/403 → "Layanan media sedang
  bermasalah, admin sedang memperbaikinya."; model menolak generate
  (penanda kanonis muse2api "Model generated no media, only text")
  → "Pembuatan video belum tersedia untuk akun ini. Gambar tetap
  bisa dibuat." (tanpa "coba lagi" — penolakan akun/wilayah permanen;
  perbaikan 8 Des 2026 sesudah video live gagal di 40%). Chat TIDAK PERNAH gantung
  / crash karena media. Pemeriksaan kuota/limit yang SUDAH ADA di jalur
  chat (batas pesan, jatah tamu 5/30 mnt, kuota mingguan) jalan SEBELUM
  generate; pemakaian token dihitung dari estimasi teks balasan
  (pendek) seperti chat biasa.
- **SSE progres (kontrak baru)** — selama polling, stream mengirim
  event bernama (selain `meta` + delta teks):
  ```
  event: media_progress
  data: {"type":"media_progress","kind":"image","progress":45}
  ```
  `progress` = 0–100 dari status task upstream, `null` bila belum ada
  info; dikirim tiap poll (~2 dtk, juga sebagai heartbeat agar koneksi
  tidak mati — gambar sampai 300 dtk). Web merender indikator
  "Membuat gambar… 45%" + bilah progres di area balasan
  (`onMediaProgress` di `api.ts`, `.media-progress` di `ChatRoom`).
  Teks balasan SELALU dikirim juga sebagai delta teks biasa sebelum
  `[DONE]` — supaya web tidak menganggap stream kosong dan menjalankan
  fallback non-stream (yang akan men-generate DUA KALI). Sesudah
  stream selesai, web memuat ulang `GET /api/conversations/:id`
  supaya galeri lampiran asisten tampil (pesan lokal streaming tidak
  membawa lampiran). Non-stream (`stream:false`) membalas JSON bentuk
  chat biasa + `"attachments": [...]` + `"conversation_id"`.
- **Mode native**: task API media hanya ada di muse2api — di mode
  native, niat media jatuh ke chat teks biasa (tanpa crash/gantung).
- **Keputusan terbuka (BUKAN dibangun, follow-up untuk Rams)**:
  kuota media khusus per role (free/VIP) — saat ini media ikut limit
  chat yang ada (batas pesan + jatah tamu + kuota mingguan dari
  estimasi teks balasan). Edit gambar dari lampiran (image-to-image)
  juga follow-up, bukan v1.
- **TIDAK ada migrasi DB** (tabel `uploads` / `message_attachments`
  sudah ada). TIDAK ada perubahan installer.

### Lampiran — `POST /api/uploads` dan `GET /api/uploads/:id`

> ✅ TERIMPLEMENTASI (8 Des 2026). Dua tahap: unggah dulu, lalu
> kirim `attachments` lewat `POST /api/chat`.

**`POST /api/uploads`** — `multipart/form-data`, satu file per
request (field `file`). Auth sama seperti chat: JWT cookie/Bearer
ATAU tamu via `X-Device-Id` (mutasi via cookie wajib lolos cek CSRF).
**Tamu ephemeral (migrasi 0006): upload tamu DITOLAK `400`** —
upload dua langkah (file ditulis dulu, baru dikaitkan saat chat)
tidak mungkin tanpa menyimpan file tamu di disk/DB.
Response `201` (login saja):
```json
{"id": "uuid", "filename": "kucing.jpg", "mime": "image/jpeg",
 "size": 1234567, "kind": "image", "url": "/api/uploads/<uuid>"}
```
- `kind`: `image` | `video` | `file` (dari MIME hasil sniffing).
- Batas: maks 5 lampiran/pesan; gambar ≤10 MB, video ≤100 MB,
  file lain ≤25 MB (lebih → `400`); tipe dikenali dari ISI file
  (magic bytes), bukan ekstensi — tipe tak dikenal → `400`;
  executable/script ditolak (exe/ELF/shell/JS/HTML/SVG → `400`).
  Gambar yang diterima: jpeg/png/gif/webp; video: mp4/webm/mov.
  File lain: pdf/zip/txt/dokumen umum/audio.
- Penyimpanan: disk VPS (`UPLOAD_DIR`, default
  `/opt/aisenpai/uploads`), nama file acak UUID (tanpa path
  traversal); isi file TIDAK disimpan di DB. Upload yang belum
  dikaitkan ke pesan manapun (yatim) belum dibersihkan otomatis
  (TODO: job bersih-bersih).

**`GET /api/uploads/:id`** — menyajikan file HANYA untuk pemilik
(user yang sama / device tamu yang sama). Tamu memuat gambar/video
lewat `<img>`/`<video>` tanpa header: boleh pakai query
`?device=<device-id>` (device id adalah kredensial tamu — sama
seperti header `X-Device-Id`). `Content-Type` dari MIME tersimpan;
gambar/video `inline` (mendukung `Range` → `206` untuk video),
file lain `attachment` (unduh). Bukan pemilik → `404` (sengaja
disamarkan, bukan 403).

### `GET /api/conversations` — daftar chat user/tamu (paginasi)
### `GET /api/conversations/:id` — satu chat + pesannya
### `DELETE /api/conversations/:id` — soft delete (`deleted_at`)
### `GET /api/usage` — pemakaian minggu ini:
`{"week_start":"2026-12-07","total_tokens_estimated":12345,"limit":50000000,"remaining_tokens":49987655,"percent_used":0,"reset_at":"2026-12-14","role":"free","note":"Token adalah estimasi, bukan hitungan resmi upstream."}`.
`remaining_tokens` = limit − terpakai (min 0); `percent_used` integer 0–100; `reset_at` = Senin berikutnya 00:00 UTC (tanggal reset kuota). Admin: `"limit":null`, `"remaining_tokens":null`, `"percent_used":0`.

## 3. Models — `GET /api/models` dan `GET /v1/models`
Response: `{"data":[{"id":"muse-spark","object":"model","status":"available"}]}`.
Hanya yang `available` yang bisa dipilih. Yang `coming_soon`
ditampilkan dengan status itu (client tidak boleh mengirimnya).

## 4. API key client — `/api/keys` (login)

> ✅ TERIMPLEMENTASI (Modul 5, 8 Des 01:23 WIB, dites live).

- `POST /api/keys` `{"name":"Hermes"}` — Response SEKALI menampilkan
  key lengkap: `{"id":"...","name":"Hermes","key":"sk-aisenpai-...","prefix":"..."}`.
  Simpan key-nya saat itu juga — tidak bisa dilihat lagi.
- `GET /api/keys` — daftar key (prefix + `last_used_at`, tanpa hash).
- `DELETE /api/keys/:id` — revoke (`is_active=false`).

## 5. OpenAI-compatible (API key) — `/v1/*`

> ✅ TERIMPLEMENTASI (Modul 5, 8 Des 01:23 WIB, dites live lawan upstream dummy).
> **Host khusus agent (8 Des 2026): `https://router.app-premium.my.id/v1`** — vhost
> nginx + sertifikat Let's Encrypt dibuat installer (§9b); backend yang sama
> dengan API utama. **PEMISAHAN (8 Des 2026, perintah Rams): host API utama
> `aisenpai2api.app-premium.my.id` TIDAK melayani `/v1` (nginx 403
> `api_key_host_moved` + arah ke router); host router HANYA melayani `/v1` +
> `/healthz`.** Halaman docs publik: `https://app-premium.my.id/docs/api`.
> **Tool/function calling — EMULASI (8 Des 2026, perintah Rams: "token
> boros gapapa"):** upstream (UI web muse.ai) TIDAK punya `tool_calls`
> native, jadi backend jadi PENERJEMAH (`backend/src/services/
> tool_emulation.rs`, HANYA `/v1`): request berisi `tools` +
> `tool_choice` ("auto"|"none"|"required"|{function:{name}}) disuntik
> jadi instruksi prompt ke upstream. Mekanisme UTAMA (revisi 8 Des
> 15:46 WIB): konvensi baris — bila client mendeklarasikan tool
> terminal dan/atau baca file, model diminta membalas SATU BARIS
> `PERINTAH: <perintah shell>` atau `BACA: <path file>`; backend
> merakit JSON `arguments`-nya dari skema tool dan mengembalikan
> `tool_calls` OpenAI-compatible (`finish_reason: "tool_calls"`).
> JSON `{"tool_calls":[...]}` tetap diparse dulu sebagai cadangan,
> dan instruksi JSON dipakai bila client tidak mendeklarasikan tool
> terminal/baca file. Alasan: model TIDAK PERNAH memakai JSON untuk
> tugas nyata (6 desain instruksi gagal live, termasuk baris generik
> `PANGGIL: <tool> <JSON>`), tapi MEMATUHI `PERINTAH:`/`BACA:`
> persis (tes live 8 Des 15:46 WIB) — upstream adalah agen Muse
> sendiri (VM /home/hatch, tool native muse.*), jadi model hanya
> diminta MENULIS perintah/path mentah, bukan mengadopsi format tool
> client. Bila model tidak membalas baris itu, balasan teks biasa
> (`finish_reason: "stop"`).
> Eksekusi tool TETAP di client agen (Hermes/Cline/OpenCode) — backend
> TIDAK PERNAH mengeksekusi tool. Request lanjutan membawa hasil tool
> sebagai pesan role `"tool"` (diterjemahkan jadi teks
> `[Hasil tool "<nama>": ...]` untuk upstream). Maks 32 tools.
> Batasan jujur: BUKAN native — model kadang tidak membalas baris
> PERINTAH:/BACA: (jatuh ke teks biasa); token membengkak karena tiap langkah agen
> mengirim ulang SELURUH history + hasil tool; streaming + tools =
> jawaban dirakit dulu baru dikirim sekaligus (bukan token demi token).
> `/api/chat` (web) TIDAK berubah — tanpa tools.

### `POST /v1/chat/completions`
Request persis OpenAI:
```json
{"model":"muse-spark","messages":[{"role":"user","content":"halo"}],"stream":false}
```
Response persis OpenAI (`chat.completion`, `model:"muse-spark"`,
`choices[0].message.content`, `usage` berisi **estimasi** kami —
tulis di docs bahwa ini estimasi). Streaming: SSE seperti OpenAI.
Tidak ada batas panjang per pesan di /v1 (agen mengirim system
prompt ribuan karakter); pembatasnya kuota token mingguan pemilik
key. Batas 4.000 karakter free hanya berlaku di chat web
(`/api/chat`).

### Tool calling (emulasi) — `POST /v1/chat/completions`
Request boleh membawa `tools` (maks 32, bentuk OpenAI:
`[{"type":"function","function":{"name","description","parameters"}}]`)
dan `tool_choice` (`"auto"` default | `"none"` | `"required"` |
`{"type":"function","function":{"name":"..."}}`). Role `"tool"`
diterima di `messages` (hasil eksekusi dari client, wajib
`tool_call_id`); pesan assistant boleh membawa `tool_calls` tanpa
`content`. Bila model memanggil tool, respons membawa
`choices[0].message.tool_calls` (`[{id:"call_...",type:"function",
function:{name,arguments}}]`, arguments string JSON) dan
`finish_reason: "tool_calls"`; client mengeksekusi tool-nya sendiri
lalu mengirim hasilnya sebagai pesan `{"role":"tool",
"tool_call_id":"call_...","content":"..."}` di request berikut.
Estimasi token prompt ikut menghitung blok instruksi tool yang
disuntik. Blok instruksi ditempel di awal pesan `user` terakhir, bukan
dikirim sebagai pesan `system` — muse2api tidak meneruskan pesan
`system` ke model (terbukti tes live 8 Des 15:22 WIB: instruksi
"PISANG" di system diabaikan total, model menjawab dari
pengetahuannya sendiri). Pesan `system` dari client juga tidak
sampai ke model — jadi system prompt agen (mis. Hermes) tidak
dibaca; yang dibaca model adalah pesan `user` + blok instruksi
tool. Tanpa `tools` (atau `tool_choice: "none"`) perilaku sama
seperti chat biasa — tidak ada yang berubah.

### `GET /v1/models`
Sama seperti §3 (format OpenAI: `{"object":"list","data":[...]}`).

### `GET /v1/models/{id}`
Satu model, bentuk sama seperti item list (8 Des 2026 — untuk router/client
yang mem-probe satu model, mis. 9Router saat import provider). Model
`coming_soon` tetap dikembalikan dengan statusnya; tidak boleh dikirim ke
`/v1/chat/completions`.

## 6. Pembayaran (Tokopay) — `/api/payments/*` (login)

> ✅ TERIMPLEMENTASI (Modul 7, 8 Des 01:37 WIB, dites live end-to-end
> lawan Tokopay dummy). Tokopay ASLI belum dites — butuh merchant ID
> + secret di env VPS.
>
> Perubahan 8 Des 2026 (migrasi 0007): **webhook Tokopay DIHAPUS**,
> diganti **poller 1 menit** (cek status `pending` ke Tokopay tiap
> 60 detik dari server). URL callback di merchant Tokopay boleh
> dikosongkan. VIP aktif hanya lewat poller + tombol "Cek Pembayaran"
> (keduanya memakai `recheck_and_activate` yang sama).

### `GET /api/plans` (publik) — daftar paket aktif
`{"plans":[{"slug":"vip","display_name":"VIP","description":"...","features":["500 juta token per minggu",...],"weekly_token_limit":500000000,"price_idr":25000,"original_price_idr":50000,"discount_percent":50,"duration_days":30,"max_message_chars":null,"max_messages_per_conversation":null,"is_highlighted":true,"is_active":true,"sort_order":1}]}` — urut `sort_order`, `slug`. Dipakai halaman premium.

### `GET /api/payment-methods` (publik) — daftar metode aktif
`{"methods":[{"code":"QRIS","label":"QRIS","category":"qris","is_active":true,"sort_order":1}]}` — urut `sort_order`, `code`. Dipakai checkout.

### `POST /api/payments/create`
Request: `{"plan":"vip","channel":"QRIS"}` — plan = slug apa pun yang
`is_active` DAN `price_idr > 0` (bukan lagi hardcode `vip`); plan
`free`/harga 0 → 400. Channel HARUS ada di tabel `payment_methods`
dan `is_active` (bukan konstanta lagi) — channel tidak dikenal →
400, channel nonaktif → 400. Harga diambil server dari tabel
`plans`. Response:
`{"payment_id":"...","reference":"AIS-20261208-XXXX","plan_slug":"vip","amount_idr":25000,"channel":"QRIS","checkout_url":"...","qr_url":"...","va_number":null,"expires_at":"..."}`.
(Harga 25000 di atas contoh saja — harga final belum diputuskan.)

### `GET /api/payments/:id` — status pembayaran user itu.
### `POST /api/payments/:id/check` — "Cek Pembayaran": cek-ulang
status ke Tokopay dari server, aktifkan VIP bila sudah lunas.

## 7. Admin — `/api/admin/*` (role admin saja)

> ✅ TERIMPLEMENTASI (Modul 8, 8 Des 01:42 WIB, dites live end-to-end
> dengan Postgres + server). `GET /api/admin/audit-logs` tambahan
> di luar kontrak awal (untuk melihat audit log).

- `GET /api/admin/users` — daftar user + role + pemakaian.
- `POST /api/admin/users/:id/role` — ubah role (`admin`/`vip`/`free`).
- `GET /api/admin/payments` — daftar pembayaran.
- `GET /api/admin/usage` — agregat pemakaian mingguan.
- Paket langganan + metode pembayaran (migrasi 0007, 8 Des 2026):
  `GET /api/admin/plans` (semua plan, termasuk nonaktif),
  `POST /api/admin/plans` (body: `slug` lowercase `[a-z0-9-]`,
  `display_name`, `description?`, `features?`,
  `weekly_token_limit` null = tanpa batas, `price_idr`,
  `original_price_idr`, `discount_percent` 0..100, `duration_days`
  > 0, `max_message_chars`, `max_messages_per_conversation`,
  `is_highlighted?`, `is_active?`, `sort_order?`; harga ≥ 0),
  `PATCH /api/admin/plans/:slug` (partial, semua field kecuali
  slug; `weekly_token_limit: null` = set tanpa batas),
  `DELETE /api/admin/plans/:slug` (tolak 400 bila `free`; tolak
  409 bila masih dirujuk payments/subscriptions),
  `GET /api/admin/payment-methods`,
  `POST /api/admin/payment-methods` (body: `code` uppercase
  `[A-Z0-9_]+`, `label`, `category` salah satu
  `qris|ewallet|virtual_account|pulsa|retail`, `is_active?`,
  `sort_order?`),
  `PATCH /api/admin/payment-methods/:code` (label/kategori/
  is_active/sort_order; code tidak berubah; TIDAK ada DELETE —
  nonaktifkan saja). Semua aksi tulis tercatat di audit log
  (`plan.create/update/delete`, `payment_method.create/update`).
- Cookie upstream (Modul 10, `docs/06-native-upstream.md` §7) —
  `POST/GET/PATCH/DELETE /api/admin/cookies[/:id]`,
  `POST /api/admin/cookies/:id/header|test|refresh`,
  `GET /api/admin/users/:id/cookies` + `POST/DELETE` assignment.
  Fase 2 (8 Des ~07:30 WIB, lokal saja): `GET
  /api/admin/cookies/:id/usage` — sisa token mentah (probe RSC §15:
  `sufficient | exhausted | unknown`) dan `POST
  /api/admin/cookies/:id/test-chat` — uji chat penuh via browser
  (body `{prompt?}`, maks 60 dtk; respons `{ok, first_token_ms,
  snippet, detail}`).
  **Pengguna yang pernah terhubung (migrasi 0006, 8 Des 2026):**
  `GET /api/admin/cookies/:id/guest-users` — respons
  `{"cookie_id","label","login_users":[{"user_id","email","role",
  "pinned_conversations","last_used"}],"guest_seen":[{"device_hash_prefix",
  "first_seen","last_seen","chat_count"}]}`. `login_users` = user
  login yang conversation-nya pernah pin ke cookie ini (bukan
  assignment — tampil juga bila assignment sudah dilepas);
  `guest_seen` = tamu anonim dari `cookie_guest_seen` (hash device
  dipotong 12 karakter; tanpa email/IP/isi). Hanya terisi dari chat
  mode native — mode muse2api tidak memakai cookie.
  **Status token tersimpan + refresh massal (migrasi 0008, 8 Des
  2026):** `UpstreamCookie` kini membawa `token_percent_used:
  int?` (0..100, dari `usage.percentUsed` probe, atau dihitung
  `100 * (1 - topupBalance/topupTotal)` bila persen tidak ada;
  `null` bila keduanya tidak tersedia), `token_status:
  'sufficient'|'exhausted'|'unknown'?`, dan `token_checked_at`.
  `GET /api/admin/cookies/:id/usage` tetap mengembalikan bentuk lama
  `{cookie_id, label, status, usage}` (usage = hasil mentah probe),
  TAPI kini juga menyimpan hasil probe ke kolom token_* itu.
  `POST /api/admin/cookies/usage-refresh` (admin, tanpa body) —
  probe ulang SEMUA cookie SEQUENSIAL (satu per satu, bukan paralel),
  simpan tiap hasil; cookie yang gagal di-probe mendapat status
  `'unknown'` dan refresh lanjut; respons `{total, ok, exhausted,
  unknown, results: [{cookie_id, label, status}]}` (`status` per
  cookie = token_status-nya, `ok` = jumlah `'sufficient'`).
  Nilai token_* HANYA tampilan admin — tidak dipakai alokasi/fallback
  (probe RSC rapuh; "token habis" pemakaian = kegagalan saat cookie
  dipakai). `login_users` di guest-users kini GABUNGAN pinned
  conversations + jejak chat `cookie_user_usage` (dedupe per user_id,
  `last_used` = max keduanya, `pinned_conversations` 0 bila hanya
  dari usage) — tampil juga bila conversation sudah dihapus atau chat
  lewat `/v1` tanpa conversation.
  Auto-rotasi + pengingat expiry (8 Des ~08:30 WIB, lokal saja,
  §16 docs/06): respons cookie (daftar + detail) kini membawa
  `expires_soon: boolean` (sisa umur < 6 jam) dan
  `last_rotation_names: string[]` (nama cookie yang terakhir
  dirotasi). Rotasi `Set-Cookie` dari respons `GET /api/session`
  (HTTP 200) di-merge otomatis ke header tersimpan (uji sesi /
  refresh sesi juga menerapkan rotasi yang sama). Audit log sistem
  baru (actor `null`): `cookie.expiry_soon` (sekali saat pertama
  masuk jendela <6 jam) dan `cookie.dead` (sekali saat transisi ke
  mati).

## 8. Yang belum masuk kontrak (fase 2)

- `POST /api/image` → upstream `/v1/images/generations`.
- `POST /api/video` → upstream `/v1/videos` (async + polling).
