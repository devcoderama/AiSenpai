<script lang="ts">
	import { page } from '$app/stores';
	import ChatRoom from '$lib/ChatRoom.svelte';
</script>

{#key $page.params.id}
	<ChatRoom id={$page.params.id ?? null} />
{/key}
