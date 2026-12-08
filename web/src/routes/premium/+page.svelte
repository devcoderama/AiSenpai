<script lang="ts">
	// Halaman Premium — logika pembayaran SAMA seperti sebelumnya
	// (create/check/list, QR/VA/pay URL, riwayat); hanya tampilan yang
	// dibuat bersih ala ChatGPT + string lewat i18n.
	import Icon from '$lib/Icon.svelte';
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import {
		ApiError,
		PAYMENT_CHANNELS,
		checkPayment,
		createPayment,
		formatRupiah,
		getStoredUser,
		isLoggedIn,
		listMyPayments,
		type Payment,
		type PaymentCreateResult
	} from '$lib/api';
	import { dict, fmtDate, fmtDateTime } from '$lib/i18n';

	const PRICE = 25000;
	const ORIGINAL = 50000;

	let user = $state(getStoredUser());
	let channel = $state<string>('QRIS');
	let creating = $state(false);
	let error = $state('');
	let checkout = $state<PaymentCreateResult | null>(null);
	let checking = $state(false);
	let checkResult = $state('');
	let payments = $state<Payment[]>([]);
	let loading = $state(true);

	onMount(async () => {
		if (!isLoggedIn()) {
			goto('/masuk');
			return;
		}
		try {
			payments = await listMyPayments();
		} catch {
			payments = [];
		} finally {
			loading = false;
		}
	});

	async function handleCreate() {
		creating = true;
		error = '';
		checkResult = '';
		checkout = null;
		try {
			checkout = await createPayment(channel);
			payments = await listMyPayments();
		} catch (e) {
			error = e instanceof ApiError ? e.message : $dict.premium.createError;
		} finally {
			creating = false;
		}
	}

	async function handleCheck() {
		if (!checkout) return;
		checking = true;
		checkResult = '';
		try {
			const res = await checkPayment(checkout.payment_id);
			const status = res.payment.status;
			if (status === 'paid') {
				checkResult = $dict.premium.paidMsg;
				checkout = { ...checkout, status: 'paid' };
				if (user) user = { ...user, role: 'vip' };
			} else {
				checkResult = $dict.premium.stillPending(status, res.gateway_status ?? '-');
			}
			payments = await listMyPayments();
		} catch (e) {
			checkResult = e instanceof ApiError ? e.message : $dict.premium.checkError;
		} finally {
			checking = false;
		}
	}
</script>

<svelte:head>
	<title>{$dict.premium.title}</title>
</svelte:head>

<div class="container narrow">
	<h1>{$dict.premium.heading}</h1>
	<p class="muted">{$dict.premium.subtitle}</p>

	{#if user?.role === 'vip'}
		<p class="success">{$dict.premium.alreadyVip}</p>
	{:else if user?.role === 'admin'}
		<p class="success">{$dict.premium.alreadyAdmin}</p>
	{/if}

	<section class="card price-card">
		<h2>{$dict.premium.vipTitle}</h2>
		<p class="price">
			<s class="muted">{formatRupiah(ORIGINAL)}</s>
			<strong>{formatRupiah(PRICE)}</strong>
			<span class="badge vip">{$dict.premium.discount}</span>
		</p>
		<ul>
			<li>{$dict.premium.feat1}</li>
			<li>{$dict.premium.feat2}</li>
			<li>{$dict.premium.feat3}</li>
		</ul>
		<p class="small muted">{$dict.premium.priceNote}</p>
	</section>

	{#if error}
		<p class="error">{error}</p>
	{/if}

	{#if !checkout}
		<section class="card">
			<h2>{$dict.premium.chooseMethod}</h2>
			<div class="channels">
				{#each PAYMENT_CHANNELS as ch}
					<button
						class="channel"
						class:selected={channel === ch}
						onclick={() => (channel = ch)}
						type="button">{ch}</button
					>
				{/each}
			</div>
			<button class="btn" onclick={handleCreate} disabled={creating || user?.role === 'admin'}>
				{creating
					? $dict.premium.creatingOrder
					: $dict.premium.payButton(formatRupiah(PRICE), channel)}
			</button>
		</section>
	{:else}
		<section class="card">
			<h2>{$dict.premium.checkoutTitle}</h2>
			<p>
				{$dict.premium.reference}: <code>{checkout.reference}</code><br />
				{$dict.premium.amount}: <b>{formatRupiah(checkout.amount_idr)}</b> via {checkout.channel}<br />
				{$dict.premium.status}: <b>{checkout.status}</b>
			</p>
			{#if checkout.qr_url}
				<p>{$dict.premium.scanQr}</p>
				<!-- Bila QR gagal dimuat (mis. link dummy saat tes), sembunyikan
				     gambarnya — link bayar di bawah tetap bisa dipakai. -->
				<img
					class="qr"
					src={checkout.qr_url}
					alt="QR pembayaran"
					onerror={(e) => {
						(e.currentTarget as HTMLImageElement).style.display = 'none';
					}}
				/>
			{/if}
			{#if checkout.va_number}
				<p>{$dict.premium.vaNumber}: <code>{checkout.va_number}</code></p>
			{/if}
			{#if checkout.checkout_url}
				<p>
					<a class="btn" href={checkout.checkout_url} target="_blank" rel="noreferrer"
						>{$dict.premium.openPayPage} <Icon name="arrow-right" /></a
					>
				</p>
			{/if}
			{#if checkout.expires_at}
				<p class="small muted">
					{$dict.premium.validUntil}: {fmtDateTime(checkout.expires_at)}
				</p>
			{/if}
			<div class="actions">
				<button class="btn" onclick={handleCheck} disabled={checking}>
					{checking ? $dict.premium.checking : $dict.premium.checkPayment}
				</button>
				<button
					class="btn btn-ghost"
					onclick={() => {
						checkout = null;
						checkResult = '';
					}}>{$dict.premium.newOrder}</button
				>
			</div>
			{#if checkResult}
				<p class={checkout.status === 'paid' ? 'success' : 'error'}>{checkResult}</p>
			{/if}
		</section>
	{/if}

	{#if !loading && payments.length > 0}
		<section class="card">
			<h2>{$dict.premium.history}</h2>
			<table class="pay-table">
				<thead>
					<tr>
						<th>{$dict.premium.colReference}</th>
						<th>{$dict.premium.colMethod}</th>
						<th>{$dict.premium.colAmount}</th>
						<th>{$dict.premium.colStatus}</th>
						<th>{$dict.premium.colDate}</th>
					</tr>
				</thead>
				<tbody>
					{#each payments as p (p.id)}
						<tr>
							<td><code>{p.reference}</code></td>
							<td>{p.channel}</td>
							<td>{formatRupiah(p.amount_idr)}</td>
							<td><span class="badge {p.status === 'paid' ? 'vip' : ''}">{p.status}</span></td>
							<td class="small muted">{fmtDate(p.created_at)}</td>
						</tr>
					{/each}
				</tbody>
			</table>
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
	.price {
		font-size: 1.6rem;
	}
	.price s {
		font-size: 1.1rem;
		margin-right: 0.5rem;
	}
	.price-card ul {
		color: var(--muted);
		padding-left: 1.2rem;
	}
	.channels {
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem;
		margin: 1rem 0;
	}
	.channel {
		border: 1px solid var(--glass-border);
		border-radius: 999px;
		padding: 0.5rem 1rem;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		font-weight: 600;
	}
	.channel.selected {
		border-color: var(--text);
		background: var(--sidebar-hover);
		color: var(--text);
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
	.pay-table {
		width: 100%;
		border-collapse: collapse;
		font-size: 0.92rem;
	}
	.pay-table th,
	.pay-table td {
		text-align: left;
		padding: 0.5rem;
		border-bottom: 1px solid var(--border);
	}
	@media (max-width: 640px) {
		.pay-table th:nth-child(5),
		.pay-table td:nth-child(5) {
			display: none;
		}
	}
</style>
