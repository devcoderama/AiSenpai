<script lang="ts">
	// Callback OAuth dashboard admin (Opsi B): token kembali ke origin ini
	// dari backend ({ADMIN_BASE_URL}/auth/callback#access_token=...).
	// Pola sama seperti callback web client: baca fragment -> simpan sesi
	// -> verifikasi role admin ke server -> masuk dashboard.
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import {
		clearSession,
		fetchMyUsage,
		saveTokensFromFragment,
		HttpError
	} from '$lib/api';
	import { dict, t } from '$lib/i18n';

	let status = $state('');
	let error = $state('');

	onMount(async () => {
		status = $dict.callback.processing;
		const url = new URL(window.location.href);
		const oauth = url.searchParams.get('oauth');
		if (oauth === 'akun_diblokir') {
			goto('/masuk?oauth=akun_diblokir');
			return;
		}
		if (oauth === 'ditolak') {
			goto('/masuk?oauth=ditolak');
			return;
		}
		// Token dikirim backend di FRAGMENT (#access_token=...&refresh_token=...)
		// — bukan query — supaya tidak masuk log server.
		const saved = saveTokensFromFragment(window.location.hash);
		if (!saved) {
			error = $dict.callback.tokenMissing;
			status = '';
			return;
		}
		// Bersihkan fragment dari address bar (token jangan tertinggal di URL).
		history.replaceState(null, '', '/auth/callback');
		status = $dict.callback.checking;
		try {
			// Role efektif dicek ke server (bukan dari klaim token saja).
			const usage = await fetchMyUsage();
			if (usage.role !== 'admin') {
				clearSession();
				error = $dict.login.notAdmin(saved.email, usage.role);
				status = '';
				return;
			}
		} catch (e) {
			clearSession();
			error = e instanceof HttpError ? e.message : $dict.callback.tokenMissing;
			status = '';
			return;
		}
		goto('/');
	});
</script>

<svelte:head>
	<title>{$dict.callback.title}</title>
</svelte:head>

<div class="container narrow">
	{#if error}
		<p class="error">{error}</p>
		<a class="btn" href="/masuk">{$dict.callback.backToLogin}</a>
	{:else}
		<p>{status}</p>
		<p class="muted small">{$dict.callback.wait}</p>
	{/if}
</div>

<style>
	.narrow {
		max-width: 480px;
		text-align: center;
		padding-top: 4rem;
	}
</style>
