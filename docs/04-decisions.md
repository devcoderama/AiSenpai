# 04 — Keputusan (ADR log)

Catat setiap keputusan di sini dengan tanggal, biar tidak diulang / tidak lupa.

## ADR-001 — Nama repo: AiSenpai
- Tanggal: 2026-12-08
- Diputuskan oleh: Rams
- Isi: repo GitHub `devcoderama/AiSenpai`, proyek chat AI web + Android.

## ADR-002 — Desain dulu, kode belakangan
- Tanggal: 2026-12-08
- Diputuskan oleh: Rams
- Isi: repo dibuat dulu untuk merancang proyek (`docs/`), kode aplikasi baru ditulis setelah kebutuhan di `01-requirements.md` disepakati.

## ADR-003 — Upstream API: muse2api
- Tanggal: 2026-12-07
- Diputuskan oleh: Rams (repo + contoh curl)
- Isi: pakai `https://github.com/devcoderama/muse2api`, endpoint `POST /v1/chat/completions`, model `muse-chat` → `muse-spark`. Sudah terverifikasi hidup dari contoh curl Rams.

## ADR-004 — Hosting: Netlify, bukan Vercel
- Tanggal: 2026-11-29 (preferensi umum Rams) — diterapkan ke AiSenpai 2026-12-07
- Isi: proyek baru hosting di Netlify, Vercel sudah kebanyakan proyek. Badge 'Powered by Netlify' dimatikan.

## ADR-005 — Backend: proxy server-side, key tidak di client
- Tanggal: 2026-12-07
- Isi: web + Android hanya manggil `/api/chat` milik sendiri. Proxy (Netlify Function / SvelteKit `+server.ts`) yang pegang `MUSE2API_KEY` di env server. Alasan: key upstream = key admin muse2api (README muse2api), kalau taruh di client = sama dengan menyerahkan hak admin.

## ADR-006 — Stack web: SvelteKit
- Tanggal: 2026-12-07 (usulan, belum disetujui final)
- Isi: web pakai SvelteKit + adapter Netlify, sama seperti web SubSenpai. Status: USULAN — tunggu konfirmasi Rams di `01-requirements.md`.

## ADR-007 — Stack Android: Kotlin + Jetpack Compose
- Tanggal: 2026-12-07 (usulan, belum disetujui final)
- Isi: Android native Kotlin, Compose, OkHttp SSE, Room untuk history. Status: USULAN.

## ADR-008 — Repo Private + pemakaian pribadi
- Tanggal: 2026-12-08 00:04 WIB
- Diputuskan oleh: Rams ("private aja bre")
- Isi: repo `devcoderama/AiSenpai` diubah dari Public ke Private. Proyek untuk pemakaian pribadi saja, bukan publik. Catatan: repo sempat dibuat Public oleh browser (00:04 WIB) sebelum perintah ini — diubah ke Private sesudahnya.

---
<!-- Tambah ADR baru di bawah dengan nomor berurutan. Jangan hapus ADR lama — kalau keputusan berubah, tulis ADR baru yang membatalkan/mengganti ADR lama. -->
