# 06 — Native Upstream: ganti muse2api dengan client Rust native ke muse.ai

- **Status:** Desain + **Fase 1 SELESAI (live di VPS 8 Des ~06:12 WIB)** + **Fase 2 SELESAI (implementasi lokal 8 Des ~07:30 WIB, BELUM di-push, BELUM deploy — verifikasi lokal saja, lihat `docs/05-code-structure.md` butir 17)**. Default tetap `UPSTREAM_MODE=muse2api` — tidak ada cutover.
- **Tanggal:** 2026-12-08
- **Acuan riset:** muse2api v1.6.12 (repo `devcoderama/muse2api`, dibaca dari source; TIDAK ada nilai cookie asli yang disalin ke dokumen ini — hanya NAMA cookie dan struktur).
- **Keputusan Rams yang sudah masuk ke desain ini (8 Des 05:27, 05:31 + 05:42 WIB):**
  - Cookie sesi muse.ai disimpan di DB (terenkripsi), ditambah dari dashboard admin.
  - Cookie diambil manual oleh Rams dari DevTools browser setelah login muse.ai — ditempel sebagai string header `Cookie:` utuh.
  - Alokasi TETAP: admin boleh pakai SEMUA cookie; VIP = 5 cookie YANG SAMA selamanya per user; free = 1 cookie YANG SAMA selamanya per user. Tidak ada rotasi, tidak ada re-assign otomatis. Alasan: tiap cookie membawa konteks percakapan sendiri di muse.ai — request satu user tidak boleh pindah-pindah cookie supaya sesi tidak kecampur.
  - **Jawaban Rams 8 Des 05:42 WIB (Q1):** bila token salah satu cookie habis (kuota upstream) atau sesinya mati, conversation FALLBACK BERURUTAN ke cookie berikutnya DALAM set yang sama (slot 1→2→3→4→5) dan menetap di sana; set tidak pernah berubah. Stuck hanya bila seluruh set habis.
  - **Jawaban Rams 8 Des 05:42 WIB (Q2):** tamu memakai cookie yang MASIH BELUM DIPAKAI VIP/free; bila tidak ada cookie tersedia, pakai cookie khusus public/tamu (`is_guest`).
  - Kalau cookie yang di-assign mati/habis dan seluruh set sudah habis, user terdampak tidak bisa chat sampai admin mengganti cookie itu / me-reassign manual dari dashboard.

## Ringkasan eksekutif

**Temuan riset paling penting: muse2api TIDAK memanggil REST API chat tersembunyi milik muse.ai.**
Ia menjalankan headless Chromium dan mengotomasi web client muse.ai lewat CDP
(Chrome DevTools Protocol): buka `https://muse.ai/thread/new`, isi textarea,
klik Send, lalu membaca DOM bubble asisten sambil mengetik. Satu-satunya
bagian yang memakai HTTP langsung adalah **pembaruan sesi**
(`GET /api/session` + `POST /api/hatch/vm/wake`).

Konsekuensinya untuk "native client":

1. Client Rust native **harus mengendalikan Chromium lewat CDP** (crate
   `chromiumoxide` — async, tokio-native — adalah kandidat utama), atau
   seseorang harus me-reverse-engineer protokol wire yang dipakai web client
   muse.ai (kemungkinan WebSocket) — pekerjaan riset terpisah yang TIDAK
   dicakup muse2api dan TIDAK dicakup dokumen ini.
2. Kontrak yang dipakai AiSenpai hari ini (`POST /v1/chat/completions` ala
   OpenAI + SSE) **bukan** kontrak muse.ai — itu kontrak yang dibuat
   muse2api. Client native harus **mereproduksi kontrak itu secara internal**,
   supaya `routes/chat.rs` dan `routes/openai.rs` tidak berubah.
3. Cookie adalah kredensial sesi dengan umur pendek (khususnya `hatch_vml`
   ~2 hari, tidak diperpanjang oleh pemakaian — lihat §1.3). Admin akan
   re-paste header cookie secara berkala; desain ini membuat proses itu
   semudah mungkin (satu textarea, tulis ulang seluruh header) dan membuat
   cookie mati langsung kelihatan di dashboard beserta user yang terdampak.

**Keputusan Rams 8 Des 05:42 WIB (Q1, Q2, Q4–Q8 — lihat §14):** VIP
memakai 5 cookie tetap dengan fallback BERURUTAN di dalam set (token
habis/sesi mati → slot berikutnya, sampai slot 5; set tidak pernah
berubah); tamu memakai cookie yang belum dipakai VIP/free, atau cookie
khusus public/tamu bila tidak ada; RAM VPS bebas 6 GB (Chromium muat
nyaman, `NATIVE_CONCURRENCY` awal 4); pool akun bisa tumbuh dan set VIP
yang belum lengkap di-top-up otomatis sampai 5; cookie tes tersedia
banyak; admin pin per-conversation; muse2api dimatikan setelah cutover,
tanpa cadangan (rollback setelah itu = install ulang — lihat §12).

## 1. Protokol muse.ai web yang dipakai muse2api

### 1.1 Arsitektur muse2api (yang harus ditiru)

- Satu instance Chromium headless (remote-debugging port 19210, profil
  `~/muse2api-profiles/generate`, jendela 1440x2400).
- Chat = otomasi browser, BUKAN HTTP request ke endpoint chat. Tidak ada
  endpoint REST chat yang dipakai muse2api.
- Akun = satu set cookie (`data/accounts.json` di muse2api). Setiap akun
  dipakai secara eksklusif: **satu akun tidak pernah dipakai dua task
  bersamaan** (mutex per akun). Semaphore global membatasi konkurensi
  (`MUSE2API_CONCURRENCY`, default 2 di `.env.example`, 8 di kode).
- Keepalive daemon tiap 15 menit: memperbarui sesi akun yang tidak
  di-keepalive > 6 jam dan akan kedaluwarsa < 36 jam, atau yang statusnya
  tidak ok.

### 1.2 Endpoint HTTP yang benar-benar ada (pembaruan sesi)

Satu-satunya HTTP API langsung ke muse.ai yang dipakai muse2api:

**`GET https://muse.ai/api/session`** — cek + perbarui sesi.

Header yang dikirim (fingerprint browser bersama, `services/native/browser_headers.rs` — Brave di macOS, tangkapan Rams 8 Des 2026; dulunya Chrome 135 Linux, diubah 8 Des ~08:15 WIB supaya sama dengan browser asli):

| Header | Nilai |
|---|---|
| `User-Agent` | `Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/155.0.0.0 Safari/537.36` |
| `accept-language` | `en-US,en;q=0.9` |
| `sec-ch-ua` | `"Brave";v="155", "Chromium";v="155", "Not(A:Brand";v="24"` |
| `sec-ch-ua-mobile` | `?0` |
| `sec-ch-ua-platform` | `"macOS"` |
| `sec-fetch-dest` | `empty` |
| `sec-fetch-mode` | `cors` |
| `sec-fetch-site` | `same-origin` |
| `sec-gpc` | `1` |
| `priority` | `u=1, i` |
| `Origin` | `https://muse.ai` |
| `Referer` | `https://muse.ai/thread/new` |
| `Cookie` | string header cookie utuh (verbatim, lihat §6) |

Fingerprint yang sama dipakai probe sisa token (§15) — hanya header
spesifik endpoint (`Accept`, `Content-Type`, `next-action`,
`x-deployment-id`) yang berbeda. TIDAK PERNAH dikirim:
`Authorization` (pakai Cookie, bukan Bearer) dan `x-device-id`
(header kita sendiri ke API kita sendiri).

Respons:

| Status / body | Arti |
|---|---|
| 200 + JSON `status == "assigned"` | Sesi hidup, workspace ter-assign. |
| 200 tapi `status != "assigned"` | `MuseSessionUnavailable` — tidak ada workspace. |
| 401 | Sesi mati (cookie tidak berlaku lagi). |
| 403 | Akses ditolak (kemungkinan region/egress diblokir). |
| Lainnya (non-200) | Error generik. |
| 407 (saat pakai proxy) | Gagal autentikasi proxy. |

Catatan penting dari riset:

- **Panen `Set-Cookie` dari setiap respons.** muse.ai bisa merotasi cookie
  lewat respons ini. muse2api menggabungkan (merge) cookie baru ke pool-nya.
  AiSenpai kini mengikuti merge otomatis ini (§6.4, D13, §16 — keputusan
  Rams 8 Des 07:58 WIB; aturan lama "header atomik, tanpa auto-merge"
  sudah dibalikkan).
- Pembaruan hanya dilakukan bila > 10 menit sejak pembaruan terakhir
  (cache per akun).
- Menurut docstring muse2api, pembaruan memperpanjang `hatch_vml` +48 jam,
  `hatch_sess` +30 hari, `hatch_gw` +1 tahun. **TAPI** pengukuran di kode
  yang sama (`store.py`) menemukan kebalikannya: setelah pembuatan baru,
  `expires` keempat cookie inti TIDAK bergerak sama sekali. Aturan yang
  dipakai muse2api: **jangan pernah menaikkan estimasi expiry hanya karena
  cek berhasil** — hanya expiry asli dari cookie, atau anchor import awal,
  yang dipercaya. Sampai diuji live dengan cookie asli, desain ini
  menganggap `hatch_vml` berumur ~2 hari sejak import (lihat §1.3 dan
  pertanyaan terbuka Q3).

**`POST https://muse.ai/api/hatch/vm/wake`** — membangunkan VM workspace.

- Body JSON: `{vm_id, retry_count: 0, connect_attempt_id: <uuid>}`.
- Hanya dipanggil bila respons `/api/session` membawa `vm_id` dan
  `vm_state != "DISABLED"`.
- Setelah itu verifikasi lagi dengan `GET /api/session`; `wake_ok` bila
  `vm_state == "RUNNING"`.
- Alasan ada langkah ini: workspace muse.ai bisa "tidur"; chat pertama
  setelah tidur butuh VM bangun dulu (latensi awal lebih lama).

### 1.3 Cookie — NAMA, peran, masa berlaku

> Hanya nama dan peran. TIDAK ada nilai cookie di dokumen ini, di mana pun.

| Nama cookie | Peran | Masa berlaku yang diketahui |
|---|---|---|
| `hatch_sess` | **Kredensial login (HttpOnly).** Satu-satunya cookie yang wajib ada saat import; tanpa ini sesi tidak bisa dipakai. | Diperpanjang +30 hari menurut docstring pembaruan. |
| `hatch_vml` | Token workspace. **Cookie yang menentukan umur akun.** | TTL tetap ~2 hari (`VML_TTL = 2*86400`). Tidak diperpanjang oleh pemakaian (temuan terukur). Bila expiry asli tidak diketahui, estimasi = waktu import + 2 hari. |
| `hatch_gw` | Gateway token; bisa dirotasi oleh `/api/session`. | Diperpanjang +1 tahun menurut docstring pembaruan. |
| `hatch_native_auth_device` | Penanda device auth native. | Expiry 30 hari, tapi TIDAK menentukan hidup/mati akun. |
| Cookie non-inti (`_fbp`, `wd`, `dpr`, dll.) | Diterbitkan ulang tiap kunjungan oleh muse.ai. | Tidak penting; ikut tersimpan apa adanya di dalam string header utuh. |

Cara muse2api menangani cookie (sebagai referensi, BUKAN yang ditiru mentah-mentah):

- Cookie diinjeksikan ke Chromium via `Network.setCookie` untuk domain
  `.muse.ai` dan `muse.ai`, `secure: true`, `path: /`. Expiry yang
  dilewatkan: expiry asli bila > sekarang + 1 jam, else sekarang + 7 hari
  (jangan pernah melewatkan expiry yang sudah lewat — Chromium membuang
  `hatch_vml`).
- Setelah pembuatan (generate), cookie dibaca balik dari browser
  (`Network.getCookies`, termasuk HttpOnly) dan digabung ke pool (merge
  expiry, tidak pernah menimpa).
- Prioritas penentuan expiry akun: expiry asli `hatch_vml` > waktu
  import/sinkron + 2 hari > expiry cookie inti paling awal.

**Yang dipakai AiSenpai (sesuai klarifikasi Rams):** seluruh cookie disimpan
sebagai **satu string header utuh** (§6), dikirim verbatim, diganti utuh.
Tidak ada penyimpanan per-nama cookie, tidak ada merge otomatis.

### 1.4 Alur chat di dalam browser

Urutan yang dilakukan muse2api per request chat (ini yang harus diulang
client Rust native lewat CDP):

1. **Pilih tab.** Pakai ulang tab hangat bila ada (tab yang sama dipakai
   < 24 bubble, tanpa lampiran, tidak stuck) — jawaban pertama ~2 detik.
   Jika tidak ada tab hangat, navigasi ke `/thread/new`.
2. **Isi prompt.** Textarea dicari dari placeholder (placeholder berbahasa
   Mandarin untuk "message"). Nilai di-set lewat React prototype setter +
   event `input`/`change` (atau `Input.insertText` untuk teks < 500 karakter).
3. **Kirim.** Tombol Send dikenali dari aria-label / data-testid
   `hatch-composer-send-button` (label Send/发送/發送/傳送/送出); fallback
   Ctrl+Enter / Enter. Munculnya tombol membuktikan React menerima input.
4. **Baca jawaban dengan polling tiap 60 ms.** Scroll container bagian
   dalam ke bawah (virtual list — pesan baru tidak ada di DOM sebelum
   di-scroll), baca bubble asisten terakhir yang tidak kosong:
   `div[class*="hatch-chat-groupable-bubble"]` dengan
   `hatch-agent-bubble-bg`, ambil `innerText`. Delta = sufiks baru dari teks.
5. **Selesai** bila tombol Stop (`hatch-composer-stop-button`) hilang +
   3 poll berturut-turut (~0,18 dtk) tanpa teks baru; ATAU tombol Stop masih
   ada + teks stabil ≥ 80 poll (~5 dtk).
6. **Timeout.** Deadline token pertama 40 detik; timeout chat default
   300 detik.

**Deteksi error (dari teks/DOM, bukan dari status HTTP):**

| Gejala | Arti |
|---|---|
| "Still sending" / "Delivery not confirmed" / "Connecting..." setelah 14 dtk tanpa token pertama | Generation error / stuck. |
| Teks cocok regex kuota ("额度不足\|积分不足\|out of credits\|达到上限\|token limit") | Kuota akun upstream habis. |
| Prosa "media service busy" / 503 / overload | Layanan media sibuk. |
| Teks stabil yang merupakan penolakan model | Model menolak menjawab. |

### 1.5 Konstruksi prompt (`build_chat_prompt`)

muse2api melipat `messages[]` ala OpenAI menjadi SATU string prompt:

- Satu user turn tanpa system prompt → dikirim **verbatim** (apa adanya).
- Jika ada system prompt / multi-turn:
  `"Background and task setup:\n{system}"` lalu blok-blok
  `"User:\n..."` / `"Assistant:\n..."` digabung `"\n\n"`.
- Tool result menjadi `"[Tool execution result]\n..."` sebagai user.
- String `danger-full-access` di teks system dibersihkan menjadi
  `standard-workspace-access`.

**Catatan perilaku ganda (quirk):** API-nya stateless per panggilan
(setiap panggilan bisa jatuh ke akun/halaman berbeda), jadi histori
dilipat ke prompt. Tapi bila tab hangat dipakai ulang, tab itu JUGA
menyimpan histori thread — jadi histori bisa terlihat dua kali oleh model.
Desain AiSenpai (§9, keputusan D11) memakai thread baru per request agar
perilaku ini tidak terjadi. **DIBALIK 8 Des 10:38 WIB (D14, laporan Rams):
satu percakapan web = satu thread muse.ai yang dipakai ulang** (kolom
`conversations.upstream_thread_id`, migrasi 0005). Saat MELANJUTKAN thread
tersimpan, yang dikirim HANYA turn user baru verbatim — tanpa lipatan
histori — karena thread itu sendiri sudah menyimpan histori; melipat lagi
berarti histori terlihat dua kali. Lipatan §1.5 hanya dipakai saat thread
baru (belum ada id tersimpan, atau thread tersimpan hilang dan jatuh
kembali ke `/thread/new`).

### 1.6 Model

- Web muse.ai adalah agen auto-routing **tanpa pemilih model di UI**;
  semua request jatuh ke asisten web yang sama (menyebut dirinya Koda,
  di bawahnya model seri Muse). Field `model` hanya untuk kompatibilitas
  downstream.
- muse2api menyediakan `muse-spark` (teks/kode), `muse-image`,
  `muse-video`; alias `muse-chat`, `muse-text`, `muse-llm`, `koda`,
  `gpt-4o`, `gpt-5`, `claude-sonnet-4`, `deepseek-chat`, dll. dipetakan ke
  `muse-spark`.
- AiSenpai hari ini mengirim model upstream `muse-chat` (kolom
  `models.upstream_model`). Di client native, nilai ini tidak lagi dikirim
  ke mana pun sebagai parameter — yang penting hanya slug `muse-spark` di
  sisi AiSenpai tetap `available`. **Jangan seed nama model baru.**

### 1.7 Format SSE yang keluar dari muse2api (kontrak yang harus ditiru persis)

`POST /v1/chat/completions` dengan `stream: true`:

1. Chunk pertama langsung: `{"role": "assistant"}` sebagai delta.
2. Chunk konten: `{"choices":[{"delta":{"content":"..."}}]}` — muse2api
   mem-pacing 2 karakter per 12 ms (efek typewriter). Client native
   TIDAK wajib meniru pacing ini; yang wajib sama adalah bentuk chunk.
3. Chunk akhir: `finish_reason: "stop"`.
4. Opsional chunk usage (`choices: []` + `usage`) bila
   `stream_options.include_usage`.
5. `data: [DONE]`.
6. Error di tengah stream: SSE `{"error": {...}}` (auth_error 401 /
   server_error 502/500).
7. Non-stream: JSON chat.completion lengkap + `usage` (selalu 0 kecuali
   `MUSE2API_ESTIMATE_USAGE=1`, lalu estimasi + header
   `X-Muse2api-Usage: estimated`; estimatornya SAMA dengan AiSenpai: 1 per
   karakter CJK, 1 per 4 karakter lain).

Endpoint lain di muse2api yang memakai mesin yang sama: `/v1/responses`
dan Anthropic `/v1/messages`. **Di luar scope Module 10** — AiSenpai hanya
memakai `/v1/chat/completions`.

### 1.8 Pool & konkurensi muse2api

- `pick_account`: utamakan akun hangat yang sehat, rotasi tiap 15 pemakaian
  atau saat error, LRU berdasarkan (`last_used`, `use_count`), akun sibuk
  dikecualikan, yang sehat (`ok` bukan False) diutamakan.
- Chat: 2 percobaan dengan failover ke akun berbeda pada percobaan ke-2;
  bila ada chunk yang sudah ter-yield, tidak ada retry.
- Sukses → tandai akun ok + sinkronkan cookie balik; error auth → tandai
  akun buruk.
- Proxy HTTP/SOCKS5 per akun didukung (tidak pernah fallback diam-diam ke
  koneksi langsung bila proxy gagal); password proxy tidak pernah muncul di
  API/log/respons (hanya server, username, `has_password`).
- **Di AiSenpai, aturan pick/rotasi/failover ini DIGANTI oleh alokasi tetap
  Rams (§5).** Yang dipertahankan: mutex per cookie (satu cookie = max 1
  request bersamaan) dan semaphore global.

### 1.9 Admin API muse2api (referensi untuk endpoint baru kita)

Semua di belakang bearer `MUSE2API_KEY` (key itu sekaligus key admin):

- `GET /admin/status`, `GET /admin/accounts` (tampilan publik membuang
  `cookies` dan password proxy; menampilkan `cookie_count`,
  `essential_ok`, `expires_estimated`), `POST /admin/accounts` (body
  `{label, cookies{}, cookie_header, batch, expires{}, proxy{}}`; batch =
  satu `label | string-cookie` per baris; `parse_cookie_text` menerima
  `a=1; b=2`, JSON, atau baris Set-Cookie),
- `PATCH /admin/accounts/{id}` (label/enabled/proxy; 409 bila sibuk),
  `DELETE /admin/accounts/{id}`,
  `POST /admin/accounts/{id}/test` (benar-benar membuka muse.ai untuk
  verifikasi login; juga membaca kuota dari panel Settings),
  `POST /admin/accounts/{id}/relogin`,
  `POST /admin/accounts/{id}/cookies` (top-up cookie; me-reset
  `expiry_anchor` ke sekarang untuk sesi yang benar-benar baru),
  `POST /admin/accounts/{id}/quota` (membaca Settings → General → Usage:
  "Free plan / Weekly limit resets on Sep 30 / 1% used / ..."),
  `GET /healthz` → `{"status":"ok"}`, `GET /readyz` → ready/no_account +
  jumlah akun + browser_running.
- Ekstensi Chrome untuk import cookie sekali klik + script
  `tools/get_muse_cookie.py` — **tidak dipakai AiSenpai** (Rams ambil
  manual dari DevTools, §6).

### 1.10 Batasan yang diwarisi dari upstream

- Tidak ada function/tool calling yang andal (protokol tool default mati;
  definisi tool hanya disuntik sebagai teks prompt bila
  `MUSE2API_TOOL_PROTOCOL=1`, dan asisten menolak "fake tool calls").
- `usage` upstream selalu 0 / tidak andal — metering tetap estimasi
  AiSenpai (lihat `schema.sql`: semua token adalah ESTIMASI).
- Kuota akun muse.ai hanya bisa dibaca dari UI Settings (butuh ~8 detik,
  menahan lock generation) — bukan API.
- Satu akun upstream men-serialisasi request (satu cookie = satu request
  bersamaan).
- Browser automation rapuh terhadap perubahan UI muse.ai (selector
  berubah → chat gagal). Ini risiko operasional permanen desain ini (§13).

## 2. Keputusan desain utama

| # | Keputusan | Alasan / catatan |
|---|---|---|
| D1 | Client native = **Chromium via CDP** (crate `chromiumoxide`, async tokio-native). Bukan HTTP-only. | Chat tidak punya endpoint REST; satu-satunya jalan yang terbukti adalah otomasi UI (§1.1). Riset protokol wire web client (kemungkinan WebSocket) adalah proyek terpisah, bukan Module 10. |
| D2 | **Kontrak internal dipertahankan.** Hanya `services/upstream.rs` yang diganti; `routes/chat.rs` dan `routes/openai.rs` tidak berubah. | Bentuk SSE, event `meta`, `[DONE]`, estimasi token, dan kuota tetap sama dari sudut pandang web client / API key (§9). |
| D3 | **Alokasi TETAP, sesuai klarifikasi Rams.** VIP = 5 cookie yang sama selamanya; free = 1 cookie yang sama selamanya; admin = semua cookie, tidak terikat assignment. Assignment ditulis sekali saat user pertama kali chat (pilih cookie sehat yang paling sedikit pemakainya SAAT ITU SAJA), lalu dikunci selamanya. **Tidak ada rotasi antar set. Tidak ada re-assign otomatis.** Perubahan hanya manual oleh admin. **Pengecualian satu-satunya: fallback BERURUTAN di dalam set** — bila token cookie yang di-pin habis atau sesinya mati, conversation beralih ke slot berikutnya dalam set yang sama (1→2→3→4→5) dan menetap di sana; set tidak pernah bertambah/diganti oleh fallback (§5.2). Bila assignment awal hanya dapat < 5 karena pool kecil, sistem men-top-up sampai 5 saat admin menambah cookie baru — hanya MENAMBAH, tidak mengganti (§5.1). | Alasan Rams: tiap cookie membawa konteks percakapan sendiri — request satu user tidak boleh pindah-pindah cookie. Fallback di dalam set adalah jawaban Rams 8 Des 05:42 WIB (Q1). |
| D4 | **Pinning per-conversation di dalam set user + fallback berurutan.** Tiap conversation dikunci ke 1 cookie dari set user saat conversation dibuat (free: satu-satunya cookie; VIP: satu dari 5 cookie-nya; admin: satu dari seluruh pool; tamu: satu dari pool yang belum dipakai — lihat D10). Request dalam satu conversation memakai cookie pin-nya; bila cookie itu tokennya habis (kuota upstream, terdeteksi dari teks/DOM §1.4) atau sesinya mati (401), conversation PINDAH ke slot berikutnya dalam set yang sama dan menetap di sana (§5.2). Bila seluruh set habis/mati, request gagal dan user stuck sampai admin bertindak. | Interpretasi desain atas "VIP pakai 5 cookie" + "request tidak boleh pindah-pindah cookie": 5 cookie dipakai paralel antar conversation, fallback hanya di dalam set. **Dijawab Rams 8 Des 05:42 WIB (Q1).** |
| D5 | **Cookie disimpan sebagai satu string header utuh (verbatim), terenkripsi.** Dikirim ke upstream apa adanya. Parsing hanya untuk validasi + tampilan nama. Penggantian = tulis ulang seluruh header. | Klarifikasi Rams 8 Des 05:31 WIB. Satu header = satu unit atomik; tidak ada simpan per-nama, tidak ada merge otomatis, tidak ada rangkai ulang. **DIUBAH 8 Des 07:58 WIB (D13):** auto-merge rotasi `Set-Cookie` kini DIIZINKAN — header tetap disimpan utuh sebagai satu string, tapi backend boleh memperbarui value per-nama dari rotasi server (§6.4, §16). |
| D6 | **Konkurensi: 1 cookie = max 1 request bersamaan** (mutex per cookie), antre max 60 detik lalu error. Semaphore global default **4** (RAM VPS bebas 6 GB — jawaban Rams 8 Des 05:42 WIB, Q4; satu browser Chromium ~600–870 MB, jadi 4 browser bersamaan ≈ 2,4–3,5 GB + backend + Postgres masih muat nyaman; tetap di bawah batas RAM). | Meniru eksklusivitas per akun muse2api (§1.8). VIP dengan 5 cookie bisa menjalankan sampai 5 conversation bersamaan (satu per cookie) — dibatasi semaphore global 4. |
| D7 | **Health check berkala via `GET /api/session`** (HTTP ringan, tanpa browser), tiap 15 menit, seperti keepalive muse2api. Status cookie + user terdampak tampil jelas di dashboard. Cookie mati → conversation fallback dulu ke slot berikutnya dalam set (§5.2); user stuck hanya bila seluruh set habis — baru admin bertindak. | Konsekuensi langsung D3: tidak ada fallback DI LUAR set, jadi deteksi + visibilitas adalah penggantinya. |
| D8 | **Enkripsi at rest AES-256-GCM**, kunci `COOKIE_ENC_KEY` dari env (base64 32 byte, dibuat acak saat install). Cookie tidak pernah muncul utuh di log, respons API, atau dashboard — hanya label + nama-nama cookie + mask. | Sama pola dengan rahasia lain di schema ini (hanya hash/prefix yang disimpan — lihat `api_keys`, `email_otps`, `sessions`). |
| D9 | **Migrasi dual-path dengan flag `UPSTREAM_MODE=muse2api|native`** (default `muse2api` sampai cutover). | Native dibangun di samping path lama; rollback = balikkan env (§12). |
| D10 | **Tamu: pin per-conversation ke cookie yang BELUM dipakai VIP/free.** Tamu tidak punya `user_id`, jadi tanpa assignment permanen. Saat conversation tamu dibuat, pilih cookie `status='active'` yang belum dirujuk assignment mana pun (`is_guest=false`, least-loaded sehat saat itu); bila pool unassigned kosong, pakai cookie khusus public/tamu yang ditandai admin (`is_guest=true`, §3). Bila cookie pin tamu mati/habis, conversation tamu fallback ke cookie unassigned sehat lain, lalu ke cookie tamu. Cookie tamu tidak pernah masuk assignment VIP/free. | **Dijawab Rams 8 Des 05:42 WIB (Q2).** |
| D11 | **Thread baru per request** (`/thread/new`), tanpa warm-tab reuse di fase 1. | Stateless dan dapat diprediksi; cocok dengan kontrak `/v1` yang stateless; menghindari quirk "histori terlihat dua kali" (§1.5). Warm-tab reuse adalah optimasi fase lanjut (token pertama ~2 dtk vs navigasi baru). **DIBALIK 8 Des 10:38 WIB (D14):** satu percakapan web = satu thread muse.ai yang dipakai ulang; thread baru per request hanya untuk `/v1` (stateless) dan "Uji chat". Alasan pembalikan: laporan Rams — satu chat web menghasilkan dua thread muse.ai (kirim foto vs minta gambar) dan gambar balasan tidak sampai ke web. |
| D12 | **Prompt folding di dalam client native** (setara `build_chat_prompt` muse2api, §1.5). | AiSenpai hari ini mengirim `messages[]` lengkap ke muse2api dan muse2api yang melipat; setelah muse2api dicabut, pelipatan harus terjadi di dalam backend kita. |
| D13 | **Auto-rotasi `Set-Cookie` + pengingat expiry (MEMBALIKKAN D5 bagian "tanpa auto-merge").** Backend mengikuti rotasi dari respons `GET /api/session` (merge per-nama, §6.4/§16) dan memperingatkan expiry <6 jam (lencana dashboard + audit log transisi saja). | **Keputusan Rams 8 Des 07:58 WIB** ("Gas, buat auto-rotasi + pengingat expiry"). Alasan: `/api/session` sudah terbukti live mengembalikan `Set-Cookie` (tercatat "Rotasi tercatat" 8 Des 07:56 WIB di dashboard) dan muse2api memang menggabungkan rotasi ke pool-nya. Ini sekaligus eksperimen Q3: data rotasi yang tercatat akan menjawab apakah `/api/session` memperpanjang `hatch_vml`. |
| D14 | **Persistensi thread + penangkapan gambar balasan asisten (MEMBALIKKAN D11).** (1) Satu percakapan web (`/api/chat`) memakai ulang satu thread muse.ai: id thread disimpan di `conversations.upstream_thread_id` (migrasi 0005, nullable) dan ditulis segera setelah navigasi mendarat di `/thread/<id>`; percakapan baru → `/thread/new` lalu id ditangkap dari URL hasil; thread tersimpan yang hilang (redirect ke `/thread/new`) → buka thread baru + perbarui id. (2) Saat melanjutkan thread, prompt = HANYA turn user baru verbatim (tanpa lipatan histori); thread baru tetap memakai lipatan `prompt.rs` (§1.5). (3) Gambar di bubble asisten ditangkap: `<img>` di bubble terakhir diunduh di konteks browser (cookie sesi ikut; `https`/`blob:`/`data:`), disimpan lewat service uploads (`kind=image`, maks 10 MB/gambar, maks 5/balasan, dedupe src, oversize/gagal di-skip + warn-log — chat tidak digagalkan), lalu ditautkan ke pesan asisten sebagai `message_attachments` sehingga `GET /api/conversations/:id` mengembalikannya dan web merendernya di galeri bubble (snippet `attGallery`, dipakai cabang user DAN asisten). SSE teks tidak berubah. | **Keputusan Rams 8 Des 10:38 WIB** ("gas bre perbaiki" — 2 screenshot: gambar kucing muncul di muse.ai tapi tidak sampai ke web; satu chat web membuat dua thread muse.ai). Hanya path native; **mode muse2api tetap text-only** (tidak ada thread reuse, tidak ada gambar balasan). `/v1` stateless dan "Uji chat" tetap thread baru per request. Percakapan lama (id null) membuka thread baru pada pesan pertama pasca-fix lalu menguncinya. Tamu memakai mekanisme yang sama. Batasan: gambar lintas origin yang CDN-nya tidak mengizinkan CORS tidak bisa di-fetch di halaman dan di-skip; gambar bisa jadi orphan bila pesan asisten tidak pernah tersimpan (stream kosong) — TODO cleanup yang sama seperti upload orphan. |

## 3. Skema DB baru — draft migrasi 0002

> DRAF. JANGAN terapkan ke database mana pun. Gaya mengikuti
> `backend/schema.sql` / `backend/migrations/0001_init.sql` (UUID PK,
> `timestamptz`, trigger `set_updated_at()`, enum).

```sql
-- ============================================================================
-- 0002_native_upstream.sql — cookie sesi muse.ai + assignment tetap
-- (DRAFT — Modul 10, desain docs/06-native-upstream.md)
-- ============================================================================

-- ---------------------------------------------------------------------------
-- Enum status cookie
-- ---------------------------------------------------------------------------
DO $$ BEGIN
  CREATE TYPE cookie_status AS ENUM (
    'active',       -- sehat, bisa dipakai
    'dead',         -- /api/session 401 / login gagal: sesi mati
    'rate_limited', -- upstream menolak karena kuota/rate limit
    'blocked',      -- 403 / akses ditolak (region/egress)
    'disabled'      -- dinonaktifkan manual oleh admin
  );
EXCEPTION WHEN duplicate_object THEN NULL;
END $$;

-- ---------------------------------------------------------------------------
-- upstream_cookies — SATU BARIS = SATU HEADER COOKIE UTUH (satu akun muse.ai)
-- cookie_header_encrypted: string header `Cookie:` utuh APA ADANYA,
--   terenkripsi AES-256-GCM (lihat §4). TIDAK ADA kolom nilai cookie
--   plainteks di tabel ini — sama prinsipnya dengan api_keys/email_otps
--   yang hanya menyimpan hash/prefix.
-- cookie_names: NAMA-NAMA cookie hasil parse header (untuk tampilan
--   dashboard saja, mis. ['hatch_sess','hatch_vml','hatch_gw', ...]).
--   Nilai TIDAK PERNAH disimpan di sini.
-- is_guest: TRUE = cookie khusus public/tamu (jawaban Rams Q2, 8 Des
--   05:42 WIB). Cookie tamu TIDAK PERNAH masuk assignment VIP/free;
--   dipakai tamu hanya bila pool unassigned kosong (§5.2).
-- expires_at: estimasi kedaluwarsa (anchor import + 2 hari untuk hatch_vml
--   bila expiry asli tidak diketahui — lihat §1.3). Bukan kebenaran mutlak.
-- last_error: pesan error terakhir (tanpa nilai cookie).
-- ---------------------------------------------------------------------------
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
  last_error              TEXT,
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
-- user_cookie_assignments — SET TETAP cookie per user (keputusan Rams).
-- free: 1 baris. VIP: 5 baris. Admin: TIDAK PUNYA baris (pakai semua cookie).
-- Ditulis SEKALI saat user pertama kali chat (pilih cookie sehat yang
-- paling sedikit pemakainya SAAT ITU SAJA), lalu TIDAK BERUBAH kecuali
-- admin mengubah manual. Slot 1..5 adalah URUTAN FALLBACK (1→2→3→4→5,
-- §5.2) — bukan sekadar penomoran. Fallback TIDAK PERNAH mengganti
-- anggota set; ia hanya memindahkan PIN conversation ke slot berikut.
-- assigned_by: NULL = sistem (first chat); UUID = admin yang mengubah.
-- ---------------------------------------------------------------------------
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
-- NOTE: ON DELETE RESTRICT pada cookie_id disengaja — cookie tidak bisa
-- dihapus selama masih ada assignment. Admin harus re-assign dulu (§7).

-- ---------------------------------------------------------------------------
-- conversations.upstream_cookie_id — PIN per-conversation (keputusan D4).
-- Diisi saat conversation dibuat: free = satu-satunya cookie user;
-- VIP = satu dari 5 cookie user (least-loaded di antara kelimanya saat itu);
-- admin = satu dari seluruh pool yang sehat; tamu = satu dari pool
-- UNASSIGNED yang sehat, atau cookie khusus tamu bila pool unassigned
-- kosong (§5.2, jawaban Q2).
-- NULL hanya untuk conversation yang dibuat sebelum migrasi ini / bila
-- tidak ada cookie sehat sama sekali (chat akan gagal dengan pesan jelas).
-- ON DELETE SET NULL: bila cookie dihapus paksa (setelah assignment
-- dilepas), conversation lama tetap kebaca, tapi chat baru di conversation
-- itu tidak bisa jalan sampai admin me-reassign user-nya.
-- ---------------------------------------------------------------------------
ALTER TABLE conversations
  ADD COLUMN IF NOT EXISTS upstream_cookie_id UUID
  REFERENCES upstream_cookies (id) ON DELETE SET NULL;
CREATE INDEX IF NOT EXISTS idx_conversations_upstream_cookie
  ON conversations (upstream_cookie_id);
```

**Yang TIDAK ada di migrasi ini (sengaja):**

- Tidak ada kolom nilai cookie plainteks, tidak ada kolom expiry per-nama
  cookie (header bersifat atomik — satu `expires_at` per baris).
- Tidak ada tabel log pemakaian per cookie yang terpisah — `use_count` +
  `last_used_at` di `upstream_cookies` cukup untuk "lihat pemakaian per
  cookie"; rincian per-request (bila dibutuhkan) bisa dibaca dari
  `messages` (yang sudah mencatat waktu + estimasi token) dan `audit_logs`.
- Aksi admin atas cookie dicatat di `audit_logs` yang sudah ada
  (`action` mis. `cookie.add`, `cookie.replace_header`,
  `cookie.reassign`, `cookie.delete`).

## 4. Enkripsi cookie at rest

- Algoritma: **AES-256-GCM** (crate Rust `aes-gcm`).
- Kunci: env baru **`COOKIE_ENC_KEY`** — 32 byte acak, disimpan sebagai
  base64 di `/etc/aisenpai/backend.env` (mode 600, sama seperti
  `JWT_SECRET`/`OTP_PEPPER`). Dibuat saat install/update oleh installer:
  `openssl rand -base64 32`. **Server menolak start bila env ini tidak ada
  atau bukan 32 byte (saat mode native aktif)** — sama pola dengan
  `MUSE2API_KEY` yang hari ini wajib.
- Per enkripsi: nonce 96-bit acak, disimpan di `cookie_header_nonce`;
  ciphertext (+ tag GCM) di `cookie_header_encrypted`. Dekripsi hanya
  terjadi di dalam proses backend, di memori, saat membangun request
  upstream — tidak pernah ditulis ke log, tidak pernah dikirim ke client.
- **Rotasi kunci** (bila kunci bocor / berkala): di luar scope Module 10 —
  butuh job re-enkripsi (baca semua baris dengan kunci lama, tulis ulang
  dengan kunci baru). Dicatat sebagai pekerjaan lanjutan, bukan blocker.
- **Aturan mask di semua permukaan:**
  - Respons API admin: `label`, `cookie_names`, `status`, `expires_at`,
    `use_count`, `last_used_at`, `last_error`, `affected_users` — TIDAK
    PERNAH ada nilai cookie, potongan nilai, atau prefix nilai.
  - Log backend: bila request upstream gagal, log hanya `cookie_id`,
    `label`, status HTTP, dan potongan pesan error upstream (tanpa header).
  - Dashboard: nama-nama cookie sebagai chip + mask `••••••••` sebagai
    penanda "ada nilai tersimpan" — bukan nilai itu sendiri.
  - Error ke user akhir: pesan generik ("Sesi upstream bermasalah,
    admin sedang memperbaikinya") — tanpa detail cookie.

## 5. Aturan alokasi & lifecycle

### 5.1 Assignment pertama (sekali, saat user pertama kali chat)

```
saat POST /api/chat (atau /v1/chat/completions) dari user login
  yang BELUM punya assignment:
    1. tentukan N dari role efektif: admin -> (tidak ada assignment),
       vip -> 5, free -> 1
    2. ambil cookie status='active' DAN is_guest=false, urutkan
       "paling sedikit pemakai":
       - jumlah assignment yang sudah menunjuk cookie itu (ASC)
       - lalu use_count (ASC), lalu last_used_at (ASC, NULL dulu)
       (cookie tamu TIDAK PERNAH masuk assignment VIP/free — Q2)
    3. ambil N teratas; bila cookie sehat < N, ambil sebanyak yang ada
       (jangan gagal — user tetap bisa chat dengan yang ada)
    4. bila TIDAK ADA cookie sehat sama sekali -> chat gagal 503 dengan
       pesan "Layanan AI belum tersedia, admin sedang menyiapkan sesi"
    5. tulis N baris ke user_cookie_assignments dalam SATU transaksi
       (assigned_by NULL = sistem). Sejak saat ini SET TERKUNCI.
```

- "Paling sedikit pemakai" hanya dinilai **pada momen itu saja**.
  Setelah terkunci, tidak ada penyeimbangan ulang — beban bisa timpang
  seiring waktu; itu konsekuensi yang diterima dari keputusan Rams.
- Bila pool bertambah (admin menambah cookie baru), cookie yang SUDAH
  ADA di set seorang user tidak berubah dan tidak pindah slot. User baru
  mendapat cookie baru itu bila ia sedang paling sedikit pemakainya saat
  assignment mereka. Admin BOLEH menambah assignment manual ke user lama
  dari dashboard (§7).
- **Top-up (jawaban Q5, 8 Des 05:42 WIB).** Pool bisa tumbuh karena Rams
  menambah akun. Bila assignment seorang VIP hanya berisi < 5 cookie
  (karena pool kecil saat assignment dibuat), sistem MENAMBAH
  assignment-nya sampai 5 saat cookie sehat baru tersedia — dicek
  otomatis saat user itu chat berikutnya (sebelum request diproses).
  Top-up HANYA MENAMBAH slot kosong (slot yang belum terisi) dengan
  cookie sehat non-tamu yang paling sedikit pemakainya; cookie yang
  sudah ada di set TIDAK PERNAH diganti atau dipindah slot oleh top-up.
  Aturan yang sama berlaku untuk free yang assignment-nya 0 (mis.
  assignment terakhirnya dilepas admin).
- Slot 1..5 adalah URUTAN FALLBACK (§5.2): bila cookie slot 1 habis/
  mati, conversation pindah ke slot 2, lalu 3, 4, 5. Slot tidak pernah
  diacak ulang.

### 5.2 Pemakaian saat chat (pin per-conversation + fallback berurutan dalam set, D4)

```
saat conversation dibuat:
  free  -> upstream_cookie_id = satu-satunya cookie assignment user
  vip   -> upstream_cookie_id = satu dari 5 cookie user, pilih yang
           paling sedikit pemakainya DI ANTARA KELIMANYA saat itu
           (hitung conversation aktif yang pin ke tiap cookie)
  admin -> upstream_cookie_id = satu dari SELURUH pool sehat (admin
           boleh pakai semua, termasuk cookie tamu), least-loaded
           saat itu (admin tidak terikat assignment)
  tamu  -> upstream_cookie_id = satu dari pool UNASSIGNED yang sehat
           (cookie status='active' yang belum dirujuk assignment
           VIP/free mana pun), least-loaded saat itu; bila pool
           unassigned kosong, pakai cookie khusus tamu
           (is_guest=true) yang sehat

saat request chat masuk:
  cookie = conversations.upstream_cookie_id (SELALU ini, tidak ada
  pemilihan ulang per request)
  kunci mutex cookie itu; bila cookie sedang dipakai request lain,
  antre max 60 detik, lalu gagal 503 "upstream sibuk, coba lagi"
```

**Fallback berurutan di dalam set (jawaban Rams Q1, 8 Des 05:42 WIB).**
Set user TIDAK PERNAH berubah karena fallback — yang berpindah hanya
PIN conversation ke slot berikutnya. Dua pemicu, dua arti yang berbeda:

| Pemicu | Cara deteksi | Arti |
|---|---|---|
| **Token habis** (kuota akun upstream habis) | Teks balasan cocok regex kuota §1.4 ("额度不足\|out of credits\|..." dst.) — balasan itu BUKAN jawaban, melainkan pesan error upstream | Akun upstream kehabisan kuota (biasanya reset mingguan). Cookie ditandai `status='rate_limited'` + `last_error`. |
| **Sesi mati** | `GET /api/session` 401 saat cek sesi (§9.2 langkah 3), atau login gagal di browser | Cookie tidak berlaku lagi (kedaluwarsa/dicabut). Cookie ditandai `status='dead'` + `last_error`. |

Alur fallback (VIP; admin analog dengan pool; tamu analog dengan pool
unassigned → cookie tamu):

```
saat request chat gagal karena pemicu di atas pada cookie pin saat ini:
  1. tandai cookie itu (rate_limited / dead) + last_error
  2. bila BELUM ada chunk SSE yang ter-yield ke client:
       pin conversation maju ke slot berikutnya dalam set user
       (slot+1; VIP: 1→2→3→4→5; free: tidak ada slot berikut)
       UPDATE conversations.upstream_cookie_id (menetap di slot baru —
       pin TIDAK PERNAH kembali otomatis ke slot lama)
       ULANGI request dari awal pada cookie slot baru
       (langkah 3–6 §9.2: cek sesi, buka browser, kirim prompt)
  3. bila SUDAH ada chunk yang ter-yield (jawaban sudah mengalir lalu
     putus di tengah): JANGAN retry — kirim SSE error + akhiri stream
     (retry akan menggandakan jawaban). Request BERIKUTNYA memakai
     slot baru.
  4. bila semua slot dalam set sudah dicoba dan gagal (VIP: ke-5 habis/
     mati; free: satu-satunya habis/mati): request gagal — respons ke
     user: pesan jelas bahwa sesi upstream habis dan admin sedang
     memperbaikinya. User stuck sampai admin bertindak (§5.3).
```

Catatan:

- Fallback TIDAK mengubah set: slot yang sudah dilewati tetap menjadi
  anggota set user (bila cookie itu hidup lagi — mis. kuota reset
  mingguan atau admin ganti header — conversation BARU boleh pin ke
  cookie itu lagi bila least-loaded; pin conversation LAMA tidak
  kembali otomatis).
- Setiap percobaan fallback mengirim ulang prompt dari awal pada cookie
  baru — dari sudut pandang user, request tetap satu jawaban. Percobaan
  yang gagal karena kuota mungkin tetap memakan sedikit kuota akun itu
  (upstream menghitung percobaan kirim); itu konsekuensi yang diterima.
- Free user hanya punya 1 slot → tidak ada fallback; token habis/sesi
  mati langsung berarti request gagal (lihat §5.3).
- Cookie `disabled` manual atau `blocked` (403) diperlakukan sama
  seperti `dead` untuk fallback (pindah slot); bedanya hanya pada status
  yang ditandai dan pesan `last_error`.

### 5.3 Kalau seluruh set habis — user stuck sampai admin bertindak (konsekuensi D3)

Fallback §5.2 adalah garis pertahanan pertama. Bagian ini mengatur apa
yang terjadi bila garis itu habis:

1. Request chat user itu gagal. Respons ke user: pesan jelas bahwa sesi
   upstream habis/bermasalah dan admin sedang memperbaikinya — BUKAN
   error teknis mentah.
2. Health check (§10) menandai cookie `status='dead'` /
   `rate_limited` + `last_error`.
3. **Dashboard wajib menandai dengan jelas (a) cookie mana yang
   mati/habis, dan (b) user mana yang terdampak** — daftar user + jumlah
   conversation yang pin ke cookie itu — supaya admin bisa bertindak.
   (User yang masih punya slot sehat dalam set-nya TIDAK terdampak dan
   TIDAK tampil di daftar ini — mereka sudah fallback diam-diam.)
4. Admin bertindak manual, dua cara (keduanya dari dashboard):
   - **Ganti header cookie** (`PUT /api/admin/cookies/{id}/header`):
     paste header segar dari DevTools → cookie yang sama (id sama)
     hidup lagi → semua user yang di-assign ke cookie itu langsung bisa
     chat lagi tanpa re-assign. Ini cara yang diharapkan paling sering
     (umur `hatch_vml` ~2 hari → re-paste berkala). Perhatian:
     conversation yang sudah fallback ke slot lain TIDAK kembali
     otomatis ke cookie ini — pin menetap di slot baru; conversation
     BARU boleh pin ke cookie ini lagi bila least-loaded.
   - **Re-assign manual** (`POST /api/admin/users/{id}/cookies`):
     pindahkan user ke cookie sehat lain. Dipakai bila cookie itu memang
     tidak bisa diperbarui (akun muse.ai dicabut / diblokir permanen).
5. Sampai admin bertindak, user yang seluruh set-nya habis tetap tidak
   bisa chat. Tidak ada jalan pintas otomatis DI LUAR set — sesuai
   keputusan Rams.

### 5.4 Perubahan role

| Perubahan | Perilaku assignment |
|---|---|
| free → VIP | Tambah assignment sampai 5 (pilih least-loaded sehat saat itu, slot 2..5). Set lama (slot 1) tetap. (Ini juga yang terjadi pada top-up §5.1.) |
| VIP → free (subscription habis) | Assignment tetap tersimpan 5 baris, tapi chat hanya memakai **slot 1**. Selama free, set efektif = {slot 1} saja — bila slot 1 habis/mati, TIDAK ada fallback ke slot 2..5. Bila user naik VIP lagi, set 5 yang sama pulih tanpa pemilihan baru, dan fallback ke seluruh set pulih. |
| VIP dengan < 5 (pool kecil saat assignment) | **Top-up otomatis sampai 5** saat cookie sehat baru tersedia (§5.1) — hanya menambah slot kosong, tidak mengganti yang sudah ada. |
| user → admin | Assignment diabaikan (admin pakai semua cookie). Baris lama tetap tersimpan; bila kembali jadi non-admin, set lama dipakai lagi. |
| admin → free/VIP | Bila belum pernah punya assignment, dibuat saat first chat berikutnya (§5.1). Bila pernah punya, set lama dipakai lagi. |
| User dihapus | Assignment ikut terhapus (`ON DELETE CASCADE` di `user_id`). |

### 5.5 Siklus hidup satu cookie (state machine)

```
active --(GET /api/session 401 / login gagal)--> dead
active --(kuota upstream habis)---------------> rate_limited
active --(403)--------------------------------> blocked
active --(admin nonaktifkan)------------------> disabled
dead / rate_limited / blocked --(admin ganti header + tes lolos)--> active
dead / rate_limited / blocked --(health check lolos sendiri)------> active
   (health check BOLEH menghidupkan lagi cookie yang tadinya rate_limited/
    blocked bila probe berhasil — tapi TIDAK PERNAH menaikkan expires_at
    hanya karena probe berhasil; lihat §1.2)
disabled --(admin aktifkan + tes lolos)-------> active
```

- Cookie `dead`/`rate_limited`/`blocked`/`disabled` tidak pernah dipilih
  untuk assignment baru maupun pin conversation baru.
- Cookie yang di-`disabled` manual tetap menyimpan assignment-nya; user
  yang pin ke cookie itu ikut tidak bisa chat sampai admin mengaktifkan
  lagi / me-reassign — sama perlakuannya dengan `dead` dari sisi user.

## 6. Input cookie dari DevTools — format header utuh

### 6.1 Cara Rams memperoleh cookie (sudah dijawab — bukan pertanyaan terbuka lagi)

1. Login ke muse.ai di browser biasa.
2. Buka DevTools → tab Network (atau Application → Cookies).
3. Salin string header `Cookie:` utuh dari salah satu request ke
   `muse.ai` (atau salin semua cookie dari panel Application).
4. Tempel ke textarea di dashboard admin → simpan.

### 6.2 Input dashboard

- **Satu field teks (textarea) untuk tempelan header utuh.** Admin tidak
  perlu memecah per nama cookie. Boleh ditempel dengan atau tanpa prefix
  `Cookie:` di depannya, dan boleh mengandung baris baru (akan
  dinormalisasi).
- **Opsional:** terima juga JSON daftar cookie (`[{"name": ...,
  "value": ...}, ...]`) bila gampang — server mengubahnya menjadi string
  header kanonis `nama=nilai; nama=nilai` lalu menyimpannya dengan cara
  yang sama. Ini jalan alternatif, bukan jalan utama.
- Tombol: **"Simpan"** (validasi + simpan) dan setelah tersimpan,
  **"Uji"** (cek sesi, §7). Alur yang disarankan: simpan → uji otomatis
  jalan → status tampil.

### 6.3 Parsing & validasi (server-side, saat tambah)

Parsing dilakukan HANYA untuk dua keperluan: validasi saat tambah, dan
tampilan nama di dashboard. Nilai cookie tidak pernah disimpan terpisah.

```
normalisasi:
  - buang prefix "Cookie:" bila ada; gabungkan baris baru menjadi spasi
  - pecah berdasarkan ';' -> potong spasi di tiap segmen
  - tiap segmen harus berbentuk nama=nilai (nama tanpa spasi/'=')
  - nilai boleh mengandung '=' (ambil '=' pertama sebagai pemisah)

validasi minimal (tolak dengan pesan jelas bila gagal):
  - WAJIB ada `hatch_sess` (kredensial login — tanpa ini sesi tidak bisa
    dipakai). Pesan: "Header tidak mengandung cookie sesi hatch_sess.
    Pastikan Anda menyalin header Cookie dari request ke muse.ai setelah
    login."
  - PERINGATAN (bukan penolakan) bila `hatch_vml` atau `hatch_gw` tidak
    ada: "hatch_vml/hatch_gw tidak ditemukan — cookie tetap disimpan,
    tapi umur sesi tidak bisa diestimasi / sesi mungkin tidak stabil."
    (Alasan: muse2api hanya mewajibkan hatch_sess untuk import; tidak
    adanya dua cookie lain belum tentu berarti belum login.)
  - tolak header kosong, tolak segmen tanpa '='.
  - batas panjang: tolak header > 64 KB (tidak wajar untuk header Cookie).

yang disimpan:
  - cookie_header_encrypted = enkripsi string header hasil normalisasi
    (bentuk kanonis "nama=nilai; nama=nilai")
  - cookie_names = daftar nama hasil parse (untuk tampilan)
  - expires_at = estimasi awal: sekarang + 2 hari (anchor hatch_vml,
    §1.3) — diperbarui bila health check menemukan expiry asli
```

### 6.4 Pengiriman ke upstream & penggantian header

- **Saat request ke upstream: kirim header `Cookie:` itu secara verbatim
  (utuh), jangan dirangkai ulang dari cookie satu-per-satu.** Client
  native mendekripsi string header dari DB dan memasangnya apa adanya
  pada `GET /api/session`, `POST /api/hatch/vm/wake`, dan injeksi cookie
  ke Chromium (dipecah hanya di titik injeksi CDP, karena CDP
  `Network.setCookie` bekerja per cookie — tapi string yang disimpan
  tetap satu kesatuan).
- **Rotasi `Set-Cookie` DIIKUTI otomatis (D13, keputusan Rams 8 Des
  07:58 WIB — MEMBALIKKAN aturan lama).** Aturan lama (§6.4 versi
  awal): "tidak ada merge otomatis; health check hanya mencatat
  `rotation_noted_at` sebagai sinyal re-import". Aturan baru: bila
  respons `/api/session` membawa `Set-Cookie`, backend MERGE rotasi
  itu ke header tersimpan (ganti value nama yang sama, tambah nama
  baru, jangan hapus nama lain; penghapusan eksplisit server — value
  kosong + `Expires` lampau / `Max-Age <= 0` — menghapus nama itu),
  enkripsi ulang dengan `COOKIE_ENC_KEY`, lalu simpan
  (`services/native/rotation.rs`, §16). Polanya meniru
  `renew_session_http` muse2api: TIDAK ADA endpoint `/refresh`
  terpisah — renewal-nya adalah `GET /api/session` itu sendiri.
  Panen `Set-Cookie` DULU, sebelum menilai status workspace:
  respons HTTP 200 non-"assigned" pun rotasinya tetap disimpan.
  Respons non-2xx (401/403) TIDAK PERNAH di-merge (bisa membawa
  `Set-Cookie` penghapus yang merusak header tersimpan). Throttle:
  cookie `active` yang baru di-renew <10 menit lalu tidak di-renew
  lagi (keepalive muse2api jalan tiap 15 menit, jadi throttle ini
  praktis hanya menahan ketukan manual "Uji sesi"/"Refresh sesi"
  yang beruntun). `expires_at` hanya digeser oleh expiry `hatch_vml`
  hasil rotasi yang lebih lambat dari yang tersimpan — expiry cookie
  lain (mis. `hatch_gw` +1 tahun) TIDAK BOLEH menggelembungkan
  estimasi umur sesi. Nilai +48 jam (`hatch_vml`) / +30 hari
  (`hatch_sess`) / +1 tahun (`hatch_gw`) dari docstring muse2api
  adalah nilai yang DIKEMBALIKAN server sebagai atribut `Expires`,
  BUKAN konstanta untuk di-hardcode — kode hanya membaca atribut
  yang diterima. Log/audit hanya nama cookie + delta expiry, tanpa
  nilai cookie. Rotasi diterapkan dari health check tiap 15 menit
  dan dari endpoint uji sesi / refresh sesi (satu helper bersama).
- **Bila satu cookie di dalam header kedaluwarsa: admin mengganti
  SELURUH header itu (tulis ulang), bukan per cookie.** Form "Ganti
  header" = textarea yang sama seperti tambah; submit menimpa blob
  terenkripsi + `cookie_names` + me-reset anchor expiry (sekarang +
  2 hari) + status kembali `active` (setelah tes lolos). Semua assignment
  dan pin conversation yang menunjuk cookie itu (id sama) langsung hidup
  lagi — tidak perlu re-assign.

## 7. Endpoint admin baru

Semua di bawah `/api/admin/*`, memakai extractor `AdminUser` yang sudah
ada (token tidak ada/tidak valid → 401, bukan admin → 403). Semua aksi
tulis dicatat ke `audit_logs`. Semua respons **tidak pernah** mengandung
nilai cookie (hanya `label`, `cookie_names`, mask `••••••••`, status,
statistik).

| Method & path | Fungsi | Body / respons penting |
|---|---|---|
| `POST /api/admin/cookies` | Tambah cookie (header utuh atau JSON — §6.2). Validasi §6.3; simpan terenkripsi; jalankan uji sesi awal (HTTP `GET /api/session`) lalu kembalikan status. | Body: `{label, cookie_header, is_guest?}` atau `{label, cookies_json, is_guest?}`. `is_guest=true` menandai cookie khusus public/tamu (Q2) — cookie tamu tidak pernah masuk assignment VIP/free. Respons: `{id, label, is_guest, cookie_names, status, expires_at}` + `warnings[]` (mis. `hatch_vml` tidak ada). Error 422 + pesan jelas bila `hatch_sess` tidak ada. |
| `GET /api/admin/cookies` | List + status semua cookie. | Tiap item: `{id, label, is_guest, cookie_names, status, expires_at, use_count, last_used_at, last_checked_at, last_error, assigned_users_count, pinned_conversations_count}`. |
| `GET /api/admin/cookies/{id}` | Detail satu cookie. | Seperti list + `affected_users[]` (`{user_id, email, role}`) + conversation yang pin ke cookie ini + riwayat `last_error`. |
| `PATCH /api/admin/cookies/{id}` | Ubah label / aktif-nonaktifkan (`status: disabled` ↔ `active`, butuh tes lolos untuk mengaktifkan lagi) / tandai cookie tamu (`is_guest: true/false`). | 409 bila cookie sedang dipakai request yang berjalan. Mengubah `is_guest` tidak memengaruhi conversation tamu yang sudah pin ke cookie itu; cookie yang dijadikan tamu tidak lagi dipilih untuk assignment VIP/free baru. |
| `PUT /api/admin/cookies/{id}/header` | **Ganti seluruh header** (tulis ulang, §6.4). | Body: `{cookie_header}` (atau `cookies_json`). Validasi sama seperti tambah; reset anchor expiry; status → `active` setelah tes lolos. |
| `DELETE /api/admin/cookies/{id}` | Hapus cookie. | **Ditolak 409** bila masih ada assignment atau conversation yang pin ke cookie ini (admin harus re-assign dulu — ini menjaga `ON DELETE RESTRICT`). Hapus hanya bila sudah tidak dirujuk. Alternatif yang ditolak: hapus paksa + assignment menggantung (akan membuat user tidak bisa chat tanpa jejak yang jelas). |
| `POST /api/admin/cookies/{id}/test` | Uji sesi (cepat, HTTP saja): `GET /api/session` + bila perlu `POST /api/hatch/vm/wake`. | Respons: `{ok, vm_state, status_baru, detail}`. Tidak membuka browser. |
| `POST /api/admin/cookies/{id}/test-chat` | Uji chat penuh via browser (kirim prompt "ping", tunggu token pertama, timeout 60 dtk). | Respons: `{ok, first_token_ms, snippet}` atau error. Memakai satu slot semaphore global. |
| `GET /api/admin/cookies/{id}/usage` | Cek sisa token/kuota upstream cookie ini (probe Server Action RSC, §15). | Respons: `{cookie_id, label, status, usage: {status: sufficient \| exhausted \| unknown, subscription_type, tier{...}, usage{...}, topupBalance, topupTotal, topupRowValueLabel, note}}` — angka MENTAH apa adanya. `unknown` = bentuk respons tak dikenal, BUKAN vonis mati; tidak mengubah status cookie. |
| `POST /api/admin/cookies/{id}/refresh` | Paksa pembaruan sesi sekarang (`/api/session` + wake bila perlu). | Respons status baru. |
| `GET /api/admin/users/{id}/cookies` | Lihat assignment (set tetap) satu user. | `{user_id, email, role, cookies: [{cookie_id, label, slot, status, assigned_at}]}`. |
| `POST /api/admin/users/{id}/cookies` | **Re-assign manual / tambah assignment** (satu-satunya cara assignment berubah). | Body: `{cookie_id, slot?}`. Validasi: cookie harus `active`; slot 1..5; user VIP max 5, free max 1 (bila penuh, admin harus melepas dulu). |
| `DELETE /api/admin/users/{id}/cookies/{cookie_id}` | Lepas satu assignment. | Bila itu assignment TERAKHIR user, assignment baru dibuat otomatis saat user itu chat berikutnya (§5.1). Dipakai sebelum menghapus cookie atau memindahkan user. |
| `GET /api/admin/cookies/{id}/users` | Daftar user terdampak satu cookie (dipakai dashboard menandai dampak). | `{users: [{user_id, email, role, pinned_conversations}]}`. |

**Yang TIDAK dibuat:** endpoint rotasi otomatis, endpoint re-assign
massal otomatis, endpoint import batch dari file — semuanya bertentangan
dengan D3/D5. Bila nanti dibutuhkan, itu keputusan baru dari Rams.

## 8. Perubahan dashboard admin-web (halaman kelola cookie)

Halaman baru **"Cookie Upstream"** di admin-web (SvelteKit, proyek
`aisenpai-admin` terpisah — tetap hosting terpisah dari web client).
Mengikuti preferensi UI Rams: tombol aksi satu baris rata tengah yang
bisa digeser ke samping (bukan menumpuk vertikal); sakelar geser ala
Tokopay untuk tampil/sembunyi (ON = aktif); tabel pendek, konten panjang
pindah ke halaman detail.

- **Form tambah cookie:** field label + checkbox "Cookie khusus public/tamu" (`is_guest` — Q2) + textarea besar untuk tempelan
  header utuh (+ link "cara menyalin dari DevTools" — langkah §6.1) +
  tombol "Simpan & Uji". Validasi client-side ringan (cek ada teks
  `hatch_sess=` di dalam tempelan — hanya peringatan dini; validasi
  sebenarnya di server). Pesan error server ditampilkan apa adanya
  (mis. "tidak mengandung hatch_sess").
- **Tabel cookie:** kolom Label | Tamu (badge "Tamu" bila `is_guest`) |
  Status (badge: Aktif/Mati/Rate-limited/Diblokir/Nonaktif) | Cookie
  (chip nama-nama) | Kedaluwarsa (hitung mundur, merah bila < 12 jam) |
  Pemakaian (`use_count`) | Terakhir dipakai | User terdampak (badge
  merah + angka bila > 0) | Aksi (satu baris: Uji, Ganti header,
  Nonaktifkan, Hapus). Baris cookie mati diberi latar merah muda supaya
  langsung kelihatan. VIP dengan assignment < 5 tampil dengan penanda
  "menunggu top-up" sampai pool bertambah (§5.1).
- **Detail per cookie (klik baris):** daftar user terdampak (email +
  role + jumlah conversation yang pin) + tombol "Re-assign" per user +
  tombol "Ganti header" + `last_error` + tombol "Uji chat".
- **Section "User terdampak"** (di atas tabel bila ada cookie mati):
  daftar user yang cookienya mati + tombol re-assign cepat. Ini
  pemenuhan eksplisit klarifikasi Rams: dashboard harus menandai cookie
  mana yang mati + user mana yang terdampak.
- **Detail per user (dari halaman Users yang sudah ada):** tambah blok
  "Cookie upstream" — daftar assignment user (slot + label + status
  cookie) + tombol tambah/lepas assignment (memakai endpoint §7).
- **Tidak pernah menampilkan nilai cookie** — di form pun, setelah
  tersimpan, textarea "Ganti header" selalu kosong (bukan terisi nilai
  lama); admin selalu paste ulang dari DevTools.

## 9. Perubahan chat flow (client Rust native)

### 9.1 Modul baru

```
backend/src/services/
  upstream.rs            -- DIPERTAHANKAN sebagai trait + dispatch:
                          --   trait UpstreamClient { chat_stream(...), chat_once(...) }
                          --   Muse2ApiClient (implementasi lama, dipakai bila
                          --   UPSTREAM_MODE=muse2api)
                          --   NativeClient (implementasi baru, UPSTREAM_MODE=native)
  native/
    mod.rs               -- NativeClient: resolve cookie -> kirim prompt -> SSE
    browser.rs           -- manajemen Chromium (chromiumoxide): satu browser,
                          --   halaman per request, injeksi cookie, kirim prompt,
                          --   polling bubble (§1.4)
    session.rs           -- GET /api/session + POST /api/hatch/vm/wake (§1.2),
                          --   cache pembaruan >10 menit, dekripsi header
    prompt.rs            -- pelipatan messages[] -> satu string (§1.5)
    cookies.rs           -- enkripsi/dekripsi AES-256-GCM (§4), parse header
                          --   (nama saja), validasi hatch_sess (§6.3)
    pool.rs              -- mutex per cookie, semaphore global, assignment
                          --   tetap + pin per-conversation + fallback
                          --   berurutan dalam set (§5)
    health.rs            -- background task health check tiap 15 menit (§10)
```

### 9.2 Alur request chat (mode native)

```
POST /api/chat (tidak berubah) / POST /v1/chat/completions (tidak berubah)
  -> resolve caller, validasi model/pesan, cek kuota (tidak berubah)
  -> conversation dibuat / dilanjutkan; BILA conversation baru:
       pin upstream_cookie_id (§5.2)
  -> NativeClient::chat_stream(cookie_id, prompt_terlipat):
       1. dekripsi header cookie (dari DB, di memori saja)
       2. kunci mutex cookie (antre max 60 dtk)
       3. pastikan sesi: bila >10 menit sejak pembaruan terakhir,
          GET /api/session (+ wake bila perlu). 401 -> tandai cookie
          'dead', lepas mutex, FALLBACK ke slot berikutnya dalam set
          (§5.2) — ulangi dari langkah 3 pada cookie baru; bila set
          habis, gagalkan request (pesan §5.3).
       4. browser: navigasi ke thread tersimpan (`/thread/<id>` dari
          `conversations.upstream_thread_id`, D14) bila ada, atau
          `/thread/new` bila belum ada / thread hilang; injeksi cookie;
          tangkap id thread dari URL hasil navigasi dan simpan ke DB
          segera (sebelum streaming); isi prompt — HANYA turn user baru
          verbatim bila melanjutkan thread, lipatan `prompt.rs` bila
          thread baru — lalu klik Send (atau fallback Enter)
       5. polling bubble tiap 60 ms -> delta teks -> ubah ke chunk SSE
          OpenAI (bentuk SAMA seperti muse2api: delta role dulu,
          lalu delta content, lalu finish_reason stop, lalu [DONE]);
          polling juga membaca `<img>` di bubble asisten terakhir
          (D14, §9.5)
       6. deteksi error dari teks/DOM (§1.4): kuota (teks cocok regex)
          -> tandai cookie 'rate_limited'; bila BELUM ada chunk
          ter-yield, FALLBACK ke slot berikutnya dan ulangi request
          dari langkah 3; bila SUDAH ada chunk, akhiri stream dengan
          SSE error (request berikutnya memakai slot baru); bila set
          habis, error 429. stuck/timeout -> 504; refusal -> teruskan
          teks apa adanya (bukan error sistem)
       7. lepas mutex; update last_used_at + use_count
  -> route meneruskan SSE ke client (tidak berubah), menyimpan pesan
     asisten + usage estimasi (tidak berubah)
```

### 9.3 Yang tetap sama

- Kontrak `POST /api/chat` (request/response, event SSE `meta` +
  `data:` + `[DONE]`, `conversation_id`) dan `POST /v1/chat/completions`.
- Estimasi token (1/CJK, 1/4 karakter lain) dan agregasi kuota mingguan
  di `user_token_usage_weekly` (kolom `total_tokens`).
- Batas free (4.000 karakter/pesan, 50 pesan/conversation), jatah tamu
  (5 chat/30 menit), auth JWT/API key, dan semua route lain.
- Model yang tersedia: hanya `muse-spark` (`upstream_model` `muse-chat`
  tidak lagi dikirim ke mana pun — kolom DB tetap ada untuk kompatibilitas,
  nilainya tidak dipakai mode native).

### 9.4 Yang berubah

- `services/upstream.rs`: dari klien HTTP muse2api menjadi trait +
  dua implementasi (dispatch lewat `UPSTREAM_MODE`).
- `config.rs`: `MUSE2API_BASE_URL`/`MUSE2API_KEY` menjadi opsional
  (hanya wajib bila `UPSTREAM_MODE=muse2api`); env baru §11.
- Pelipatan prompt pindah dari muse2api ke `native/prompt.rs` (D12).
- Model timeout: dari satu timeout reqwest 55 detik menjadi deadline
  token pertama 40 dtk + idle 60 dtk + absolut 300 dtk (default muse2api)
  — angka final diputuskan saat implementasi; streaming panjang tidak
  boleh terpotong timeout tunggal.
- Error mapping menjadi eksplisit (sebelumnya semua non-2xx upstream
  menjadi `AppError::Internal` generik):

| Kondisi native | Respons ke client |
|---|---|
| Cookie `dead` (401 sesi) | 502 + pesan "Sesi upstream bermasalah, admin sedang memperbaikinya" + tandai cookie `dead` + fallback ke slot berikutnya (§5.2) |
| Kuota upstream habis | 429 + pesan kuota + fallback ke slot berikutnya (§5.2) |
| Seluruh slot dalam set habis (VIP ke-5 / free satu-satunya / tamu tanpa cookie) | 429 (kuota) atau 502 (sesi) + pesan "Sesi upstream habis, admin sedang memperbaikinya" — user stuck sampai admin bertindak (§5.3) |
| Cookie sibuk (antre > 60 dtk) | 503 + "upstream sibuk, coba lagi" |
| Tidak ada cookie sehat saat assignment | 503 + "Layanan AI belum tersedia" |
| Timeout / stuck / VM gagal bangun | 504 + pesan timeout |
| Error lain | 502 generik |

- **Kebutuhan VPS:** Chromium harus terinstal di VPS (installer
  menambahkan paket `chromium` via apt) + RAM. muse2api mencatat satu
  browser ~600 MB idle, ~870 MB puncak. RAM VPS Rams bebas 6 GB
  (jawaban Q4, 8 Des 05:42 WIB) — Chromium + backend + Postgres muat
  nyaman; `NATIVE_CONCURRENCY` awal 4 (§11).

### 9.5 Persistensi thread + gambar balasan asisten (D14)

Diimplementasikan 8 Des ~10:39–11:00 WIB, lokal saja (BELUM di-push,
BELUM di-deploy — produksi masih mode muse2api, jadi efeknya baru
terlihat setelah trial mode native + "Uji chat" lolos).

- **Skema:** migrasi 0005 (`backend/migrations/0005_thread_sync.sql`,
  + `backend/schema.sql`): `conversations.upstream_thread_id TEXT`
  nullable. Installer sudah me-loop `backend/migrations/*.sql`
  (langkah 6b) — tidak ada perubahan installer. Jumlah tabel tetap 19
  (kolom, bukan tabel); diuji di PG16 sementara: fresh (schema +
  0001→0005) = 19 tabel + kolom ada; DB lama (kolom di-drop) + apply
  0005 dua kali = kolom kembali + idempoten.
- **Alur thread:** `ChatContext` membawa `conversation_id`; client
  native membaca id tersimpan (`resolve_plan`) dan membuka
  `https://muse.ai/thread/<id>` (helper `thread_url_for` /
  `thread_id_from_url` di `browser.rs`). Id thread dikirim ke route
  lewat event `BrowserEvent::ThreadResolved` dan disimpan segera
  (`set_conversation_thread_id`) — sebelum streaming dimulai — supaya
  fallback percobaan berikutnya memakai id terbaru. Thread hilang
  (redirect ke `/thread/new`) → prompt kembali ke lipatan + id
  diperbarui ke thread baru. `/v1` (tanpa conversation) dan "Uji chat"
  tetap thread baru per request.
- **Gambar:** `POLL_JS` mengembalikan `images` (src absolut dari
  `<img>` di bubble asisten terakhir); saat selesai, gambar diunduh
  di konteks browser (`fetch` + `credentials:'include'` untuk `https`/
  `blob:`, parse langsung untuk `data:`), MIME di-sniff ulang dari
  byte (harus `image/*`), maks 10 MB/gambar + maks 5/balasan, dedupe
  per src; disimpan lewat service uploads yang sama (`kind=image`,
  owner = user/tamu chat itu) lalu ditautkan ke pesan asisten
  (`attach_assistant_images` di `routes/chat.rs`, non-stream + stream
  background task). Kegagalan/oversize di-skip + warn-log, tidak
  pernah menggagalkan chat. SSE teks tidak berubah.
- **Web:** galeri lampiran di `ChatRoom.svelte` diekstrak ke snippet
  `attGallery(atts)` dan dirender di cabang pesan user DAN asisten
  (sebelumnya hanya user). `attachmentSrc` sudah menangani tamu
  (`?device=`) untuk semua pesan. Diverifikasi Playwright mock 12/12
  (`aisenpai-assistant-gallery-check.js`): galeri asisten tampil +
  src benar + gambar termuat, teks tetap di bawah galeri, regresi
  galeri user, lightbox + Escape, 390px + 1280px overflowX=false.
- **E2E backend:** `native_e2e_mock` bagian 4 (mock thread + `<img>`):
  pesan ke-2 di percakapan yang sama memakai ulang `/thread/<id>`
  yang sama (`/thread/new` tidak dikunjungi lagi) dan prompt-nya
  hanya turn baru verbatim; 3 gambar tersimpan + tertaut + muncul di
  payload conversation; thread tersimpan yang hilang (`hilang-*`
  → 302 ke `/thread/new`) → fallback thread baru + id diperbarui.
  Full suite: `cargo test` 75/75 (paralel, TMPDIR=/tmp),
  `cargo check` 0 error 0 warning.

## 10. Health check & keepalive (background task)

- Task Tokio dengan interval **15 menit** (sama seperti keepalive
  muse2api), jalan terus selama server hidup (mode native saja).
- Per cookie `status IN ('active','rate_limited','blocked')` (tidak
  untuk `disabled` dan tidak untuk `dead` yang sudah ditandai — `dead`
  hanya hidup lagi lewat ganti header manual atau tes manual lolos;
  `rate_limited`/`blocked` boleh pulih sendiri bila probe lolos):
  1. `GET /api/session` dengan header verbatim (§1.2).
  2. 200 + `status == "assigned"` → `status='active'`,
     `last_checked_at=now()`; bila ada `vm_id` dan `vm_state` bukan
     `RUNNING`/`DISABLED` → `POST /api/hatch/vm/wake` + verifikasi ulang.
  3. 401 → `status='dead'`, `last_error` terisi (dashboard + user
     terdampak langsung kelihatan).
  4. 403 → `status='blocked'`; pola kuota → `status='rate_limited'`.
  5. Bila respons membawa `Set-Cookie` → MERGE rotasi ke header
     tersimpan (§6.4, D13, §16): ganti value nama yang sama, tambah
     nama baru, nama lain utuh; `rotation_noted_at=now()` +
     `last_rotation_names` diperbarui. Merge untuk SEMUA respons
     HTTP 200 (panen sebelum menilai status workspace); respons
     non-2xx tidak pernah di-merge. Throttle <10 menit untuk cookie
     `active`.
- **Tidak pernah menaikkan `expires_at` hanya karena probe berhasil**
  (§1.2). `expires_at` hanya berubah bila: (a) admin mengganti header
  (reset ke sekarang + 2 hari), (b) rotasi `Set-Cookie` membawa
  expiry `hatch_vml` yang lebih lambat dari yang tersimpan (§16),
  atau (c) health check membaca expiry asli yang lebih baru dari
  cookie yang dikembalikan browser (bila implementasi membaca balik
  cookie dari CDP — opsional fase 2).
- Cookie yang `expires_at` < sekarang + 6 jam tampil dengan lencana
  peringatan "segera kedaluwarsa" di dashboard (daftar + detail) dan
  dicatat SATU audit log `cookie.expiry_soon` saat pertama kali masuk
  jendela <6 jam (dijaga `expiry_warned_at`; direset bila header
  diganti utuh atau rotasi memperpanjang expiry keluar jendela).
  Ambang 6 jam adalah keputusan 8 Des 07:58 WIB — desain awal memakai
  12 jam. Saat cookie mati (transisi ke `dead`), dicatat SATU audit
  log `cookie.dead`. Tidak ada kanal notifikasi baru (Telegram/email)
  — pengingat hidup di dashboard + audit log.

## 11. Perubahan config / env

| Variabel | Status |
|---|---|
| `MUSE2API_BASE_URL` | Tetap selama fase dual-path; **dicabut setelah cutover** (§12 fase 5). |
| `MUSE2API_KEY` | Tetap selama fase dual-path; **dicabut setelah cutover**. Selama dual-path, hanya wajib bila `UPSTREAM_MODE=muse2api`. |
| `UPSTREAM_MODE` | **BARU.** `muse2api` (default) atau `native`. Satu-satunya saklar cutover. |
| `COOKIE_ENC_KEY` | **BARU, wajib saat mode native.** Base64 32 byte; dibuat installer (`openssl rand -base64 32`), disimpan di `/etc/aisenpai/backend.env` mode 600. |
| `NATIVE_CHROMIUM_PATH` | BARU, opsional (default auto-detect: `google-chrome`, `chromium`, cache Playwright). |
| `NATIVE_CDP_PORT` | Direncanakan di desain awal; **TIDAK diimplementasikan di Fase 2** (satu browser per request, port CDP dipilih Chromium sendiri). |
| `NATIVE_CHAT_TIMEOUT_SECS` | BARU, opsional (default 300, min 60). |
| `NATIVE_FIRST_TOKEN_TIMEOUT_SECS` | BARU, opsional (default 40, min 5). |
| `NATIVE_CONCURRENCY` | BARU, opsional (default 4 — semaphore global; RAM VPS bebas 6 GB, jawaban Q4 8 Des 05:42 WIB). |
| `NATIVE_KEEPALIVE_INTERVAL_SECS` | Direncanakan di desain awal; **TIDAK diimplementasikan** — health check memakai konstanta internal 15 menit (`HEALTH_CHECK_INTERVAL_SECS`). |
| `MUSE_TOKEN_PROBE_URL` | BARU (Fase 2), opsional — override URL probe sisa token, HANYA untuk tes mock lokal; kosong = produksi `https://muse.ai/` (§15). |
| `MUSE_CHAT_URL` / `MUSE_SESSION_URL` / `MUSE_WAKE_URL` | BARU (Fase 1–2), opsional — override URL muse.ai, HANYA untuk tes mock lokal; kosong = produksi. |

Perubahan installer (`deploy/install-vps.sh`): pasang Google Chrome
`.deb` resmi (Ubuntu 24.04 tidak menyediakan chromium `.deb` —
dialihkan ke snap; langkah non-fatal, gagal → peringatan saja),
hasilkan `COOKIE_ENC_KEY` bila belum ada (jangan menimpa yang sudah ada
— kunci lama dibutuhkan untuk mendekripsi cookie yang tersimpan!),
tulis `UPSTREAM_MODE=muse2api` sebagai default awal.

## 12. Rencana migrasi bertahap

**Fase 0 — Riset (selesai).** Dokumen ini. Tidak ada kode berubah.

**Fase 1 — Fondasi tanpa mengubah chat flow.**
Migrasi 0002 + enkripsi (§3–§4) + endpoint admin (§7) + halaman
dashboard (§8). `UPSTREAM_MODE` tetap `muse2api`; chat masih lewat
muse2api eksternal. Rams bisa mulai menambah cookie dari dashboard dan
melihat statusnya (health check jalan dalam mode "amati saja" — probe
`/api/session` tanpa dipakai chat).

**Fase 2 — Native client di samping path lama. ✅ SELESAI (implementasi
lokal 8 Des ~07:30 WIB, BELUM di-push, BELUM deploy — verifikasi lokal
saja, lihat `docs/05-code-structure.md` butir 17).**
Modul `services/native/*` (§9.1) + Chromium di VPS (installer) +
probe sisa token (§15). `UPSTREAM_MODE=native` hanya diuji di
environment dev / dengan cookie uji (akun muse.ai khusus tes, bukan
akun produksi). Cookie akun tes tersedia banyak (jawaban Rams Q6,
8 Des 05:42 WIB) — Fase 2 tidak terblokir soal cookie tes. Chat diuji:
prompt pendek, prompt panjang, multi-turn (histori dilipat), stream
terputus di tengah (client disconnect → pesan parsial tersimpan),
error cookie mati (401 buatan), antrean 2 request ke cookie yang sama.
Yang sudah terbukti lokal (mock, bukan live): health check + probe
token + chat tamu streaming. Yang MASIH menunggu deploy VPS + cookie
tes Rams: chat native live, probe token live (tanpa state tree), uji
`test-chat` live.

**Fase 3 — Uji paralel terbatas.**
`UPSTREAM_MODE=native` di VPS produksi tapi hanya untuk admin (flag
per-role: admin memakai native, user lain tetap muse2api) — atau
jendela uji terjadwal. Bandingkan: tingkat sukses chat, latency token
pertama, bentuk SSE (harus identik dengan muse2api), dan tidak ada
kebocoran cookie di log.

**Fase 4 — Cutover.**
`UPSTREAM_MODE=native` menjadi default di env produksi. Setelah
cutover diputuskan stabil, service muse2api lama DIMATIKAN (jawaban
Rams Q8, 8 Des 05:42 WIB — tidak disimpan sebagai cadangan). SEBELUM
dimatikan, simpan dulu yang dibutuhkan untuk rollback (lihat catatan
rollback di bawah) — setelah dimatikan, rollback tidak lagi sekadar
balik env.

**Fase 5 — Cabut muse2api.**
Service muse2api sudah dimatikan di akhir Fase 4 (Q8). Fase 5: hapus
`MUSE2API_*` dari env + config, hapus `Muse2ApiClient`, hapus
dokumentasi muse2api dari docs, dan cabut/decommission instalasi
muse2api di VPS lama (`muse2api.app-premium.my.id` / raymuse — mana
yang masih dipakai produksi saat itu).

**Kriteria "siap cutover" (semua harus terpenuhi):**

1. 50+ chat uji berturut-turut di mode native tanpa gagal (campuran
   pendek/panjang/multi-turn).
2. Token pertama < 40 dtk pada ≥ 95% request; tidak ada request yang
   menggantung melewati timeout absolut 300 dtk tanpa error yang jelas.
3. SSE yang diterima web client identik bentuknya dengan mode muse2api
   (role delta pertama, delta content, `finish_reason: stop`, `[DONE]`).
4. Cookie mati terdeteksi health check < 15 menit dan tampil di
   dashboard beserta user terdampak; ganti header dari dashboard
   menghidupkan lagi cookie itu.
5. Dua request bersamaan ke satu cookie mengantre dengan benar (tidak
   ada interleaving jawaban antar user).
6. Tidak ada nilai cookie di log server selama seluruh pengujian
   (grep log untuk potongan header — harus nol).
7. Rollback teruji: balik `UPSTREAM_MODE=muse2api` + restart →
   chat jalan lagi lewat path lama. (Diuji selama Fase 4, saat service
   lama masih jalan; setelah Fase 5, rollback = install ulang — lihat
   catatan rollback di bawah.)

**Rollback:** selama service muse2api lama MASIH JALAN (Fase 1–4),
rollback = ubah `UPSTREAM_MODE` kembali ke `muse2api` + restart
service. Assignment cookie dan data 0002 tidak mengganggu path lama
(path lama tidak membaca tabel baru). SETELAH service lama dimatikan/
dihapus (Fase 5), rollback TIDAK LAGI sekadar balik env — rollback =
install ulang muse2api dari repo (`devcoderama/muse2api`) + pulihkan
config-nya, baru balik `UPSTREAM_MODE`. Karena itu SEBELUM mematikan
service lama, simpan: (a) file env muse2api (berisi kunci dan
konfigurasi service itu) di tempat aman di luar server yang dimatikan,
(b) catatan cara install/upgrade service itu (repo + perintah installer
+ domain yang dilayani), (c) snapshot/panduan port + reverse proxy-nya.
Kriteria "siap cutover" no. 7 (rollback teruji) HARUS diuji SEBELUM
Fase 5 — yaitu saat service lama masih jalan.

## 13. Risiko & batasan

1. **Umur cookie pendek.** `hatch_vml` ~2 hari dan (menurut pengukuran
   muse2api) tidak diperpanjang pemakaian. Admin harus re-paste header
   secara rutin — ini beban operasional permanen sampai terbukti
   pembaruan `/api/session` memperpanjangnya (Q3 — eksperimen
   auto-rotasi §16 kini berjalan; bukti live yang ditunggu: apakah
   `expires_at` cookie muse1 geser maju dari 10 Des 07.01 setelah
   deploy). Dashboard memberi peringatan kedaluwarsa (§10) untuk
   mengurangi kejutan.
2. **Browser automation rapuh.** Selector DOM muse.ai
   (`hatch-composer-send-button`, class bubble, placeholder textarea)
   bisa berubah sewaktu-waktu tanpa pemberitahuan → chat gagal massal.
   Mitigasi: health check + test-chat dari dashboard langsung ketahuan;
   rollback ke muse2api selalu tersedia sampai fase 5.
3. **Satu cookie = satu request bersamaan.** Saat ramai, user mengantre
   (max 60 dtk). VIP dengan 5 cookie punya paralelisme lebih; free
   dengan 1 cookie tidak. Ini konsekuensi arsitektur upstream, bukan
   bug — tapi ekspektasi harus dijaga.
4. **Fallback hanya di dalam set — tidak ada fallback DI LUAR set (by
   design).** VIP yang seluruh 5 slot-nya habis, atau free yang 1
   cookie-nya habis, stuck sampai admin bertindak. Ini keputusan Rams
   (§5.2–§5.3, jawaban Q1), bukan kekurangan yang boleh "diperbaiki
   diam-diam" — bila Rams berubah pikiran, itu perubahan desain, bukan
   bugfix.
5. **RAM Chromium di VPS.** Satu browser ~600–870 MB. RAM VPS bebas
   6 GB (jawaban Q4, 8 Des 05:42 WIB) — `NATIVE_CONCURRENCY` awal 4
   masih menyisakan ruang untuk backend + Postgres; jangan menaikkan
   di atas 4 tanpa mengukur RAM lagi.
6. **Tidak ada tool/function calling** dan **usage tetap estimasi** —
   batasan upstream yang diwarisi (§1.10).
7. **Rotasi `Set-Cookie` kini diikuti (§6.4, D13, §16)** — risiko
   lama ("rotasi yang tidak diikuti bisa membuat sesi mati lebih
   cepat") sudah ditutup dengan auto-merge. Risiko sisanya: bila
   server TIDAK pernah memberi `hatch_vml` baru, `expires_at` tidak
   bergerak dan admin tetap harus re-paste tiap ~2 hari (Q3) — data
   rotasi yang tercatat (`last_rotation_names`, log nama + delta
   expiry, audit `cookie.expiry_soon`/`cookie.dead`) adalah yang
   akan menjawabnya.

## 14. Pertanyaan terbuka untuk Rams

> Pertanyaan format cookie (header utuh vs JSON vs per-nama) SUDAH
> DIJAWAB Rams 8 Des 05:31 WIB — DevTools, paste string header `Cookie:`
> utuh — dan dicoret dari daftar ini. Q1, Q2, Q4, Q5, Q6, Q7, Q8 SUDAH
> DIJAWAB Rams 8 Des 05:42 WIB (ditandai ✅ di bawah). Yang masih
> terbuka hanya Q3 (butuh uji live) dan Q9 (scope nanti).

- **Q1 — Pemakaian 5 cookie VIP. ✅ DIJAWAB 8 Des 05:42 WIB.** VIP
  dapat 5 cookie untuk dipakai supaya sesi tidak kecampur; saat token
  salah satu cookie habis, FALLBACK ke cookie selanjutnya DALAM set 5
  itu, sampai cookie ke-5. Desain diperbarui (§5.2, D3/D4): fallback
  BERURUTAN slot 1→2→3→4→5, pin menetap di slot baru, set tidak pernah
  berubah; bila ke-5 habis/mati semua, user stuck sampai admin bertindak.
- **Q2 — Tamu. ✅ DIJAWAB 8 Des 05:42 WIB.** Tamu memakai cookie yang
  MASIH BELUM DIPAKAI VIP/free (pool unassigned, pin per-conversation);
  kalau tidak ada cookie tersedia, pakai cookie khusus public/tamu
  (`is_guest=true`, §3, D10). Cookie tamu tidak pernah masuk assignment
  VIP/free.
- **Q3 — Apakah `/api/session` memperpanjang umur cookie?**
  Docstring muse2api bilang `hatch_vml` +48 jam tiap pembaruan, tapi
  pengukuran di kode yang sama bilang expiry TIDAK bergerak. Ini
  menentukan apakah admin harus re-paste tiap ~2 hari atau lebih
  jarang. **Eksperimen DIIMPLEMENTASIKAN lokal (8 Des ~08:15 WIB, §16, D13) — belum deploy, jadi belum BERJALAN live:**
  backend mengikuti rotasi `Set-Cookie` otomatis dan mencatat
  `expires_at` lama vs baru di log + `last_rotation_names` di DB.
  Bukti live yang ditunggu sesudah deploy: apakah `expires_at`
  cookie muse1 geser maju dari 10 Des 07.01. Bila geser — vml
  diperpanjang `/api/session`, re-paste jadi jarang. Bila tidak
  geser — di akun itu `/api/session` tidak memperpanjang vml, admin
  tetap re-paste tiap ~2 hari. Jangan simpulkan sebelum data live
  masuk. Terkait: rotasi `Set-Cookie` dari respons `/api/session`
  SUDAH diikuti otomatis (§6.4) — pertanyaan yang tersisa hanya
  apakah rotasi itu membawa `hatch_vml` baru.
- **Q4 — RAM VPS. ✅ DIJAWAB 8 Des 05:42 WIB.** RAM VPS masih lega
  6 GB. Chromium (~600–870 MB) + backend + Postgres muat nyaman;
  `NATIVE_CONCURRENCY` awal 4 (§11, D6).
- **Q5 — Berapa akun muse.ai yang Rams siapkan? ✅ DIJAWAB 8 Des
  05:42 WIB.** Bisa banyak, tergantung mood Rams — pool bisa tumbuh.
  Desain diperbarui (§5.1): VIP yang saat assignment hanya dapat < 5
  di-top-up otomatis sampai 5 saat admin menambah cookie baru (hanya
  menambah, tidak mengganti).
- **Q6 — Cookie uji. ✅ DIJAWAB 8 Des 05:42 WIB.** Cookie akun tes
  tersedia banyak. Fase 2 tidak terblokir soal cookie tes (§12).
- **Q7 — Admin & pin conversation. ✅ DIJAWAB 8 Des 05:42 WIB.** Ya
  — admin pin per-conversation, sama seperti yang diusulkan desain
  (tetap 1 cookie per conversation; admin boleh pakai semua cookie,
  dengan fallback ke cookie pool sehat lain bila pin-nya habis/mati,
  §5.2).
- **Q8 — Setelah cutover, muse2api dimatikan atau disimpan? ✅ DIJAWAB
  8 Des 05:42 WIB.** Dimatikan saja — sudah tidak kepake, tidak
  disimpan sebagai cadangan. Desain diperbarui (§12): service lama
  dimatikan di akhir Fase 4, dicabut total di Fase 5; rollback setelah
  itu = install ulang muse2api (bukan sekadar balik env) — yang perlu
  disimpan sebelum dimatikan dicatat di §12.
- **Q9 — Image/video.** muse2api juga punya `muse-image`/`muse-video`.
  Apakah generasi gambar/video masuk scope nanti (fase terpisah), atau
  chat teks saja selamanya? (Tidak memengaruhi Module 10 — hanya untuk
  perencanaan.)

---

## 15. Probe sisa token upstream (Server Action RSC) — Fase 2

Temuan Rams 8 Des ~07:02 WIB, terverifikasi live lewat Reqable
(mengamati traffic web client muse.ai). Probe ini BUKAN bagian dari
protokol muse2api — ini Server Action Next.js yang dipakai halaman
pengaturan muse.ai untuk menampilkan sisa kuota.

### 15.1 Request

```
POST https://muse.ai/
Accept: text/x-component
content-type: text/plain;charset=UTF-8
next-action: 406cd44441421b58cea8309747129141947de9f499
origin: https://muse.ai
referer: https://muse.ai/thread/<thread-yang-sudah-ada>
sec-fetch-dest: empty
sec-fetch-mode: cors
sec-fetch-site: same-origin
User-Agent: <Chrome 155 Mac>
x-deployment-id: dpl_7YPDGj9jaSteMezUq5CcejifZT4i
Cookie: <header utuh tersimpan>
Body: [{"includeAgreement":true}]
```

### 15.2 Respons

Stream RSC (format flight Next.js). Baris `1:{...}` berisi objek
subscription. Nilai yang teramati 8 Des (akun FREE):

- `success: true`, `subscriptionType: "FREE"`.
- `tier`: `{tierId: "hatch_free", name: "Muse Free", tierCode: "HATCH_FREE", isPaid: false, rank: 0}`.
- `usage`: `{state: "METERED", percentUsed: 0, resetsAt: 1797270182 (= 14 Des), quotaStatus: "SUFFICIENT"}`.
- `statusSubtitle: "Weekly limit resets on Dec 14"`.
- `topupBalance: 40000000`, `topupTotal: 40000000`, `topupRowValueLabel: "0% used (1B tokens left)"`.

### 15.3 Aturan implementasi (`services/native/token_probe.rs`)

- **Fragilitas — perlakukan sebagai rapuh.** `next-action` dan
  `x-deployment-id` teramati 8 Des dan **bisa berubah tiap deploy
  muse.ai**. Bila probe mulai mengembalikan `unknown` untuk SEMUA
  cookie padahal sesi hidup, kemungkinan besar salah satu nilai ini
  berubah — amati ulang traffic web client muse.ai dan perbarui
  konstanta di `token_probe.rs` (bukan di env).
- **Referer generik, tanpa state tree.** Observasi Rams memakai
  referer + `next-router-state-tree` sebuah thread yang sudah ada.
  Backend tidak punya konteks thread, jadi probe memakai referer
  generik `https://muse.ai/thread/new` TANPA state tree. **Apakah
  action bekerja seperti itu BELUM TERBUKTI live** — hanya bisa
  diuji sesudah deploy VPS dengan cookie asli (diuji lokal hanya
  melawan mock RSC). Bila tidak bekerja: opsi (a) buat thread dulu
  via CDP lalu pakai URL-nya sebagai referer, atau (b) fallback ke
  session probe saja (tanpa info kuota).
- **Habis:** `quotaStatus != "SUFFICIENT"` ATAU `percentUsed >= 100`
  → `BalanceStatus::Exhausted`.
- **Unknown (bukan vonis mati):** bentuk respons tak dikenal, HTTP
  non-2xx, timeout, atau info langganan terbaca tapi tanpa
  `quotaStatus`/`percentUsed` → `BalanceStatus::Unknown`. Unknown
  TIDAK menggagalkan chat, TIDAK menandai cookie mati, dan TIDAK
  mengubah status apa pun — hanya warning di log.
- **JANGAN pernah menaikkan `expires_at` dari hasil probe** (sama
  seperti §10: probe hanya mengamati).
- **JANGAN mengarang semantik `topupBalance` vs "1B tokens left"** —
  tampilkan angka mentah apa adanya di dashboard + respons API.
- **Override tes:** `MUSE_TOKEN_PROBE_URL` (env, hanya untuk tes
  mock lokal; kosong = produksi). Fungsi
  `check_token_balance(client, url_override, cookie_header)` tidak
  pernah mengembalikan error — kegagalan apa pun menjadi `Unknown`.

### 15.4 Pemakaian

- **Health check (§10, observe-only):** sesudah session probe
  melaporkan sesi hidup, jalankan probe token. Habis →
  `update_cookie_health(status = "rate_limited")` + `last_error`
  berisi persen/kuota. Unknown → keputusan session probe dibiarkan
  apa adanya. Cookie yang sudah `dead`/`blocked`/`disabled` tidak
  di-probe tokennya.
- **Endpoint admin:** `GET /api/admin/cookies/{id}/usage` (§7) —
  dekripsi header di memori, probe, kembalikan `TokenBalance` mentah.
- **Dashboard admin:** kartu "Sisa token upstream" di detail cookie
  (tombol "Cek sisa token", menampilkan angka mentah + label
  upstream) — lihat §8.

## 16. Auto-rotasi + pengingat expiry (D13, 8 Des ~08:30 WIB — lokal, belum deploy)

Status: selesai diimplementasi + terverifikasi lokal (cargo test
49/49, admin-web check 0 + build lolos). Belum di-push, belum
di-deploy ke VPS. Pembuktian live Q3 menunggu deploy (lihat akhir
bagian ini).

### 16.1 Cara kerja rotasi (`services/native/rotation.rs`)

- Sumber: HANYA respons `GET /api/session` untuk baris cookie yang
  sama (health check tiap 15 menit + endpoint uji sesi / refresh
  sesi — satu helper `apply_rotation_if_any`). TIDAK ADA endpoint
  `/refresh` terpisah; renewal-nya ya `/api/session` itu sendiri
  (pola `renew_session_http` muse2api).
- Panen `Set-Cookie` DULU, sebelum menilai status workspace:
  merge untuk SEMUA respons HTTP 200, apa pun isi body-nya
  (200 + `status != "assigned"` pun rotasinya disimpan). Respons
  non-2xx (401/403) TIDAK PERNAH di-merge.
- Parse tiap baris `Set-Cookie` (`name=value; Expires=...;
  Max-Age=...; Path=...`): `Max-Age` menang atas `Expires` (RFC
  6265); penghapusan eksplisit (value kosong + `Expires` lampau /
  `Max-Age <= 0`) menghapus nama itu dari header. Baris yang tidak
  bisa diparse dilewati dengan warning, tidak pernah fatal.
- Merge: ganti value nama yang sama, tambah nama baru, nama lain
  UTUH. Lalu enkripsi ulang (`COOKIE_ENC_KEY`) + simpan; set
  `rotation_noted_at=now()` + `last_rotation_names` (migrasi 0003
  juga menambah `expiry_warned_at`).
- Throttle: cookie `active` yang terakhir di-renew <10 menit lalu
  tidak di-renew lagi (jam = `rotation_noted_at`).
- `expires_at` HANYA digeser oleh expiry `hatch_vml` hasil rotasi
  yang lebih lambat dari yang tersimpan. Bila `hatch_vml` dirotasi
  TANPA atribut expiry, `expires_at` tidak bergerak. Expiry cookie
  lain tidak memengaruhi estimasi umur. Nilai +48j/+30h/+1th adalah
  atribut `Expires` dari server, bukan konstanta.
- Keamanan: nilai cookie TIDAK PERNAH ditulis ke log, audit, atau
  respons API. Yang tercatat: nama cookie yang dirotasi + `expires_at`
  lama vs baru.

### 16.2 Pengingat expiry

- Flag `expires_soon`: sisa umur < 6 jam. Dihitung SQL di
  `COOKIE_COLS` (`expires_at < now() + interval '6 hours'`) dan
  backend (`EXPIRY_SOON_WINDOW_SECS`) — keduanya harus sama.
- Dashboard admin: lencana kuning (`badge-rate_limited`, "Segera
  kedaluwarsa" / "Expiring soon", tooltip berisi saran re-paste) di
  daftar cookie DAN halaman detail; halaman detail juga menampilkan
  `last_rotation_names` di baris "Rotasi tercatat".
- Audit log (actor sistem, `actor_id = NULL`): `cookie.expiry_soon`
  SATU kali saat pertama masuk jendela <6 jam (dijaga
  `expiry_warned_at`; direset bila header diganti utuh atau rotasi
  memperpanjang expiry keluar jendela); `cookie.dead` SATU kali saat
  transisi ke `dead`. Tidak ada spam per siklus.
- Tidak ada kanal notifikasi baru (Telegram/email). Bila Rams mau
  push notification, itu follow-up terpisah.

### 16.3 Bukti live Q3 yang ditunggu (sesudah deploy)

- `expires_at` cookie muse1 harus geser maju dari **10 Des 07.01**
  bila server memberi `hatch_vml` baru. Pantau di dashboard
  ("Kedaluwarsa (est.)" + "Rotasi tercatat") dan log server (baris
  "rotasi cookie …: … -> …").
- Bila TIDAK geser setelah beberapa siklus health check — laporkan
  apa adanya: di akun itu `/api/session` tidak memperpanjang vml,
  admin tetap re-paste tiap ~2 hari. Jangan mengarang jawaban.

### 16.4 Fingerprint header diseragamkan (8 Des ~08:15 WIB)

- Semua panggilan HTTP langsung backend → muse.ai (probe sesi
  `GET /api/session` + wake, probe token RSC) memakai satu pembangun
  bersama `services/native/browser_headers.rs` — fingerprint Brave di
  macOS dari tangkapan Rams (UA Chrome 155 Mac, `sec-ch-ua` Brave
  v155, `sec-ch-ua-platform "macOS"`, `accept-language
  en-US,en;q=0.9`, `sec-fetch-*`, `sec-gpc 1`, `priority u=1, i`).
- Sebelumnya probe sesi memakai UA Chrome 135 Linux + sebagian
  header saja, sementara probe token memakai `accept-language
  en-US,en;q=0.8` — kini seragam. Header spesifik per endpoint
  (`Accept`, `Content-Type`, `Origin`, `Referer`, `Cookie`,
  `next-action`, `x-deployment-id`) tetap per endpoint. Tanpa
  `Authorization`, tanpa `x-device-id`.
- Alur CDP/browser tidak disentuh — browser mengirim header-nya
  sendiri.
- Verifikasi: 2 unit test `browser_headers` (10 field persis +
  tanpa `Authorization`/`x-device-id`/`Cookie`/`Origin`/`Referer`)
  + mock e2e mengasersi UA Brave/macOS benar-benar terkirim di
  probe sesi dan probe token.

## Lampiran — peta file yang disentuh (saat implementasi nanti, bukan sekarang)

| Area | File | Perubahan |
|---|---|---|
| DB | `backend/migrations/0002_native_upstream.sql` (baru) | §3 |
| Backend | `backend/src/services/upstream.rs` | Trait + dispatch (§9.1) |
| Backend | `backend/src/services/native/*` (baru) | Browser/CDP, sesi, prompt, enkripsi, pool, health (§9.1) |
| Backend | `backend/src/routes/admin.rs` | Endpoint §7 |
| Backend | `backend/src/routes/chat.rs`, `backend/src/routes/openai.rs` | Pin `upstream_cookie_id` saat conversation dibuat; selain itu tidak berubah |
| Backend | `backend/src/config.rs` | Env §11 |
| Deploy | `deploy/install-vps.sh` | Pasang Google Chrome `.deb` resmi (Fase 2, non-fatal) + hasilkan `COOKIE_ENC_KEY` |
| Admin-web | `admin-web/src/routes/cookies/...` (baru) | Halaman §8 |
| Docs | `docs/04-decisions.md` | ADR baru saat implementasi disetujui |
| Docs | `docs/05-code-structure.md` | Perbarui peta modul |
