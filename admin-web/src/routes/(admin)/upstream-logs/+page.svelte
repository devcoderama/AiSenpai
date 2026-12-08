<script lang="ts">
	import { goto } from '$app/navigation';
	import { fetchUpstreamLogs, formatDate, HttpError, type UpstreamChatLog } from '$lib/api';
	import { dict, t } from '$lib/i18n';
	import { onMount } from 'svelte';

	const PAGE_SIZE = 20;

	let logs = $state<UpstreamChatLog[]>([]);
	let offset = $state(0);
	let hasMore = $state(false);
	let loading = $state(true);
	let error = $state('');
	let filterOutcome = $state('');

	onMount(() => muat(0));

	async function muat(newOffset: number) {
		loading = true;
		error = '';
		try {
			const res = await fetchUpstreamLogs({ limit: PAGE_SIZE, offset: newOffset });
			logs = res.upstream_logs;
			offset = newOffset;
			hasMore = res.upstream_logs.length === PAGE_SIZE;
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().upstreamLogs.loadError;
		} finally {
			loading = false;
		}
	}

	function badgeOutcome(outcome: string): string {
		if (outcome === 'done') return 'badge-active';
		if (outcome === 'timeout' || outcome === 'page_not_ready' || outcome === 'onboarding')
			return 'badge-pending';
		if (outcome === 'session_dead' || outcome === 'error' || outcome === 'quota')
			return 'badge-failed';
		return '';
	}

	function threadPendek(threadId: string | null): string {
		if (!threadId) return '—';
		return threadId.length > 8 ? `${threadId.slice(0, 8)}…` : threadId;
	}

	let filtered = $derived(
		filterOutcome
			? logs.filter((l) => l.outcome.toLowerCase().includes(filterOutcome.toLowerCase()))
			: logs
	);
</script>

<svelte:head>
	<title>{$dict.upstreamLogs.title} — AiSenpai {$dict.common.admin}</title>
</svelte:head>

<h1>{$dict.upstreamLogs.title}</h1>
<p class="muted">{$dict.upstreamLogs.hint}</p>

<div class="card">
	<label for="filter">{$dict.upstreamLogs.filterLabel}</label>
	<input
		id="filter"
		type="search"
		placeholder={$dict.upstreamLogs.filterPlaceholder}
		bind:value={filterOutcome}
	/>
</div>

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={() => muat(offset)}>{$dict.common.retry}</button></div>
{:else}
	<div class="card">
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>{$dict.upstreamLogs.colUser}</th>
						<th>{$dict.upstreamLogs.colCookie}</th>
						<th>{$dict.upstreamLogs.colOutcome}</th>
						<th>{$dict.upstreamLogs.colThread}</th>
						<th>{$dict.upstreamLogs.colTime}</th>
					</tr>
				</thead>
				<tbody>
					{#each filtered as log}
						<tr onclick={() => goto(`/upstream-logs/${log.id}`)}>
							<td>{log.user_email ?? $dict.upstreamLogs.guest}</td>
							<td>{log.cookie_label ?? '—'}</td>
							<td><span class="badge {badgeOutcome(log.outcome)}">{log.outcome}</span></td>
							<td>{threadPendek(log.thread_id)}</td>
							<td>{formatDate(log.created_at)}</td>
						</tr>
					{/each}
					{#if filtered.length === 0}
						<tr><td colspan="5" class="muted">{$dict.upstreamLogs.empty}</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div class="pager">
			<button disabled={offset === 0} onclick={() => muat(offset - PAGE_SIZE)}
				>{$dict.common.prev}</button
			>
			<button disabled={!hasMore} onclick={() => muat(offset + PAGE_SIZE)}
				>{$dict.common.next}</button
			>
		</div>
	</div>
{/if}
