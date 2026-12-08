<script lang="ts">
	import {
		createPaymentMethod,
		fetchAdminPaymentMethods,
		HttpError,
		updatePaymentMethod,
		type PaymentMethodAdmin,
		type PaymentMethodCategory
	} from '$lib/api';
	import Icon from '$lib/Icon.svelte';
	import { dict, t } from '$lib/i18n';
	import Skeleton from '$lib/Skeleton.svelte';
	import Toggle from '$lib/Toggle.svelte';
	import { onMount } from 'svelte';

	const CATEGORIES: PaymentMethodCategory[] = [
		'qris',
		'ewallet',
		'virtual_account',
		'pulsa',
		'retail'
	];

	let methods = $state<PaymentMethodAdmin[]>([]);
	let loading = $state(true);
	let error = $state('');
	let notice = $state('');
	let saving = $state(false);
	let togglingCode = $state<string | null>(null);

	// Form tambah/ubah. editingCode null = mode tambah (code bisa diisi);
	// terisi = mode ubah (code dikunci, tidak bisa diubah).
	let editingCode = $state<string | null>(null);
	let fCode = $state('');
	let fLabel = $state('');
	let fCategory = $state<PaymentMethodCategory>('qris');
	let fActive = $state(true);
	let fSort = $state('0');

	onMount(() => muat());

	async function muat() {
		loading = true;
		error = '';
		try {
			const res = await fetchAdminPaymentMethods();
			methods = [...res.methods].sort((a, b) => a.sort_order - b.sort_order);
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().methods.loadError;
		} finally {
			loading = false;
		}
	}

	function categoryLabel(cat: PaymentMethodCategory): string {
		const d = t().methods;
		switch (cat) {
			case 'qris':
				return d.catQris;
			case 'ewallet':
				return d.catEwallet;
			case 'virtual_account':
				return d.catVirtualAccount;
			case 'pulsa':
				return d.catPulsa;
			case 'retail':
				return d.catRetail;
		}
	}

	function resetForm() {
		editingCode = null;
		fCode = '';
		fLabel = '';
		fCategory = 'qris';
		fActive = true;
		fSort = '0';
	}

	function mulaiUbah(m: PaymentMethodAdmin) {
		editingCode = m.code;
		fCode = m.code;
		fLabel = m.label;
		fCategory = m.category;
		fActive = m.is_active;
		fSort = String(m.sort_order);
		error = '';
		notice = '';
	}

	async function simpan() {
		const d = t().methods;
		if ((!editingCode && !fCode.trim()) || !fLabel.trim()) {
			error = d.fillRequired;
			return;
		}
		const sort = Number(fSort.trim());
		saving = true;
		error = '';
		notice = '';
		try {
			if (editingCode) {
				await updatePaymentMethod(editingCode, {
					label: fLabel.trim(),
					category: fCategory,
					is_active: fActive,
					sort_order: Number.isNaN(sort) ? 0 : sort
				});
			} else {
				await createPaymentMethod({
					code: fCode.trim().toUpperCase().replace(/\s+/g, '_'),
					label: fLabel.trim(),
					category: fCategory,
					is_active: fActive,
					sort_order: Number.isNaN(sort) ? 0 : sort
				});
			}
			notice = d.saved(fLabel.trim());
			resetForm();
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : d.saveError;
		} finally {
			saving = false;
		}
	}

	/** Toggle aktif cepat per baris — PATCH is_active saja. */
	async function toggleAktif(m: PaymentMethodAdmin, value: boolean) {
		togglingCode = m.code;
		error = '';
		notice = '';
		try {
			await updatePaymentMethod(m.code, { is_active: value });
			methods = methods.map((x) =>
				x.code === m.code ? { ...x, is_active: value } : x
			);
			notice = t().methods.saved(m.label);
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().methods.saveError;
			await muat();
		} finally {
			togglingCode = null;
		}
	}
</script>

<svelte:head>
	<title>{$dict.methods.title} — AiSenpai {$dict.common.admin}</title>
</svelte:head>

<h1>{$dict.methods.title}</h1>
<p class="muted">{$dict.methods.hint}</p>

{#if notice}
	<div class="success">{notice}</div>
{/if}
{#if error}
	<div class="error">{error}</div>
{/if}

<div class="card">
	<h2 style="margin-top: 0;">
		{editingCode ? $dict.methods.editTitle(fLabel || editingCode) : $dict.methods.addTitle}
	</h2>
	<div class="form-grid">
		<div>
			<label for="code">{$dict.methods.codeLabel}</label>
			<input
				id="code"
				type="text"
				placeholder={$dict.methods.codePlaceholder}
				bind:value={fCode}
				disabled={editingCode !== null}
				style="text-transform: uppercase;"
			/>
			<p class="muted small">{$dict.methods.codeHint}</p>
		</div>
		<div>
			<label for="label">{$dict.methods.labelLabel}</label>
			<input
				id="label"
				type="text"
				placeholder={$dict.methods.labelPlaceholder}
				bind:value={fLabel}
			/>
		</div>
		<div>
			<label for="category">{$dict.methods.categoryLabel}</label>
			<select
				id="category"
				value={fCategory}
				onchange={(e) =>
					(fCategory = (e.currentTarget as HTMLSelectElement)
						.value as PaymentMethodCategory)}
			>
				{#each CATEGORIES as c (c)}
					<option value={c}>{categoryLabel(c)}</option>
				{/each}
			</select>
		</div>
		<div>
			<label for="sort">{$dict.methods.sortLabel}</label>
			<input id="sort" type="number" step="1" bind:value={fSort} />
		</div>
	</div>
	<Toggle
		label={$dict.methods.activeToggle}
		checked={fActive}
		onchange={(v) => (fActive = v)}
	/>
	<div class="actions" style="margin-top: 0.75rem;">
		<button class="btn" disabled={saving} onclick={simpan}>
			{saving
				? $dict.common.saving
				: editingCode
					? $dict.methods.saveBtn
					: $dict.methods.createBtn}
		</button>
		{#if editingCode}
			<button class="btn btn-ghost" disabled={saving} onclick={resetForm}>
				{$dict.methods.cancelEdit}
			</button>
		{/if}
	</div>
</div>

{#if loading}
	<Skeleton lines={6} />
{:else if error && methods.length === 0}
	<div class="actions"><button onclick={muat}>{$dict.common.retry}</button></div>
{:else}
	<div class="card">
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>{$dict.methods.colCode}</th>
						<th>{$dict.methods.colLabel}</th>
						<th>{$dict.methods.colCategory}</th>
						<th>{$dict.methods.colActive}</th>
						<th>{$dict.methods.colOrder}</th>
						<th>{$dict.methods.colActions}</th>
					</tr>
				</thead>
				<tbody>
					{#each methods as m (m.code)}
						<tr>
							<td><code>{m.code}</code></td>
							<td>{m.label}</td>
							<td>{categoryLabel(m.category)}</td>
							<td>
								<div class="row-toggle">
									<Toggle
										label={m.code}
										checked={m.is_active}
										onchange={(v) => toggleAktif(m, v)}
									/>
								</div>
								<span class="muted small">
									{togglingCode === m.code
										? $dict.common.saving
										: m.is_active
											? $dict.methods.active
											: $dict.methods.inactive}
								</span>
							</td>
							<td>{m.sort_order}</td>
							<td>
								<button
									class="btn btn-ghost btn-sm"
									onclick={() => mulaiUbah(m)}
									title={$dict.methods.editBtn}
								>
									<Icon name="pen-to-square" />
									{$dict.methods.editBtn}
								</button>
							</td>
						</tr>
					{/each}
					{#if methods.length === 0}
						<tr><td colspan="6" class="muted">{$dict.methods.empty}</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<p class="muted small">{$dict.methods.hint}</p>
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
	/* Toggle per baris: hanya switch-nya, tanpa label teks. */
	.row-toggle :global(.toggle-row) {
		padding: 0;
		gap: 0;
	}
	.row-toggle :global(.toggle-row > span:first-child) {
		display: none;
	}
</style>
