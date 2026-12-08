<script lang="ts">
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import { fetchMe, migrateGuest } from '$lib/api';
	import { dict } from '$lib/i18n';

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
		// Cookie auth: backend menyetel cookie HttpOnly lalu redirect
		// ke sini TANPA token di fragment. Verifikasi sesi lewat
		// GET /api/auth/me (sekalian mengisi info user untuk UI).
		// Bila me gagal (401) -> sesi tidak terbentuk, tampilkan error.
		try {
			await fetchMe();
		} catch {
			error = $dict.callback.tokenMissing;
			status = '';
			return;
		}
		status = $dict.callback.migrating;
		await migrateGuest();
		goto('/chat');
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
