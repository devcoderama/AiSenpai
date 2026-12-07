<script lang="ts">
	import { goto } from '$app/navigation';
	import { fetchAuditLogs, formatDate, HttpError, type AuditLog } from '$lib/api';
	import { auditCache } from '$lib/cache';
	import { dict, t } from '$lib/i18n';
	import { onMount } from 'svelte';

	const PAGE_SIZE = 20;

	let logs = $state<AuditLog[]>([]);
	let offset = $state(0);
	let hasMore = $state(false);
	let loading = $state(true);
	let error = $state('');
	let filterAction = $state('');

	onMount(() => muat(0));

	async function muat(newOffset: number) {
		loading = true;
		error = '';
		try {
			const res = await fetchAuditLogs({ limit: PAGE_SIZE, offset: newOffset });
			logs = res.audit_logs;
			offset = newOffset;
			hasMore = res.audit_logs.length === PAGE_SIZE;
			auditCache.set(res.audit_logs);
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().audit.loadError;
		} finally {
			loading = false;
		}
	}

	function detailSingkat(log: AuditLog): string {
		const d = log.detail as Record<string, unknown> | null;
		if (!d) return '—';
		if (log.action === 'role_change') {
			return t().audit.roleChange(
				String(d.email ?? ''),
				String(d.old_role ?? '?'),
				String(d.new_role ?? '?')
			);
		}
		return JSON.stringify(d).slice(0, 80);
	}

	let filtered = $derived(
		filterAction
			? logs.filter((l) => l.action.toLowerCase().includes(filterAction.toLowerCase()))
			: logs
	);
</script>

<svelte:head>
	<title>{$dict.audit.title} — AiSenpai {$dict.common.admin}</title>
</svelte:head>

<h1>{$dict.audit.title}</h1>
<p class="muted">{$dict.audit.hint}</p>

<div class="card">
	<label for="filter">{$dict.audit.filterLabel}</label>
	<input
		id="filter"
		type="search"
		placeholder={$dict.audit.filterPlaceholder}
		bind:value={filterAction}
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
						<th>{$dict.audit.colActor}</th>
						<th>{$dict.audit.colAction}</th>
						<th>{$dict.audit.colDetail}</th>
						<th>{$dict.audit.colTime}</th>
					</tr>
				</thead>
				<tbody>
					{#each filtered as log}
						<tr onclick={() => goto(`/audit/${log.id}`)}>
							<td>{log.actor_email ?? '—'}</td>
							<td>{log.action}</td>
							<td>{detailSingkat(log)}</td>
							<td>{formatDate(log.created_at)}</td>
						</tr>
					{/each}
					{#if filtered.length === 0}
						<tr><td colspan="4" class="muted">{$dict.audit.empty}</td></tr>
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
