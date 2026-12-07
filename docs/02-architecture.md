# 02 — Arsitektur AiSenpai (usulan)

> Status: USULAN — akan disesuaikan setelah `01-requirements.md` diisi Rams.

## Gambaran

```
[ Web (SvelteKit) ] ─┐
                      ├─► [ /api/chat di domain sendiri ] ─► [ Proxy server ] ─► [ muse2api upstream ]
[ Android (Kotlin) ] ─┘        (Netlify Function)              (pegang MUSE2API_KEY di env)
```

Client TIDAK PERNAH manggil muse2api langsung dan TIDAK PERNAH melihat URL/key upstream.

## Komponen

### 1. Web — `web/`
- SvelteKit, adapter Netlify, hosting Netlify (preferensi Rams).
- Halaman: daftar chat, ruang chat, pengaturan (system prompt, model).
- History lokal: localStorage (MVP).
- Panggil backend: `POST /api/chat` (same-origin, tanpa key).

### 2. Backend proxy — `backend/` (atau `web/src/routes/api/chat/+server.ts`)
- Satu endpoint: `POST /api/chat`.
- Tugasnya: validasi input (max pesan, max panjang teks), rate-limit per IP, teruskan ke upstream.
- Env server (Netlify Environment Variables, bukan di kode):
  - `MUSE2API_BASE_URL` — alamat muse2api
  - `MUSE2API_KEY` — key admin upstream
- Streaming: teruskan `ReadableStream` upstream (SSE) mentah-mentah ke client.
- Timeout: `AbortSignal.timeout(55000)` — di bawah limit Netlify Function 60 detik.
- Yang TIDAK boleh dilakukan proxy: mengembalikan URL/key upstream, meneruskan `/admin`, atau membiarkan request tanpa batas.

### 3. Android — `android/`
- Kotlin native, Jetpack Compose, Material 3.
- HTTP: OkHttp + SSE untuk streaming.
- History lokal: Room.
- API client sama persis dengan web (kontrak di `03-api-contract.md`).
- Key upstream TIDAK ada di APK — Android manggil `/api/chat` yang sama.

## Alasan pemilihan

| Pilihan | Alasan |
|---|---|
| Netlify, bukan Vercel | Preferensi Rams 29 Nov: Vercel sudah kebanyakan proyek. Netlify Function 60 detik cukup untuk chat. |
| SvelteKit | Sama seperti web SubSenpai — pola sudah dikenal, adapter Netlify sudah terbukti. |
| Proxy, bukan direct call | Key upstream = key admin (README muse2api). Direct call = key bisa di-extract dari APK/JS. |
| Monorepo satu repo | Web + Android + backend proxy dalam satu repo `AiSenpai`, satu sumber kebenaran untuk kontrak API. |

## Yang belum diputuskan

- Auth pengguna (login Google / tanpa login / app-key) — tunggu `01-requirements.md`.
- Penyimpanan history server-side vs lokal saja — tunggu kebutuhan Rams.
- Gambar/video: butuh pola async (bikin task + polling) karena limit 60 detik Netlify — masuk fase 2.
