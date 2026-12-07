<script lang="ts">
	import '../app.css';
	import { page } from '$app/stores';
	import { goto } from '$app/navigation';
	import type { Snippet } from 'svelte';
	import { authUser, logout } from '$lib/api';

	let { children }: { children: Snippet } = $props();

	async function handleLogout() {
		await logout();
		goto('/');
	}
</script>

<header class="topbar">
	<a class="logo" href="/">Ai<span>Senpai</span></a>
	<nav>
		<a href="/chat" class:active={$page.url.pathname.startsWith('/chat')}>Chat</a>
		<a href="/premium" class:active={$page.url.pathname === '/premium'}>Premium</a>
		{#if $authUser}
			<a href="/pengaturan" class:active={$page.url.pathname === '/pengaturan'}>Pengaturan</a>
			<span class="badge {$authUser.role}">{$authUser.role}</span>
			<button class="btn btn-ghost btn-sm" onclick={handleLogout}>Keluar</button>
		{:else}
			<a href="/masuk" class="btn btn-sm">Masuk</a>
		{/if}
	</nav>
</header>

<main>
	{@render children()}
</main>
