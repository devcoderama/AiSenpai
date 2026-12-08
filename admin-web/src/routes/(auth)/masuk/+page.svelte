<script lang="ts">
	// Login admin ala modal ChatGPT: kartu 440px di tengah, tombol
	// Google/GitHub, divider "ATAU", email + OTP, tombol hitam "Lanjutkan".
	// ALUR AUTH TETAP SAMA PERSIS seperti sebelumnya.
	import { goto } from '$app/navigation';
	import { page } from '$app/stores';
	import {
		API_BASE,
		apiPublic,
		clearSession,
		fetchMyUsage,
		getSession,
		saveSession,
		HttpError
	} from '$lib/api';
	import GoogleLogo from '$lib/GoogleLogo.svelte';
	import Icon from '$lib/Icon.svelte';
	import { dict, t } from '$lib/i18n';
	import { onMount } from 'svelte';

	let email = $state('');
	let code = $state('');
	let step = $state<'email' | 'otp'>('email');
	let loading = $state(false);
	let error = $state('');
	let info = $state('');

	onMount(() => {
		if (getSession()) goto('/');
		// Error OAuth dari callback (?oauth=ditolak / akun_diblokir).
		const oauth = $page.url.searchParams.get('oauth');
		if (oauth === 'akun_diblokir') error = t().login.oauthBlocked;
		else if (oauth === 'ditolak') error = t().login.oauthDenied;
	});

	async function kirimOtp() {
		error = '';
		info = '';
		if (!email.includes('@')) {
			error = t().login.invalidEmail;
			return;
		}
		loading = true;
		try {
			await apiPublic<{ message: string }>('/api/auth/email/start', { email });
			step = 'otp';
			info = t().login.otpSent;
		} catch (e) {
			error = e instanceof HttpError ? e.message : t().login.sendFailed;
		} finally {
			loading = false;
		}
	}

	async function masuk() {
		error = '';
		loading = true;
		try {
			const res = await apiPublic<{
				access_token: string;
				refresh_token: string;
				user: { id: string; email: string; role: string };
			}>('/api/auth/email/finish', { email, code });
			saveSession({
				accessToken: res.access_token,
				refreshToken: res.refresh_token,
				email: res.user.email,
				role: res.user.role
			});
			// Periksa role dari server (bukan dari klaim token lama).
			const usage = await fetchMyUsage();
			if (usage.role !== 'admin') {
				clearSession();
				error = t().login.notAdmin(res.user.email, usage.role);
				return;
			}
			goto('/');
		} catch (e) {
			error =
				e instanceof HttpError ? e.message : t().login.loginFailed;
		} finally {
			loading = false;
		}
	}
</script>

<svelte:head>
	<title>{$dict.login.title}</title>
</svelte:head>

<div class="login-page">
	<div class="login-card">
		<h2>{$dict.login.welcome}</h2>
		<p class="muted sub">{$dict.login.subtitle}</p>

		{#if error}
			<p class="error">{error}</p>
		{/if}
		{#if info}
			<p class="success">{info}</p>
		{/if}

		<div class="oauth">
			<a class="oauth-btn" href="{API_BASE}/api/auth/google?target=admin">
				<GoogleLogo />
				{$dict.login.google}
			</a>
			<a class="oauth-btn" href="{API_BASE}/api/auth/github?target=admin">
				<Icon name="github" size="1.15rem" />
				{$dict.login.github}
			</a>
		</div>

		<div class="divider"><span>{$dict.login.orEmail}</span></div>

		{#if step === 'email'}
			<div class="field">
				<label for="email">{$dict.login.emailLabel}</label>
				<input
					id="email"
					type="email"
					placeholder={$dict.login.emailPlaceholder}
					bind:value={email}
					autocomplete="email"
					onkeydown={(e) => e.key === 'Enter' && kirimOtp()}
				/>
			</div>
			<button class="btn btn-block" disabled={loading} onclick={kirimOtp}>
				{loading ? $dict.login.sending : $dict.login.sendOtp}
			</button>
		{:else}
			<div class="field">
				<label for="code">{$dict.login.otpLabel}</label>
				<input
					id="code"
					type="text"
					inputmode="numeric"
					maxlength="6"
					placeholder={$dict.login.otpPlaceholder}
					bind:value={code}
					onkeydown={(e) => e.key === 'Enter' && masuk()}
				/>
			</div>
			<button class="btn btn-block" disabled={loading || code.length !== 6} onclick={masuk}>
				{loading ? $dict.login.verifying : $dict.login.verify}
			</button>
			<button
				class="link-btn"
				disabled={loading}
				onclick={() => {
					step = 'email';
					code = '';
					error = '';
				}}>{$dict.login.changeEmail}</button
			>
		{/if}

		<p class="small muted center oauth-note">{$dict.login.oauthNote}</p>
	</div>
</div>

<style>
	.login-page {
		min-height: 100dvh;
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 1rem;
	}
	.login-card {
		width: 100%;
		max-width: 440px;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		border: 1px solid var(--glass-border);
		border-radius: 16px;
		box-shadow: var(--glass-shadow), var(--shadow-lg);
		padding: 2rem 1.75rem 1.5rem;
	}
	.login-card h2 {
		margin: 0 0 0.35rem;
		font-size: 1.5rem;
		font-weight: 700;
		text-align: center;
	}
	.sub {
		text-align: center;
		margin: 0 0 1.5rem;
	}
	.oauth {
		display: flex;
		flex-direction: column;
		gap: 0.75rem;
	}
	.oauth-btn {
		display: flex;
		align-items: center;
		justify-content: center;
		gap: 0.6rem;
		width: 100%;
		padding: 0.7rem 1rem;
		border: 1px solid var(--glass-border-dark);
		border-radius: 999px;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur-sm);
		backdrop-filter: var(--glass-blur-sm);
		font-weight: 500;
		color: var(--text);
	}
	.oauth-btn:hover {
		background: var(--sidebar-hover);
		text-decoration: none;
	}
	.divider {
		display: flex;
		align-items: center;
		gap: 0.75rem;
		color: var(--muted);
		font-size: 0.85rem;
		margin: 1.25rem 0;
	}
	.divider::before,
	.divider::after {
		content: '';
		flex: 1;
		height: 1px;
		background: var(--border);
	}
	.btn-block {
		width: 100%;
	}
	.link-btn {
		color: var(--link);
		font-size: 0.9rem;
		padding: 0;
		background: transparent;
		border: none;
		display: block;
		margin: 0.75rem auto 0;
	}
	.link-btn:hover {
		text-decoration: underline;
		background: transparent;
	}
	.center {
		text-align: center;
	}
	.oauth-note {
		margin: 1.25rem 0 0;
		line-height: 1.5;
	}

	@supports not ((backdrop-filter: blur(1px)) or (-webkit-backdrop-filter: blur(1px))) {
		.login-card,
		.oauth-btn {
			background: var(--surface);
			border-color: var(--border);
		}
	}
</style>
