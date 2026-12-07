# 03 — Kontrak API (web & Android pakai yang sama)

> Kontrak antara client (web/Android) dan proxy kita sendiri.
> Proxy lalu meneruskan ke upstream muse2api. Client tidak kenal upstream.

## Endpoint proxy (milik kita)

### `POST /api/chat`

**Request (dari client):**
```json
{
  "messages": [
    {"role": "system", "content": "Kamu asisten yang ramah, jawab singkat."},
    {"role": "user", "content": "halo, balas singkat"}
  ],
  "stream": true
}
```

- `messages`: array, `role` = `system` | `user` | `assistant`, `content` = string.
- `stream`: boolean, default `true` (disarankan — jawaban muncul sambil jalan).

**Response — mode streaming (`stream: true`):**
- `Content-Type: text/event-stream`, body SSE OpenAI-compatible (`data: {...}` per chunk, diakhiri `data: [DONE]`).
- Client merangkai `choices[0].delta.content` jadi satu jawaban.

**Response — mode non-streaming (`stream: false`):**
```json
{
  "id": "chatcmpl-...",
  "object": "chat.completion",
  "created": 1796662154,
  "model": "muse-spark",
  "choices": [
    {"index": 0, "finish_reason": "stop",
     "message": {"role": "assistant", "content": "Halo! Ada yang bisa kubantu?"}}
  ],
  "usage": {"prompt_tokens": 0, "completion_tokens": 0, "total_tokens": 0}
}
```

**Error (dari proxy):**
- `400` — input tidak valid (messages kosong, teks terlalu panjang).
- `429` — rate-limit (terlalu banyak request dari IP yang sama).
- `502` — upstream gagal / timeout (proxy memberi pesan, tanpa membocorkan URL upstream).
- `504` — upstream terlalu lama (> 55 detik, di bawah limit Netlify 60 detik).

## Endpoint upstream (HANYA dipanggil proxy, bukan client)

### `POST {MUSE2API_BASE_URL}/v1/chat/completions`
- Header: `Authorization: Bearer {MUSE2API_KEY}`, `Content-Type: application/json`.
- Body: `{"model": "muse-chat", "messages": [...], "stream": true|false}`.
- Catatan: `model` request `muse-chat` dibalas upstream sebagai `muse-spark`. `usage` selalu 0.

## Yang belum masuk kontrak (fase 2)

- `POST /api/image` → upstream `/v1/images/generations` (`muse-image`).
- `POST /api/video` → upstream `/v1/videos` (async, client polling `GET /api/video/{id}`).
- Keduanya BELUM disepakati — tunggu `01-requirements.md`.
