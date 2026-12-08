<script lang="ts">
	// Halaman dokumentasi API (publik, tanpa login) — 8 Des 2026.
	// Ditulis Bahasa Indonesia (pengguna utama Rams + pengguna AiSenpai);
	// contoh kode berbahasa Inggris mengikuti konvensi OpenAI.
	// TIDAK pakai $dict: halaman teknis, bukan UI aplikasi.
	import Icon from '$lib/Icon.svelte';
	import { onMount } from 'svelte';

	onMount(() => {
		// Tombol "Salin" di tiap blok kode (8 Des 2026, permintaan Rams):
		// dibuat lewat JS supaya satu pola berlaku untuk semua <pre>.
		const blocks = document.querySelectorAll('.docs pre');
		blocks.forEach((pre) => {
			const wrap = document.createElement('div');
			wrap.className = 'copy-wrap';
			pre.parentNode?.insertBefore(wrap, pre);
			wrap.appendChild(pre);
			const btn = document.createElement('button');
			btn.type = 'button';
			btn.className = 'copy-btn';
			btn.textContent = 'Salin';
			btn.addEventListener('click', async () => {
				const text = (pre as HTMLElement).innerText;
				let ok = false;
				try {
					await navigator.clipboard.writeText(text);
					ok = true;
				} catch {
					// Fallback browser lama / tanpa izin clipboard.
					const ta = document.createElement('textarea');
					ta.value = text;
					ta.style.position = 'fixed';
					ta.style.opacity = '0';
					document.body.appendChild(ta);
					ta.select();
					try {
						ok = document.execCommand('copy');
					} catch {
						ok = false;
					}
					ta.remove();
				}
				btn.textContent = ok ? 'Disalin' : 'Gagal menyalin';
				setTimeout(() => (btn.textContent = 'Salin'), 1500);
			});
			wrap.appendChild(btn);
		});
	});
</script>

<svelte:head>
	<title>Dokumentasi API — AiSenpai</title>
	<meta
		name="description"
		content="API AiSenpai yang kompatibel OpenAI: pakai di 9Router, OpenCode, Hermes, atau client OpenAI apa pun."
	/>
</svelte:head>

<div class="container docs">
	<p><a href="/"><Icon name="arrow-left" /> Beranda</a></p>
	<h1>Dokumentasi API</h1>
	<p class="muted">
		API AiSenpai mengikuti format <b>OpenAI API v1</b> — jadi bisa dipakai di agent atau router apa
		pun yang mendukung endpoint OpenAI: <b>9Router</b>, <b>OpenCode</b>, <b>Hermes</b>, SDK OpenAI,
		atau <code>curl</code> biasa. Tidak perlu SDK khusus AiSenpai.
	</p>

	<table class="facts">
		<tbody>
			<tr><th>Base URL</th><td><code>https://router.app-premium.my.id/v1</code></td></tr>
			<tr><th>Model</th><td><code>muse-spark</code> (Muse Spark)</td></tr>
			<tr>
				<th>Autentikasi</th>
				<td>Header <code>Authorization: Bearer sk-aisenpai-...</code></td>
			</tr>
			<tr><th>Format</th><td>JSON; streaming via SSE (<code>text/event-stream</code>)</td></tr>
		</tbody>
	</table>

	<p class="muted small">
		Host lama <code>https://aisenpai2api.app-premium.my.id/v1</code> <b>tidak melayani API key</b> —
		host itu khusus backend web + aplikasi Android (auth JWT/cookie). Request <code>/v1</code> ke sana
		ditolak 403 dengan arahan ke host router ini.
	</p>

	<h2>1. Buat API key</h2>
	<ol>
		<li>Masuk ke AiSenpai, buka <a href="/pengaturan">Pengaturan <Icon name="arrow-right" /> Kelola akses</a>.</li>
		<li>Beri nama key (mis. <code>9router</code> atau <code>opencode</code>), lalu <b>Buat key</b>.</li>
		<li>Salin key-nya <b>segera</b> — key lengkap (<code>sk-aisenpai-</code> + 32 karakter) hanya
			ditampilkan sekali. Di server hanya tersimpan prefix + hash-nya.</li>
		<li>Key yang sudah dicabut (<i>revoke</i>) tidak bisa dipakai lagi. Satu key = satu pemilik;
			limit token mengikuti paket pemilik key (lihat §8).</li>
	</ol>
	<p class="muted small">
		Jangan taruh key di repo publik, screenshot, atau chat. Key bukan JWT login — key TIDAK berlaku
		di <code>/api/*</code> (web chat), dan JWT login TIDAK berlaku di <code>/v1/*</code>.
	</p>

	<h2>2. Endpoint</h2>
	<h3><code>GET /v1/models</code></h3>
	<p>Daftar model. Publik, tanpa autentikasi. Balasan bentuk OpenAI:</p>
	<pre><code>{`{
  "object": "list",
  "data": [
    {
      "id": "muse-spark",
      "object": "model",
      "owned_by": "muse",
      "display_name": "Muse Spark",
      "status": "available"
    }
  ]
}`}</code></pre>

	<h3><code>GET /v1/models/{"{id}"}</code></h3>
	<p>Satu model (mis. <code>/v1/models/muse-spark</code>). Dipakai router/client yang mem-probe satu
		model sebelum chat. Model <code>coming_soon</code> tetap dikembalikan dengan statusnya — tapi
		tidak boleh dikirim ke <code>/v1/chat/completions</code>.</p>

	<h3><code>POST /v1/chat/completions</code></h3>
	<p>Chat. Butuh API key. <b>Stateless</b>: tidak ada <code>conversation_id</code>, tidak ada riwayat
		yang disimpan — client mengirim seluruh <code>messages</code> setiap request.</p>
	<table class="params">
		<thead><tr><th>Field</th><th>Wajib</th><th>Keterangan</th></tr></thead>
		<tbody>
			<tr><td><code>model</code></td><td>Ya</td><td><code>muse-spark</code> (hanya yang <code>status: available</code>).</td></tr>
			<tr><td><code>messages</code></td><td>Ya</td><td>Array <code>{"{role, content}"}</code>; role <code>system</code> / <code>user</code> / <code>assistant</code> / <code>tool</code> (hasil tool, lihat §7). Tidak boleh kosong.</td></tr>
			<tr><td><code>tools</code></td><td>Tidak</td><td>Array tool gaya OpenAI (<code>{"{type: 'function', function: {name, description, parameters}}"}</code>, maks 32). Bila ada, model bisa membalas <code>tool_calls</code> — lihat §7.</td></tr>
			<tr><td><code>tool_choice</code></td><td>Tidak</td><td><code>"auto"</code> (default) / <code>"none"</code> / <code>"required"</code> / <code>{"{type: 'function', function: {name}}"}</code>.</td></tr>
			<tr><td><code>stream</code></td><td>Tidak</td><td>Default <code>true</code> (SSE). Kirim <code>false</code> untuk balasan JSON biasa.</td></tr>
			<tr><td><code>temperature</code>, <code>max_tokens</code></td><td>Tidak</td><td>Diterima supaya client OpenAI tidak error, tapi <b>tidak diteruskan</b> ke upstream.</td></tr>
		</tbody>
	</table>
	<p>
		Balasan non-stream bentuk OpenAI (<code>choices[0].message.content</code>) + <code>usage</code>:
		<code>prompt_tokens</code>, <code>completion_tokens</code>, <code>total_tokens</code>. Streaming
		mengirim chunk OpenAI (<code>choices[0].delta.content</code>, <code>finish_reason: "stop"</code>)
		lalu <code>data: [DONE]</code>.
	</p>

	<h2>3. Contoh: curl</h2>
	<pre><code>{`curl https://router.app-premium.my.id/v1/chat/completions \\
  -H "Authorization: Bearer sk-aisenpai-ISI_KEY_ANDA" \\
  -H "Content-Type: application/json" \\
  -d '{
    "model": "muse-spark",
    "messages": [{"role": "user", "content": "halo"}],
    "stream": false
  }'`}</code></pre>

	<h2>4. Contoh: Python (SDK OpenAI)</h2>
	<pre><code>{`from openai import OpenAI

client = OpenAI(
    base_url="https://router.app-premium.my.id/v1",
    api_key="sk-aisenpai-ISI_KEY_ANDA",
)

resp = client.chat.completions.create(
    model="muse-spark",
    messages=[{"role": "user", "content": "halo"}],
)
print(resp.choices[0].message.content)
print(resp.usage)  # prompt/completion/total (estimasi)`}</code></pre>

	<h2>5. 9Router</h2>
	<p>Tambah provider baru (OpenAI-compatible) di 9Router:</p>
	<ol>
		<li><b>Base URL:</b> <code>https://router.app-premium.my.id/v1</code></li>
		<li><b>API Key:</b> key <code>sk-aisenpai-...</code> dari §1.</li>
		<li><b>Model:</b> <code>muse-spark</code> — atau import dari <code>GET /v1/models</code>.</li>
	</ol>
	<p class="muted small">
		9Router tinggal meneruskan request ke endpoint di atas; tidak ada setting khusus AiSenpai.
	</p>

	<h2>6. OpenCode (lokal)</h2>
	<p>
		Buat/ubah <code>~/.config/opencode/opencode.json</code> (global, berlaku semua project) lalu
		pilih model <code>aisenpai/muse-spark</code> di OpenCode:
	</p>
	<pre><code>{`{
  "$schema": "https://opencode.ai/config.json",
  "provider": {
    "aisenpai": {
      "npm": "@ai-sdk/openai-compatible",
      "name": "AiSenpai",
      "options": {
        "baseURL": "https://router.app-premium.my.id/v1",
        "apiKey": "{env:AISENPAI_API_KEY}"
      },
      "models": {
        "muse-spark": { "name": "Muse Spark" }
      }
    }
  }
}`}</code></pre>
	<p>
		Simpan key sebagai environment variable supaya tidak tertulis di file config:
		<code>export AISENPAI_API_KEY=sk-aisenpai-...</code> (atau masukkan lewat perintah
		<code>/connect</code> di OpenCode dengan provider ID <code>aisenpai</code>).
	</p>
	<div class="warn">
		<b>Tool calling — sudah bisa (emulasi):</b> AiSenpai sekarang mendukung
		<code>tools</code> / <code>tool_choice</code> lewat emulasi (lihat §7) — jadi OpenCode/Hermes
		bisa mode agen, dengan catatan jujur di §7. Yang belum berubah: generate gambar/video hanya
		ada di web chat, tidak lewat <code>/v1/*</code>.
	</div>

	<h2>7. Tool calling (emulasi)</h2>
	<p>
		Upstream AiSenpai (UI web muse.ai) tidak punya <code>tool_calls</code> native — jadi backend
		menerjemahkan: <code>tools</code> yang lo kirim disuntik jadi instruksi ke model. Mekanisme
		utamanya konvensi baris: untuk tool terminal / baca file, model diminta membalas satu baris
		<code>PERINTAH: &lt;perintah shell&gt;</code> atau <code>BACA: &lt;path file&gt;</code>,
		lalu backend yang merakit JSON <code>tool_calls</code>-nya dan mengembalikannya dalam format
		OpenAI. JSON <code>tool_calls</code> dari model tetap diterima sebagai cadangan. Eksekusi tool
		tetap di agen lo (Hermes/Cline/OpenCode), <b>bukan</b> di server AiSenpai.
	</p>
	<p>
		Catatan penting: pesan <code>system</code> <b>tidak diteruskan</b> upstream ke model (terbukti
		tes live) — jadi system prompt agen lo tidak dibaca model. Yang dibaca model adalah pesan
		<code>user</code> + blok instruksi tool yang ditempel backend di awal pesan user terakhir.
	</p>
	<p>Contoh gaya Hermes — agen minta baca file, model memanggil tool:</p>
	<pre><code>{`curl https://router.app-premium.my.id/v1/chat/completions \\
  -H "Authorization: Bearer sk-aisenpai-ISI_KEY_ANDA" \\
  -H "Content-Type: application/json" \\
  -d '{
    "model": "muse-spark",
    "messages": [{"role": "user", "content": "Apa isi README.md?"}],
    "tools": [{
      "type": "function",
      "function": {
        "name": "read_file",
        "description": "Baca isi sebuah file",
        "parameters": {
          "type": "object",
          "properties": {"path": {"type": "string"}},
          "required": ["path"]
        }
      }
    }],
    "tool_choice": "auto",
    "stream": false
  }'`}</code></pre>
	<p>Balasan model (bila memanggil tool):</p>
	<pre><code>{`{
  "choices": [{
    "message": {
      "role": "assistant",
      "content": null,
      "tool_calls": [{
        "id": "call_...",
        "type": "function",
        "function": {
          "name": "read_file",
          "arguments": "{\\"path\\": \\"README.md\\"}"
        }
      }]
    },
    "finish_reason": "tool_calls"
  }]
}`}</code></pre>
	<p>
		Agen mengeksekusi tool itu di perangkatnya sendiri, lalu mengirim hasilnya sebagai pesan
		<code>role: "tool"</code> di request berikut — dan loop berlanjut sampai model memberi
		jawaban akhir:
	</p>
	<pre><code>{`{"role": "tool", "tool_call_id": "call_...", "content": "# Judul proyek..."}`}</code></pre>
	<p class="muted small">
		Batasan jujur — <b>bukan native</b>: model kadang gagal mengikuti format JSON (jatuh ke
		balasan teks biasa, <code>finish_reason: "stop"</code>); token membengkak karena tiap
		langkah agen mengirim ulang seluruh riwayat + hasil tool; streaming + tools = jawaban
		dirakit dulu baru dikirim sekaligus, bukan token demi token. Maks 32 tools per request.
	</p>

	<h2>8. Batasan &amp; kuota</h2>
	<ul>
		<li><b>Stateless:</b> tiap request harus membawa konteks sendiri di <code>messages</code>.
			Riwayat chat web (<code>/api/chat</code>) tidak terbaca dari <code>/v1/*</code>.</li>
		<li><b>Chat teks saja:</b> generate gambar/video hanya ada di web chat, tidak lewat
			<code>/v1/*</code>.</li>
		<li><b>Token adalah estimasi AiSenpai</b> (1 token per karakter CJK, 1 token per 4 karakter
			lain), bukan hitungan resmi upstream — upstream selalu mengembalikan <code>usage: 0</code>.</li>
		<li><b>Limit mengikuti paket pemilik key</b> (mingguan, reset Senin 00:00 UTC): free 50 juta
			token, VIP 500 juta token. Tidak ada batas panjang per pesan di /v1 — batasnya kuota token
			mingguan (batas 4.000 karakter hanya berlaku di chat web).</li>
		<li><b>Pakai streaming</b> untuk jawaban panjang — jawaban dikirim bertahap via SSE.</li>
	</ul>

	<h2>9. Error</h2>
	<p>Semua error berbentuk <code>{"{"}"error": {"{"}"code", "message"{"}"}{"}"}</code>:</p>
	<table class="params">
		<thead><tr><th>HTTP</th><th>Code</th><th>Arti</th></tr></thead>
		<tbody>
			<tr><td>400</td><td><code>invalid_input</code></td><td>Model tidak ditemukan / belum tersedia, <code>messages</code> kosong, role tak dikenal, <code>tools</code> / <code>tool_choice</code> tidak valid (lebih dari 32 tools, nama duplikat, tool tak dikenal).</td></tr>
			<tr><td>401</td><td><code>unauthorized</code></td><td>Key hilang, salah format, dicabut, atau akun diblokir.</td></tr>
			<tr><td>404</td><td><code>not_found</code></td><td>Model tidak ada (<code>GET /v1/models/{"{id}"}</code>).</td></tr>
			<tr><td>429</td><td><code>quota_exceeded</code></td><td>Kuota token mingguan pemilik key habis.</td></tr>
			<tr><td>502 / 503 / 504</td><td><code>bad_gateway</code> / <code>service_unavailable</code> / <code>gateway_timeout</code></td><td>Upstream bermasalah / sibuk / tidak merespons — coba lagi sebentar lagi.</td></tr>
		</tbody>
	</table>

	<p class="muted small">
		Pertanyaan soal API? Tanya lewat chat AiSenpai atau kanal komunitas SubSenpai/AiSenpai.
	</p>
</div>

<style>
	.docs {
		max-width: 760px;
	}
	.docs h2 {
		margin-top: 2rem;
	}
	.docs h3 {
		margin-top: 1.25rem;
	}
	.facts {
		width: 100%;
		border-collapse: collapse;
		margin: 1rem 0;
	}
	.facts th,
	.facts td {
		text-align: left;
		padding: 0.5rem 0.75rem;
		border: 1px solid var(--glass-border);
		vertical-align: top;
	}
	.facts th {
		white-space: nowrap;
		width: 130px;
	}
	.params {
		width: 100%;
		border-collapse: collapse;
		margin: 1rem 0;
		font-size: 0.92rem;
	}
	.params th,
	.params td {
		text-align: left;
		padding: 0.5rem 0.6rem;
		border: 1px solid var(--glass-border);
		vertical-align: top;
	}
	pre {
		background: var(--sidebar-hover);
		border: 1px solid var(--glass-border);
		border-radius: 10px;
		padding: 0.9rem 1rem;
		overflow-x: auto;
		font-size: 0.85rem;
		line-height: 1.5;
	}
	pre code {
		background: none;
		padding: 0;
		border-radius: 0;
		word-break: normal;
	}
	.warn {
		background: var(--danger-bg);
		border: 1px solid var(--danger-border);
		border-radius: 10px;
		padding: 0.9rem 1rem;
		margin: 1rem 0;
	}
	/* Tombol "Salin" dibuat lewat JS (onMount) — selektornya :global
	   supaya svelte-check tidak menandainya unused. */
	:global(.copy-wrap) {
		position: relative;
	}
	:global(.copy-btn) {
		position: absolute;
		top: 8px;
		right: 8px;
		padding: 0.3rem 0.7rem;
		font-size: 0.8rem;
		border-radius: 8px;
		border: 1px solid var(--glass-border);
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		color: inherit;
		cursor: pointer;
	}
	:global(.copy-btn:hover) {
		background: var(--sidebar-hover);
	}
</style>
