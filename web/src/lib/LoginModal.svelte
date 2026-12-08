<script lang="ts">
	// Modal login ala ChatGPT: overlay gelap + kartu tengah.
	// Flow SAMA seperti halaman /masuk lama (Google/GitHub/email-OTP,
	// token dari fragment, migrate-guest) — hanya tampilannya berubah.
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import { ApiError, emailFinish, emailStart, migrateGuest, oauthStartUrl } from '$lib/api';
	import { dict, t } from '$lib/i18n';
	import { closeLoginModal, loginError, loginModalOpen } from '$lib/ui';

	let email = $state('');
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
		<div class="modal">
			<button class="icon-btn close-btn" onclick={close} aria-label={$dict.common.close}>
				<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round"><path d="M18 6 6 18M6 6l12 12" /></svg>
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
					<svg viewBox="0 0 24 24" class="brand-icon" aria-hidden="true">
						<path fill="#4285F4" d="M23.49 12.27c0-.79-.07-1.54-.19-2.27H12v4.51h6.47a5.53 5.53 0 0 1-2.4 3.58v3h3.86c2.26-2.09 3.56-5.17 3.56-8.82z" />
						<path fill="#34A853" d="M12 24c3.24 0 5.95-1.08 7.93-2.91l-3.86-3c-1.08.72-2.45 1.16-4.07 1.16-3.13 0-5.78-2.11-6.73-4.96H1.29v3.09C3.26 21.3 7.31 24 12 24z" />
						<path fill="#FBBC05" d="M5.27 14.29A7.2 7.2 0 0 1 4.89 12c0-.8.14-1.57.38-2.29V6.62H1.29a12 12 0 0 0 0 10.76l3.98-3.09z" />
						<path fill="#EA4335" d="M12 4.75c1.77 0 3.35.61 4.6 1.8l3.42-3.42C17.95 1.19 15.24 0 12 0 7.31 0 3.26 2.7 1.29 6.62l3.98 3.09C6.22 6.86 8.87 4.75 12 4.75z" />
					</svg>
					{$dict.login.google}
				</button>
				<button class="oauth-btn" onclick={() => oauth('github')}>
					<svg viewBox="0 0 24 24" class="brand-icon" fill="currentColor" aria-hidden="true">
						<path d="M12 .297c-6.63 0-12 5.373-12 12 0 5.303 3.438 9.8 8.205 11.385.6.113.82-.258.82-.577 0-.285-.01-1.04-.015-2.04-3.338.724-4.042-1.61-4.042-1.61C4.422 18.07 3.633 17.7 3.633 17.7c-1.087-.744.084-.729.084-.729 1.205.084 1.838 1.236 1.838 1.236 1.07 1.835 2.809 1.305 3.495.998.108-.776.417-1.305.76-1.605-2.665-.3-5.466-1.332-5.466-5.93 0-1.31.465-2.38 1.235-3.22-.135-.303-.54-1.523.105-3.176 0 0 1.005-.322 3.3 1.23.96-.267 1.98-.399 3-.405 1.02.006 2.04.138 3 .405 2.28-1.552 3.285-1.23 3.285-1.23.645 1.653.24 2.873.12 3.176.765.84 1.23 1.91 1.23 3.22 0 4.61-2.805 5.625-5.475 5.92.42.36.81 1.096.81 2.22 0 1.606-.015 2.896-.015 3.286 0 .315.21.69.825.57C20.565 22.092 24 17.592 24 12.297c0-6.627-5.373-12-12-12" />
					</svg>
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
	.brand-icon {
		width: 1.15rem;
		height: 1.15rem;
		flex-shrink: 0;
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
