# 01 — Kebutuhan AiSenpai

> Dokumen ini diisi bareng Rams sebelum kode ditulis.
> Bagian bertanda **TODO (Rams)** = belum diputuskan, tunggu jawaban Rams.
> Bagian tanpa TODO = sudah disepakati / sudah terverifikasi.

## 1. Tujuan

**TODO (Rams):** tulis dalam 1–2 kalimat — AiSenpai ini buat siapa, buat apa?
Contoh yang belum disetujui: _"Chat AI pribadi yang bisa dibuka dari web dan HP Android, jawabannya dari Muse via muse2api."_

## 2. Pengguna

- **Diputuskan Rams 8 Des 00:04 WIB: PRIBADI saja (cuma Rams).** Repo GitHub juga Private.
- Login: belum diputuskan — opsi: tanpa login (proxy saja) atau kunci sederhana. Tunggu Rams.

## 3. Platform & prioritas

- Web: SvelteKit + Netlify (sesuai preferensi Rams 29 Nov: Netlify, bukan Vercel).
- Android: Kotlin native + Jetpack Compose (rencana).
- **TODO (Rams):** yang dibangun duluan — web dulu, Android dulu, atau bareng?

## 4. Fitur MVP (chat saja dulu)

- [ ] Chat multi-turn (riwayat percakapan nyambung)
- [ ] Streaming jawaban (efek ketik, SSE)
- [ ] Buat chat baru, ganti chat, hapus chat
- [ ] History tersimpan lokal (web: localStorage, Android: Room)
- [ ] Markdown + tombol salin + regenerate
- [ ] System prompt yang bisa diubah pengguna
- [ ] Pilih model (`muse-chat` — alias ke `muse-spark`)

**TODO (Rams):** centang / coret / tambah dari daftar di atas.

## 5. Fitur fase 2 (belum disetujui)

- [ ] Gambar: `POST /v1/images/generations` (`muse-image`, size 16:9 / 9:16)
- [ ] Video: `POST /v1/videos` (async, polling task)
- [ ] Upload gambar/file sebagai referensi
- [ ] Lainnya: ______ (isi Rams)

**TODO (Rams):** fase 2 mau masuk sekarang atau nanti saja?

## 6. Bukan fitur (untuk sekarang)

- Tool-call / function calling — upstream tidak mendukung beneran (chat teks polos saja).
- Hitung token akurat — upstream `usage` selalu 0, jadi tidak ada meteran token.

## 7. Batasan yang sudah diketahui

- muse2api adalah reverse-engineer muse.ai web (bukan API resmi) — bisa rusak kalau Meta mengubah web-nya, sesi akun perlu renewal 48 jam.
- Satu akun = serial (concurrency > 1 tidak menambah kecepatan kalau cuma 1 akun).
- Netlify Function limit 60 detik (sync/streaming) — cukup untuk chat, tidak cukup untuk video/gambar yang lama (butuh pola async/polling).
- API key upstream = key admin — tidak boleh bocor ke client (lihat `02-architecture.md`).

## 8. Pertanyaan terbuka untuk Rams

1. Nama tampilan app di web/Android: "AiSenpai" saja, atau ada nama lain?
2. Bahasa utama UI: Indonesia saja, atau Indonesia + Inggris?
3. Tampilan: gelap saja, atau ada mode terang? (SubSenpai web pakai tema Netflix gelap.)
4. Ada fitur login / batas pemakaian / premium? Atau gratis bebas dulu?
5. Domain web mau apa? (mis. `aisenpai.web.id`, atau subdomain `app-premium.my.id`?)
