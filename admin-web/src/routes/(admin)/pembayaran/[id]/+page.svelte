<script lang="ts">
	import { page } from '$app/stores';
	import { fetchPayments, formatDate, formatRupiah, HttpError, type AdminPayment } from '$lib/api';
	import { paymentCache } from '$lib/cache';
	import { dict, t } from '$lib/i18n';
	import { onMount } from 'svelte';

	let payment = $state<AdminPayment | null>(null);
	let loading = $state(true);
	let error = $state('');

	const id = $page.params.id ?? '';

	onMount(async () => {
		const cached = paymentCache.find(id);
		if (cached) {
			payment = cached;
			loading = false;
			return;
		}
		try {
			const res = await fetchPayments({ limit: 100, offset: 0 });
			paymentCache.set(res.payments);
			payment = res.payments.find((p) => p.id === id) ?? null;
			if (!payment) error = t().payments.notFound;
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().payments.loadDetailError;
		} finally {
			loading = false;
		}
	});
</script>

<div class="actions" style="justify-content: flex-start;">
	<a class="btn btn-ghost" href="/pembayaran">{$dict.payments.backToList}</a>
</div>

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error && !payment}
	<div class="error">{error}</div>
{:else if payment}
	<h1>{formatRupiah(payment.amount_idr)} — {payment.channel}</h1>
	<div class="card">
		<dl class="kv">
			<dt>{$dict.payments.colEmail}</dt>
			<dd>{payment.user_email}</dd>
			<dt>{$dict.payments.colStatus}</dt>
			<dd><span class="badge badge-{payment.status}">{payment.status}</span></dd>
			<dt>{$dict.payments.plan}</dt>
			<dd>{payment.plan_slug}</dd>
			<dt>{$dict.payments.reference}</dt>
			<dd>{payment.reference}</dd>
			<dt>{$dict.payments.trx}</dt>
			<dd>{payment.tokopay_trx_id ?? '—'}</dd>
			<dt>{$dict.payments.created}</dt>
			<dd>{formatDate(payment.created_at)}</dd>
			<dt>{$dict.payments.paid}</dt>
			<dd>{formatDate(payment.paid_at)}</dd>
			<dt>{$dict.payments.idLabel}</dt>
			<dd>{payment.id}</dd>
		</dl>
	</div>
	<p class="muted">
		{$dict.payments.note}
	</p>
{/if}
