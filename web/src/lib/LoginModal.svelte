<script lang="ts">
	// Modal login ala ChatGPT: overlay gelap + kartu tengah.
	// Flow SAMA seperti halaman /masuk lama (Google/GitHub/email-OTP,
	// token dari fragment, migrate-guest) — hanya tampilannya berubah.
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import { fade, scale } from 'svelte/transition';
	import { ApiError, emailFinish, emailStart, migrateGuest, oauthStartUrl } from '$lib/api';
	import GoogleLogo from '$lib/GoogleLogo.svelte';
	import Icon from '$lib/Icon.svelte';
	import { dict, t } from '$lib/i18n';
	import { closeLoginModal, loginError, loginModalOpen } from '$lib/ui';

	let email = $state('');
	// Transisi hormati prefers-reduced-motion (durasi 0 bila aktif).
	const reduceMotion =
		typeof window !== 'undefined' &&
		window.matchMedia('(prefers-reduced-motion: reduce)').matches;
	const anim = (ms: number) => (reduceMotion ? 0 : ms);
	let code = $state('');
	let step: 'email' | 'otp' = $state('email');
	let loading = $state(false);
	let error = $state('');
	let info = $state('');
	let emailInput: HTMLInputElement | undefined = $state();
	let codeInput: HTMLInputElement | undefined = $state();

	// Error OAuth (dari store) ditampilkan di modal.
	$effect(() => {
		if ($loginError) error = $loginError;
	});

	$effect(() => {
		if ($loginModalOpen) {
			step = 'email';
			code = '';
			error = $loginError;
			info = '';
			setTimeout(() => emailInput?.focus(), 50);
		}
	});

	function close() {
		closeLoginModal();
		// Bila modal dibuka lewat route /masuk, tutup = kembali ke beranda.
		if (typeof window !== 'undefined' && window.location.pathname === '/masuk') goto('/');
	}

	function onKeydown(e: KeyboardEvent) {
		if (e.key === 'Escape') close();
	}

	onMount(() => {
		window.addEventListener('keydown', onKeydown);
		return () => window.removeEventListener('keydown', onKeydown);
	});

	async function startOtp() {
		if (!email.includes('@')) {
			error = t().login.invalidEmail;
			return;
		}
		loading = true;
		error = '';
		try {
			const res = await emailStart(email.trim());
			info = res.message || t().login.otpSent;
			step = 'otp';
			setTimeout(() => codeInput?.focus(), 50);
		} catch (e) {
			error = e instanceof ApiError ? e.message : t().login.sendFailed;
		} finally {
			loading = false;
		}
	}

	async function finishOtp() {
		if (code.trim().length !== 6) {
			error = t().login.otpLength;
			return;
		}
		loading = true;
		error = '';
		try {
			await emailFinish(email.trim(), code.trim());
			await migrateGuest();
			closeLoginModal();
			goto('/chat');
		} catch (e) {
			error = e instanceof ApiError ? e.message : t().login.wrongCode;
		} finally {
			loading = false;
		}
	}

	function oauth(provider: 'google' | 'github') {
		// Navigasi penuh ke backend — backend redirect ke provider,
		// lalu kembali ke /auth/callback dengan token di fragment.
		window.location.href = oauthStartUrl(provider);
	}
</script>

{#if $loginModalOpen}
	<div
		class="overlay"
		transition:fade={{ duration: anim(150) }}
		role="dialog"
		aria-modal="true"
		aria-label={$dict.login.welcome}
		onclick={(e) => {
			if (e.target === e.currentTarget) close();
		}}
		onkeydown={(e) => {
			if (e.key === 'Escape') close();
		}}
		tabindex="-1"
	>
		<div class="modal" transition:scale={{ duration: anim(180), start: 0.96 }}>
			<button class="icon-btn close-btn" onclick={close} aria-label={$dict.common.close}>
				<Icon name="xmark" />
			</button>

			<h2>{$dict.login.welcome}</h2>
			<p class="muted sub">{$dict.login.subtitle}</p>

			{#if error}
				<p class="error">{error}</p>
			{/if}
			{#if info}
				<p class="success">{info}</p>
			{/if}

			<div class="oauth">
				<button class="oauth-btn" onclick={() => oauth('google')}>
					<GoogleLogo />
					{$dict.login.google}
				</button>
				<button class="oauth-btn" onclick={() => oauth('github')}>
					<Icon name="github" size="1.15rem" />
					{$dict.login.github}
				</button>
			</div>

			<div class="divider"><span>{$dict.login.orEmail}</span></div>

			{#if step === 'email'}
				<div class="field">
					<label for="login-email">{$dict.login.emailLabel}</label>
					<input
						id="login-email"
						bind:this={emailInput}
						type="email"
						placeholder={$dict.login.emailPlaceholder}
						bind:value={email}
						autocomplete="email"
						onkeydown={(e) => e.key === 'Enter' && startOtp()}
					/>
				</div>
				<button class="btn btn-block" onclick={startOtp} disabled={loading}>
					{loading ? $dict.login.sending : $dict.login.sendOtp}
				</button>
			{:else}
				<div class="field">
					<label for="login-code">{$dict.login.otpLabel.replace('{email}', email)}</label>
					<input
						id="login-code"
						bind:this={codeInput}
						type="text"
						inputmode="numeric"
						maxlength="6"
						placeholder={$dict.login.otpPlaceholder}
						bind:value={code}
						onkeydown={(e) => e.key === 'Enter' && finishOtp()}
					/>
				</div>
				<button class="btn btn-block" onclick={finishOtp} disabled={loading}>
					{loading ? $dict.login.verifying : $dict.login.verify}
				</button>
				<button
					class="link-btn"
					onclick={() => {
						step = 'email';
						code = '';
						error = '';
					}}>{$dict.login.changeEmail}</button
				>
				<p class="small muted">{$dict.login.otpNote}</p>
			{/if}

			<p class="small center signup">
				<button
					class="link-btn"
					onclick={() => {
						step = 'email';
						emailInput?.focus();
					}}>{$dict.login.noAccount}</button
				>
			</p>

			<p class="small muted center agree">
				{$dict.login.agree}
				<a href="/ketentuan">{$dict.login.terms}</a> ·
				<a href="/privasi">{$dict.login.privacy}</a>
			</p>
		</div>
	</div>
{/if}

<style>
	.overlay {
		position: fixed;
		inset: 0;
		z-index: 100;
		background: rgba(0, 0, 0, 0.5);
		/* Kaca: halaman di belakang modal ikut ter-blur halus. */
		-webkit-backdrop-filter: blur(8px) saturate(1.2);
		backdrop-filter: blur(8px) saturate(1.2);
		display: flex;
		align-items: center;
		justify-content: center;
		padding: 1rem;
	}
	.modal {
		position: relative;
		width: 100%;
		max-width: 440px;
		max-height: calc(100dvh - 2rem);
		overflow-y: auto;
		background: var(--glass-bg-strong);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		color: var(--text);
		border: 1px solid var(--glass-border);
		border-radius: 16px;
		box-shadow: var(--glass-shadow);
		padding: 2rem 1.75rem 1.5rem;
	}
	.close-btn {
		position: absolute;
		top: 0.75rem;
		right: 0.75rem;
	}
	.modal h2 {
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
		border: 1px solid var(--glass-border);
		border-radius: 999px;
		background: var(--glass-bg);
		-webkit-backdrop-filter: var(--glass-blur);
		backdrop-filter: var(--glass-blur);
		font-weight: 500;
	}
	.oauth-btn:hover {
		background: var(--sidebar-hover);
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
	}
	.link-btn:hover {
		text-decoration: underline;
	}
	.center {
		text-align: center;
	}
	.signup {
		margin: 1.25rem 0 0.5rem;
	}
	.agree {
		margin: 0.5rem 0 0;
		line-height: 1.5;
	}
</style>
