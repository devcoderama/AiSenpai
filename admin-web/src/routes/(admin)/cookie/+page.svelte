<script lang="ts">
	import { goto } from '$app/navigation';
	import {
		addCookie,
		fetchCookies,
		formatDate,
		HttpError,
		refreshAllCookieUsage,
		type UpstreamCookie
	} from '$lib/api';
	import { dict, fmtNum, t } from '$lib/i18n';
	import Toggle from '$lib/Toggle.svelte';
	import { onMount } from 'svelte';

	let cookies = $state<UpstreamCookie[]>([]);
	let loading = $state(true);
	let error = $state('');
	let saving = $state(false);
	let notice = $state('');

	// Cek sisa token semua cookie (probe sequential di server).
	let checkingAll = $state(false);
	let checkSummary = $state('');
	let checkErr = $state('');

	// Form tambah cookie.
	let label = $state('');
	let header = $state('');
	let isGuest = $state(false);

	onMount(() => muat());

	async function muat() {
		loading = true;
		error = '';
		try {
			const res = await fetchCookies();
			cookies = res.cookies;
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.loadError;
		} finally {
			loading = false;
		}
	}

	async function tambah() {
		if (!label.trim() || !header.trim()) {
			error = t().cookies.fillBoth;
			return;
		}
		saving = true;
		error = '';
		notice = '';
		try {
			const res = await addCookie({
				label: label.trim(),
				cookie_header: header.trim(),
				is_guest: isGuest
			});
			const d = t().cookies;
			const test = res.test.ok
				? d.testOk(res.test.vm_state ?? d.unknownVm)
				: d.testFail(res.test.error ?? d.unknownError);
			notice =
				d.saved(res.cookie.label) +
				' ' +
				test +
				(res.warnings.length > 0 ? d.warnings(res.warnings.join(' ')) : '');
			label = '';
			header = '';
			isGuest = false;
			await muat();
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().cookies.addError;
		} finally {
			saving = false;
		}
	}

	async function cekSemua() {
		checkingAll = true;
		checkErr = '';
		checkSummary = '';
		try {
			const res = await refreshAllCookieUsage();
			checkSummary = t().cookies.checkAllSummary(res.ok, res.exhausted, res.unknown);
			await muat();
		} catch (e) {
			checkErr = e instanceof HttpError ? e.message : t().cookies.checkAllError;
		} finally {
			checkingAll = false;
		}
	}

	function tokenBadgeClass(c: UpstreamCookie): string {
		if (c.token_status === 'exhausted') return 'dead';
		if (c.token_percent_used === null || c.token_percent_used === undefined)
			return 'disabled';
		if (c.token_percent_used >= 100) return 'dead';
		if (c.token_percent_used >= 80) return 'rate_limited';
		return 'active';
	}

	function statusLabel(s: string): string {
		const d = t().cookies;
		switch (s) {
			case 'active':
				return d.statusActive;
			case 'dead':
				return d.statusDead;
			case 'rate_limited':
				return d.statusRateLimited;
			case 'blocked':
				return d.statusBlocked;
			case 'disabled':
				return d.statusDisabled;
			default:
				return s;
		}
	}
</script>

<svelte:head>
	<title>{$dict.cookies.title} — AiSenpai {$dict.common.admin}</title>
</svelte:head>

<h1>{$dict.cookies.title}</h1>
<p class="muted">
	{$dict.cookies.intro}
</p>

<div class="card">
	<h2 style="margin-top: 0;">{$dict.cookies.addTitle}</h2>
	<p class="muted">
		{$dict.cookies.addHint}
	</p>
	<details class="muted">
		<summary>{$dict.common.moreDetails}</summary>
		<p class="muted">{$dict.cookies.addSteps}</p>
	</details>
	<label for="label">{$dict.cookies.labelLabel}</label>
	<input
		id="label"
		type="text"
		placeholder={$dict.cookies.labelPlaceholder}
		bind:value={label}
	/>
	<label for="header" style="margin-top: 0.75rem;">{$dict.cookies.headerLabel}</label>
	<textarea
		id="header"
		rows="4"
		placeholder={$dict.cookies.headerPlaceholder}
		bind:value={header}
	></textarea>
	<Toggle
		label={$dict.cookies.guestToggle}
		checked={isGuest}
		onchange={(v) => (isGuest = v)}
	/>
	<div class="actions" style="margin-top: 0.75rem;">
		<button class="btn" disabled={saving} onclick={tambah}>
			{saving ? $dict.cookies.savingBtn : $dict.cookies.saveBtn}
		</button>
	</div>
</div>

{#if notice}
	<div class="card">{notice}</div>
{/if}

{#if loading}
	<p class="muted">{$dict.common.loading}</p>
{:else if error}
	<div class="error">{error}</div>
	<div class="actions"><button onclick={muat}>{$dict.common.retry}</button></div>
{:else}
	<div class="card">
		<div class="actions" style="justify-content: flex-start;">
			<button class="btn" disabled={checkingAll} onclick={cekSemua}>
				{checkingAll ? $dict.cookies.checkingAll : $dict.cookies.checkAllBtn}
			</button>
		</div>
		{#if checkSummary}
			<p class="muted">{checkSummary}</p>
		{/if}
		{#if checkErr}
			<div class="error">{checkErr}</div>
		{/if}
		<div class="table-wrap">
			<table>
				<thead>
					<tr>
						<th>{$dict.cookies.colLabel}</th>
						<th>{$dict.cookies.colStatus}</th>
						<th>{$dict.cookies.colCookie}</th>
						<th>{$dict.cookies.colUse}</th>
						<th>{$dict.cookies.colToken}</th>
						<th>{$dict.cookies.colExpiry}</th>
						<th>{$dict.cookies.colLastCheck}</th>
					</tr>
				</thead>
				<tbody>
					{#each cookies as c}
						<tr onclick={() => goto(`/cookie/${c.id}`)}>
							<td>
								{c.label}
								{#if c.is_guest}
									<span class="badge badge-free">{$dict.cookies.guestBadge}</span>
								{/if}
								{#if c.last_error}
									<br /><span class="muted" style="font-size: 0.8rem;">{c.last_error}</span>
								{/if}
							</td>
							<td>
							<span class="badge badge-{c.status}">{statusLabel(c.status)}</span>
							{#if c.expires_soon}
								<span class="badge badge-rate_limited" title={$dict.cookies.expirySoonHint}
									>{$dict.cookies.expirySoon}</span
								>
							{/if}
						</td>
							<td class="muted" style="font-size: 0.85rem;">
								{c.cookie_names.join(', ') || '—'}
							</td>
							<td>{fmtNum(c.use_count)}</td>
							<td>
								{#if c.token_status === 'exhausted'}
									<span class="badge badge-dead">{$dict.cookies.tokenExhausted}</span>
								{:else if c.token_percent_used !== null && c.token_percent_used !== undefined}
									<span class="badge badge-{tokenBadgeClass(c)}"
										>{$dict.cookies.tokenUsed(c.token_percent_used)}</span
									>
								{:else}
									—
								{/if}
								{#if c.token_label}
									<br /><span class="muted" style="font-size: 0.8rem;">{c.token_label}</span>
								{/if}
								{#if c.token_checked_at}
									<br /><span class="muted" style="font-size: 0.8rem;"
										>{formatDate(c.token_checked_at)}</span
									>
								{/if}
							</td>
							<td>{formatDate(c.expires_at)}</td>
							<td>{formatDate(c.last_checked_at)}</td>
						</tr>
					{/each}
					{#if cookies.length === 0}
						<tr><td colspan="7" class="muted">{$dict.cookies.empty}</td></tr>
					{/if}
				</tbody>
			</table>
		</div>
		<div class="actions">
			<button onclick={muat}>{$dict.cookies.reload}</button>
		</div>
	</div>
{/if}
