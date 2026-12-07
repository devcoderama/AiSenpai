<script lang="ts">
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
			error = e instanceof ApiError ? e.message : 'Gagal membuat pembayaran. Coba lagi.';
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
				checkResult = 'Pembayaran lunas! VIP kamu aktif 30 hari. Selamat menikmati limit 500 juta token/minggu.';
				checkout = { ...checkout, status: 'paid' };
				if (user) user = { ...user, role: 'vip' };
			} else {
				checkResult = `Status masih "${status}" (gateway: ${res.gateway_status ?? '-'}). Selesaikan pembayaran dulu, lalu cek lagi.`;
			}
			payments = await listMyPayments();
		} catch (e) {
			checkResult = e instanceof ApiError ? e.message : 'Gagal mengecek status.';
		} finally {
			checking = false;
		}
	}
</script>

<svelte:head>
	<title>Premium VIP — AiSenpai</title>
</svelte:head>

<div class="container">
	<h1>Premium VIP</h1>
	<p class="muted">
		Limit 500 juta token/minggu, tanpa batas panjang pesan dan jumlah pesan per conversation.
	</p>

	{#if user?.role === 'vip'}
		<p class="success">Kamu sudah VIP. Terima kasih! 🎉</p>
	{:else if user?.role === 'admin'}
		<p class="success">Kamu admin — tanpa batas pemakaian.</p>
	{/if}

	<section class="card price-card">
		<h2>VIP — 30 hari</h2>
		<p class="price">
			<s class="muted">{formatRupiah(ORIGINAL)}</s>
			<strong>{formatRupiah(PRICE)}</strong>
			<span class="badge vip">Diskon 50%</span>
		</p>
		<ul>
			<li>500 juta token/minggu (dari 50 juta)</li>
			<li>Tanpa batas 4.000 karakter/pesan</li>
			<li>Tanpa batas 50 pesan/conversation</li>
		</ul>
		<p class="small muted">
			Harga diambil dari server — yang kamu bayar selalu sesuai paket di atas. VIP aktif setelah
			pembayaran terverifikasi (webhook Tokopay atau tombol "Cek Pembayaran" di bawah).
		</p>
	</section>

	{#if error}
		<p class="error">{error}</p>
	{/if}

	{#if !checkout}
		<section class="card">
			<h2>Pilih metode pembayaran</h2>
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
				{creating ? 'Membuat order…' : `Bayar ${formatRupiah(PRICE)} via ${channel}`}
			</button>
		</section>
	{:else}
		<section class="card">
			<h2>Selesaikan pembayaran</h2>
			<p>
				Referensi: <code>{checkout.reference}</code><br />
				Jumlah: <b>{formatRupiah(checkout.amount_idr)}</b> via {checkout.channel}<br />
				Status: <b>{checkout.status}</b>
			</p>
			{#if checkout.qr_url}
				<p>Scan QR di bawah (atau buka link bayar):</p>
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
				<p>Nomor Virtual Account: <code>{checkout.va_number}</code></p>
			{/if}
			{#if checkout.checkout_url}
				<p><a class="btn" href={checkout.checkout_url} target="_blank" rel="noreferrer">Buka halaman bayar →</a></p>
			{/if}
			{#if checkout.expires_at}
				<p class="small muted">Berlaku sampai: {new Date(checkout.expires_at).toLocaleString('id-ID')}</p>
			{/if}
			<div class="actions">
				<button class="btn" onclick={handleCheck} disabled={checking}>
					{checking ? 'Mengecek…' : 'Cek Pembayaran'}
				</button>
				<button
					class="btn btn-ghost"
					onclick={() => {
						checkout = null;
						checkResult = '';
					}}>Buat order baru</button
				>
			</div>
			{#if checkResult}
				<p class={checkout.status === 'paid' ? 'success' : 'error'}>{checkResult}</p>
			{/if}
		</section>
	{/if}

	{#if !loading && payments.length > 0}
		<section class="card">
			<h2>Riwayat pembayaran kamu</h2>
			<table class="pay-table">
				<thead>
					<tr><th>Referensi</th><th>Metode</th><th>Jumlah</th><th>Status</th><th>Tanggal</th></tr>
				</thead>
				<tbody>
					{#each payments as p (p.id)}
						<tr>
							<td><code>{p.reference}</code></td>
							<td>{p.channel}</td>
							<td>{formatRupiah(p.amount_idr)}</td>
							<td><span class="badge {p.status === 'paid' ? 'vip' : ''}">{p.status}</span></td>
							<td class="small muted">{new Date(p.created_at).toLocaleDateString('id-ID')}</td>
						</tr>
					{/each}
				</tbody>
			</table>
		</section>
	{/if}
</div>

<style>
	.container {
		display: flex;
		flex-direction: column;
		gap: 1rem;
	}
	.price {
		font-size: 1.6rem;
	}
	.price s {
		font-size: 1.1rem;
		margin-right: 0.5rem;
	}
	.channels {
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem;
		margin: 1rem 0;
	}
	.channel {
		border: 1px solid var(--border);
		border-radius: 999px;
		padding: 0.5rem 1rem;
		background: var(--bg-3);
		font-weight: 600;
	}
	.channel.selected {
		border-color: var(--accent);
		background: #2a0f11;
		color: #fff;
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
