<script lang="ts">
	// Shell admin ala ChatGPT: sidebar 260px (bisa di-collapse jadi rail 48px,
	// di HP jadi drawer), top bar tenang, konten max-width.
	// Logika cek admin + keluar TETAP SAMA seperti sebelumnya.
	import { goto } from '$app/navigation';
	import { page } from '$app/stores';
	import { clearSession, fetchMyUsage, getSession, HttpError } from '$lib/api';
	import { dict } from '$lib/i18n';
	import { effectiveTheme, setThemePref, themePref, type ThemePref } from '$lib/theme';
	import { onMount } from 'svelte';

	let { children } = $props();

	// status: 'cek' | 'ok' | 'bukan-admin' | 'belum-login'
	let status = $state<'cek' | 'ok' | 'bukan-admin' | 'belum-login'>('cek');
	let myEmail = $state('');
	let myRole = $state('');

	let collapsed = $state(false);
	let drawerOpen = $state(false);

	const LS_COLLAPSED = 'aisenpai-admin-collapsed';

	onMount(async () => {
		try {
			collapsed = localStorage.getItem(LS_COLLAPSED) === 'on';
		} catch {
			/* abaikan */
		}
		const session = getSession();
		if (!session) {
			status = 'belum-login';
			goto('/masuk');
			return;
		}
		try {
			const usage = await fetchMyUsage();
			myEmail = session.email;
			myRole = usage.role;
			if (usage.role !== 'admin') {
				status = 'bukan-admin';
				return;
			}
			status = 'ok';
		} catch (e) {
			if (e instanceof HttpError && e.status === 401) {
				status = 'belum-login';
				goto('/masuk');
			} else {
				status = 'bukan-admin';
			}
		}
	});

	function keluar() {
		clearSession();
		goto('/masuk');
	}

	function toggleCollapse() {
		collapsed = !collapsed;
		try {
			localStorage.setItem(LS_COLLAPSED, collapsed ? 'on' : 'off');
		} catch {
			/* abaikan */
		}
	}

	function openSidebar() {
		if (typeof window !== 'undefined' && window.innerWidth < 768) {
			drawerOpen = true;
		} else {
			collapsed = false;
			try {
				localStorage.setItem(LS_COLLAPSED, 'off');
			} catch {
				/* abaikan */
			}
		}
	}

	function closeSidebar() {
		drawerOpen = false;
	}

	function cycleTheme() {
		const order: ThemePref[] = ['system', 'light', 'dark'];
		const next = order[(order.indexOf($themePref) + 1) % order.length];
		setThemePref(next);
	}

	let navItems = $derived([
		{ id: 'dashboard', href: '/', label: $dict.nav.dashboard, icon: 'grid' },
		{ id: 'users', href: '/pengguna', label: $dict.nav.users, icon: 'users' },
		{ id: 'payments', href: '/pembayaran', label: $dict.nav.payments, icon: 'card' },
		{ id: 'cookies', href: '/cookie', label: $dict.nav.cookies, icon: 'key' },
		{ id: 'audit', href: '/audit', label: $dict.nav.audit, icon: 'list' }
	]);

	function isActive(item: { href: string }): boolean {
		const path = $page.url.pathname;
		if (item.href === '/') return path === '/';
		return path === item.href || path.startsWith(item.href + '/');
	}

	let settingsActive = $derived(
		$page.url.pathname === '/pengaturan' || $page.url.pathname.startsWith('/pengaturan/')
	);

	let initials = $derived(myEmail ? myEmail[0].toUpperCase() : 'A');
</script>

{#if status === 'cek'}
	<div class="container"><p class="muted">{$dict.nav.checkingSession}</p></div>
{:else if status === 'bukan-admin'}
	<div class="container">
		<div class="error">
			{$dict.nav.notAdmin(myEmail, myRole)}
		</div>
		<div class="actions">
			<button onclick={keluar}>{$dict.nav.logoutSwitch}</button>
		</div>
	</div>
{:else if status === 'ok'}
	<div class="admin-shell" class:collapsed>
		<aside class="admin-sidebar" class:open={drawerOpen} aria-label={$dict.common.admin}>
			<div class="side-top">
				<a class="brand" href="/" onclick={closeSidebar}>
					<span class="brand-mark">A</span>
					<span class="brand-text">AiSenpai</span>
					<span class="admin-badge">{$dict.common.admin}</span>
				</a>
				<button
					class="icon-btn side-collapse"
					onclick={() => {
						if (typeof window !== 'undefined' && window.innerWidth < 768) closeSidebar();
						else toggleCollapse();
					}}
					aria-label={$dict.common.hideSidebar}
					title={$dict.common.hideSidebar}
				>
					<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="m11 17-5-5 5-5" /><path d="m18 17-5-5 5-5" /></svg>
				</button>
			</div>

			<nav class="side-nav">
				{#each navItems as item (item.id)}
					<a
						href={item.href}
						class="nav-item"
						class:active={isActive(item)}
						onclick={closeSidebar}
						title={item.label}
					>
						{#if item.icon === 'grid'}
							<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><rect x="3" y="3" width="7" height="7" rx="1.5" /><rect x="14" y="3" width="7" height="7" rx="1.5" /><rect x="3" y="14" width="7" height="7" rx="1.5" /><rect x="14" y="14" width="7" height="7" rx="1.5" /></svg>
						{:else if item.icon === 'users'}
							<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M16 21v-2a4 4 0 0 0-4-4H6a4 4 0 0 0-4 4v2" /><circle cx="9" cy="7" r="4" /><path d="M22 21v-2a4 4 0 0 0-3-3.87" /><path d="M16 3.13a4 4 0 0 1 0 7.75" /></svg>
						{:else if item.icon === 'card'}
							<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><rect x="2" y="5" width="20" height="14" rx="2" /><path d="M2 10h20" /></svg>
						{:else if item.icon === 'key'}
							<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><circle cx="7.5" cy="15.5" r="5.5" /><path d="m21 2-9.6 9.6" /><path d="m15.5 7.5 3 3L22 7l-3-3" /></svg>
						{:else}
							<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M8 6h13" /><path d="M8 12h13" /><path d="M8 18h13" /><path d="M3 6h.01" /><path d="M3 12h.01" /><path d="M3 18h.01" /></svg>
						{/if}
						<span class="nav-label">{item.label}</span>
					</a>
				{/each}
			</nav>

			<div class="side-bottom">
				<a href="/pengaturan" class="nav-item" class:active={settingsActive} onclick={closeSidebar} title={$dict.nav.settings}>
					<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12.22 2h-.44a2 2 0 0 0-2 2v.18a2 2 0 0 1-1 1.73l-.43.25a2 2 0 0 1-2 0l-.15-.08a2 2 0 0 0-2.73.73l-.22.38a2 2 0 0 0 .73 2.73l.15.1a2 2 0 0 1 1 1.72v.51a2 2 0 0 1-1 1.74l-.15.09a2 2 0 0 0-.73 2.73l.22.38a2 2 0 0 0 2.73.73l.15-.08a2 2 0 0 1 2 0l.43.25a2 2 0 0 1 1 1.73V20a2 2 0 0 0 2 2h.44a2 2 0 0 0 2-2v-.18a2 2 0 0 1 1-1.73l.43-.25a2 2 0 0 1 2 0l.15.08a2 2 0 0 0 2.73-.73l.22-.39a2 2 0 0 0-.73-2.73l-.15-.08a2 2 0 0 1-1-1.74v-.5a2 2 0 0 1 1-1.74l.15-.09a2 2 0 0 0 .73-2.73l-.22-.38a2 2 0 0 0-2.73-.73l-.15.08a2 2 0 0 1-2 0l-.43-.25a2 2 0 0 1-1-1.73V4a2 2 0 0 0-2-2z" /><circle cx="12" cy="12" r="3" /></svg>
					<span class="nav-label">{$dict.nav.settings}</span>
				</a>
				<a href="/pengaturan" class="profile" onclick={closeSidebar} title={myEmail}>
					<span class="avatar" aria-hidden="true">{initials}</span>
					<span class="profile-text">
						<span class="profile-email">{myEmail}</span>
						<span class="badge badge-admin">{myRole}</span>
					</span>
				</a>
				<button class="nav-item logout" onclick={keluar} title={$dict.nav.logout}>
					<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M9 21H5a2 2 0 0 1-2-2V5a2 2 0 0 1 2-2h4" /><path d="m16 17 5-5-5-5" /><path d="M21 12H9" /></svg>
					<span class="nav-label">{$dict.nav.logout}</span>
				</button>
			</div>
		</aside>

		{#if drawerOpen}
			<div
				class="drawer-backdrop"
				role="presentation"
				onclick={closeSidebar}
				onkeydown={(e) => e.key === 'Escape' && closeSidebar()}
			></div>
		{/if}

		<div class="admin-main">
			<header class="admin-topbar">
				<button
					class="icon-btn"
					onclick={openSidebar}
					aria-label={$dict.common.showSidebar}
					title={$dict.common.showSidebar}
				>
					<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M4 6h16" /><path d="M4 12h16" /><path d="M4 18h16" /></svg>
				</button>
				<span class="topbar-title">AiSenpai {$dict.common.admin}</span>
				<span class="topbar-spacer"></span>
				<button
					class="icon-btn"
					onclick={cycleTheme}
					aria-label={$dict.common.themeCycle}
					title="{$dict.common.themeCycle} ({$themePref})"
				>
					{#if $effectiveTheme === 'dark'}
						<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"><path d="M12 3a6 6 0 0 0 9 9 9 9 0 1 1-9-9Z" /></svg>
					{:else}
						<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><circle cx="12" cy="12" r="4" /><path d="M12 2v2" /><path d="M12 20v2" /><path d="m4.93 4.93 1.41 1.41" /><path d="m17.66 17.66 1.41 1.41" /><path d="M2 12h2" /><path d="M20 12h2" /><path d="m6.34 17.66-1.41 1.41" /><path d="m19.07 4.93-1.41 1.41" /></svg>
					{/if}
				</button>
			</header>
			<main class="admin-content">
				{@render children()}
			</main>
		</div>
	</div>
{/if}

<style>
	.admin-shell {
		display: flex;
		min-height: 100dvh;
	}
	.admin-sidebar {
		width: 260px;
		flex-shrink: 0;
		background: var(--glass-bg-strong);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border-right: 1px solid var(--glass-border);
		padding: 0.75rem;
		display: flex;
		flex-direction: column;
		gap: 0.25rem;
		position: sticky;
		top: 0;
		height: 100dvh;
	}
	.side-top {
		display: flex;
		align-items: center;
		justify-content: space-between;
		gap: 0.5rem;
		padding: 0.25rem 0.25rem 0.75rem;
	}
	.brand {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		color: var(--text);
		font-weight: 700;
		font-size: 1.05rem;
		min-width: 0;
	}
	.brand:hover {
		text-decoration: none;
	}
	.brand-mark {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 1.9rem;
		height: 1.9rem;
		border-radius: 999px;
		background: var(--accent);
		color: var(--on-accent);
		font-size: 1rem;
		flex-shrink: 0;
	}
	.admin-badge {
		font-size: 0.7rem;
		font-weight: 700;
		text-transform: uppercase;
		letter-spacing: 0.05em;
		padding: 0.1rem 0.45rem;
		border-radius: 999px;
		background: var(--surface-2);
		border: 1px solid var(--border);
		color: var(--muted);
	}
	.side-nav {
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
		color: var(--text);
		background: transparent;
		border: none;
	}
	.nav-item:hover {
		background: var(--sidebar-hover);
		text-decoration: none;
	}
	.nav-item.active {
		background: var(--sidebar-hover);
		font-weight: 600;
	}
	.nav-item svg {
		width: 1.2rem;
		height: 1.2rem;
		flex-shrink: 0;
		color: var(--muted);
	}
	.nav-item.active svg {
		color: var(--text);
	}
	.nav-item.logout {
		color: var(--danger);
	}
	.nav-item.logout svg {
		color: var(--danger);
	}
	.side-bottom {
		margin-top: auto;
		display: flex;
		flex-direction: column;
		gap: 0.15rem;
		border-top: 1px solid var(--border);
		padding-top: 0.5rem;
	}
	.profile {
		display: flex;
		align-items: center;
		gap: 0.65rem;
		padding: 0.55rem 0.7rem;
		border-radius: 10px;
		color: var(--text);
		min-width: 0;
	}
	.profile:hover {
		background: var(--sidebar-hover);
		text-decoration: none;
	}
	.avatar {
		display: inline-flex;
		align-items: center;
		justify-content: center;
		width: 2rem;
		height: 2rem;
		border-radius: 999px;
		background: #7a8a7d;
		color: #fff;
		font-weight: 700;
		font-size: 0.9rem;
		flex-shrink: 0;
	}
	.profile-text {
		display: flex;
		flex-direction: column;
		gap: 0.15rem;
		min-width: 0;
		align-items: flex-start;
	}
	.profile-email {
		font-size: 0.9rem;
		font-weight: 600;
		white-space: nowrap;
		overflow: hidden;
		text-overflow: ellipsis;
		max-width: 100%;
	}

	/* Rail 48px saat collapse manual. */
	.admin-shell.collapsed .admin-sidebar {
		width: 48px;
		padding: 0.75rem 0.25rem;
		align-items: center;
	}
	.admin-shell.collapsed .brand-text,
	.admin-shell.collapsed .admin-badge,
	.admin-shell.collapsed .nav-label,
	.admin-shell.collapsed .profile-text,
	.admin-shell.collapsed .side-collapse {
		display: none;
	}
	.admin-shell.collapsed .brand {
		justify-content: center;
	}
	.admin-shell.collapsed .nav-item {
		justify-content: center;
		padding: 0.55rem 0;
	}
	.admin-shell.collapsed .profile {
		justify-content: center;
		padding: 0.55rem 0;
	}
	.admin-shell.collapsed .side-top {
		justify-content: center;
	}

	.admin-main {
		flex: 1;
		min-width: 0;
		display: flex;
		flex-direction: column;
	}
	.admin-topbar {
		display: flex;
		align-items: center;
		gap: 0.5rem;
		padding: 0.6rem 1rem;
		position: sticky;
		top: 0;
		z-index: 20;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border-bottom: 1px solid var(--glass-border);
	}
	.topbar-title {
		font-weight: 600;
		font-size: 0.95rem;
		color: var(--muted);
	}
	.topbar-spacer {
		flex: 1;
	}
	.admin-content {
		flex: 1;
		width: 100%;
		max-width: 1024px;
		margin: 0 auto;
		padding: 1.5rem 1.25rem 3rem;
		min-width: 0;
	}
	.drawer-backdrop {
		display: none;
	}

	@media (max-width: 767px) {
		.admin-sidebar {
			position: fixed;
			left: 0;
			top: 0;
			bottom: 0;
			z-index: 40;
			transform: translateX(-100%);
			transition: transform 0.2s ease;
			box-shadow: var(--shadow-lg);
		}
		.admin-sidebar.open {
			transform: translateX(0);
		}
		.admin-shell.collapsed .admin-sidebar {
			width: 260px;
			padding: 0.75rem;
			align-items: stretch;
		}
		.admin-shell.collapsed .brand-text,
		.admin-shell.collapsed .admin-badge,
		.admin-shell.collapsed .nav-label,
		.admin-shell.collapsed .profile-text {
			display: revert;
		}
		.admin-shell.collapsed .side-collapse {
			display: inline-flex;
		}
		.admin-shell.collapsed .nav-item,
		.admin-shell.collapsed .profile {
			justify-content: flex-start;
			padding: 0.55rem 0.7rem;
		}
		.admin-shell.collapsed .side-top {
			justify-content: space-between;
		}
		.drawer-backdrop {
			display: block;
			position: fixed;
			inset: 0;
			z-index: 30;
			background: rgba(0, 0, 0, 0.5);
		}
		.admin-content {
			padding: 1rem 0.75rem 2.5rem;
		}
	}

	/* Fallback kaca: browser tanpa backdrop-filter — sidebar/topbar solid. */
	@supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
		.admin-sidebar {
			background: var(--sidebar-bg);
			border-right-color: var(--border);
		}
		.admin-topbar {
			background: var(--bg);
			border-bottom-color: var(--border);
		}
	}
</style>
