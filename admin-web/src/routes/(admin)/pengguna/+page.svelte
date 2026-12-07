<script lang="ts">
	import { goto } from '$app/navigation';
	import {
		fetchUsers,
		HttpError,
		type AdminUser
	} from '$lib/api';
	import { userCache } from '$lib/cache';
	import { onMount } from 'svelte';

	const PAGE_SIZE = 20;

	let users = $state<AdminUser[]>([]);
	let q = $state('');
	let offset = $state(0);
	let hasMore = $state(false);
	let loading = $state(true);
	let error = $state('');
	let searchInput = $state('');

	onMount(() => muat(0, ''));

	async function muat(newOffset: number, query: string) {
		loading = true;
		error = '';
		try {
			const res = await fetchUsers({ q: query || undefined, limit: PAGE_SIZE, offset: newOffset });
			users = res.users;
			offset = newOffset;
			q = query;
			hasMore = res.users.length === PAGE_SIZE;
			userCache.set(res.users);
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal memuat pengguna.';
		} finally {
			loading = false;
		}
	}

	function cari() {
		muat(0, searchInput.trim());
	}
</script>

<h1>Pengguna</h1>
<p class="muted">Klik baris untuk membuka detail &amp; ubah role.</p>

<div class="card">
	<label for="cari">Cari email</label>
	<input
		id="cari"
		type="search"
		placeholder="nama@contoh.id"
		bind:value={searchInput}
		onkeydown={(e) => e.key === 'Enter' && cari()}
	/>
	<div class="actions" style="margin-top: 0.75rem;">
		<button class="primary" onclick={cari}>Cari</button>
		{#if q}
			<button
				onclick={() => {
					searchInput = '';
					muat(0, '');
				}}>Hapus filter</button
			>
		{/if}
	</div>
</div>

{#if loading}
	<p class="muted">Memuat…</p>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={() => muat(offset, q)}>Coba lagi</button></div>
{:else}
	<div class="card">
		<div class="table-wrap">
			<table>
				<thead>
					<tr><th>Email</th><th>Role</th><th>Token minggu ini</th></tr>
				</thead>
				<tbody>
					{#each users as u}
						<tr onclick={() => goto(`/pengguna/${u.id}`)}>
							<td>{u.email}{u.is_banned ? ' (diblokir)' : ''}</td>
							<td><span class="badge badge-{u.role}">{u.role}</span></td>
							<td>{u.tokens_this_week.toLocaleString('id-ID')}</td>
						</tr>
					{/each}
					{#if users.length === 0}
						<tr><td colspan="3" class="muted">Tidak ada pengguna.</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div class="pager">
			<button disabled={offset === 0} onclick={() => muat(offset - PAGE_SIZE, q)}>‹ Sebelumnya</button>
			<button disabled={!hasMore} onclick={() => muat(offset + PAGE_SIZE, q)}>Berikutnya ›</button>
		</div>
	</div>
{/if}
