<script lang="ts">
	import { goto } from '$app/navigation';
	import { fetchPayments, formatRupiah, HttpError, type AdminPayment } from '$lib/api';
	import { paymentCache } from '$lib/cache';
	import { onMount } from 'svelte';

	const PAGE_SIZE = 20;

	let payments = $state<AdminPayment[]>([]);
	let offset = $state(0);
	let hasMore = $state(false);
	let loading = $state(true);
	let error = $state('');

	onMount(() => muat(0));

	async function muat(newOffset: number) {
		loading = true;
		error = '';
		try {
			const res = await fetchPayments({ limit: PAGE_SIZE, offset: newOffset });
			payments = res.payments;
			offset = newOffset;
			hasMore = res.payments.length === PAGE_SIZE;
			paymentCache.set(res.payments);
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal memuat pembayaran.';
		} finally {
			loading = false;
		}
	}
</script>

<h1>Pembayaran</h1>
<p class="muted">Klik baris untuk membuka detail. VIP hanya aktif lewat webhook Tokopay terverifikasi.</p>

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
					<tr><th>Email</th><th>Channel</th><th>Nominal</th><th>Status</th></tr>
				</thead>
				<tbody>
					{#each payments as p}
						<tr onclick={() => goto(`/pembayaran/${p.id}`)}>
							<td>{p.user_email}</td>
							<td>{p.channel}</td>
							<td>{formatRupiah(p.amount_idr)}</td>
							<td><span class="badge badge-{p.status}">{p.status}</span></td>
						</tr>
					{/each}
					{#if payments.length === 0}
						<tr><td colspan="4" class="muted">Belum ada pembayaran.</td></tr>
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
