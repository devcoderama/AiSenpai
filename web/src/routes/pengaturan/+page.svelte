<script lang="ts">
	// Pengaturan ala ChatGPT: nav kiri berkaca + ikon, konten tengah ~730px
	// dalam kartu kaca per seksi, baris label-kiri/kontrol-kanan.
	// Konten yang sudah ada (profil, usage, API keys) dipertahankan — hanya disusun ulang.
	import Icon from '$lib/Icon.svelte';
	import Skeleton from '$lib/Skeleton.svelte';
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import { fade } from 'svelte/transition';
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
		ACCENT_CHOICES,
		ACCENT_COLORS,
		accentChoice,
		fontChoice,
		getCustomColors,
		isValidHex,
		resetCustomColors,
		setAccent,
		setCustomColor,
		setFont,
		type AccentChoice,
		type FontChoice
	} from '$lib/appearance';
	import { dict, fmtDate, fmtNum, langPref, LANG_OPTIONS, setLangPref, type LangPref } from '$lib/i18n';
	import type { IconName } from '$lib/icons';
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

	// Durasi transisi 0 bila user minta reduced-motion (pola Batch 1).
	function anim(ms: number): number {
		if (typeof window !== 'undefined' && window.matchMedia('(prefers-reduced-motion: reduce)').matches)
			return 0;
		return ms;
	}

	const SECTION_ICONS: Record<Section, IconName> = {
		umum: 'sliders',
		tampilan: 'palette',
		personalisasi: 'user',
		akses: 'key',
		akun: 'circle-user'
	};

	let navItems = $derived([
		{ id: 'umum' as Section, label: $dict.settings.navGeneral, icon: SECTION_ICONS.umum },
		{ id: 'tampilan' as Section, label: $dict.settings.navAppearance, icon: SECTION_ICONS.tampilan },
		{
			id: 'personalisasi' as Section,
			label: $dict.settings.navPersonal,
			icon: SECTION_ICONS.personalisasi
		},
		{ id: 'akses' as Section, label: $dict.settings.navAccess, icon: SECTION_ICONS.akses },
		{ id: 'akun' as Section, label: $dict.settings.navAccount, icon: SECTION_ICONS.akun }
	]);
	let filteredNav = $derived(
		navItems.filter((n) => n.label.toLowerCase().includes(navQuery.trim().toLowerCase()))
	);

	let initials = $derived(user?.email ? user.email[0].toUpperCase() : '?');

	let accentOptions = $derived(
		ACCENT_CHOICES.map((id) => ({
			id,
			label:
				id === 'default'
					? $dict.settings.accentDefault
					: id === 'green'
						? $dict.settings.accentGreen
						: id === 'purple'
							? $dict.settings.accentPurple
							: id === 'orange'
								? $dict.settings.accentOrange
								: $dict.settings.accentPink,
			color: ACCENT_COLORS[id][$effectiveTheme]
		}))
	);

	let fontCards = $derived([
		{ id: 'sans' as FontChoice, label: $dict.settings.fontSans, cls: 'font-sans' },
		{ id: 'serif' as FontChoice, label: $dict.settings.fontSerif, cls: 'font-serif' },
		{ id: 'mono' as FontChoice, label: $dict.settings.fontMono, cls: 'font-mono' }
	]);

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

	// Pemilih warna native selalu menghasilkan #rrggbb valid — terapkan langsung.
	function onColorInput(kind: 'bg' | 'fg', value: string) {
		if (kind === 'bg') bgHex = value.toUpperCase();
		else fgHex = value.toUpperCase();
		applyHex(kind, value);
	}

	function colorValue(hex: string, fallback: string): string {
		return isValidHex(hex) ? hex.toUpperCase() : fallback;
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
			<Icon name="magnifying-glass" />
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
					aria-current={section === n.id ? 'page' : undefined}
				>
					<Icon name={n.icon} />
					<span class="nav-label">{n.label}</span>
				</button>
			{/each}
		</nav>
		<button class="nav-item logout" onclick={handleLogout}>
			<Icon name="right-from-bracket" />
			<span class="nav-label">{$dict.common.logout}</span>
		</button>
	</aside>

	<section class="settings-content">
		<h1>{$dict.settings.heading}</h1>

		{#if loading}
			<div class="card"><Skeleton lines={6} /></div>
		{:else}
			{#if error}
				<p class="error">{error}</p>
			{/if}

			{#if section === 'umum'}
				<div class="card section-card" transition:fade={{ duration: anim(140) }}>
					<div class="section-head">
						<span class="section-icon"><Icon name="sliders" /></span>
						<h2>{$dict.settings.navGeneral}</h2>
					</div>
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
				</div>
			{/if}

			{#if section === 'tampilan'}
				<div class="card section-card" transition:fade={{ duration: anim(140) }}>
					<div class="section-head">
						<span class="section-icon"><Icon name="palette" /></span>
						<h2>{$dict.settings.appearance}</h2>
					</div>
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
									<span class="pv-side"></span>
									<span class="pv-main">
										<span class="pv-bubble pv-assistant"></span>
										<span class="pv-bubble pv-user"></span>
										<span class="pv-composer"></span>
									</span>
								</span>
								<span class="theme-card-label">
									{#if $themePref === c.pref}
										<Icon name="circle-check" cls="theme-check" />
									{:else}
										<span class="theme-radio" aria-hidden="true"></span>
									{/if}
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
							<div class="row-title">{$dict.settings.accentLabel}</div>
							<div class="row-desc">{$dict.settings.accentDesc}</div>
						</div>
						<div class="accent-swatches" role="group" aria-label={$dict.settings.accentLabel}>
							{#each accentOptions as a (a.id)}
								<button
									class="accent-swatch"
									class:selected={$accentChoice === a.id}
									style="--sw: {a.color}"
									onclick={() => setAccent(a.id as AccentChoice)}
									aria-pressed={$accentChoice === a.id}
									aria-label={a.label}
									title={a.label}
								>
									{#if $accentChoice === a.id}
										<Icon name="check" />
									{/if}
								</button>
							{/each}
						</div>
					</div>
					<div class="setting-row">
						<div class="row-label">
							<div class="row-title">{$dict.settings.bgLabel}</div>
						</div>
						<div class="hex-control">
							<input
								type="color"
								class="color-picker"
								value={colorValue(
									bgHex,
									$effectiveTheme === 'dark' ? '#212121' : '#fcfcfc'
								)}
								oninput={(e) => onColorInput('bg', (e.currentTarget as HTMLInputElement).value)}
								aria-label={$dict.settings.bgLabel}
							/>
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
							<input
								type="color"
								class="color-picker"
								value={colorValue(
									fgHex,
									$effectiveTheme === 'dark' ? '#ececec' : '#0d0d0d'
								)}
								oninput={(e) => onColorInput('fg', (e.currentTarget as HTMLInputElement).value)}
								aria-label={$dict.settings.fgLabel}
							/>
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
					<p class="small muted">{$dict.settings.customColorHint}</p>

					<details class="adv" bind:open={advOpen}>
						<summary>{$dict.settings.advanced}</summary>
						<div class="setting-row">
							<div class="row-label">
								<div class="row-title">{$dict.settings.fontLabel}</div>
							</div>
							<div class="font-cards">
								{#each fontCards as f (f.id)}
									<button
										class="font-card {f.cls}"
										class:selected={$fontChoice === f.id}
										onclick={() => setFont(f.id)}
										aria-pressed={$fontChoice === f.id}
									>
										<span class="font-aa" aria-hidden="true">Aa</span>
										<span class="font-name">{f.label}</span>
										{#if $fontChoice === f.id}
											<span class="font-check"><Icon name="circle-check" /></span>
										{/if}
									</button>
								{/each}
							</div>
						</div>
						<div class="setting-row">
							<div class="row-label">
								<div class="row-title">{$dict.settings.colorLabel}</div>
							</div>
							<button class="btn btn-ghost btn-sm" onclick={resetColors}>{$dict.settings.reset}</button>
						</div>
					</details>
				</div>
			{/if}

			{#if section === 'personalisasi'}
				<div class="card section-card" transition:fade={{ duration: anim(140) }}>
					<div class="section-head">
						<span class="section-icon"><Icon name="user" /></span>
						<h2>{$dict.settings.navPersonal}</h2>
					</div>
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
				</div>
			{/if}

			{#if section === 'akses'}
				<div class="card section-card" transition:fade={{ duration: anim(140) }}>
					<div class="section-head">
						<span class="section-icon"><Icon name="key" /></span>
						<h2>{$dict.settings.apiKeys}</h2>
					</div>
					<p class="muted small">{$dict.settings.apiKeysDesc}</p>
					<p class="muted small">
						<a href="/docs/api">Lihat dokumentasi API <Icon name="arrow-right" /></a>
					</p>

					{#if createdKey}
						<div class="card key-created">
							<p><b>{$dict.settings.keyCreatedTitle(createdKey.name)}</b></p>
							<p><code>{createdKey.key}</code></p>
							<div class="actions-row">
								<button class="btn btn-sm" onclick={copyKey}>
									<Icon name="copy" />
									{copied ? $dict.common.copied : $dict.settings.copyKey}
								</button>
								<button class="btn btn-ghost btn-sm" onclick={() => (createdKey = null)}>
									{$dict.common.close}
								</button>
							</div>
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
							<Icon name="plus" />
							{creating ? $dict.settings.creatingKey : $dict.settings.createKey}
						</button>
					</div>

					{#if keys.length === 0}
						<p class="muted">{$dict.settings.noKeys}</p>
					{:else}
						<div class="key-list">
							{#each keys as k (k.id)}
								<div class="key-card">
									<span class="key-icon"><Icon name="key" /></span>
									<div class="key-info">
										<div class="key-name">{k.name}</div>
										<code class="small">sk-aisenpai-{k.key_prefix}…</code>
										<div class="small muted">
											{$dict.settings.lastUsed}: {k.last_used_at ?? $dict.settings.neverUsed}
										</div>
									</div>
									{#if k.is_active}
										<button
											class="btn btn-danger btn-sm"
											onclick={() => handleRevoke(k.id, k.name)}
											aria-label="{$dict.settings.revoke} {k.name}"
										>
											<Icon name="trash-can" />
											{$dict.settings.revoke}
										</button>
									{:else}
										<span class="badge">{$dict.settings.revoked}</span>
									{/if}
								</div>
							{/each}
						</div>
					{/if}
				</div>
			{/if}

			{#if section === 'akun'}
				<div class="card section-card" transition:fade={{ duration: anim(140) }}>
					<div class="section-head">
						<span class="section-icon"><Icon name="circle-user" /></span>
						<h2>{$dict.settings.profile}</h2>
					</div>
					{#if user}
						<div class="profile-card">
							<span class="profile-avatar" aria-hidden="true">{initials}</span>
							<div class="profile-info">
								<div class="profile-email">{user.email}</div>
								<div class="small muted">{$dict.settings.signedInAs}</div>
							</div>
							<span class="badge {user.role}">{user.role}</span>
						</div>
					{/if}
					{#if usage}
						<p class="small muted">{$dict.settings.week}: {usage.week_start} · {usage.note}</p>
					{/if}

					<div class="usage-card">
						<div class="section-head usage-head">
							<span class="section-icon"><Icon name="credit-card" /></span>
							<h2>{$dict.settings.usageTitle}</h2>
						</div>
						{#if usage}
							<div class="usage-big">
								{fmtNum(usage.total_tokens_estimated)}
								{#if usage.limit !== null}
									<span class="usage-limit">/ {fmtNum(usage.limit)} {$dict.settings.usageUnit}</span>
								{:else}
									<span class="usage-limit">{$dict.settings.usageUnlimited}</span>
								{/if}
							</div>
							{#if usage.limit !== null}
								<div class="progress usage-progress">
									<div style="width: {(usage.percent_used ?? usagePercent())}%"></div>
								</div>
								<p class="small muted">
									{$dict.settings.usedPercent(usage.percent_used ?? usagePercent())} ·
									{$dict.settings.remaining}: {fmtNum(usage.remaining_tokens ?? 0)}
									{$dict.settings.usageUnit}
								</p>
							{:else}
								<p class="small muted">
									{$dict.settings.remaining}: {$dict.settings.unlimitedShort}
								</p>
							{/if}
							{#if usage.reset_at}
								<p class="small muted">{$dict.settings.resetOn(fmtDate(usage.reset_at))}</p>
							{/if}
							{#if usage.role === 'free'}
								<p>
									{$dict.settings.needMore}
									<a class="btn btn-sm" href="/premium">{$dict.settings.upgradeLink}</a>
								</p>
							{/if}
						{:else}
							<p class="muted">{$dict.settings.usageUnavailable}</p>
						{/if}
					</div>
					<button class="btn btn-ghost btn-sm" onclick={handleLogout}>
						<Icon name="right-from-bracket" />
						{$dict.settings.logout}
					</button>
				</div>
			{/if}
		{/if}
	</section>
</div>

<style>
	.settings-shell {
		display: flex;
		min-height: 100dvh;
	}
	/* Nav kaca: permukaan translusen + blur, sticky setinggi layar. */
	.settings-nav {
		width: 260px;
		flex-shrink: 0;
		background: var(--glass-bg-strong);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border-right: 1px solid var(--glass-border);
		padding: 1rem;
		display: flex;
		flex-direction: column;
		gap: 0.5rem;
		position: sticky;
		top: 0;
		height: 100dvh;
	}
	.back-link {
		display: inline-flex;
		align-items: center;
		gap: 0.45rem;
		color: var(--muted);
		font-size: 0.9rem;
		padding: 0.4rem 0.7rem;
	}
	.back-link:hover {
		color: var(--text);
		text-decoration: none;
	}
	.nav-search {
		position: relative;
		display: flex;
		align-items: center;
	}
	.nav-search :global(.fa-icon) {
		position: absolute;
		left: 0.85rem;
		color: var(--placeholder);
		pointer-events: none;
	}
	.nav-search input {
		border-radius: 999px;
		padding: 0.5rem 0.9rem 0.5rem 2.3rem;
		font-size: 0.92rem;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		border-color: var(--glass-border-dark);
	}
	.settings-nav nav {
		display: flex;
		flex-direction: column;
		gap: 0.15rem;
	}
	.nav-item {
		display: flex;
		align-items: center;
		gap: 0.65rem;
		width: 100%;
		text-align: left;
		padding: 0.55rem 0.7rem;
		border-radius: 10px;
		font-size: 0.95rem;
		background: transparent;
		border: 1px solid transparent;
		transition:
			transform 0.15s ease,
			background 0.15s ease,
			box-shadow 0.15s ease;
	}
	.nav-item :global(.fa-icon) {
		color: var(--muted);
	}
	.nav-item:hover {
		background: var(--sidebar-hover);
		transform: translateY(-1px);
	}
	.nav-item.active {
		background: var(--glass-bg-strong);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		border-color: var(--glass-border);
		box-shadow: var(--glass-shadow);
		font-weight: 600;
	}
	.nav-item.active :global(.fa-icon) {
		color: var(--link);
	}
	.nav-label {
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
	}
	.nav-item.logout {
		margin-top: auto;
		color: var(--danger);
	}
	.nav-item.logout :global(.fa-icon) {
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
	.section-card {
		padding: 1.5rem;
	}
	.section-head {
		display: flex;
		align-items: center;
		gap: 0.6rem;
		margin-bottom: 0.75rem;
	}
	.section-head h2 {
		font-size: 1.1rem;
		margin: 0;
	}
	.section-icon {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 2rem;
		height: 2rem;
		border-radius: 10px;
		background: var(--glass-bg-strong);
		border: 1px solid var(--glass-border);
		color: var(--link);
		flex-shrink: 0;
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
	.color-picker {
		width: 2.4rem;
		height: 2.4rem;
		padding: 2px;
		border-radius: 10px;
		border: 1px solid var(--glass-border-dark);
		background: var(--glass-bg);
		cursor: pointer;
		flex-shrink: 0;
	}
	.color-picker::-webkit-color-swatch-wrapper {
		padding: 0;
	}
	.color-picker::-webkit-color-swatch {
		border: none;
		border-radius: 7px;
	}
	.color-picker::-moz-color-swatch {
		border: none;
		border-radius: 7px;
	}
	.hex-input {
		width: 110px;
		text-transform: uppercase;
	}

	/* Swatch aksen: lingkaran warna, centang FA saat terpilih. */
	.accent-swatches {
		display: flex;
		gap: 0.5rem;
		flex-shrink: 0;
	}
	.accent-swatch {
		width: 2.25rem;
		height: 2.25rem;
		border-radius: 999px;
		background: var(--sw);
		border: 2px solid transparent;
		color: #fff;
		display: inline-flex;
		align-items: center;
		justify-content: center;
		padding: 0;
		transition:
			transform 0.15s ease,
			box-shadow 0.15s ease;
	}
	.accent-swatch:hover {
		transform: translateY(-2px) scale(1.05);
	}
	.accent-swatch.selected {
		border-color: var(--text);
		box-shadow:
			0 0 0 2px var(--surface),
			0 0 0 4px var(--link);
	}

	/* Kartu pratinjau tema: mini chat (sidebar + bubble + composer). */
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
		transition:
			transform 0.15s ease,
			box-shadow 0.15s ease,
			outline-color 0.15s ease;
	}
	.theme-card:hover {
		transform: translateY(-2px);
		box-shadow: var(--shadow-lg);
	}
	.theme-card.selected {
		outline: 2px solid var(--link);
		outline-offset: 1px;
	}
	.preview {
		display: flex;
		height: 84px;
		border: 1px solid var(--border);
		border-radius: 10px;
		overflow: hidden;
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
	.pv-side {
		width: 26%;
		flex-shrink: 0;
		border-right: 1px solid rgba(128, 128, 128, 0.25);
	}
	.preview-light .pv-side {
		background: #f3f3f3;
	}
	.preview-dark .pv-side {
		background: #171717;
	}
	.preview-system .pv-side {
		background: rgba(0, 0, 0, 0.05);
	}
	.pv-main {
		flex: 1;
		display: flex;
		flex-direction: column;
		gap: 6px;
		padding: 8px;
		min-width: 0;
	}
	.pv-bubble {
		height: 9px;
		border-radius: 999px;
	}
	.pv-assistant {
		width: 72%;
		align-self: flex-start;
	}
	.pv-user {
		width: 55%;
		align-self: flex-end;
	}
	.pv-composer {
		height: 13px;
		border-radius: 999px;
		margin-top: auto;
	}
	.preview-light .pv-assistant {
		background: #d4d4d4;
	}
	.preview-light .pv-user {
		background: #0d0d0d;
	}
	.preview-light .pv-composer {
		background: #fff;
		border: 1px solid #e5e5e5;
	}
	.preview-dark .pv-assistant {
		background: #4a4a4a;
	}
	.preview-dark .pv-user {
		background: #ececec;
	}
	.preview-dark .pv-composer {
		background: #2f2f2f;
		border: 1px solid #424242;
	}
	.preview-system .pv-assistant {
		background: linear-gradient(90deg, #d4d4d4 50%, #4a4a4a 50%);
	}
	.preview-system .pv-user {
		background: linear-gradient(90deg, #0d0d0d 50%, #ececec 50%);
	}
	.preview-system .pv-composer {
		background: linear-gradient(90deg, #fff 50%, #2f2f2f 50%);
		border: 1px solid rgba(128, 128, 128, 0.4);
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
	.theme-check {
		color: var(--link);
	}

	/* Kartu contoh font: "Aa" besar + nama, bukan cuma label teks. */
	.font-cards {
		display: flex;
		gap: 0.5rem;
		flex-shrink: 0;
	}
	.font-card {
		position: relative;
		display: flex;
		flex-direction: column;
		align-items: center;
		gap: 0.15rem;
		min-width: 4.5rem;
		padding: 0.6rem 0.8rem;
		border-radius: 12px;
		border: 1px solid var(--glass-border);
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		transition:
			transform 0.15s ease,
			box-shadow 0.15s ease;
	}
	.font-card:hover {
		transform: translateY(-2px);
	}
	.font-card.selected {
		outline: 2px solid var(--link);
		outline-offset: 1px;
		box-shadow: var(--glass-shadow);
	}
	.font-aa {
		font-size: 1.5rem;
		line-height: 1.1;
		font-weight: 700;
	}
	.font-card.font-sans .font-aa,
	.font-card.font-sans .font-name {
		font-family:
			system-ui,
			-apple-system,
			'Segoe UI',
			Roboto,
			sans-serif;
	}
	.font-card.font-serif .font-aa,
	.font-card.font-serif .font-name {
		font-family: Georgia, 'Times New Roman', Times, serif;
	}
	.font-card.font-mono .font-aa,
	.font-card.font-mono .font-name {
		font-family: ui-monospace, SFMono-Regular, Menlo, Consolas, monospace;
	}
	.font-name {
		font-size: 0.85rem;
	}
	.font-check {
		position: absolute;
		top: -0.45rem;
		right: -0.45rem;
		color: var(--link);
		background: var(--surface);
		border-radius: 999px;
		line-height: 1;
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

	/* Kartu profil akun. */
	.profile-card {
		display: flex;
		align-items: center;
		gap: 0.85rem;
		padding: 1rem;
		border-radius: var(--radius);
		background: var(--glass-bg-subtle);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		border: 1px solid var(--glass-border);
		margin-bottom: 1rem;
	}
	.profile-avatar {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 2.75rem;
		height: 2.75rem;
		border-radius: 999px;
		background: var(--avatar-bg);
		color: #fff;
		font-weight: 700;
		font-size: 1.2rem;
		flex-shrink: 0;
	}
	.profile-info {
		min-width: 0;
		flex: 1;
	}
	.profile-email {
		font-weight: 700;
		word-break: break-all;
	}

	/* Kartu pemakaian: angka besar + progress beranimasi. */
	.usage-card {
		padding: 1rem;
		border-radius: var(--radius);
		background: var(--glass-bg-subtle);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		border: 1px solid var(--glass-border);
		margin: 1rem 0;
	}
	.usage-head {
		margin-bottom: 0.5rem;
	}
	.usage-big {
		font-size: 1.7rem;
		font-weight: 800;
		line-height: 1.2;
	}
	.usage-limit {
		font-size: 0.95rem;
		font-weight: 500;
		color: var(--muted);
	}
	.usage-progress {
		margin: 0.75rem 0 0.5rem;
	}
	.usage-progress > div {
		transition: width 0.6s ease;
	}

	/* API keys sebagai kartu kaca, bukan tabel polos. */
	.key-form {
		display: flex;
		gap: 0.5rem;
		margin: 1rem 0;
	}
	.key-form input {
		flex: 1;
	}
	.key-created {
		background: var(--success-bg);
		border-color: var(--success-border);
		margin-bottom: 1rem;
	}
	.key-list {
		display: flex;
		flex-direction: column;
		gap: 0.6rem;
	}
	.key-card {
		display: flex;
		align-items: center;
		gap: 0.75rem;
		padding: 0.85rem 1rem;
		border-radius: var(--radius);
		background: var(--glass-bg-subtle);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		border: 1px solid var(--glass-border);
		transition:
			transform 0.15s ease,
			box-shadow 0.15s ease;
	}
	.key-card:hover {
		transform: translateY(-1px);
		box-shadow: var(--glass-shadow);
	}
	.key-icon {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 2rem;
		height: 2rem;
		border-radius: 10px;
		background: var(--glass-bg-strong);
		border: 1px solid var(--glass-border);
		color: var(--link);
		flex-shrink: 0;
	}
	.key-info {
		flex: 1;
		min-width: 0;
	}
	.key-name {
		font-weight: 700;
		word-break: break-word;
	}
	.actions-row {
		display: flex;
		gap: 0.5rem;
		flex-wrap: wrap;
	}

	@media (max-width: 768px) {
		.settings-shell {
			flex-direction: column;
		}
		.settings-nav {
			width: 100%;
			height: auto;
			position: static;
			border-right: none;
			border-bottom: 1px solid var(--glass-border);
			padding: 0.75rem;
		}
		.settings-nav nav {
			flex-direction: row;
			overflow-x: auto;
			gap: 0.25rem;
			padding-bottom: 0.25rem;
		}
		.nav-item {
			width: auto;
			white-space: nowrap;
			background: var(--glass-bg);
			-webkit-backdrop-filter: var(--glass-blur-sm);
			backdrop-filter: var(--glass-blur-sm);
			border: 1px solid var(--glass-border);
			border-radius: 999px;
		}
		.nav-item.logout {
			margin-top: 0.5rem;
		}
		.settings-content {
			max-width: 100%;
			padding: 1rem;
		}
		.section-card {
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
		.key-card {
			flex-wrap: wrap;
		}
		.font-cards {
			flex-wrap: wrap;
		}
	}

	/* Fallback kaca: browser tanpa backdrop-filter — nav/kartu solid. */
	@supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
		.settings-nav,
		.nav-item.active,
		.font-card,
		.profile-card,
		.usage-card,
		.key-card {
			background: var(--surface);
			border-color: var(--border);
		}
	}

	@media (prefers-reduced-motion: reduce) {
		.nav-item,
		.nav-item:hover,
		.accent-swatch,
		.accent-swatch:hover,
		.theme-card,
		.theme-card:hover,
		.font-card,
		.font-card:hover,
		.key-card,
		.key-card:hover {
			transform: none;
			transition: none;
		}
		.usage-progress > div {
			transition: none;
		}
	}
</style>
