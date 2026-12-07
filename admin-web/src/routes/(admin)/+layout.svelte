<script lang="ts">
	import { goto } from '$app/navigation';
	import { page } from '$app/stores';
	import { clearSession, fetchMyUsage, getSession, HttpError } from '$lib/api';
	import { onMount } from 'svelte';

	let { children } = $props();

	// status: 'cek' | 'ok' | 'bukan-admin' | 'belum-login'
	let status = $state<'cek' | 'ok' | 'bukan-admin' | 'belum-login'>('cek');
	let myEmail = $state('');
	let myRole = $state('');

	onMount(async () => {
		const session = getSession();
		if (!session) {
			status = 'belum-login';
			goto('/masuk');
			return;
		}
		try {
			const usage = await fetchMyUsage();
			myEmail = session.email;
			myRole = usage.role;
			if (usage.role !== 'admin') {
				status = 'bukan-admin';
				return;
			}
			status = 'ok';
		} catch (e) {
			if (e instanceof HttpError && e.status === 401) {
				status = 'belum-login';
				goto('/masuk');
			} else {
				status = 'bukan-admin';
			}
		}
	});

	function keluar() {
		clearSession();
		goto('/masuk');
	}

	function aktif(path: string): boolean {
		return $page.url.pathname === path;
	}
</script>

{#if status === 'cek'}
	<div class="container"><p class="muted">Memeriksa sesi…</p></div>
{:else if status === 'bukan-admin'}
	<div class="container">
		<div class="error">
			Akun {myEmail || 'ini'} role-nya "{myRole || 'bukan admin'}", bukan admin. Dashboard ini
			hanya untuk admin — data tidak ditampilkan.
		</div>
		<div class="actions">
			<button onclick={keluar}>Keluar &amp; ganti akun</button>
		</div>
	</div>
{:else if status === 'ok'}
	<nav class="topnav">
		<span class="brand">AiSenpai Admin</span>
		<a href="/" class:active={aktif('/')}>Ringkasan</a>
		<a href="/pengguna" class:active={$page.url.pathname.startsWith('/pengguna')}>Pengguna</a>
		<a href="/pembayaran" class:active={$page.url.pathname.startsWith('/pembayaran')}
			>Pembayaran</a
		>
		<a href="/audit" class:active={$page.url.pathname.startsWith('/audit')}>Audit Log</a>
		<a href="/cookie" class:active={$page.url.pathname.startsWith('/cookie')}
			>Cookie Upstream</a
		>
		<span class="spacer"></span>
		<span class="muted" style="align-self: center;">{myEmail}</span>
		<a href="/masuk" onclick={(e) => { e.preventDefault(); keluar(); }}>Keluar</a>
	</nav>
	<div class="container">
		{@render children()}
	</div>
{/if}
