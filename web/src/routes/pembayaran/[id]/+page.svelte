<script lang="ts">
	// Detail pembayaran — /pembayaran/<id>.
	// Status di-auto-refresh tiap 30 detik sampai terminal
	// (paid/expired/failed/cancelled). 404 / milik user lain -> error
	// generik saja (jangan bocorkan detail).
	import Icon from '$lib/Icon.svelte';
	import Skeleton from '$lib/Skeleton.svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { onDestroy, onMount } from 'svelte';
	import {
		ApiError,
		checkPayment,
		formatRupiah,
		getPayment,
		isLoggedIn,
		type Payment
	} from '$lib/api';
	import { dict, fmtDateTime } from '$lib/i18n';

	const TERMINAL = new Set(['paid', 'expired', 'failed', 'cancelled']);

	let id = $derived(page.params.id ?? '');
	let payment = $state<Payment | null>(null);
	let loading = $state(true);
	let error = $state('');
	let checking = $state(false);
	let checkResult = $state('');
	let copied = $state(false);
	let timer: ReturnType<typeof setInterval> | null = null;

	function statusLabel(status: string): string {
		switch (status) {
			case 'paid':
				return $dict.paymentDetail.statusPaid;
			case 'failed':
				return $dict.paymentDetail.statusFailed;
			case 'expired':
				return $dict.paymentDetail.statusExpired;
			case 'cancelled':
				return $dict.paymentDetail.statusCancelled;
			default:
				return $dict.paymentDetail.statusPending;
		}
	}

	async function refresh() {
		if (!id) return;
		try {
			const res = await getPayment(id);
			payment = res;
			if (TERMINAL.has(payment.status)) stopAutoRefresh();
		} catch {
			error = $dict.paymentDetail.loadError;
			stopAutoRefresh();
		}
	}

	function stopAutoRefresh() {
		if (timer !== null) {
			clearInterval(timer);
			timer = null;
		}
	}

	onMount(async () => {
		if (!isLoggedIn()) {
			goto('/masuk');
			return;
		}
		if (!id) {
			error = $dict.paymentDetail.notFound;
			loading = false;
			return;
		}
		await refresh();
		loading = false;
		if (payment && !TERMINAL.has(payment.status)) {
			timer = setInterval(refresh, 30_000);
		}
	});

	onDestroy(stopAutoRefresh);

	async function handleCheck() {
		if (!payment) return;
		checking = true;
		checkResult = '';
		try {
			const res = await checkPayment(payment.id);
			// Backend mengembalikan status datar (tanpa objek payment) —
			// tempel ke baris yang sudah ada, lalu refresh penuh.
			payment = { ...payment, status: res.status };
			if (res.status === 'paid') {
				checkResult = $dict.paymentDetail.paidMsg;
				stopAutoRefresh();
			} else {
				checkResult = $dict.paymentDetail.stillPending(
					res.status,
					res.gateway_status ?? '-'
				);
			}
		} catch (e) {
			checkResult = e instanceof ApiError ? e.message : $dict.paymentDetail.checkError;
		} finally {
			checking = false;
		}
	}

	async function copyVa() {
		if (!payment?.va_number) return;
		try {
			await navigator.clipboard.writeText(payment.va_number);
			copied = true;
			setTimeout(() => (copied = false), 2000);
		} catch {
			/* abaikan — nomor tetap terlihat di layar */
		}
	}
</script>

<svelte:head>
	<title>{$dict.paymentDetail.title}</title>
</svelte:head>

<div class="container narrow">
	<a class="back-link" href="/premium">
		<Icon name="arrow-left" /> {$dict.paymentDetail.backToPlans}
	</a>
	<h1>{$dict.paymentDetail.heading}</h1>

	{#if loading}
		<Skeleton lines={5} />
	{:else if error || !payment}
		<p class="error">{error || $dict.paymentDetail.notFound}</p>
	{:else}
		{#if payment.status === 'paid'}
			<section class="card success-card">
				<h2>
					<Icon name="circle-check" /> {$dict.paymentDetail.vipActive}
				</h2>
				<p>{$dict.paymentDetail.vipActiveDesc}</p>
				<a class="btn" href="/chat">{$dict.paymentDetail.goToChat}</a>
			</section>
		{/if}

		<section class="card">
			<p>
				{$dict.paymentDetail.reference}: <code>{payment.reference}</code><br />
				{$dict.paymentDetail.amount}: <b>{formatRupiah(payment.amount_idr)}</b><br />
				{$dict.paymentDetail.plan}: <b>{payment.plan_slug}</b><br />
				{$dict.paymentDetail.method}: <b>{payment.channel}</b><br />
				{$dict.paymentDetail.status}:
				<span class="badge {payment.status === 'paid' ? 'vip' : ''}"
					>{statusLabel(payment.status)}</span
				>
			</p>
			{#if payment.qr_url}
				<p>{$dict.paymentDetail.scanQr}</p>
				<!-- Bila QR gagal dimuat (mis. link dummy saat tes), sembunyikan
				     gambarnya — link bayar di bawah tetap bisa dipakai. -->
				<img
					class="qr"
					src={payment.qr_url}
					alt="QR pembayaran"
					onerror={(e) => {
						(e.currentTarget as HTMLImageElement).style.display = 'none';
					}}
				/>
			{/if}
			{#if payment.va_number}
				<p>
					{$dict.paymentDetail.vaNumber}: <code>{payment.va_number}</code>
					<button class="btn btn-ghost btn-sm" onclick={copyVa} type="button">
						<Icon name="copy" />
						{copied ? $dict.paymentDetail.copied : $dict.paymentDetail.copyVa}
					</button>
				</p>
			{/if}
			{#if payment.checkout_url}
				<p>
					<a class="btn" href={payment.checkout_url} target="_blank" rel="noreferrer"
						>{$dict.paymentDetail.openPayPage} <Icon name="arrow-right" /></a
					>
				</p>
			{/if}
			{#if payment.expires_at}
				<p class="small muted">
					{$dict.paymentDetail.validUntil}: {fmtDateTime(payment.expires_at)}
				</p>
			{/if}
			{#if !TERMINAL.has(payment.status)}
				<p class="small muted">{$dict.paymentDetail.autoRefreshNote}</p>
			{/if}
			<div class="actions">
				<button class="btn" onclick={handleCheck} disabled={checking}>
					{checking ? $dict.paymentDetail.checking : $dict.paymentDetail.checkPayment}
				</button>
			</div>
			{#if checkResult}
				<p class={payment.status === 'paid' ? 'success' : 'error'}>{checkResult}</p>
			{/if}
		</section>
	{/if}
</div>

<style>
	.narrow {
		max-width: 720px;
		display: flex;
		flex-direction: column;
		gap: 1rem;
	}
	.narrow h1 {
		font-size: 1.6rem;
		margin: 0;
	}
	.back-link {
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
	}
	.qr {
		max-width: 260px;
		width: 100%;
		background: #fff;
		padding: 0.5rem;
		border-radius: 8px;
	}
	.actions {
		display: flex;
		gap: 0.5rem;
		flex-wrap: wrap;
		margin-top: 1rem;
	}
	.success-card {
		border-color: var(--text);
	}
</style>
