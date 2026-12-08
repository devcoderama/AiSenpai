<script lang="ts">
	// Pengaturan ala ChatGPT: nav kiri (Cari + seksi + Keluar di bawah),
	// konten tengah ~730px, baris label-kiri/kontrol-kanan.
	// Konten yang sudah ada (profil, usage, API keys) dipertahankan — hanya disusun ulang.
	import Icon from '$lib/Icon.svelte';
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import {
		ApiError,
		createKey,
		getStoredUser,
		getUsage,
		isLoggedIn,
		listKeys,
		logout,
		revokeKey,
		type ApiKeyRow,
		type Usage,
		type User
	} from '$lib/api';
	import {
		fontChoice,
		getCustomColors,
		isValidHex,
		resetCustomColors,
		setCustomColor,
		setFont,
		type FontChoice
	} from '$lib/appearance';
	import { dict, fmtDate, fmtNum, langPref, LANG_OPTIONS, setLangPref, type LangPref } from '$lib/i18n';
	import { getProfile, saveProfile, type Profile } from '$lib/profile';
	import { effectiveTheme, setThemePref, themePref, type ThemePref } from '$lib/theme';

	type Section = 'umum' | 'tampilan' | 'personalisasi' | 'akses' | 'akun';

	let section = $state<Section>('umum');
	let navQuery = $state('');

	let user = $state<User | null>(getStoredUser());
	let usage = $state<Usage | null>(null);
	let keys = $state<ApiKeyRow[]>([]);
	let loading = $state(true);
	let error = $state('');
	let newKeyName = $state('');
	let createdKey = $state<{ key: string; name: string } | null>(null);
	let creating = $state(false);
	let copied = $state(false);

	// Tampilan lanjutan
	let bgHex = $state('');
	let fgHex = $state('');
	let colorError = $state('');
	let advOpen = $state(false);

	// Personalisasi
	let profile = $state<Profile>(getProfile());
	let persSaved = $state(false);

	let navItems = $derived([
		{ id: 'umum' as Section, label: $dict.settings.navGeneral },
		{ id: 'tampilan' as Section, label: $dict.settings.navAppearance },
		{ id: 'personalisasi' as Section, label: $dict.settings.navPersonal },
		{ id: 'akses' as Section, label: $dict.settings.navAccess },
		{ id: 'akun' as Section, label: $dict.settings.navAccount }
	]);
	let filteredNav = $derived(
		navItems.filter((n) => n.label.toLowerCase().includes(navQuery.trim().toLowerCase()))
	);

	onMount(async () => {
		if (!isLoggedIn()) {
			goto('/masuk');
			return;
		}
		const cc = getCustomColors();
		bgHex = cc.bg ?? '';
		fgHex = cc.fg ?? '';
		try {
			const [u, k] = await Promise.all([getUsage(), listKeys()]);
			usage = u;
			keys = k;
			// Role terbaru dari server (bukan dari token lama).
			if (user) user = { ...user, role: u.role };
		} catch (e) {
			error = e instanceof ApiError ? e.message : $dict.settings.loadError;
		} finally {
			loading = false;
		}
	});

	function applyHex(kind: 'bg' | 'fg', value: string) {
		const v = value.trim();
		if (v === '') {
			setCustomColor(kind, null);
			colorError = '';
			return;
		}
		if (!isValidHex(v)) {
			colorError = $dict.settings.invalidHex;
			return;
		}
		colorError = '';
		setCustomColor(kind, v.toUpperCase());
	}

	function resetColors() {
		resetCustomColors();
		bgHex = '';
		fgHex = '';
		colorError = '';
	}

	function savePersonalization() {
		saveProfile(profile);
		persSaved = true;
		setTimeout(() => (persSaved = false), 2500);
	}

	async function handleCreateKey() {
		const name = newKeyName.trim() || 'API Key';
		creating = true;
		error = '';
		try {
			const res = await createKey(name);
			createdKey = { key: res.key, name: res.name };
			newKeyName = '';
			keys = await listKeys();
		} catch (e) {
			error = e instanceof ApiError ? e.message : $dict.settings.createError;
		} finally {
			creating = false;
		}
	}

	async function handleRevoke(id: string, name: string) {
		if (!confirm($dict.settings.revokeConfirm(name))) return;
		try {
			await revokeKey(id);
			keys = await listKeys();
		} catch (e) {
			error = e instanceof ApiError ? e.message : $dict.settings.revokeError;
		}
	}

	async function copyKey() {
		if (!createdKey) return;
		try {
			await navigator.clipboard.writeText(createdKey.key);
			copied = true;
			setTimeout(() => (copied = false), 2000);
		} catch {
			/* clipboard tidak tersedia — user bisa seleksi manual */
		}
	}

	async function handleLogout() {
		await logout();
		goto('/');
	}

	function usagePercent(): number {
		if (!usage || usage.limit === null) return 0;
		return Math.min(100, Math.round((usage.total_tokens_estimated / usage.limit) * 100));
	}

	function themeCard(pref: ThemePref, label: string, desc: string) {
		return { pref, label, desc };
	}
	let themeCards = $derived([
		themeCard('system', $dict.settings.themeSystem, $dict.settings.themeSystemDesc),
		themeCard('light', $dict.settings.themeLight, ''),
		themeCard('dark', $dict.settings.themeDark, '')
	]);
</script>

<svelte:head>
	<title>{$dict.settings.title}</title>
</svelte:head>

<div class="settings-shell">
	<aside class="settings-nav">
		<a class="back-link" href="/chat"><Icon name="arrow-left" /> {$dict.settings.backToApp}</a>
		<div class="nav-search">
			<input
				type="text"
				bind:value={navQuery}
				placeholder={$dict.settings.navSearchPlaceholder}
				aria-label={$dict.settings.navSearch}
			/>
		</div>
		<nav>
			{#each filteredNav as n (n.id)}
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

				<div class="setting-row">
					<div class="row-label">
						<div class="row-title">{$dict.settings.presetLabel}</div>
					</div>
					<select aria-label={$dict.settings.presetLabel} disabled>
						<option>{$dict.settings.presetValue}</option>
					</select>
				</div>
				<div class="setting-row">
					<div class="row-label">
						<div class="row-title">{$dict.settings.accentLabel}</div>
					</div>
					<select aria-label={$dict.settings.accentLabel} disabled>
						<option>{$dict.settings.accentDefault}</option>
					</select>
				</div>
				<div class="setting-row">
					<div class="row-label">
						<div class="row-title">{$dict.settings.bgLabel}</div>
					</div>
					<div class="hex-control">
						<span
							class="hex-swatch"
							style="background: {bgHex || ($effectiveTheme === 'dark' ? '#212121' : '#FCFCFC')}"
							aria-hidden="true"
						></span>
						<input
							type="text"
							class="hex-input"
							bind:value={bgHex}
							placeholder={$effectiveTheme === 'dark' ? '#212121' : '#FCFCFC'}
							onchange={() => applyHex('bg', bgHex)}
							aria-label={$dict.settings.bgLabel}
						/>
					</div>
				</div>
				<div class="setting-row">
					<div class="row-label">
						<div class="row-title">{$dict.settings.fgLabel}</div>
					</div>
					<div class="hex-control">
						<span
							class="hex-swatch"
							style="background: {fgHex || ($effectiveTheme === 'dark' ? '#ECECEC' : '#0D0D0D')}"
							aria-hidden="true"
						></span>
						<input
							type="text"
							class="hex-input"
							bind:value={fgHex}
							placeholder={$effectiveTheme === 'dark' ? '#ECECEC' : '#0D0D0D'}
							onchange={() => applyHex('fg', fgHex)}
							aria-label={$dict.settings.fgLabel}
						/>
					</div>
				</div>
				{#if colorError}
					<p class="error">{colorError}</p>
				{/if}

				<details class="adv" bind:open={advOpen}>
					<summary>{$dict.settings.advanced}</summary>
					<div class="setting-row">
						<div class="row-label">
							<div class="row-title">{$dict.settings.fontLabel}</div>
						</div>
						<div class="pill-group">
							<button
								class:active={$fontChoice === 'sans'}
								onclick={() => setFont('sans' as FontChoice)}
							>
								<span class="dot"></span>{$dict.settings.fontSans}
							</button>
							<button
								class:active={$fontChoice === 'serif'}
								onclick={() => setFont('serif' as FontChoice)}
							>
								<span class="dot"></span>{$dict.settings.fontSerif}
							</button>
							<button
								class:active={$fontChoice === 'mono'}
								onclick={() => setFont('mono' as FontChoice)}
							>
								<span class="dot"></span>{$dict.settings.fontMono}
							</button>
						</div>
					</div>
					<div class="setting-row">
						<div class="row-label">
							<div class="row-title">{$dict.settings.colorLabel}</div>
						</div>
						<button class="btn btn-ghost btn-sm" onclick={resetColors}>{$dict.settings.reset}</button>
					</div>
				</details>
			{/if}

			{#if section === 'personalisasi'}
				<h2>{$dict.settings.navPersonal}</h2>
				<div class="field">
					<label for="pers-name">{$dict.settings.persName}</label>
					<input
						id="pers-name"
						type="text"
						bind:value={profile.name}
						placeholder={$dict.settings.persNamePlaceholder}
					/>
				</div>
				<div class="field">
					<label for="pers-nick">{$dict.settings.persNickname}</label>
					<input
						id="pers-nick"
						type="text"
						bind:value={profile.nickname}
						placeholder={$dict.settings.persNicknamePlaceholder}
					/>
					<p class="small muted">{$dict.settings.persNicknameHint}</p>
				</div>
				<div class="field">
					<label for="pers-job">{$dict.settings.persJob}</label>
					<input
						id="pers-job"
						type="text"
						bind:value={profile.job}
						placeholder={$dict.settings.persJobPlaceholder}
					/>
				</div>
				<div class="field">
					<label for="pers-about">{$dict.settings.persAbout}</label>
					<textarea
						id="pers-about"
						rows="4"
						bind:value={profile.about}
						placeholder={$dict.settings.persAboutPlaceholder}
					></textarea>
				</div>
				<button class="btn" onclick={savePersonalization}>{$dict.settings.persSave}</button>
				{#if persSaved}
					<p class="success">{$dict.settings.persSaved}</p>
				{/if}
			{/if}

			{#if section === 'akses'}
				<h2>{$dict.settings.apiKeys}</h2>
				<p class="muted small">{$dict.settings.apiKeysDesc}</p>
				<p class="muted small"><a href="/docs/api">Lihat dokumentasi API <Icon name="arrow-right" /></a></p>

				{#if createdKey}
					<div class="success">
						<p><b>{$dict.settings.keyCreatedTitle(createdKey.name)}</b></p>
						<p><code>{createdKey.key}</code></p>
						<button class="btn btn-sm" onclick={copyKey}
							>{copied ? $dict.common.copied : $dict.settings.copyKey}</button
						>
						<button class="btn btn-ghost btn-sm" onclick={() => (createdKey = null)}
							>{$dict.common.close}</button
						>
					</div>
				{/if}

				<div class="key-form">
					<input
						type="text"
						placeholder={$dict.settings.keyNamePlaceholder}
						bind:value={newKeyName}
						onkeydown={(e) => e.key === 'Enter' && handleCreateKey()}
					/>
					<button class="btn" onclick={handleCreateKey} disabled={creating}>
						{creating ? $dict.settings.creatingKey : $dict.settings.createKey}
					</button>
				</div>

				{#if keys.length === 0}
					<p class="muted">{$dict.settings.noKeys}</p>
				{:else}
					<table class="keys-table">
						<thead>
							<tr>
								<th>Nama</th>
								<th>Prefix</th>
								<th>{$dict.settings.lastUsed}</th>
								<th></th>
							</tr>
						</thead>
						<tbody>
							{#each keys as k (k.id)}
								<tr>
									<td>{k.name}</td>
									<td><code>sk-aisenpai-{k.key_prefix}…</code></td>
									<td class="small muted">{k.last_used_at ?? $dict.settings.neverUsed}</td>
									<td>
										{#if k.is_active}
											<button
												class="btn btn-danger btn-sm"
												onclick={() => handleRevoke(k.id, k.name)}
											>
												{$dict.settings.revoke}
											</button>
										{:else}
											<span class="badge">{$dict.settings.revoked}</span>
										{/if}
									</td>
								</tr>
							{/each}
						</tbody>
					</table>
				{/if}
			{/if}

			{#if section === 'akun'}
				<h2>{$dict.settings.profile}</h2>
				{#if user}
					<p>Email: <b>{user.email}</b></p>
					<p>{$dict.settings.role}: <span class="badge {user.role}">{user.role}</span></p>
				{/if}
				{#if usage}
					<p class="small muted">{$dict.settings.week}: {usage.week_start} · {usage.note}</p>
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
						<div class="progress"><div style="width: {(usage.percent_used ?? usagePercent())}%"></div></div>
						<p class="small muted">{$dict.settings.usedPercent(usage.percent_used ?? usagePercent())}</p>
					{/if}
					<p class="small muted">
						{$dict.settings.remaining}: {#if usage.limit !== null}{fmtNum(usage.remaining_tokens ?? 0)} {$dict.settings.usageUnit}{:else}{$dict.settings.unlimitedShort}{/if}
					</p>
					{#if usage.reset_at}<p class="small muted">{$dict.settings.resetOn(fmtDate(usage.reset_at))}</p>{/if}
					{#if usage.role === 'free'}
						<p>
							{$dict.settings.needMore}
							<a href="/premium">{$dict.settings.upgradeLink}</a>.
						</p>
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
		min-height: 100dvh;
	}
	.settings-nav {
		width: 260px;
		flex-shrink: 0;
		border-right: 1px solid var(--border);
		padding: 1rem;
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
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
	.nav-search input {
		border-radius: 999px;
		padding: 0.5rem 0.9rem;
		font-size: 0.92rem;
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
		max-width: 730px;
		padding: 2rem;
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

	/* Baris pengaturan: label kiri, kontrol kanan, full-width. */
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
	.hex-control {
		display: flex;
		align-items: center;
		gap: 0.5rem;
	}
	.hex-swatch {
		width: 1.6rem;
		height: 1.6rem;
		border-radius: 8px;
		border: 1px solid var(--border-strong);
		flex-shrink: 0;
	}
	.hex-input {
		width: 110px;
		text-transform: uppercase;
	}

	/* Kartu pratinjau tema. */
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
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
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
	.adv {
		margin-top: 1rem;
		border-top: 1px solid var(--border);
		padding-top: 0.75rem;
	}
	.adv summary {
		cursor: pointer;
		font-weight: 600;
		padding: 0.4rem 0;
	}

	.key-form {
		display: flex;
		gap: 0.5rem;
		margin: 1rem 0;
	}
	.key-form input {
		flex: 1;
	}
	.keys-table {
		width: 100%;
		border-collapse: collapse;
		font-size: 0.92rem;
	}
	.keys-table th,
	.keys-table td {
		text-align: left;
		padding: 0.5rem;
		border-bottom: 1px solid var(--border);
	}

	@media (max-width: 768px) {
		.settings-shell {
			flex-direction: column;
		}
		.settings-nav {
			width: 100%;
			border-right: none;
			border-bottom: 1px solid var(--border);
			padding: 0.75rem;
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
		.settings-content {
			max-width: 100%;
			padding: 1rem;
		}
		.theme-cards {
			grid-template-columns: repeat(3, 1fr);
			gap: 0.5rem;
		}
		.setting-row {
			flex-wrap: wrap;
		}
		.setting-row select {
			min-width: 140px;
		}
		.key-form {
			flex-direction: column;
		}
		.keys-table th:nth-child(3),
		.keys-table td:nth-child(3) {
			display: none;
		}
	}
</style>
