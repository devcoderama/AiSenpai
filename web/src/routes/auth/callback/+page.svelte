<script lang="ts">
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import { migrateGuest, saveTokensFromFragment } from '$lib/api';

	let status = $state('Memproses login…');
	let error = $state('');

	onMount(async () => {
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
		if (!saveTokensFromFragment(window.location.hash)) {
			error = 'Token tidak ditemukan di URL callback. Coba login lagi.';
			status = '';
			return;
		}
		// Bersihkan fragment dari address bar (token jangan tertinggal di URL).
		history.replaceState(null, '', '/auth/callback');
		status = 'Memindahkan chat tamu (bila ada)…';
		await migrateGuest();
		goto('/chat');
	});
</script>

<svelte:head>
	<title>Memproses login — AiSenpai</title>
</svelte:head>

<div class="container narrow">
	{#if error}
		<p class="error">{error}</p>
		<a class="btn" href="/masuk">Kembali ke halaman masuk</a>
	{:else}
		<p>{status}</p>
		<p class="muted small">Mohon tunggu sebentar…</p>
	{/if}
</div>

<style>
	.narrow {
		max-width: 480px;
		text-align: center;
		padding-top: 4rem;
	}
</style>
