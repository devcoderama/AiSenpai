<script lang="ts">
	import { page } from '$app/stores';
	import { fetchPayments, formatDate, formatRupiah, HttpError, type AdminPayment } from '$lib/api';
	import { paymentCache } from '$lib/cache';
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
			if (!payment) error = 'Pembayaran tidak ditemukan di 100 terbaru.';
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal memuat pembayaran.';
		} finally {
			loading = false;
		}
	});
</script>

<div class="actions" style="justify-content: flex-start;">
	<a class="btn" href="/pembayaran">‹ Daftar pembayaran</a>
</div>

{#if loading}
	<p class="muted">Memuat…</p>
{:else if error && !payment}
	<div class="error">{error}</div>
{:else if payment}
	<h1>{formatRupiah(payment.amount_idr)} — {payment.channel}</h1>
	<div class="card">
		<dl class="kv">
			<dt>Email</dt>
			<dd>{payment.user_email}</dd>
			<dt>Status</dt>
			<dd><span class="badge badge-{payment.status}">{payment.status}</span></dd>
			<dt>Paket</dt>
			<dd>{payment.plan_slug}</dd>
			<dt>Reference</dt>
			<dd>{payment.reference}</dd>
			<dt>Trx Tokopay</dt>
			<dd>{payment.tokopay_trx_id ?? '—'}</dd>
			<dt>Dibuat</dt>
			<dd>{formatDate(payment.created_at)}</dd>
			<dt>Dibayar</dt>
			<dd>{formatDate(payment.paid_at)}</dd>
			<dt>ID</dt>
			<dd>{payment.id}</dd>
		</dl>
	</div>
	<p class="muted">
		Status payment hanya berubah lewat webhook Tokopay terverifikasi atau
		cek status server-side — tidak bisa diubah dari dashboard.
	</p>
{/if}
