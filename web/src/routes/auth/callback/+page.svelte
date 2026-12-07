<script lang="ts">
	import { goto } from '$app/navigation';
	import { onMount } from 'svelte';
	import { migrateGuest, saveTokensFromFragment } from '$lib/api';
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
		// Token dikirim backend di FRAGMENT (#access_token=...&refresh_token=...)
		// — bukan query — supaya tidak masuk log server.
		if (!saveTokensFromFragment(window.location.hash)) {
			error = $dict.callback.tokenMissing;
			status = '';
			return;
		}
		// Bersihkan fragment dari address bar (token jangan tertinggal di URL).
		history.replaceState(null, '', '/auth/callback');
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
