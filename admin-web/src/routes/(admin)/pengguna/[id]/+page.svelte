<script lang="ts">
	import { page } from '$app/stores';
	import {
		changeUserRole,
		fetchUsers,
		formatDate,
		HttpError,
		type AdminUser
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

	const id = $page.params.id ?? '';

	onMount(async () => {
		const cached = userCache.find(id);
		if (cached) {
			user = cached;
			loading = false;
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
	});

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
{/if}
