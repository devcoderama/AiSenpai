<script lang="ts">
	// Pengaturan admin — sederhana: Umum (bahasa), Tampilan (3 kartu
	// pratinjau tema ala ChatGPT), Akun (profil + pemakaian + keluar).
	import Icon from '$lib/Icon.svelte';
	import { goto } from '$app/navigation';
	import { clearSession, fetchMyUsage, getSession, HttpError, type MyUsage } from '$lib/api';
	import { dict, fmtNum, LANG_OPTIONS, langPref, setLangPref, type LangPref } from '$lib/i18n';
	import { effectiveTheme, setThemePref, themePref, type ThemePref } from '$lib/theme';
	import { onMount } from 'svelte';

	type Section = 'umum' | 'tampilan' | 'akun';

	let section = $state<Section>('umum');
	let usage = $state<MyUsage | null>(null);
	let loading = $state(true);
	let error = $state('');

	let email = $state('');

	let navItems = $derived([
		{ id: 'umum' as Section, label: $dict.settings.navGeneral },
		{ id: 'tampilan' as Section, label: $dict.settings.navAppearance },
		{ id: 'akun' as Section, label: $dict.settings.navAccount }
	]);

	let themeCards = $derived([
		{ pref: 'system' as ThemePref, label: $dict.settings.themeSystem, desc: $dict.settings.themeSystemDesc },
		{ pref: 'light' as ThemePref, label: $dict.settings.themeLight, desc: '' },
		{ pref: 'dark' as ThemePref, label: $dict.settings.themeDark, desc: '' }
	]);

	onMount(async () => {
		const session = getSession();
		email = session?.email ?? '';
		try {
			usage = await fetchMyUsage();
		} catch (e) {
			error = e instanceof HttpError ? e.message : $dict.settings.loadError;
		} finally {
			loading = false;
		}
	});

	function usagePercent(): number {
		if (!usage || usage.limit === null) return 0;
		return Math.min(100, Math.round((usage.total_tokens_estimated / usage.limit) * 100));
	}

	function handleLogout() {
		clearSession();
		goto('/masuk');
	}
</script>

<svelte:head>
	<title>{$dict.settings.title}</title>
</svelte:head>

<div class="settings-shell">
	<aside class="settings-nav">
		<a class="back-link" href="/"><Icon name="arrow-left" /> {$dict.settings.backToApp}</a>
		<nav>
			{#each navItems as n (n.id)}
				<button
					class="nav-item"
					class:active={section === n.id}
					onclick={() => (section = n.id)}
				>
					{n.label}
				</button>
			{/each}
		</nav>
		<button class="nav-item logout" onclick={handleLogout}>{$dict.common.logout}</button>
	</aside>

	<section class="settings-content">
		<h1>{$dict.settings.heading}</h1>

		{#if loading}
			<p class="muted">{$dict.common.loading}</p>
		{:else}
			{#if error}
				<p class="error">{error}</p>
			{/if}

			{#if section === 'umum'}
				<h2>{$dict.settings.navGeneral}</h2>
				<div class="setting-row">
					<div class="row-label">
						<div class="row-title">{$dict.settings.language}</div>
						<div class="row-desc">{$dict.settings.languageDesc}</div>
					</div>
					<select
						aria-label={$dict.settings.language}
						value={$langPref}
						onchange={(e) => setLangPref((e.currentTarget as HTMLSelectElement).value as LangPref)}
					>
						{#each LANG_OPTIONS as opt (opt.value)}
							<option value={opt.value}>
								{opt.value === 'auto' ? $dict.settings.langAuto : opt.label}
							</option>
						{/each}
					</select>
				</div>
			{/if}

			{#if section === 'tampilan'}
				<h2>{$dict.settings.appearance}</h2>
				<p class="muted">{$dict.settings.appearanceDesc}</p>
				<div class="theme-cards">
					{#each themeCards as c (c.pref)}
						<button
							class="theme-card"
							class:selected={$themePref === c.pref}
							onclick={() => setThemePref(c.pref)}
							aria-pressed={$themePref === c.pref}
						>
							<span class="preview preview-{c.pref}" aria-hidden="true">
								<span class="pv-bar"></span>
								<span class="pv-bar"></span>
								<span class="pv-bar short"></span>
							</span>
							<span class="theme-card-label">
								<span class="theme-radio" aria-hidden="true"></span>
								{c.label}
							</span>
							{#if c.desc}
								<span class="small muted">{c.desc}</span>
							{/if}
						</button>
					{/each}
				</div>
			{/if}

			{#if section === 'akun'}
				<h2>{$dict.settings.profile}</h2>
				<p>{$dict.settings.email}: <b>{email}</b></p>
				{#if usage}
					<p>
						{$dict.settings.role}:
						<span class="badge badge-{usage.role}">{usage.role}</span>
					</p>
					<p class="small muted">
						{$dict.settings.week}: {usage.week_start} · {usage.note}
					</p>
				{/if}

				<h2>{$dict.settings.usageTitle}</h2>
				{#if usage}
					<p>
						<b>{fmtNum(usage.total_tokens_estimated)}</b>
						{#if usage.limit !== null}
							/ {fmtNum(usage.limit)} {$dict.settings.usageUnit}
						{:else}
							{$dict.settings.usageUnlimited}
						{/if}
					</p>
					{#if usage.limit !== null}
						<div class="progress"><div style="width: {usagePercent()}%"></div></div>
						<p class="small muted">{$dict.settings.usedPercent(usagePercent())}</p>
					{/if}
				{:else}
					<p class="muted">{$dict.settings.usageUnavailable}</p>
				{/if}
				<button class="btn btn-ghost btn-sm" onclick={handleLogout}>{$dict.settings.logout}</button>
			{/if}
		{/if}
	</section>
</div>

<style>
	.settings-shell {
		display: flex;
		gap: 0;
	}
	.settings-nav {
		width: 220px;
		flex-shrink: 0;
		padding: 0.25rem 1rem 0.25rem 0;
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
		border-right: 1px solid var(--border);
		margin-right: 2rem;
	}
	.back-link {
		color: var(--muted);
		font-size: 0.9rem;
		padding: 0.4rem 0.7rem;
	}
	.back-link:hover {
		color: var(--text);
		text-decoration: none;
	}
	.settings-nav nav {
		display: flex;
		flex-direction: column;
		gap: 0.15rem;
	}
	.nav-item {
		display: block;
		width: 100%;
		text-align: left;
		padding: 0.55rem 0.7rem;
		border-radius: 10px;
		font-size: 0.95rem;
		background: transparent;
		border: none;
		color: var(--text);
	}
	.nav-item:hover {
		background: var(--sidebar-hover);
	}
	.nav-item.active {
		background: var(--sidebar-hover);
		font-weight: 600;
	}
	.nav-item.logout {
		margin-top: auto;
		color: var(--danger);
	}
	.settings-content {
		flex: 1;
		min-width: 0;
	}
	.settings-content h1 {
		font-size: 1.5rem;
		margin: 0 0 1.5rem;
	}
	.settings-content h2 {
		font-size: 1.1rem;
		margin: 1.5rem 0 0.5rem;
	}
	.settings-content h2:first-of-type {
		margin-top: 0;
	}
	.setting-row {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 1rem;
		padding: 0.9rem 0;
		border-bottom: 1px solid var(--border);
	}
	.setting-row:last-child {
		border-bottom: none;
	}
	.row-title {
		font-weight: 600;
	}
	.row-desc {
		font-size: 0.85rem;
		color: var(--muted);
		margin-top: 0.15rem;
	}
	.setting-row select {
		width: auto;
		min-width: 180px;
	}

	/* Kartu pratinjau tema (pola web client). */
	.theme-cards {
		display: grid;
		grid-template-columns: repeat(3, 1fr);
		gap: 0.75rem;
		margin: 1rem 0;
	}
	.theme-card {
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
		text-align: left;
		padding: 0.6rem;
		border: 1px solid var(--glass-border);
		border-radius: 14px;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		box-shadow: var(--glass-shadow);
	}
	.theme-card.selected {
		outline: 2px solid var(--link);
		outline-offset: 1px;
	}
	.preview {
		display: flex;
		flex-direction: column;
		gap: 6px;
		height: 64px;
		border: 1px solid var(--border);
		border-radius: 10px;
		padding: 10px;
	}
	.preview-light {
		background: #fcfcfc;
	}
	.preview-dark {
		background: #212121;
	}
	.preview-system {
		background: linear-gradient(90deg, #fcfcfc 50%, #212121 50%);
	}
	.pv-bar {
		height: 8px;
		border-radius: 4px;
		background: #d4d4d4;
	}
	.pv-bar.short {
		width: 60%;
	}
	.preview-dark .pv-bar {
		background: #4a4a4a;
	}
	.preview-system .pv-bar {
		background: linear-gradient(90deg, #d4d4d4 50%, #4a4a4a 50%);
	}
	.theme-card-label {
		display: flex;
		align-items: center;
		gap: 0.45rem;
		font-weight: 600;
		font-size: 0.92rem;
	}
	.theme-radio {
		width: 16px;
		height: 16px;
		border-radius: 999px;
		border: 2px solid var(--border-strong);
		flex-shrink: 0;
	}
	.theme-card.selected .theme-radio {
		border-color: var(--link);
		background: var(--link);
		box-shadow: inset 0 0 0 3px var(--surface);
	}

	@media (max-width: 768px) {
		.settings-shell {
			flex-direction: column;
		}
		.settings-nav {
			width: 100%;
			border-right: none;
			border-bottom: 1px solid var(--border);
			margin-right: 0;
			margin-bottom: 1rem;
			padding: 0 0 0.75rem;
		}
		.settings-nav nav {
			flex-direction: row;
			overflow-x: auto;
			gap: 0.25rem;
		}
		.nav-item {
			width: auto;
			white-space: nowrap;
		}
		.nav-item.logout {
			margin-top: 0.5rem;
		}
		.theme-cards {
			gap: 0.5rem;
		}
		.setting-row {
			flex-wrap: wrap;
		}
		.setting-row select {
			min-width: 140px;
		}
	}
</style>
