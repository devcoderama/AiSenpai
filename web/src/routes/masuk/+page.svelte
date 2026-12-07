<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/stores';
	import { ApiError, emailFinish, emailStart, migrateGuest, oauthStartUrl } from '$lib/api';

	let email = $state('');
	let code = $state('');
	let step: 'email' | 'otp' = $state('email');
	let loading = $state(false);
	let error = $state('');
	let info = $state('');
	let migrated = $state(0);

	// Pesan dari callback OAuth (mis. akun diblokir / ditolak).
	const oauthError = $page.url.searchParams.get('oauth');
	if (oauthError === 'akun_diblokir') {
		error = 'Akun ini diblokir. Hubungi admin bila kamu merasa ini keliru.';
	} else if (oauthError === 'ditolak') {
		error = 'Login dibatalkan di provider. Coba lagi atau pakai email.';
	}

	async function startOtp() {
		if (!email.includes('@')) {
			error = 'Masukkan alamat email yang valid.';
			return;
		}
		loading = true;
		error = '';
		try {
			const res = await emailStart(email.trim());
			info = res.message || 'Kode OTP dikirim ke email kamu (cek inbox/spam).';
			step = 'otp';
		} catch (e) {
			error = e instanceof ApiError ? e.message : 'Gagal mengirim kode. Coba lagi.';
		} finally {
			loading = false;
		}
	}

	async function finishOtp() {
		if (code.trim().length !== 6) {
			error = 'Kode OTP 6 digit.';
			return;
		}
		loading = true;
		error = '';
		try {
			await emailFinish(email.trim(), code.trim());
			migrated = await migrateGuest();
			goto('/chat');
		} catch (e) {
			error = e instanceof ApiError ? e.message : 'Kode salah atau kedaluwarsa. Coba lagi.';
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

<svelte:head>
	<title>Masuk — AiSenpai</title>
</svelte:head>

<div class="container narrow">
	<h1>Masuk ke AiSenpai</h1>
	<p class="muted">Tanpa password. Pilih salah satu cara di bawah.</p>

	{#if error}
		<p class="error">{error}</p>
	{/if}
	{#if info}
		<p class="success">{info}</p>
	{/if}

	<div class="oauth">
		<button class="btn btn-ghost oauth-btn" onclick={() => oauth('google')}>
			<span class="g">G</span> Lanjut dengan Google
		</button>
		<button class="btn btn-ghost oauth-btn" onclick={() => oauth('github')}>
			<span class="g">GH</span> Lanjut dengan GitHub
		</button>
	</div>

	<div class="divider"><span>atau email + kode OTP</span></div>

	{#if step === 'email'}
		<div class="field">
			<label for="email">Email</label>
			<input
				id="email"
				type="email"
				placeholder="kamu@contoh.id"
				bind:value={email}
				autocomplete="email"
				onkeydown={(e) => e.key === 'Enter' && startOtp()}
			/>
		</div>
		<button class="btn" onclick={startOtp} disabled={loading}>
			{loading ? 'Mengirim…' : 'Kirim kode OTP'}
		</button>
	{:else}
		<div class="field">
			<label for="code">Kode OTP (6 digit, dikirim ke {email})</label>
			<input
				id="code"
				type="text"
				inputmode="numeric"
				maxlength="6"
				placeholder="123456"
				bind:value={code}
				onkeydown={(e) => e.key === 'Enter' && finishOtp()}
			/>
		</div>
		<button class="btn" onclick={finishOtp} disabled={loading}>
			{loading ? 'Memeriksa…' : 'Masuk'}
		</button>
		<button
			class="btn btn-ghost"
			onclick={() => {
				step = 'email';
				code = '';
				error = '';
			}}>Ganti email</button
		>
		<p class="small muted">Kode berlaku 10 menit, max 5 percobaan.</p>
	{/if}

	{#if migrated > 0}
		<p class="success">{migrated} chat tamu dipindahkan ke akun kamu.</p>
	{/if}

	<p class="small muted">
		Belum punya akun? Tidak perlu daftar terpisah — login pertama dengan email/Google/GitHub
		langsung membuat akun Free.
	</p>
	<p><a href="/chat">← Lanjut sebagai tamu dulu</a></p>
</div>

<style>
	.narrow {
		max-width: 480px;
	}
	.oauth {
		display: flex;
		flex-direction: column;
		gap: 0.75rem;
		margin: 1.5rem 0;
	}
	.oauth-btn {
		width: 100%;
		justify-content: flex-start;
		padding: 0.8rem 1rem;
	}
	.oauth-btn .g {
		font-weight: 800;
		background: var(--bg);
		border: 1px solid var(--border);
		border-radius: 6px;
		padding: 0.1rem 0.45rem;
	}
	.divider {
		display: flex;
		align-items: center;
		gap: 0.75rem;
		color: var(--muted);
		font-size: 0.85rem;
		margin: 1.5rem 0;
	}
	.divider::before,
	.divider::after {
		content: '';
		flex: 1;
		height: 1px;
		background: var(--border);
	}
</style>
