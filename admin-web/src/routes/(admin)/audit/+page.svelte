<script lang="ts">
	import { goto } from '$app/navigation';
	import { fetchAuditLogs, formatDate, HttpError, type AuditLog } from '$lib/api';
	import { auditCache } from '$lib/cache';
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
			error = e instanceof HttpError ? e.message : 'Gagal memuat audit log.';
		} finally {
			loading = false;
		}
	}

	function detailSingkat(log: AuditLog): string {
		const d = log.detail as Record<string, unknown> | null;
		if (!d) return '—';
		if (log.action === 'role_change') {
			return `${String(d.email ?? '')}: ${String(d.old_role ?? '?')} → ${String(d.new_role ?? '?')}`;
		}
		return JSON.stringify(d).slice(0, 80);
	}

	let filtered = $derived(
		filterAction
			? logs.filter((l) => l.action.toLowerCase().includes(filterAction.toLowerCase()))
			: logs
	);
</script>

<h1>Audit Log</h1>
<p class="muted">Siapa melakukan apa, kapan. Klik baris untuk melihat detail lengkap.</p>

<div class="card">
	<label for="filter">Filter aksi (mis. role_change)</label>
	<input id="filter" type="search" placeholder="role_change" bind:value={filterAction} />
</div>

{#if loading}
	<p class="muted">Memuat…</p>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={() => muat(offset)}>Coba lagi</button></div>
{:else}
	<div class="card">
		<div class="table-wrap">
			<table>
				<thead>
					<tr><th>Aktor</th><th>Aksi</th><th>Detail</th><th>Waktu</th></tr>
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
						<tr><td colspan="4" class="muted">Tidak ada log.</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div class="pager">
			<button disabled={offset === 0} onclick={() => muat(offset - PAGE_SIZE)}>‹ Sebelumnya</button>
			<button disabled={!hasMore} onclick={() => muat(offset + PAGE_SIZE)}>Berikutnya ›</button>
		</div>
	</div>
{/if}
