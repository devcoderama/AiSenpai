# AiSenpai

Chat AI untuk web dan aplikasi Android, memakai API dari [muse2api](https://github.com/devcoderama/muse2api) (OpenAI-compatible, model `muse-chat` / `muse-spark`).

> **Status: FASE DESAIN — belum ada kode aplikasi.**
> Repo GitHub **Private** (hanya Rams + yang diundang) — sesuai permintaan Rams 8 Des 00:04 WIB.
> Repo ini dibuat dulu untuk merancang proyek sebelum nulis kode.
> Semua keputusan desain dicatat di `docs/`, kode baru ditulis setelah kebutuhan di `docs/01-requirements.md` disepakati.

## Struktur (rencana)

```
AiSenpai/
├── docs/                  # Desain, kebutuhan, keputusan — ini dulu yang diisi
│   ├── 01-requirements.md # Kebutuhan Rams (TODO: isi bareng)
│   ├── 02-architecture.md # Arsitektur web + Android + backend proxy
│   ├── 03-api-contract.md # Kontrak /api/chat yang dipakai web & Android
│   └── 04-decisions.md    # ADR — keputusan yang sudah diambil
├── web/                   # Web — SvelteKit + Netlify (rencana, belum dibuat)
├── android/               # Android — Kotlin + Jetpack Compose (rencana, belum dibuat)
└── backend/               # Proxy — Netlify Function / SvelteKit +server.ts (rencana)
```

## Upstream API (sudah terverifikasi hidup)

- `POST https://muse2api.app-premium.my.id/v1/chat/completions`
- Request: `{"model":"muse-chat","messages":[{"role":"user","content":"..."}]}`
- Response: OpenAI-compatible `chat.completion`, `model: "muse-spark"`, `usage` selalu 0.
- Streaming: `stream: true` (SSE), first token 2–3 detik.
- Juga tersedia: `/v1/images/generations`, `/v1/videos` (async), `/v1/messages`.

## Aturan keamanan (tidak bisa ditawar)

- API key muse2api (`MUSE2API_KEY`) adalah **key admin** — JANGAN pernah taruh di web JS atau APK.
- Web + Android hanya manggil proxy kita sendiri (`/api/chat`).
- Proxy pegang key di env server (Netlify Environment Variables), nerusin request ke upstream, dan tidak pernah mengembalikan URL/key upstream ke client.
- Detail lengkap: `docs/02-architecture.md`.

## Cara pakai repo ini (fase desain)

1. Rams jelasin kebutuhan di chat — ane catat ke `docs/01-requirements.md`.
2. Ane update `docs/02-architecture.md` + `docs/03-api-contract.md` sesuai kebutuhan itu.
3. Kalau desain disetujui Rams, baru mulai nulis kode di `web/`, `android/`, `backend/`.
