<script lang="ts">
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import {
		ApiError,
		createKey,
		formatRupiah,
		getStoredUser,
		getUsage,
		isLoggedIn,
		listKeys,
		logout,
		revokeKey,
		type ApiKeyRow,
		type Usage,
		type User
	} from '$lib/api';

	let user = $state<User | null>(getStoredUser());
	let usage = $state<Usage | null>(null);
	let keys = $state<ApiKeyRow[]>([]);
	let loading = $state(true);
	let error = $state('');
	let newKeyName = $state('');
	let createdKey = $state<{ key: string; name: string } | null>(null);
	let creating = $state(false);
	let copied = $state(false);

	onMount(async () => {
		if (!isLoggedIn()) {
			goto('/masuk');
			return;
		}
		try {
			const [u, k] = await Promise.all([getUsage(), listKeys()]);
			usage = u;
			keys = k;
			// Role terbaru dari server (bukan dari token lama).
			if (user) user = { ...user, role: u.role };
		} catch (e) {
			error = e instanceof ApiError ? e.message : 'Gagal memuat pengaturan.';
		} finally {
			loading = false;
		}
	});

	async function handleCreateKey() {
		const name = newKeyName.trim() || 'API Key';
		creating = true;
		error = '';
		try {
			const res = await createKey(name);
			createdKey = { key: res.key, name: res.name };
			newKeyName = '';
			keys = await listKeys();
		} catch (e) {
			error = e instanceof ApiError ? e.message : 'Gagal membuat API key.';
		} finally {
			creating = false;
		}
	}

	async function handleRevoke(id: string, name: string) {
		if (!confirm(`Cabut API key "${name}"? Key ini langsung tidak bisa dipakai lagi.`)) return;
		try {
			await revokeKey(id);
			keys = await listKeys();
		} catch (e) {
			error = e instanceof ApiError ? e.message : 'Gagal mencabut API key.';
		}
	}

	async function copyKey() {
		if (!createdKey) return;
		try {
			await navigator.clipboard.writeText(createdKey.key);
			copied = true;
			setTimeout(() => (copied = false), 2000);
		} catch {
			/* clipboard tidak tersedia — user bisa seleksi manual */
		}
	}

	async function handleLogout() {
		await logout();
		goto('/');
	}

	function usagePercent(): number {
		if (!usage || usage.limit === null) return 0;
		return Math.min(100, Math.round((usage.total_tokens_estimated / usage.limit) * 100));
	}
</script>

<svelte:head>
	<title>Pengaturan — AiSenpai</title>
</svelte:head>

<div class="container">
	<h1>Pengaturan</h1>

	{#if loading}
		<p class="muted">Memuat…</p>
	{:else}
		{#if error}
			<p class="error">{error}</p>
		{/if}

		<section class="card">
			<h2>Profil</h2>
			{#if user}
				<p>Email: <b>{user.email}</b></p>
				<p>Role: <span class="badge {user.role}">{user.role}</span></p>
			{/if}
			{#if usage}
				<p class="small muted">Minggu: {usage.week_start} · {usage.note}</p>
			{/if}
			<button class="btn btn-ghost btn-sm" onclick={handleLogout}>Keluar dari akun</button>
		</section>

		<section class="card">
			<h2>Pemakaian minggu ini</h2>
			{#if usage}
				<p>
					<b>{usage.total_tokens_estimated.toLocaleString('id-ID')}</b>
					{#if usage.limit !== null}
						/ {usage.limit.toLocaleString('id-ID')} token
					{:else}
						token (tanpa batas — admin)
					{/if}
				</p>
				{#if usage.limit !== null}
					<div class="progress"><div style="width: {usagePercent()}%"></div></div>
					<p class="small muted">{usagePercent()}% terpakai</p>
				{/if}
				{#if usage.role === 'free'}
					<p>
						Butuh lebih? <a href="/premium">Upgrade ke VIP — 500 juta token/minggu</a>.
					</p>
				{/if}
			{:else}
				<p class="muted">Pemakaian tidak tersedia.</p>
			{/if}
		</section>

		<section class="card">
			<h2>API Keys</h2>
			<p class="muted small">
				Key untuk agen lain (mis. Hermes) lewat <code>POST /v1/chat/completions</code> — format
				OpenAI. Key lengkap hanya ditampilkan <b>sekali</b> saat dibuat; simpan baik-baik.
			</p>

			{#if createdKey}
				<div class="success">
					<p><b>Key baru "{createdKey.name}" — salin sekarang, tidak akan tampil lagi:</b></p>
					<p><code>{createdKey.key}</code></p>
					<button class="btn btn-sm" onclick={copyKey}>{copied ? 'Disalin ✓' : 'Salin key'}</button>
					<button class="btn btn-ghost btn-sm" onclick={() => (createdKey = null)}>Tutup</button>
				</div>
			{/if}

			<div class="key-form">
				<input
					type="text"
					placeholder="Nama key, mis. Hermes"
					bind:value={newKeyName}
					onkeydown={(e) => e.key === 'Enter' && handleCreateKey()}
				/>
				<button class="btn" onclick={handleCreateKey} disabled={creating}>
					{creating ? 'Membuat…' : 'Buat API key'}
				</button>
			</div>

			{#if keys.length === 0}
				<p class="muted">Belum ada API key.</p>
			{:else}
				<table class="keys-table">
					<thead>
						<tr><th>Nama</th><th>Prefix</th><th>Terakhir dipakai</th><th></th></tr>
					</thead>
					<tbody>
						{#each keys as k (k.id)}
							<tr>
								<td>{k.name}</td>
								<td><code>sk-aisenpai-{k.key_prefix}…</code></td>
								<td class="small muted">{k.last_used_at ?? 'belum pernah'}</td>
								<td>
									{#if k.is_active}
										<button class="btn btn-danger btn-sm" onclick={() => handleRevoke(k.id, k.name)}>
											Cabut
										</button>
									{:else}
										<span class="badge">dicabut</span>
									{/if}
								</td>
							</tr>
						{/each}
					</tbody>
				</table>
			{/if}
		</section>
	{/if}
</div>

<style>
	.container {
		display: flex;
		flex-direction: column;
		gap: 1rem;
	}
	.card h2 {
		margin-top: 0;
	}
	.key-form {
		display: flex;
		gap: 0.5rem;
		margin: 1rem 0;
	}
	.key-form input {
		flex: 1;
	}
	.keys-table {
		width: 100%;
		border-collapse: collapse;
		font-size: 0.92rem;
	}
	.keys-table th,
	.keys-table td {
		text-align: left;
		padding: 0.5rem;
		border-bottom: 1px solid var(--border);
	}
	@media (max-width: 640px) {
		.key-form {
			flex-direction: column;
		}
		.keys-table th:nth-child(3),
		.keys-table td:nth-child(3) {
			display: none;
		}
	}
</style>
