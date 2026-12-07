# AiSenpai — Web Client

Chat AI berbasis Muse Spark. SvelteKit + TypeScript, adapter Netlify, tema gelap,
UI Bahasa Indonesia. Web ini HANYA memanggil backend Rust AiSenpai — tidak pernah
memanggil upstream muse2api langsung, dan tidak menyimpan secret apa pun di client
(MUSE2API_KEY, TOKOPAY_SECRET_KEY, JWT_SECRET semuanya di env server).

## Jalankan (dev)

```bash
cp .env.example .env   # isi PUBLIC_API_BASE_URL bila backend bukan default
npm install
npm run dev            # http://localhost:5173
```

Untuk dev lawan backend lokal: backend Rust di `http://127.0.0.1:3101`, lalu

```bash
PUBLIC_API_BASE_URL=http://127.0.0.1:3101 npm run dev
```

## Build + deploy

```bash
npm run build          # output ke build/
```

Deploy ke Netlify (lihat `netlify.toml`): build command `npm run build`, publish
directory `build`. Domain produksi: `https://chat.app-premium.my.id`. Set env
`PUBLIC_API_BASE_URL=https://aisenpai2api.app-premium.my.id` di Netlify bila belum
jadi default.

## Halaman

| Rute | Isi |
|------|-----|
| `/` | Landing + paket Free/VIP |
| `/masuk` | Login Google / GitHub / email+OTP |
| `/auth/callback` | Terima token OAuth dari fragment URL |
| `/chat` dan `/chat/[id]` | Ruang chat (streaming SSE), sidebar history, tamu bisa chat tanpa login |
| `/pengaturan` | Profil + pemakaian mingguan + API keys |
| `/premium` | Upgrade VIP Rp25.000/30 hari via Tokopay (QRIS/DANA/GoPay/VA/retail) |

## Catatan

- Token (access 15 mnt + refresh 30 hari) disimpan di `localStorage`; 401
  otomatis refresh sekali lalu retry.
- Device id tamu disimpan di `localStorage` (`aisenpai_device_id`) dan dikirim
  sebagai header `X-Device-Id`. Setelah login, history tamu dipindah via
  `POST /api/auth/migrate-guest`.
- Chat streaming: event SSE pertama `event: meta` berisi `conversation_id`,
  lalu chunk `data: {...}` (OpenAI-compatible), diakhiri `data: [DONE]`.
- Token di UI selalu disebut **estimasi** — bukan hitungan resmi upstream.
- Yang belum terverifikasi: OAuth Google/GitHub asli dan Tokopay asli (butuh
  kredensial asli di env server — jangan pernah paste secret di chat).
