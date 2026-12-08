<script lang="ts">
	import {
		createPlan,
		deletePlan,
		fetchAdminPlans,
		formatRupiah,
		HttpError,
		updatePlan,
		type PlanAdmin
	} from '$lib/api';
	import ConfirmBar from '$lib/ConfirmBar.svelte';
	import Icon from '$lib/Icon.svelte';
	import { dict, fmtNum, t } from '$lib/i18n';
	import Skeleton from '$lib/Skeleton.svelte';
	import Toggle from '$lib/Toggle.svelte';
	import { onMount } from 'svelte';

	let plans = $state<PlanAdmin[]>([]);
	let loading = $state(true);
	let error = $state('');
	let notice = $state('');
	let saving = $state(false);
	let confirmSlug = $state<string | null>(null);

	// Form tambah/ubah. editingSlug null = mode tambah (slug bisa diisi);
	// terisi = mode ubah (slug dikunci, tidak bisa diubah).
	let editingSlug = $state<string | null>(null);
	let fSlug = $state('');
	let fName = $state('');
	let fDesc = $state('');
	let fPrice = $state('');
	let fOriginal = $state('');
	let fDiscount = $state('0');
	let fDuration = $state('30');
	let fTokens = $state('');
	let fMaxChars = $state('');
	let fMaxMsgs = $state('');
	let fFeatures = $state('');
	let fHighlight = $state(false);
	let fActive = $state(true);
	let fSort = $state('0');

	onMount(() => muat());

	async function muat() {
		loading = true;
		error = '';
		try {
			const res = await fetchAdminPlans();
			plans = [...res.plans].sort((a, b) => a.sort_order - b.sort_order);
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().plans.loadError;
		} finally {
			loading = false;
		}
	}

	function numOrNull(s: string): number | null {
		const n = Number(s.trim());
		return s.trim() === '' || Number.isNaN(n) ? null : n;
	}

	function numOr(s: string, fallback: number): number {
		const n = Number(s.trim());
		return s.trim() === '' || Number.isNaN(n) ? fallback : n;
	}

	function resetForm() {
		editingSlug = null;
		fSlug = '';
		fName = '';
		fDesc = '';
		fPrice = '';
		fOriginal = '';
		fDiscount = '0';
		fDuration = '30';
		fTokens = '';
		fMaxChars = '';
		fMaxMsgs = '';
		fFeatures = '';
		fHighlight = false;
		fActive = true;
		fSort = '0';
	}

	function mulaiUbah(p: PlanAdmin) {
		editingSlug = p.slug;
		fSlug = p.slug;
		fName = p.display_name;
		fDesc = p.description ?? '';
		fPrice = String(p.price_idr);
		fOriginal = String(p.original_price_idr);
		fDiscount = String(p.discount_percent);
		fDuration = String(p.duration_days);
		fTokens = p.weekly_token_limit === null ? '' : String(p.weekly_token_limit);
		fMaxChars = p.max_message_chars === null ? '' : String(p.max_message_chars);
		fMaxMsgs =
			p.max_messages_per_conversation === null
				? ''
				: String(p.max_messages_per_conversation);
		fFeatures = p.features.join('\n');
		fHighlight = p.is_highlighted;
		fActive = p.is_active;
		fSort = String(p.sort_order);
		error = '';
		notice = '';
	}

	async function simpan() {
		const d = t().plans;
		if (
			(!editingSlug && !fSlug.trim()) ||
			!fName.trim() ||
			!fPrice.trim() ||
			!fDuration.trim()
		) {
			error = d.fillRequired;
			return;
		}
		const price = numOr(fPrice, 0);
		const body = {
			display_name: fName.trim(),
			description: fDesc.trim() || undefined,
			features: fFeatures
				.split('\n')
				.map((f) => f.trim())
				.filter(Boolean),
			weekly_token_limit: numOrNull(fTokens),
			price_idr: price,
			original_price_idr: numOr(fOriginal, price),
			discount_percent: numOr(fDiscount, 0),
			duration_days: numOr(fDuration, 30),
			max_message_chars: numOrNull(fMaxChars),
			max_messages_per_conversation: numOrNull(fMaxMsgs),
			is_highlighted: fHighlight,
			is_active: fActive,
			sort_order: numOr(fSort, 0)
		};
		saving = true;
		error = '';
		notice = '';
		try {
			if (editingSlug) {
				await updatePlan(editingSlug, body);
			} else {
				await createPlan({ slug: fSlug.trim().toLowerCase(), ...body });
			}
			notice = d.saved(fName.trim());
			resetForm();
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : d.saveError;
		} finally {
			saving = false;
		}
	}

	async function hapus() {
		if (!confirmSlug) return;
		const slug = confirmSlug;
		confirmSlug = null;
		error = '';
		notice = '';
		try {
			await deletePlan(slug);
			notice = t().plans.deleted(slug);
			if (editingSlug === slug) resetForm();
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().plans.deleteError;
		}
	}
</script>

<svelte:head>
	<title>{$dict.plans.title} — AiSenpai {$dict.common.admin}</title>
</svelte:head>

<h1>{$dict.plans.title}</h1>
<p class="muted">{$dict.plans.hint}</p>

{#if notice}
	<div class="success">{notice}</div>
{/if}
{#if error}
	<div class="error">{error}</div>
{/if}

<div class="card">
	<h2 style="margin-top: 0;">
		{editingSlug ? $dict.plans.editTitle(fName || editingSlug) : $dict.plans.addTitle}
	</h2>
	<div class="form-grid">
		<div>
			<label for="slug">{$dict.plans.slugLabel}</label>
			<input
				id="slug"
				type="text"
				placeholder={$dict.plans.slugPlaceholder}
				bind:value={fSlug}
				disabled={editingSlug !== null}
			/>
			<p class="muted small">{$dict.plans.slugHint}</p>
		</div>
		<div>
			<label for="name">{$dict.plans.nameLabel}</label>
			<input
				id="name"
				type="text"
				placeholder={$dict.plans.namePlaceholder}
				bind:value={fName}
			/>
		</div>
	</div>
	<label for="desc">{$dict.plans.descLabel}</label>
	<textarea id="desc" rows="2" bind:value={fDesc}></textarea>
	<div class="form-grid">
		<div>
			<label for="price">{$dict.plans.priceLabel}</label>
			<input id="price" type="number" min="0" step="1" bind:value={fPrice} />
		</div>
		<div>
			<label for="original">{$dict.plans.originalPriceLabel}</label>
			<input id="original" type="number" min="0" step="1" bind:value={fOriginal} />
		</div>
		<div>
			<label for="discount">{$dict.plans.discountLabel}</label>
			<input
				id="discount"
				type="number"
				min="0"
				max="100"
				step="1"
				bind:value={fDiscount}
			/>
		</div>
		<div>
			<label for="duration">{$dict.plans.durationLabel}</label>
			<input id="duration" type="number" min="1" step="1" bind:value={fDuration} />
		</div>
		<div>
			<label for="tokens">{$dict.plans.tokenLimitLabel}</label>
			<input id="tokens" type="number" min="0" step="1" bind:value={fTokens} />
			<p class="muted small">{$dict.plans.tokenLimitHint}</p>
		</div>
		<div>
			<label for="maxchars">{$dict.plans.maxCharsLabel}</label>
			<input id="maxchars" type="number" min="0" step="1" bind:value={fMaxChars} />
			<p class="muted small">{$dict.plans.tokenLimitHint}</p>
		</div>
		<div>
			<label for="maxmsgs">{$dict.plans.maxMessagesLabel}</label>
			<input id="maxmsgs" type="number" min="0" step="1" bind:value={fMaxMsgs} />
			<p class="muted small">{$dict.plans.tokenLimitHint}</p>
		</div>
		<div>
			<label for="sort">{$dict.plans.sortLabel}</label>
			<input id="sort" type="number" step="1" bind:value={fSort} />
		</div>
	</div>
	<label for="features">{$dict.plans.featuresLabel}</label>
	<textarea
		id="features"
		rows="4"
		placeholder={$dict.plans.featuresHint}
		bind:value={fFeatures}
	></textarea>
	<Toggle
		label={$dict.plans.highlightedToggle}
		checked={fHighlight}
		onchange={(v) => (fHighlight = v)}
	/>
	<Toggle
		label={$dict.plans.activeToggle}
		checked={fActive}
		onchange={(v) => (fActive = v)}
	/>
	<div class="actions" style="margin-top: 0.75rem;">
		<button class="btn" disabled={saving} onclick={simpan}>
			{saving
				? $dict.common.saving
				: editingSlug
					? $dict.plans.saveBtn
					: $dict.plans.createBtn}
		</button>
		{#if editingSlug}
			<button class="btn btn-ghost" disabled={saving} onclick={resetForm}>
				{$dict.plans.cancelEdit}
			</button>
		{/if}
	</div>
</div>

{#if confirmSlug}
	<ConfirmBar
		message={$dict.plans.confirmDelete(confirmSlug)}
		confirmLabel={$dict.plans.confirmDeleteYes}
		onconfirm={hapus}
		oncancel={() => (confirmSlug = null)}
	/>
{/if}

{#if loading}
	<Skeleton lines={6} />
{:else if error && plans.length === 0}
	<div class="actions"><button onclick={muat}>{$dict.common.retry}</button></div>
{:else}
	<div class="card">
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>{$dict.plans.colName}</th>
						<th>{$dict.plans.colSlug}</th>
						<th>{$dict.plans.colPrice}</th>
						<th>{$dict.plans.colDiscount}</th>
						<th>{$dict.plans.colDuration}</th>
						<th>{$dict.plans.colTokens}</th>
						<th>{$dict.plans.colActive}</th>
						<th>{$dict.plans.colOrder}</th>
						<th>{$dict.plans.colActions}</th>
					</tr>
				</thead>
				<tbody>
					{#each plans as p (p.slug)}
						<tr>
							<td>
								{p.display_name}
								{#if p.is_highlighted}
									<span class="badge badge-vip">{$dict.plans.highlighted}</span>
								{/if}
								{#if p.description}
									<br /><span class="muted" style="font-size: 0.8rem;"
										>{p.description}</span
									>
								{/if}
							</td>
							<td><code>{p.slug}</code></td>
							<td>
								{formatRupiah(p.price_idr)}
								{#if p.original_price_idr > p.price_idr}
									<br /><s class="muted" style="font-size: 0.85rem;"
										>{formatRupiah(p.original_price_idr)}</s
									>
								{/if}
							</td>
							<td>{p.discount_percent > 0 ? `${p.discount_percent}%` : '—'}</td>
							<td>{$dict.plans.durationDays(p.duration_days)}</td>
							<td>
								{p.weekly_token_limit === null
									? $dict.plans.unlimited
									: fmtNum(p.weekly_token_limit)}
							</td>
							<td>
								<span class="badge badge-{p.is_active ? 'active' : 'disabled'}">
									{p.is_active ? $dict.plans.active : $dict.plans.inactive}
								</span>
							</td>
							<td>{p.sort_order}</td>
							<td>
								<div class="row-actions">
									<button
										class="btn btn-ghost btn-sm"
										onclick={() => mulaiUbah(p)}
										title={$dict.plans.editBtn}
									>
										<Icon name="pen-to-square" />
										{$dict.plans.editBtn}
									</button>
									<button
										class="btn btn-danger btn-sm"
										disabled={p.slug === 'free'}
										title={p.slug === 'free'
											? $dict.plans.freeCannotDelete
											: $dict.common.delete}
										onclick={() => (confirmSlug = p.slug)}
									>
										<Icon name="trash" />
										{$dict.common.delete}
									</button>
								</div>
							</td>
						</tr>
					{/each}
					{#if plans.length === 0}
						<tr><td colspan="9" class="muted">{$dict.plans.empty}</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<p class="muted small">{$dict.plans.freeCannotDelete}</p>
		<div class="actions">
			<button onclick={muat}>{$dict.common.reload}</button>
		</div>
	</div>
{/if}

<style>
	.form-grid {
		display: grid;
		grid-template-columns: 1fr 1fr;
		gap: 0 1rem;
	}
	@media (max-width: 640px) {
		.form-grid {
			grid-template-columns: 1fr;
		}
	}
	.row-actions {
		display: flex;
		gap: 0.5rem;
		flex-wrap: wrap;
	}
</style>
