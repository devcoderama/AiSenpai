<script lang="ts">
	// Shell minimal ala ChatGPT: tiap halaman membawa chrome-nya sendiri
	// (ChatRoom punya sidebar+topbar, halaman lain punya layout sendiri).
	// Layout hanya: impor CSS, inisialisasi tema + bahasa, dan modal login global.
	import '../app.css';
	import type { Snippet } from 'svelte';
	import '$lib/i18n';
	import LoginModal from '$lib/LoginModal.svelte';
	import '$lib/theme';
	import '$lib/appearance';

	let { children }: { children: Snippet } = $props();
</script>

<LoginModal />

<main>
	{@render children()}
</main>

<style>
	main {
		min-height: 100dvh;
	}
</style>
