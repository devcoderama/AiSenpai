<script lang="ts">
	import { page } from '$app/stores';
	import { fetchAuditLogs, formatDate, HttpError, type AuditLog } from '$lib/api';
	import { auditCache } from '$lib/cache';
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
			if (!log) error = 'Log tidak ditemukan di 100 terbaru.';
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal memuat log.';
		} finally {
			loading = false;
		}
	});
</script>

<div class="actions" style="justify-content: flex-start;">
	<a class="btn" href="/audit">‹ Daftar audit log</a>
</div>

{#if loading}
	<p class="muted">Memuat…</p>
{:else if error && !log}
	<div class="error">{error}</div>
{:else if log}
	<h1>{log.action}</h1>
	<div class="card">
		<dl class="kv">
			<dt>Aktor</dt>
			<dd>{log.actor_email ?? '—'}</dd>
			<dt>Target</dt>
			<dd>{log.target_type ?? '—'}{log.target_id ? ` — ${log.target_id}` : ''}</dd>
			<dt>Waktu</dt>
			<dd>{formatDate(log.created_at)}</dd>
			<dt>ID</dt>
			<dd>{log.id}</dd>
		</dl>
	</div>
	<div class="card">
		<h2>Detail</h2>
		<pre class="detail">{JSON.stringify(log.detail, null, 2) ?? '—'}</pre>
	</div>
{/if}
