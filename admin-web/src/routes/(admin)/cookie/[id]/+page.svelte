<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/stores';
	import {
		deleteCookie,
		fetchCookie,
		formatDate,
		HttpError,
		patchCookie,
		refreshCookie,
		replaceCookieHeader,
		testCookie,
		type AffectedUser,
		type UpstreamCookie
	} from '$lib/api';
	import ConfirmBar from '$lib/ConfirmBar.svelte';
	import Toggle from '$lib/Toggle.svelte';
	import { onMount } from 'svelte';

	let cookie = $state<UpstreamCookie | null>(null);
	let affected = $state<AffectedUser[]>([]);
	let loading = $state(true);
	let error = $state('');
	let notice = $state('');
	let busy = $state('');

	// Edit label / flag tamu.
	let editLabel = $state('');
	let editGuest = $state(false);

	// Ganti header.
	let showReplace = $state(false);
	let newHeader = $state('');

	// Konfirmasi hapus.
	let confirmDelete = $state(false);

	const id = $derived($page.params.id ?? '');

	onMount(() => muat());

	async function muat() {
		loading = true;
		error = '';
		try {
			const res = await fetchCookie(id);
			cookie = res.cookie;
			affected = res.affected_users;
			editLabel = res.cookie.label;
			editGuest = res.cookie.is_guest;
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal memuat cookie.';
		} finally {
			loading = false;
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

	async function uji() {
		busy = 'test';
		error = '';
		notice = '';
		try {
			const res = await testCookie(id);
			notice = res.ok
				? `Uji sesi: HIDUP (vm_state=${res.vm_state ?? '—'}). Status sekarang: ${statusLabel(res.status_baru)}.`
				: `Uji sesi: GAGAL — ${res.detail}. Status sekarang: ${statusLabel(res.status_baru)}.`;
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal menguji sesi.';
		} finally {
			busy = '';
		}
	}

	async function refresh() {
		busy = 'refresh';
		error = '';
		notice = '';
		try {
			const res = await refreshCookie(id);
			notice = res.ok
				? `Refresh sesi: HIDUP (vm_state=${res.vm_state ?? '—'}). Status sekarang: ${statusLabel(res.status_baru)}.`
				: `Refresh sesi: GAGAL — ${res.detail}. Status sekarang: ${statusLabel(res.status_baru)}.`;
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal me-refresh sesi.';
		} finally {
			busy = '';
		}
	}

	async function simpanMeta() {
		if (!cookie) return;
		busy = 'meta';
		error = '';
		notice = '';
		try {
			const res = await patchCookie(id, {
				label: editLabel.trim() || cookie.label,
				is_guest: editGuest
			});
			cookie = res.cookie;
			notice = 'Label / flag tamu tersimpan.';
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal menyimpan.';
		} finally {
			busy = '';
		}
	}

	async function gantiHeader() {
		if (!newHeader.trim()) {
			error = 'Tempel dulu string header Cookie utuh yang baru.';
			return;
		}
		busy = 'header';
		error = '';
		notice = '';
		try {
			const res = await replaceCookieHeader(id, { cookie_header: newHeader.trim() });
			cookie = res.cookie;
			notice = res.test.ok
				? `Header diganti — uji sesi: HIDUP (vm_state=${res.test.vm_state ?? '—'}).`
				: `Header diganti — uji sesi: GAGAL — ${res.test.error ?? 'tidak diketahui'}.`;
			newHeader = '';
			showReplace = false;
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal mengganti header.';
		} finally {
			busy = '';
		}
	}

	async function hapus() {
		busy = 'delete';
		error = '';
		try {
			await deleteCookie(id);
			goto('/cookie');
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal menghapus cookie.';
			confirmDelete = false;
		} finally {
			busy = '';
		}
	}
</script>

{#if loading}
	<p class="muted">Memuat…</p>
{:else if error && !cookie}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={muat}>Coba lagi</button></div>
{:else if cookie}
	<h1>{cookie.label}</h1>
	<p class="muted">
		<span class="badge badge-{cookie.status}">{statusLabel(cookie.status)}</span>
		{#if cookie.is_guest}
			<span class="badge badge-free">cookie tamu</span>
		{/if}
	</p>

	{#if error}
		<div class="error">{error}</div>
	{/if}
	{#if notice}
		<div class="card">{notice}</div>
	{/if}

	<div class="card">
		<div class="table-wrap">
			<table>
				<tbody>
					<tr><th>Nama cookie</th><td>{cookie.cookie_names.join(', ') || '—'}</td></tr>
					<tr><th>Pemakaian</th><td>{cookie.use_count.toLocaleString('id-ID')} request</td></tr>
					<tr><th>Kedaluwarsa (estimasi)</th><td>{formatDate(cookie.expires_at)}</td></tr>
					<tr><th>Cek terakhir</th><td>{formatDate(cookie.last_checked_at)}</td></tr>
					<tr><th>Terakhir dipakai</th><td>{formatDate(cookie.last_used_at)}</td></tr>
					<tr>
						<th>Rotasi tercatat</th>
						<td>
							{formatDate(cookie.rotation_noted_at)}
							{#if cookie.rotation_noted_at}
								<span class="muted"> — respons /api/session membawa Set-Cookie; ganti header dari DevTools bila sesi bermasalah.</span>
							{/if}
						</td>
					</tr>
					<tr><th>Error terakhir</th><td>{cookie.last_error ?? '—'}</td></tr>
					<tr><th>Dibuat</th><td>{formatDate(cookie.created_at)}</td></tr>
				</tbody>
			</table>
		</div>
		<div class="actions">
			<button disabled={busy !== ''} onclick={uji}>
				{busy === 'test' ? 'Menguji…' : 'Uji sesi'}
			</button>
			<button disabled={busy !== ''} onclick={refresh}>
				{busy === 'refresh' ? 'Me-refresh…' : 'Refresh sesi'}
			</button>
			<button
				disabled={busy !== ''}
				onclick={() => {
					showReplace = !showReplace;
					confirmDelete = false;
				}}
			>
				Ganti header
			</button>
			<button
				disabled={busy !== ''}
				onclick={() => {
					confirmDelete = true;
					showReplace = false;
				}}
			>
				Hapus
			</button>
		</div>
	</div>

	{#if showReplace}
		<div class="card">
			<h2 style="margin-top: 0;">Ganti header utuh</h2>
			<p class="muted">
				Tempel header Cookie segar dari DevTools (akun yang sama). Cookie yang sama
				(id sama) hidup lagi — semua user yang di-assign ke cookie ini langsung bisa
				chat lagi tanpa re-assign. Conversation yang sudah fallback ke slot lain tidak
				kembali otomatis; conversation baru boleh pin ke cookie ini lagi bila
				least-loaded.
			</p>
			<label for="new-header">Header Cookie utuh (baru)</label>
			<textarea
				id="new-header"
				rows="4"
				placeholder="hatch_sess=…; hatch_vml=…; hatch_gw=…"
				bind:value={newHeader}
			></textarea>
			<div class="actions" style="margin-top: 0.75rem;">
				<button class="primary" disabled={busy !== ''} onclick={gantiHeader}>
					{busy === 'header' ? 'Menyimpan…' : 'Simpan header baru'}
				</button>
				<button
					disabled={busy !== ''}
					onclick={() => {
						showReplace = false;
						newHeader = '';
					}}>Batal</button
				>
			</div>
		</div>
	{/if}

	{#if confirmDelete}
		<ConfirmBar
			message="Hapus cookie ini? Bila masih ada assignment user, hapus akan ditolak (409) — lepas assignment dulu."
			confirmLabel="Ya, hapus"
			onconfirm={hapus}
			oncancel={() => (confirmDelete = false)}
		/>
	{/if}

	<div class="card">
		<h2 style="margin-top: 0;">Label &amp; flag tamu</h2>
		<label for="edit-label">Label</label>
		<input id="edit-label" type="text" bind:value={editLabel} />
		<Toggle
			label="Cookie khusus tamu (is_guest) — tidak pernah masuk assignment VIP/free"
			checked={editGuest}
			onchange={(v) => (editGuest = v)}
		/>
		<div class="actions" style="margin-top: 0.75rem;">
			<button class="primary" disabled={busy !== ''} onclick={simpanMeta}>
				{busy === 'meta' ? 'Menyimpan…' : 'Simpan'}
			</button>
		</div>
	</div>

	<div class="card">
		<h2 style="margin-top: 0;">User yang terdampak</h2>
		<p class="muted">
			User yang di-assign ke cookie ini. Bila cookie mati/habis, mereka fallback ke
			slot berikutnya dalam set-nya; yang tampil di sini adalah yang pin-nya masih
			di cookie ini.
		</p>
		<div class="table-wrap">
			<table>
				<thead>
					<tr><th>Email</th><th>Role</th><th>Slot</th><th>Conversation pin</th></tr>
				</thead>
				<tbody>
					{#each affected as a}
						<tr onclick={() => goto(`/pengguna/${a.user_id}`)}>
							<td>{a.email}</td>
							<td><span class="badge badge-{a.role}">{a.role}</span></td>
							<td>{a.slot}</td>
							<td>{a.pinned_conversations}</td>
						</tr>
					{/each}
					{#if affected.length === 0}
						<tr><td colspan="4" class="muted">Tidak ada user yang di-assign ke cookie ini.</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
	</div>
{/if}
