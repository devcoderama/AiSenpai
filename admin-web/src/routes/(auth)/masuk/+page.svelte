<script lang="ts">
	import { goto } from '$app/navigation';
	import {
		API_BASE,
		apiPublic,
		clearSession,
		fetchMyUsage,
		getSession,
		saveSession,
		HttpError
	} from '$lib/api';
	import { onMount } from 'svelte';

	let email = $state('');
	let code = $state('');
	let step = $state<'email' | 'otp'>('email');
	let loading = $state(false);
	let error = $state('');
	let info = $state('');

	onMount(() => {
		if (getSession()) goto('/');
	});

	async function kirimOtp() {
		error = '';
		info = '';
		if (!email.includes('@')) {
			error = 'Masukkan email yang valid.';
			return;
		}
		loading = true;
		try {
			await apiPublic<{ message: string }>('/api/auth/email/start', { email });
			step = 'otp';
			info = 'Kode OTP 6 digit dikirim ke email. Berlaku 10 menit.';
		} catch (e) {
			error = e instanceof HttpError ? e.message : 'Gagal mengirim OTP.';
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
				error = `Akun ${res.user.email} role-nya "${usage.role}", bukan admin. Dashboard ini hanya untuk admin.`;
				return;
			}
			goto('/');
		} catch (e) {
			error =
				e instanceof HttpError
					? e.message
					: 'Login gagal. Periksa kode OTP lalu coba lagi.';
		} finally {
			loading = false;
		}
	}
</script>

<div class="container" style="max-width: 440px;">
	<h1>Admin AiSenpai</h1>
	<p class="muted">Masuk dengan email + kode OTP. Hanya akun role admin yang bisa membuka dashboard ini.</p>

	{#if error}
		<div class="error">{error}</div>
	{/if}
	{#if info}
		<div class="success">{info}</div>
	{/if}

	{#if step === 'email'}
		<div class="card">
			<label for="email">Email</label>
			<input
				id="email"
				type="email"
				placeholder="admin@contoh.id"
				bind:value={email}
				autocomplete="email"
				onkeydown={(e) => e.key === 'Enter' && kirimOtp()}
			/>
			<div class="actions" style="margin-top: 1rem;">
				<button class="primary" disabled={loading} onclick={kirimOtp}>
					{loading ? 'Mengirim…' : 'Kirim kode OTP'}
				</button>
			</div>
		</div>
	{:else}
		<div class="card">
			<p>Kode dikirim ke <strong>{email}</strong></p>
			<label for="code">Kode OTP (6 digit)</label>
			<input
				id="code"
				type="text"
				inputmode="numeric"
				maxlength="6"
				placeholder="123456"
				bind:value={code}
				onkeydown={(e) => e.key === 'Enter' && masuk()}
			/>
			<div class="actions" style="margin-top: 1rem;">
				<button class="primary" disabled={loading || code.length !== 6} onclick={masuk}>
					{loading ? 'Memeriksa…' : 'Masuk'}
				</button>
				<button
					disabled={loading}
					onclick={() => {
						step = 'email';
						code = '';
						error = '';
					}}>Ganti email</button
				>
			</div>
		</div>
	{/if}

	<div class="card">
		<h2>Login Google / GitHub</h2>
		<p class="muted">
			Login OAuth dialihkan ke web client (chat.app-premium.my.id) — token
			dikirim ke sana, bukan ke dashboard ini. Untuk dashboard admin,
			gunakan email + OTP di atas.
		</p>
		<div class="actions">
			<a class="btn" href="{API_BASE}/api/auth/google">Google</a>
			<a class="btn" href="{API_BASE}/api/auth/github">GitHub</a>
		</div>
	</div>
</div>
