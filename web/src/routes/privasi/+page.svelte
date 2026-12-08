<script lang="ts">
	import Icon from '$lib/Icon.svelte';
	import { dict } from '$lib/i18n';
</script>

<svelte:head>
	<title>{$dict.privacy.title}</title>
</svelte:head>

<div class="container narrow">
	<p><a href="/"><Icon name="arrow-left" /> {$dict.common.back}</a></p>
	<h1>{$dict.privacy.heading}</h1>
	<p class="muted small">{$dict.privacy.updated}</p>
	{#each $dict.privacy.paragraphs as p (p)}
		<p>{p}</p>
	{/each}
</div>

<style>
	.narrow {
		max-width: 680px;
	}
</style>
