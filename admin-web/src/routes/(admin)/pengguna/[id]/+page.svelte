<script lang="ts">
	import { page } from '$app/stores';
	import {
		addUserCookie,
		changeUserRole,
		fetchCookies,
		fetchUserCookies,
		fetchUsers,
		formatDate,
		HttpError,
		removeUserCookie,
		type AdminUser,
		type CookieAssignment,
		type UpstreamCookie
	} from '$lib/api';
	import { userCache } from '$lib/cache';
	import ConfirmBar from '$lib/ConfirmBar.svelte';
	import { onMount } from 'svelte';

	let user = $state<AdminUser | null>(null);
	let loading = $state(true);
	let error = $state('');
	let info = $state('');
	let pendingRole = $state<'admin' | 'vip' | 'free' | null>(null);
	let saving = $state(false);

	// Cookie upstream (Modul 10): set tetap per user — VIP 5 slot, free 1 slot.
	let assignments = $state<CookieAssignment[]>([]);
	let healthyCookies = $state<UpstreamCookie[]>([]);
	let cookieError = $state('');
	let cookieInfo = $state('');
	let cookieSaving = $state(false);
	let newCookieId = $state('');
	let newSlot = $state(1);
	let pendingRemove = $state<string | null>(null);

	const id = $page.params.id ?? '';

	onMount(async () => {
		const cached = userCache.find(id);
		if (cached) {
			user = cached;
			loading = false;
			await muatCookie();
			return;
		}
		try {
			const res = await fetchUsers({ limit: 100, offset: 0 });
			userCache.set(res.users);
			user = res.users.find((u) => u.id === id) ?? null;
			if (!user) error = 'Pengguna tidak ditemukan di 100 terbaru.';
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal memuat pengguna.';
		} finally {
			loading = false;
		}
		if (user) await muatCookie();
	});

	async function muatCookie() {
		cookieError = '';
		try {
			const [res, all] = await Promise.all([fetchUserCookies(id), fetchCookies()]);
			assignments = res.assignments;
			healthyCookies = all.cookies.filter((c) => c.status === 'active' && !c.is_guest);
			if (healthyCookies.length > 0 && !newCookieId) newCookieId = healthyCookies[0].id;
		} catch (e) {
			cookieError = e instanceof HttpError ? e.message : 'Gagal memuat assignment cookie.';
		}
	}

	async function tambahAssignment() {
		if (!newCookieId) {
			cookieError = 'Tidak ada cookie sehat yang bisa di-assign.';
			return;
		}
		cookieSaving = true;
		cookieError = '';
		cookieInfo = '';
		try {
			await addUserCookie(id, { cookie_id: newCookieId, slot: newSlot });
			cookieInfo = `Assignment slot ${newSlot} ditambahkan.`;
			await muatCookie();
		} catch (e) {
			cookieError = e instanceof HttpError ? e.message : 'Gagal menambah assignment.';
		} finally {
			cookieSaving = false;
		}
	}

	async function lepasAssignment(cookieId: string) {
		pendingRemove = null;
		cookieSaving = true;
		cookieError = '';
		cookieInfo = '';
		try {
			await removeUserCookie(id, cookieId);
			cookieInfo = 'Assignment dilepas.';
			await muatCookie();
		} catch (e) {
			cookieError = e instanceof HttpError ? e.message : 'Gagal melepas assignment.';
		} finally {
			cookieSaving = false;
		}
	}

	async function ubahRole() {
		if (!user || !pendingRole) return;
		const target = pendingRole;
		pendingRole = null;
		saving = true;
		error = '';
		info = '';
		try {
			const res = await changeUserRole(user.id, target);
			user = { ...user, role: res.role };
			info = `Role ${res.email} diubah: ${res.old_role} → ${res.role}. Tercatat di audit log.`;
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal mengubah role.';
		} finally {
			saving = false;
		}
	}
</script>

<div class="actions" style="justify-content: flex-start;">
	<a class="btn" href="/pengguna">‹ Daftar pengguna</a>
</div>

{#if loading}
	<p class="muted">Memuat…</p>
{:else if error && !user}
	<div class="error">{error}</div>
{:else if user}
	<h1>{user.email}</h1>
	<div class="card">
		<dl class="kv">
			<dt>Role</dt>
			<dd><span class="badge badge-{user.role}">{user.role}</span></dd>
			<dt>Token minggu ini</dt>
			<dd>{user.tokens_this_week.toLocaleString('id-ID')} (estimasi)</dd>
			<dt>Status</dt>
			<dd>{user.is_banned ? 'Diblokir' : 'Aktif'}</dd>
			<dt>Terdaftar</dt>
			<dd>{formatDate(user.created_at)}</dd>
			<dt>ID</dt>
			<dd>{user.id}</dd>
		</dl>
	</div>

	{#if error}
		<div class="error">{error}</div>
	{/if}
	{#if info}
		<div class="success">{info}</div>
	{/if}

	<div class="card">
		<h2>Ubah role</h2>
		<p class="muted">
			Perubahan dicatat di audit log. Role sendiri tidak bisa diubah dari sini
			(backend menolak).
		</p>
		{#if pendingRole}
			<ConfirmBar
				message="Ubah role {user.email} menjadi {pendingRole}?"
				confirmLabel="Ya, ubah role"
				onconfirm={ubahRole}
				oncancel={() => (pendingRole = null)}
			/>
		{:else}
			<div class="actions">
				<button
					class="danger"
					disabled={saving || user.role === 'admin'}
					onclick={() => (pendingRole = 'admin')}>Jadikan Admin</button
				>
				<button
					class="warn"
					disabled={saving || user.role === 'vip'}
					onclick={() => (pendingRole = 'vip')}>Jadikan VIP</button
				>
				<button
					disabled={saving || user.role === 'free'}
					onclick={() => (pendingRole = 'free')}>Jadikan Free</button
				>
			</div>
		{/if}
	</div>

	<div class="card">
		<h2>Cookie upstream</h2>
		<p class="muted">
			Set tetap cookie user ini (Modul 10): VIP 5 slot, free 1 slot. Slot 1–5 adalah
			urutan fallback bila token habis/sesi mati. Admin tidak punya assignment
			(pakai semua cookie). Set tidak berubah otomatis — hanya admin yang mengubah
			di sini, atau sistem saat first chat / top-up.
		</p>
		{#if cookieError}
			<div class="error">{cookieError}</div>
		{/if}
		{#if cookieInfo}
			<div class="success">{cookieInfo}</div>
		{/if}
		{#if pendingRemove}
			<ConfirmBar
				message="Lepas assignment cookie ini dari user?"
				confirmLabel="Ya, lepas"
				onconfirm={() => lepasAssignment(pendingRemove as string)}
				oncancel={() => (pendingRemove = null)}
			/>
		{/if}
		<div class="table-wrap">
			<table>
				<thead>
					<tr><th>Slot</th><th>Cookie</th><th>Status</th><th>Di-assign</th><th></th></tr>
				</thead>
				<tbody>
					{#each assignments as a}
						<tr>
							<td>{a.slot}</td>
							<td>
								<a href="/cookie/{a.cookie_id}">{a.label}</a>
								<br /><span class="muted" style="font-size: 0.8rem;">{a.cookie_names.join(', ')}</span>
							</td>
							<td><span class="badge badge-{a.status}">{a.status}</span></td>
							<td>{formatDate(a.assigned_at)}</td>
							<td>
								<button
									disabled={cookieSaving}
									onclick={() => (pendingRemove = a.cookie_id)}>Lepas</button
								>
							</td>
						</tr>
					{/each}
					{#if assignments.length === 0}
						<tr><td colspan="5" class="muted">Belum ada assignment — dibuat otomatis saat user pertama kali chat.</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div style="margin-top: 0.75rem;">
			<label for="new-cookie">Tambah assignment manual</label>
			<div style="display: flex; gap: 0.5rem; flex-wrap: wrap;">
				<select id="new-cookie" bind:value={newCookieId} style="flex: 1; min-width: 12rem;">
					{#each healthyCookies as c}
						<option value={c.id}>{c.label} ({c.cookie_names.join(', ')})</option>
					{/each}
					{#if healthyCookies.length === 0}
						<option value="">— tidak ada cookie sehat —</option>
					{/if}
				</select>
				<label for="new-slot" style="align-self: center;">Slot</label>
				<input
					id="new-slot"
					type="number"
					min="1"
					max="5"
					bind:value={newSlot}
					style="width: 4.5rem;"
				/>
				<button
					class="primary"
					disabled={cookieSaving || healthyCookies.length === 0}
					onclick={tambahAssignment}
				>
					{cookieSaving ? 'Menyimpan…' : 'Tambah'}
				</button>
			</div>
		</div>
	</div>
{/if}
