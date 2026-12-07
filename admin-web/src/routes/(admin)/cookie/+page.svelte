<script lang="ts">
	import { goto } from '$app/navigation';
	import {
		addCookie,
		fetchCookies,
		formatDate,
		HttpError,
		type UpstreamCookie
	} from '$lib/api';
	import Toggle from '$lib/Toggle.svelte';
	import { onMount } from 'svelte';

	let cookies = $state<UpstreamCookie[]>([]);
	let loading = $state(true);
	let error = $state('');
	let saving = $state(false);
	let notice = $state('');

	// Form tambah cookie.
	let label = $state('');
	let header = $state('');
	let isGuest = $state(false);

	onMount(() => muat());

	async function muat() {
		loading = true;
		error = '';
		try {
			const res = await fetchCookies();
			cookies = res.cookies;
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal memuat cookie.';
		} finally {
			loading = false;
		}
	}

	async function tambah() {
		if (!label.trim() || !header.trim()) {
			error = 'Isi label dan tempel string header Cookie utuh.';
			return;
		}
		saving = true;
		error = '';
		notice = '';
		try {
			const res = await addCookie({
				label: label.trim(),
				cookie_header: header.trim(),
				is_guest: isGuest
			});
			const test = res.test.ok
				? `Uji sesi: HIDUP (vm_state=${res.test.vm_state ?? '—'}).`
				: `Uji sesi: GAGAL — ${res.test.error ?? 'tidak diketahui'}. Cookie tetap tersimpan, cek statusnya.`;
			notice = `Cookie "${res.cookie.label}" tersimpan. ${test}` +
				(res.warnings.length > 0 ? ` Peringatan: ${res.warnings.join(' ')}` : '');
			label = '';
			header = '';
			isGuest = false;
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal menambah cookie.';
		} finally {
			saving = false;
		}
	}

	function statusLabel(s: string): string {
		switch (s) {
			case 'active':
				return 'Aktif';
			case 'dead':
				return 'Mati';
			case 'rate_limited':
				return 'Kuota habis';
			case 'blocked':
				return 'Diblokir';
			case 'disabled':
				return 'Nonaktif';
			default:
				return s;
		}
	}
</script>

<h1>Cookie Upstream</h1>
<p class="muted">
	Satu baris = satu akun muse.ai (satu header Cookie utuh, tersimpan terenkripsi).
	Admin memakai semua cookie; VIP dikunci ke 5 cookie; free ke 1 cookie; tamu memakai
	cookie yang belum dipakai siapa pun, atau cookie khusus tamu bila pool kosong.
	Chat masih lewat muse2api (UPSTREAM_MODE=muse2api) — cookie di sini baru dipantau
	health check tiap 15 menit sampai cutover native.
</p>

<div class="card">
	<h2 style="margin-top: 0;">Tambah cookie</h2>
	<p class="muted">
		Salin dari DevTools browser: buka muse.ai setelah login → F12 → Network →
		klik request ke muse.ai → Headers → salin nilai <code>Cookie:</code> utuh
		(mulai dari <code>hatch_sess=…</code>) lalu tempel di bawah. Nilai cookie
		tidak pernah ditampilkan lagi setelah tersimpan — hanya nama-namanya.
	</p>
	<label for="label">Label</label>
	<input id="label" type="text" placeholder="mis. Akun 1 — Gmail utama" bind:value={label} />
	<label for="header" style="margin-top: 0.75rem;">Header Cookie utuh</label>
	<textarea
		id="header"
		rows="4"
		placeholder="hatch_sess=…; hatch_vml=…; hatch_gw=…"
		bind:value={header}
	></textarea>
	<Toggle
		label="Cookie khusus tamu (is_guest) — tidak pernah masuk assignment VIP/free"
		checked={isGuest}
		onchange={(v) => (isGuest = v)}
	/>
	<div class="actions" style="margin-top: 0.75rem;">
		<button class="primary" disabled={saving} onclick={tambah}>
			{saving ? 'Menyimpan…' : 'Simpan cookie'}
		</button>
	</div>
</div>

{#if notice}
	<div class="card" style="border-color: var(--border);">{notice}</div>
{/if}

{#if loading}
	<p class="muted">Memuat…</p>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={muat}>Coba lagi</button></div>
{:else}
	<div class="card">
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>Label</th>
						<th>Status</th>
						<th>Cookie</th>
						<th>Pakai</th>
						<th>Kedaluwarsa (est.)</th>
						<th>Cek terakhir</th>
					</tr>
				</thead>
				<tbody>
					{#each cookies as c}
						<tr onclick={() => goto(`/cookie/${c.id}`)}>
							<td>
								{c.label}
								{#if c.is_guest}
									<span class="badge badge-free">tamu</span>
								{/if}
								{#if c.last_error}
									<br /><span class="muted" style="font-size: 0.8rem;">{c.last_error}</span>
								{/if}
							</td>
							<td><span class="badge badge-{c.status}">{statusLabel(c.status)}</span></td>
							<td class="muted" style="font-size: 0.85rem;">
								{c.cookie_names.join(', ') || '—'}
							</td>
							<td>{c.use_count.toLocaleString('id-ID')}</td>
							<td>{formatDate(c.expires_at)}</td>
							<td>{formatDate(c.last_checked_at)}</td>
						</tr>
					{/each}
					{#if cookies.length === 0}
						<tr><td colspan="6" class="muted">Belum ada cookie. Tambah dari form di atas.</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div class="actions">
			<button onclick={muat}>Muat ulang</button>
		</div>
	</div>
{/if}
