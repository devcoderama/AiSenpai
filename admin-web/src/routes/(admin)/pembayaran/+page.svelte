<script lang="ts">
	import { goto } from '$app/navigation';
	import { fetchPayments, formatRupiah, HttpError, type AdminPayment } from '$lib/api';
	import { paymentCache } from '$lib/cache';
	import { dict, t } from '$lib/i18n';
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
			error = e instanceof HttpError ? e.message : t().payments.loadError;
		} finally {
			loading = false;
		}
	}
</script>

<svelte:head>
	<title>{$dict.payments.title} — AiSenpai {$dict.common.admin}</title>
</svelte:head>

<h1>{$dict.payments.title}</h1>
<p class="muted">{$dict.payments.hint}</p>

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={() => muat(offset)}>{$dict.common.retry}</button></div>
{:else}
	<div class="card">
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>{$dict.payments.colEmail}</th>
						<th>{$dict.payments.colChannel}</th>
						<th>{$dict.payments.colAmount}</th>
						<th>{$dict.payments.colStatus}</th>
					</tr>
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
						<tr><td colspan="4" class="muted">{$dict.payments.empty}</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div class="pager">
			<button disabled={offset === 0} onclick={() => muat(offset - PAGE_SIZE)}
				>{$dict.common.prev}</button
			>
			<button disabled={!hasMore} onclick={() => muat(offset + PAGE_SIZE)}
				>{$dict.common.next}</button
			>
		</div>
	</div>
{/if}
