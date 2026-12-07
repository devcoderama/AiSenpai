<script lang="ts">
	import { goto } from '$app/navigation';
	import { fetchUsers, HttpError, type AdminUser } from '$lib/api';
	import { userCache } from '$lib/cache';
	import { dict, fmtNum, t } from '$lib/i18n';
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
			error = e instanceof HttpError ? e.message : t().users.loadError;
		} finally {
			loading = false;
		}
	}

	function cari() {
		muat(0, searchInput.trim());
	}
</script>

<svelte:head>
	<title>{$dict.users.title} — AiSenpai {$dict.common.admin}</title>
</svelte:head>

<h1>{$dict.users.title}</h1>
<p class="muted">{$dict.users.hint}</p>

<div class="card">
	<label for="cari">{$dict.users.searchLabel}</label>
	<input
		id="cari"
		type="search"
		placeholder={$dict.users.searchPlaceholder}
		bind:value={searchInput}
		onkeydown={(e) => e.key === 'Enter' && cari()}
	/>
	<div class="actions" style="margin-top: 0.75rem;">
		<button class="btn" onclick={cari}>{$dict.users.searchBtn}</button>
		{#if q}
			<button
				class="btn btn-ghost"
				onclick={() => {
					searchInput = '';
					muat(0, '');
				}}>{$dict.users.clearFilter}</button
			>
		{/if}
	</div>
</div>

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={() => muat(offset, q)}>{$dict.common.retry}</button></div>
{:else}
	<div class="card">
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>{$dict.users.colEmail}</th>
						<th>{$dict.users.colRole}</th>
						<th>{$dict.users.colTokens}</th>
					</tr>
				</thead>
				<tbody>
					{#each users as u}
						<tr onclick={() => goto(`/pengguna/${u.id}`)}>
							<td>{u.email}{u.is_banned ? ` (${$dict.users.banned})` : ''}</td>
							<td><span class="badge badge-{u.role}">{u.role}</span></td>
							<td>{fmtNum(u.tokens_this_week)}</td>
						</tr>
					{/each}
					{#if users.length === 0}
						<tr><td colspan="3" class="muted">{$dict.users.empty}</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div class="pager">
			<button disabled={offset === 0} onclick={() => muat(offset - PAGE_SIZE, q)}
				>{$dict.common.prev}</button
			>
			<button disabled={!hasMore} onclick={() => muat(offset + PAGE_SIZE, q)}
				>{$dict.common.next}</button
			>
		</div>
	</div>
{/if}
