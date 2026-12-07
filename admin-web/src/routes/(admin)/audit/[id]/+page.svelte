<script lang="ts">
	import { page } from '$app/stores';
	import { fetchAuditLogs, formatDate, HttpError, type AuditLog } from '$lib/api';
	import { auditCache } from '$lib/cache';
	import { dict, t } from '$lib/i18n';
	import { onMount } from 'svelte';

	let log = $state<AuditLog | null>(null);
	let loading = $state(true);
	let error = $state('');

	const id = $page.params.id ?? '';

	onMount(async () => {
		const cached = auditCache.find(id);
		if (cached) {
			log = cached;
			loading = false;
			return;
		}
		try {
			const res = await fetchAuditLogs({ limit: 100, offset: 0 });
			auditCache.set(res.audit_logs);
			log = res.audit_logs.find((a) => a.id === id) ?? null;
			if (!log) error = t().audit.notFound;
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().audit.loadDetailError;
		} finally {
			loading = false;
		}
	});
</script>

<div class="actions" style="justify-content: flex-start;">
	<a class="btn btn-ghost" href="/audit">{$dict.audit.backToList}</a>
</div>

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error && !log}
	<div class="error">{error}</div>
{:else if log}
	<h1>{log.action}</h1>
	<div class="card">
		<dl class="kv">
			<dt>{$dict.audit.colActor}</dt>
			<dd>{log.actor_email ?? '—'}</dd>
			<dt>{$dict.audit.target}</dt>
			<dd>{log.target_type ?? '—'}{log.target_id ? ` — ${log.target_id}` : ''}</dd>
			<dt>{$dict.audit.time}</dt>
			<dd>{formatDate(log.created_at)}</dd>
			<dt>{$dict.audit.idLabel}</dt>
			<dd>{log.id}</dd>
		</dl>
	</div>
	<div class="card">
		<h2>{$dict.audit.detailTitle}</h2>
		<pre class="detail">{JSON.stringify(log.detail, null, 2) ?? '—'}</pre>
	</div>
{/if}
