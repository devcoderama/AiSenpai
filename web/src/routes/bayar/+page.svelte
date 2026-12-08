<script lang="ts">
	// Halaman checkout — /bayar?plan=<slug>.
	// Paket dari GET /api/plans, metode dari GET /api/payment-methods
	// (dikelompokkan per kategori; kategori kosong tidak ditampilkan;
	// TIDAK ADA metode yang di-hardcode di sini).
	import Icon from '$lib/Icon.svelte';
	import Skeleton from '$lib/Skeleton.svelte';
	import { goto } from '$app/navigation';
	import { page } from '$app/state';
	import { onMount } from 'svelte';
	import {
		ApiError,
		createPayment,
		fetchPaymentMethods,
		fetchPlans,
		formatRupiah,
		isLoggedIn,
		type PaymentMethod,
		type PaymentMethodCategory,
		type Plan
	} from '$lib/api';
	import type { IconName } from '$lib/icons';
	import { dict, fmtNum } from '$lib/i18n';

	const CATEGORY_ORDER: PaymentMethodCategory[] = [
		'qris',
		'ewallet',
		'virtual_account',
		'pulsa',
		'retail'
	];

	const CATEGORY_ICON: Record<PaymentMethodCategory, IconName> = {
		qris: 'qrcode',
		ewallet: 'wallet',
		virtual_account: 'building-columns',
		pulsa: 'mobile-screen',
		retail: 'store'
	};

	let planSlug = $derived(page.url.searchParams.get('plan') ?? '');
	let plan = $state<Plan | null>(null);
	let methods = $state<PaymentMethod[]>([]);
	let selected = $state<string>('');
	let loading = $state(true);
	let error = $state('');
	let creating = $state(false);

	let grouped = $derived(
		CATEGORY_ORDER.map((cat) => ({
			cat,
			items: methods.filter((m) => m.category === cat)
		})).filter((g) => g.items.length > 0)
	);

	function categoryLabel(cat: PaymentMethodCategory): string {
		switch (cat) {
			case 'qris':
				return $dict.checkout.catQris;
			case 'ewallet':
				return $dict.checkout.catEwallet;
			case 'virtual_account':
				return $dict.checkout.catVirtualAccount;
			case 'pulsa':
				return $dict.checkout.catPulsa;
			case 'retail':
				return $dict.checkout.catRetail;
		}
	}

	function tokenLabel(p: Plan): string {
		return p.weekly_token_limit === null
			? $dict.checkout.unlimited
			: $dict.checkout.tokenLimit(fmtNum(p.weekly_token_limit));
	}

	onMount(async () => {
		if (!isLoggedIn()) {
			goto('/masuk');
			return;
		}
		if (!planSlug) {
			error = $dict.checkout.planNotFound;
			loading = false;
			return;
		}
		try {
			const [plans, m] = await Promise.all([fetchPlans(), fetchPaymentMethods()]);
			plan = plans.find((p) => p.slug === planSlug) ?? null;
			methods = m;
			if (!plan) error = $dict.checkout.planNotFound;
		} catch {
			error = $dict.checkout.loadError;
		} finally {
			loading = false;
		}
	});

	async function handlePay() {
		if (!plan || !selected) return;
		creating = true;
		error = '';
		try {
			const res = await createPayment(plan.slug, selected);
			goto(`/pembayaran/${encodeURIComponent(res.payment_id)}`);
		} catch (e) {
			error = e instanceof ApiError ? e.message : $dict.checkout.createError;
		} finally {
			creating = false;
		}
	}
</script>

<svelte:head>
	<title>{$dict.checkout.title}</title>
</svelte:head>

<div class="container narrow">
	<a class="back-link" href="/premium">
		<Icon name="arrow-left" /> {$dict.checkout.backToPlans}
	</a>
	<h1>{$dict.checkout.heading}</h1>

	{#if loading}
		<Skeleton lines={5} />
	{:else if error && !plan}
		<p class="error">{error}</p>
		<p class="muted">{$dict.checkout.planNotFoundHint}</p>
	{:else if plan}
		<section class="card">
			<h2>{$dict.checkout.summary}</h2>
			<h3>{plan.display_name}</h3>
			{#if plan.description}
				<p class="muted">{plan.description}</p>
			{/if}
			<p class="price">
				{#if plan.original_price_idr > plan.price_idr}
					<s class="muted">{formatRupiah(plan.original_price_idr)}</s>
				{/if}
				<strong>{formatRupiah(plan.price_idr)}</strong>
			</p>
			<p class="small muted">
				{$dict.checkout.durationDays(plan.duration_days)} · {tokenLabel(plan)}
			</p>
			{#if plan.features.length > 0}
				<ul>
					{#each plan.features as feat (feat)}
						<li><Icon name="check" /> {feat}</li>
					{/each}
				</ul>
			{/if}
		</section>

		{#if error}
			<p class="error">{error}</p>
		{/if}

		<section class="card">
			<h2>{$dict.checkout.chooseMethod}</h2>
			<p class="small muted">{$dict.checkout.selectMethodHint}</p>
			{#if methods.length === 0}
				<p class="muted">{$dict.checkout.noMethods}</p>
			{:else}
				{#each grouped as group (group.cat)}
					<h3 class="cat-title">
						<Icon name={CATEGORY_ICON[group.cat]} /> {categoryLabel(group.cat)}
					</h3>
					<div class="methods">
						{#each group.items as m (m.code)}
							<button
								class="method"
								class:selected={selected === m.code}
								onclick={() => (selected = m.code)}
								type="button"
							>
								<Icon name={CATEGORY_ICON[group.cat]} /> {m.label}
							</button>
						{/each}
					</div>
				{/each}
			{/if}
			<button
				class="btn pay-btn"
				onclick={handlePay}
				disabled={creating || !selected || plan.price_idr <= 0}
			>
				{creating
					? $dict.checkout.creatingOrder
					: $dict.checkout.payButton(formatRupiah(plan.price_idr), selected || '…')}
			</button>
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
	.price {
		font-size: 1.6rem;
	}
	.price s {
		font-size: 1.1rem;
		margin-right: 0.5rem;
	}
	.card ul {
		color: var(--muted);
		padding-left: 0;
		list-style: none;
		display: flex;
		flex-direction: column;
		gap: 0.35rem;
	}
	.cat-title {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		margin: 1rem 0 0.5rem;
		font-size: 1rem;
	}
	.methods {
		display: flex;
		flex-wrap: wrap;
		gap: 0.5rem;
	}
	.method {
		border: 1px solid var(--glass-border);
		border-radius: 999px;
		padding: 0.5rem 1rem;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		font-weight: 600;
		display: inline-flex;
		align-items: center;
		gap: 0.4rem;
	}
	.method.selected {
		border-color: var(--text);
		background: var(--sidebar-hover);
		color: var(--text);
	}
	.pay-btn {
		margin-top: 1.25rem;
	}
</style>
