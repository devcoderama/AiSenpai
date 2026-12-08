<script lang="ts">
	import { page } from '$app/stores';
	import { fetchUpstreamLog, formatDate, HttpError, type UpstreamChatLog } from '$lib/api';
	import { dict, t } from '$lib/i18n';
	import { onMount } from 'svelte';

	let log = $state<UpstreamChatLog | null>(null);
	let loading = $state(true);
	let error = $state('');
	let disalin = $state<'prompt' | 'response' | ''>('');

	const id = $page.params.id ?? '';

	onMount(async () => {
		try {
			const res = await fetchUpstreamLog(id);
			log = res.upstream_log;
		} catch (e) {
			if (e instanceof HttpError && e.status === 404) {
				error = t().upstreamLogs.notFound;
			} else {
				error = e instanceof HttpError ? e.message : t().upstreamLogs.loadDetailError;
			}
		} finally {
			loading = false;
		}
	});

	function badgeOutcome(outcome: string): string {
		if (outcome === 'done') return 'badge-active';
		if (outcome === 'timeout' || outcome === 'page_not_ready' || outcome === 'onboarding')
			return 'badge-pending';
		if (outcome === 'session_dead' || outcome === 'error' || outcome === 'quota')
			return 'badge-failed';
		return '';
	}

	function ms(nilai: number | null): string {
		return nilai === null ? '—' : `${nilai} ms`;
	}

	async function salin(teks: string, mana: 'prompt' | 'response') {
		try {
			await navigator.clipboard.writeText(teks);
		} catch {
			// Fallback bila clipboard API tidak tersedia (konteks non-aman).
			const ta = document.createElement('textarea');
			ta.value = teks;
			document.body.appendChild(ta);
			ta.select();
			try {
				document.execCommand('copy');
			} catch {
				// Abaikan — tombol tetap tidak merusak halaman.
			}
			ta.remove();
		}
		disalin = mana;
		setTimeout(() => {
			if (disalin === mana) disalin = '';
		}, 2000);
	}
</script>

{#if log}
	<div class="actions">
		<a class="btn btn-ghost" href="/upstream-logs">{$dict.upstreamLogs.backToList}</a>
		<button onclick={() => salin(log?.prompt_text ?? '', 'prompt')}>
			{$dict.upstreamLogs.copyPrompt}{disalin === 'prompt' ? ` — ${$dict.upstreamLogs.copied}` : ''}
		</button>
		<button onclick={() => salin(log?.response_text ?? '', 'response')}>
			{$dict.upstreamLogs.copyResponse}{disalin === 'response'
				? ` — ${$dict.upstreamLogs.copied}`
				: ''}
		</button>
	</div>
{/if}

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error && !log}
	<div class="error">{error}</div>
{:else if log}
	<h1>{$dict.upstreamLogs.title}</h1>
	<div class="card">
		<h2>{$dict.upstreamLogs.metaTitle}</h2>
		<dl class="kv">
			<dt>{$dict.upstreamLogs.outcome}</dt>
			<dd><span class="badge {badgeOutcome(log.outcome)}">{log.outcome}</span></dd>
			<dt>{$dict.upstreamLogs.conversation}</dt>
			<dd>{log.conversation_id ?? '—'}</dd>
			<dt>{$dict.upstreamLogs.user}</dt>
			<dd>{log.user_email ?? $dict.upstreamLogs.guest}</dd>
			<dt>{$dict.upstreamLogs.cookie}</dt>
			<dd>{log.cookie_label ?? '—'}</dd>
			<dt>{$dict.upstreamLogs.thread}</dt>
			<dd>{log.thread_id ?? '—'}</dd>
			<dt>{$dict.upstreamLogs.firstToken}</dt>
			<dd>{ms(log.first_token_ms)}</dd>
			<dt>{$dict.upstreamLogs.duration}</dt>
			<dd>{ms(log.duration_ms)}</dd>
			<dt>{$dict.upstreamLogs.time}</dt>
			<dd>{formatDate(log.created_at)}</dd>
			<dt>{$dict.upstreamLogs.idLabel}</dt>
			<dd>{log.id}</dd>
		</dl>
	</div>
	<div class="card">
		<h2>{$dict.upstreamLogs.promptTitle}</h2>
		<pre class="detail">{log.prompt_text || '—'}</pre>
	</div>
	<div class="card">
		<h2>{$dict.upstreamLogs.responseTitle}</h2>
		<pre class="detail">{log.response_text || '—'}</pre>
	</div>
{/if}
