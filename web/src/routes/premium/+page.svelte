<script lang="ts">
	// Halaman Premium — daftar paket dari server (GET /api/plans), BUKAN
	// hardcode. Checkout dipindah ke /bayar; halaman ini hanya memilih
	// paket + menampilkan riwayat pembayaran (klik baris -> /pembayaran/<id>).
	import Icon from '$lib/Icon.svelte';
	import Skeleton from '$lib/Skeleton.svelte';
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import {
		fetchPlans,
		formatRupiah,
		getStoredUser,
		isLoggedIn,
		listMyPayments,
		type Payment,
		type Plan
	} from '$lib/api';
	import { dict, fmtDate, fmtNum } from '$lib/i18n';

	let user = $state(getStoredUser());
	let plans = $state<Plan[]>([]);
	let payments = $state<Payment[]>([]);
	let loading = $state(true);
	let error = $state('');

	onMount(async () => {
		if (!isLoggedIn()) {
			goto('/masuk');
			return;
		}
		try {
			const [p, pay] = await Promise.all([
				fetchPlans(),
				listMyPayments().catch(() => [] as Payment[])
			]);
			plans = p;
			payments = pay;
		} catch {
			error = $dict.premium.loadError;
		} finally {
			loading = false;
		}
	});

	function tokenLabel(plan: Plan): string {
		return plan.weekly_token_limit === null
			? $dict.premium.unlimited
			: $dict.premium.tokenLimit(fmtNum(plan.weekly_token_limit));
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

	{#if loading}
		<Skeleton lines={5} />
	{:else if error}
		<p class="error">{error}</p>
	{:else if plans.length === 0}
		<p class="muted">{$dict.premium.loadEmpty}</p>
	{:else}
		<div class="plans">
			{#each plans as plan (plan.slug)}
				<section class="card plan-card" class:highlight={plan.is_highlighted}>
					{#if plan.is_highlighted}
						<span class="badge vip highlight-badge">
							<Icon name="crown" /> {$dict.premium.highlighted}
						</span>
					{/if}
					<h2>{plan.display_name}</h2>
					{#if plan.description}
						<p class="muted">{plan.description}</p>
					{/if}
					<p class="price">
						{#if plan.original_price_idr > plan.price_idr}
							<s class="muted">{formatRupiah(plan.original_price_idr)}</s>
						{/if}
						<strong>{formatRupiah(plan.price_idr)}</strong>
						{#if plan.discount_percent > 0}
							<span class="badge vip">{$dict.premium.discount(plan.discount_percent)}</span>
						{/if}
					</p>
					<p class="small muted">
						{$dict.premium.durationDays(plan.duration_days)} · {tokenLabel(plan)}
					</p>
					{#if plan.features.length > 0}
						<ul>
							{#each plan.features as feat (feat)}
								<li><Icon name="check" /> {feat}</li>
							{/each}
						</ul>
					{/if}
					{#if plan.price_idr > 0}
						<button
							class="btn"
							onclick={() => goto(`/bayar?plan=${encodeURIComponent(plan.slug)}`)}
							disabled={user?.role === 'admin'}
						>
							{$dict.premium.subscribe}
						</button>
					{:else}
						<p class="small muted">
							<Icon name="circle-check" /> {$dict.premium.currentPlan}
						</p>
					{/if}
				</section>
			{/each}
		</div>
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
						<tr
							class="clickable"
							onclick={() => goto(`/pembayaran/${encodeURIComponent(p.id)}`)}
						>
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
	.plans {
		display: flex;
		flex-direction: column;
		gap: 1rem;
	}
	.plan-card {
		position: relative;
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
	}
	.plan-card.highlight {
		border-color: var(--text);
		border-width: 2px;
	}
	.highlight-badge {
		align-self: flex-start;
		display: inline-flex;
		align-items: center;
		gap: 0.35rem;
	}
	.plan-card h2 {
		margin: 0;
	}
	.plan-card p {
		margin: 0;
	}
	.price {
		font-size: 1.6rem;
	}
	.price s {
		font-size: 1.1rem;
		margin-right: 0.5rem;
	}
	.plan-card ul {
		color: var(--muted);
		padding-left: 0;
		list-style: none;
		margin: 0.25rem 0;
		display: flex;
		flex-direction: column;
		gap: 0.35rem;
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
	.pay-table tr.clickable {
		cursor: pointer;
	}
	.pay-table tr.clickable:hover td {
		background: var(--sidebar-hover);
	}
	@media (max-width: 640px) {
		.pay-table th:nth-child(5),
		.pay-table td:nth-child(5) {
			display: none;
		}
	}
</style>
