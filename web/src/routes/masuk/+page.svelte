<script lang="ts">
	// Route /masuk: membuka modal login di atas tampilan chat (seperti ChatGPT).
	// Menutup modal kembali ke beranda. Error OAuth (?oauth=...) diteruskan ke modal.
	import { onMount } from 'svelte';
	import { page } from '$app/stores';
	import { t } from '$lib/i18n';
	import ChatRoom from '$lib/ChatRoom.svelte';
	import { loginError, openLoginModal } from '$lib/ui';

	onMount(() => {
		const oauth = $page.url.searchParams.get('oauth');
		if (oauth === 'akun_diblokir') loginError.set(t().login.oauthBlocked);
		else if (oauth === 'ditolak') loginError.set(t().login.oauthDenied);
		openLoginModal();
	});
</script>

<svelte:head>
	<title>Masuk — AiSenpai</title>
</svelte:head>

<ChatRoom />
